#include "ChatWindowState.h"

#if defined(Q_OS_MACOS) || defined(Q_OS_WIN) || defined(Q_OS_LINUX)

#include "ChatImageScan.h"

#include <QtCore/QBuffer>
#include <QtCore/QFile>
#include <QtCore/QMimeData>
#include <QtCore/QRegularExpression>
#include <QtCore/QStringDecoder>
#include <QtCore/QThreadPool>
#include <QtCore/QUrl>
#include <QtGui/QClipboard>
#include <QtGui/QDesktopServices>
#include <QtGui/QDropEvent>
#include <QtGui/QKeyEvent>
#include <QtGui/QShortcut>
#include <QtWidgets/QApplication>
#include <QtWidgets/QFileDialog>

#include <algorithm>
#include <optional>

using namespace ChatUi;

namespace {

constexpr auto kPictureBytes = 64 * 1024 * 1024;

QString localFile(const QMimeData *data) {
	const auto links = data ? data->urls() : QList<QUrl>();
	return links.isEmpty() ? QString() : links.first().toLocalFile();
}

bool hasPicture(const QMimeData *data) {
	return data && (data->hasImage() || !localFile(data).isEmpty());
}

QByteArray readPicture(const QString &path) {
	auto file = QFile(path);
	return file.size() <= kPictureBytes && file.open(QFile::ReadOnly) ? file.readAll() : QByteArray();
}

QByteArray picture(const QMimeData *data) {
	// A file copied in Finder comes with its icon as an image. Read the file itself.
	const auto path = localFile(data);
	if (!path.isEmpty()) return readPicture(path);
	auto result = QByteArray();
	auto buffer = QBuffer(&result);
	const auto image = data ? qvariant_cast<QImage>(data->imageData()) : QImage();
	if (!image.isNull() && buffer.open(QIODevice::WriteOnly)) image.save(&buffer, "PNG", 90);
	return result;
}

class PictureDrop final : public QObject {
public:
	PictureDrop(QWidget *target, std::function<void(QByteArray)> dropped)
	: QObject(target), _dropped(std::move(dropped)) {
		target->setAcceptDrops(true);
		target->installEventFilter(this);
	}

private:
	bool eventFilter(QObject *, QEvent *event) override {
		const auto type = event->type();
		if (type != QEvent::DragEnter && type != QEvent::DragMove && type != QEvent::Drop) return false;
		const auto drop = static_cast<QDropEvent*>(event);
		if (!hasPicture(drop->mimeData())) return false;
		drop->setDropAction(Qt::CopyAction);
		drop->accept();
		if (type == QEvent::Drop) {
			const auto bytes = picture(drop->mimeData());
			QTimer::singleShot(0, this, [=, this] { _dropped(bytes); });
		}
		return true;
	}

	std::function<void(QByteArray)> _dropped;

};

// Pasting with the keys, before the field takes the words of it.
class PasteKey final : public QObject {
public:
	PasteKey(QObject *parent, std::function<bool()> paste) : QObject(parent), _paste(std::move(paste)) {
	}

private:
	bool eventFilter(QObject *, QEvent *event) override {
		return event->type() == QEvent::KeyPress && static_cast<QKeyEvent*>(event)->matches(QKeySequence::Paste) && _paste();
	}

	std::function<bool()> _paste;

};

QString friendsIdIn(const QString &text) {
	static const auto shape = QRegularExpression(
		u"^@?([a-z]+(?:[-\u2010\u2011][a-z]+){1,2})\\z"_q, QRegularExpression::CaseInsensitiveOption);
	const auto match = shape.match(text);
	if (text.size() > 128 || !match.hasMatch()) return {};
	return match.captured(1).toLower().replace(u'\u2010', u'-').replace(u'\u2011', u'-');
}

// The fields of one of our own codes, or nothing if any part of it is not as agreed.
QHash<QString, QString> fieldsIn(const QString &text, QStringView start) {
	if (!text.startsWith(start) || text.size() > 3000) return {};
	QHash<QString, QString> fields;
	for (const auto &part : text.mid(start.size()).split(u'&')) {
		const auto equals = part.indexOf(u'=');
		const auto key = part.left(equals);
		if (equals < 1 || fields.contains(key)) return {};
		static const auto plain = QRegularExpression(u"^(?:[!$'-;=?-Z_a-z~]|%[0-9A-Fa-f]{2})+\\z"_q);
		const auto raw = part.mid(equals + 1);
		if (!plain.match(raw).hasMatch()) return {};
		auto decode = QStringDecoder(QStringDecoder::Utf8);
		const QString value = decode(QByteArray::fromPercentEncoding(raw.toLatin1()));
		if (decode.hasError()) return {};
		fields.insert(key, value);
	}
	return fields;
}

// The name is shown in a question. It must not be able to rearrange that question.
bool nameFits(const QString &name) {
	if (name.trimmed().isEmpty() || name.toUcs4().size() > 80) return false;
	for (const auto c : name) {
		if (!c.isPrint() && !c.isSurrogate()) return false;
	}
	return true;
}

// The name of the channel that a reader link opens.
QString channelIn(const QString &text) {
	const auto fields = fieldsIn(text, u"szchat://channel?");
	static const auto key = QRegularExpression(u"^[A-Za-z0-9_-]{43}\\z"_q);
	const auto host = QUrl(fields.value(u"host"_q), QUrl::StrictMode);
	const auto name = fields.value(u"name"_q);
	return fields.size() == 4 && fields.value(u"v"_q) == u"1" && nameFits(name)
		&& name.toUcs4().size() <= 64 && name.trimmed() == name && key.match(fields.value(u"key"_q)).hasMatch() && host.isValid() && host.scheme() == u"https"
		&& !host.host().isEmpty() && host.userInfo().isEmpty() && !host.hasQuery() && !host.hasFragment()
		&& host.path().isEmpty() ? name : QString();
}

// The connection code of plugins/PROTOCOL.md, or nothing if anything about it is unexpected.
QJsonObject connectionIn(const QString &text) {
	const auto fields = fieldsIn(text, u"szchat://connect?");
	static const auto source = QRegularExpression(u"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}\\z"_q);
	static const auto code = QRegularExpression(u"^[0-9a-f]{32}\\z"_q);
	static const auto id = QRegularExpression(u"^[a-z]+(-[a-z]+){1,2}\\z"_q);
	static const auto key = QRegularExpression(u"^[A-Za-z0-9._~:=+/-]{16,256}\\z"_q);
	static const auto direct = QRegularExpression(
		u"^(?:(?:[0-9.]{7,15}|\\[[0-9A-Fa-f:.]{2,45}\\]):[0-9]{1,5}(?:,(?!\\z)|\\z)){1,6}\\z"_q);
	const auto name = fields.value(u"name"_q);
	static const auto endpoint = QRegularExpression(u"^[A-Za-z0-9_-]{43}\\z"_q);
	const auto hints = int(fields.contains(u"relay"_q)) + int(fields.contains(u"direct"_q));
	if (fields.size() != 6 + hints + (hints ? 1 : 0) || fields.value(u"v"_q) != u"1" || !nameFits(name)
		|| fields.value(u"id"_q).size() > 128
		|| !id.match(fields.value(u"id"_q)).hasMatch()
		|| !source.match(fields.value(u"source"_q)).hasMatch()
		|| !code.match(fields.value(u"code"_q)).hasMatch()
		|| !key.match(fields.value(u"key"_q)).hasMatch()) return {};
	if (hints && !endpoint.match(fields.value(u"endpoint"_q)).hasMatch()) return {};
	if (fields.contains(u"relay"_q)) {
		const auto relay = fields.value(u"relay"_q);
		const auto url = QUrl(relay, QUrl::StrictMode);
		if (relay.size() > 200 || !url.isValid() || url.scheme() != u"https" || url.host().isEmpty()) return {};
	}
	if (fields.contains(u"direct"_q) && (fields.value(u"direct"_q).size() > 400
			|| !direct.match(fields.value(u"direct"_q)).hasMatch())) return {};
	auto result = QJsonObject{ { "friends_id", fields.value(u"id"_q) }, { "source", fields.value(u"source"_q) },
		{ "name", name.trimmed() }, { "code", fields.value(u"code"_q) },
		{ "key", fields.value(u"key"_q) } };
	for (const auto &hint : { u"endpoint"_q, u"relay"_q }) {
		if (fields.contains(hint)) result.insert(hint, fields.value(hint));
	}
	if (fields.contains(u"direct"_q)) {
		result.insert(u"direct"_q, QJsonArray::fromStringList(fields.value(u"direct"_q).split(u',')));
	}
	return result;
}

QString addressIn(const QString &text) {
	const auto url = QUrl(text, QUrl::StrictMode);
	return url.isValid() && url.scheme() == u"https" && !url.host().isEmpty()
		? QString::fromLatin1(url.toEncoded()) : QString();
}

}

QPushButton *ChatWindow::State::scanButton() {
	const auto result = iconButton(u"scan"_q, tr("Scan QR code"), u"scan"_q);
	connect(result, &QPushButton::clicked, this, [this] { scanCode(); });
	new PictureDrop(result, [this](const QByteArray &bytes) { scanCode(bytes); });
	return result;
}

void ChatWindow::State::scanCode(QByteArray dropped, const QString &person) {
	if (dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"scanDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Scan QR code"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	// A picture finds somebody, but only the camera can check who they are.
	const auto onlyCamera = !person.isEmpty();
	const auto view = label(onlyCamera ? QString() : tr("Drop a picture of the code here"), u"dropArea"_q);
	view->setObjectName(u"scanView"_q);
	view->setAlignment(Qt::AlignCenter);
	view->setFixedHeight((st::columnWidth - 2 * st::margin) * 9 / 16);
	box->addWidget(view);
	const auto problem = label({}, u"warning"_q, true);
	problem->setObjectName(u"scanProblem"_q);
	problem->hide();
	box->addWidget(problem);
	const auto choices = new QHBoxLayout();
	box->addLayout(choices);
	const auto more = new QHBoxLayout();
	box->addLayout(more);
	const auto tell = [=](const QString &text) {
		problem->setText(text);
		problem->setVisible(!text.isEmpty());
	};
	const auto finish = [=, this, guard = QPointer<QDialog>(popup)](const QList<ChatImageScan::Code> &codes, bool live) {
		if (!guard || !guard->isVisible()) return;
		guard->accept();
		QTimer::singleShot(0, this, [=, this] { useCodes(codes, live, person); });
	};
	const auto read = [=, guard = QPointer<QDialog>(popup)](const QByteArray &bytes) {
		if (!guard) return;
		if (bytes.isEmpty()) {
			tell(tr("Couldn’t open this picture."));
			return;
		}
		tell({});
		QThreadPool::globalInstance()->start([=] {
			const auto result = ChatImageScan::recognize(bytes, false);
			QMetaObject::invokeMethod(qApp, [=] {
				if (!guard) return;
				if (!result.codes.isEmpty()) finish(result.places, false);
				else tell(result.failed ? tr("Couldn’t open this picture.")
					: tr("No readable QR code in this picture. Try a larger or sharper one."));
			}, Qt::QueuedConnection);
		});
	};
#if defined(Q_OS_MACOS) || defined(Q_OS_LINUX)
	const auto camera = std::make_shared<std::unique_ptr<ChatImageScan::Camera>>();
	connect(popup, &QDialog::finished, popup, [=] { camera->reset(); });
	const auto live = button(tr("Use camera"), u"scanCamera"_q);
	connect(live, &QPushButton::clicked, popup, [=] {
		tell({});
		live->setEnabled(false);
		*camera = std::make_unique<ChatImageScan::Camera>(ChatImageScan::Camera::Handlers{
			[=](const QImage &image) {
				const auto ratio = view->devicePixelRatioF();
				auto shown = QPixmap::fromImage(image.scaled(view->size() * ratio,
					Qt::KeepAspectRatio, Qt::SmoothTransformation));
				shown.setDevicePixelRatio(ratio);
				view->setPixmap(shown);
			},
			[=](const QList<ChatImageScan::Code> &codes) { finish(codes, true); },
			[=](bool denied) {
				live->setEnabled(true);
				tell(denied ? tr("Allow camera access in System Settings.") : tr("No camera is available."));
			},
		});
	});
	choices->addWidget(live);
	if (onlyCamera) {
		popup->show();
		live->click();
		return;
	}
#endif
	const auto choose = button(tr("Choose picture…"), u"scanFile"_q);
	connect(choose, &QPushButton::clicked, popup, [=] {
		const auto path = QFileDialog::getOpenFileName(popup, tr("Choose picture"), {},
			tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.webp *.gif *.tif *.tiff *.bmp)"_q);
		if (!path.isEmpty()) read(readPicture(path));
	});
	choices->addWidget(choose);
	const auto paste = button(tr("Paste picture"), u"scanPaste"_q);
	connect(paste, &QPushButton::clicked, popup, [=] {
		const auto data = QGuiApplication::clipboard()->mimeData();
		if (hasPicture(data)) read(picture(data));
		else tell(tr("Copy a picture of the code first, then paste it here."));
	});
	connect(new QShortcut(QKeySequence::Paste, popup), &QShortcut::activated, paste, &QPushButton::click);
	more->addWidget(paste);
	const auto grab = button(tr("Capture from screen"), u"scanCapture"_q);
	connect(grab, &QPushButton::clicked, popup, [=, this] {
		tell({});
		grab->setEnabled(false);
		ChatImageScan::capture(w, [=, guard = QPointer<QDialog>(popup)](ChatImageScan::Taken taken, const QByteArray &bytes) {
			if (!guard) return;
			grab->setEnabled(true);
			if (taken == ChatImageScan::Taken::Yes) return read(bytes);
			if (taken == ChatImageScan::Taken::NotAllowed) tell(tr("Allow SZ Chat under Screen & System Audio Recording in System Settings, then open SZ Chat again."));
			if (taken == ChatImageScan::Taken::Missing) tell(tr("Press ⌃⇧⌘4, drag across the code, then choose Paste picture."));
		});
	});
	more->addWidget(grab);
	new PictureDrop(popup, read);
	popup->show();
	if (!dropped.isNull()) read(dropped);
}

void ChatWindow::State::useCodes(const QList<ChatImageScan::Code> &found, bool camera, const QString &whose) {
	if (found.isEmpty() || (dialog && dialog->isVisible())) return;
	auto codes = QStringList();
	for (const auto &code : found) codes.append(code.text);
	const auto ready = [this] {
		if (!online) notify(tr("SZ Chat is still starting. Scan the code again in a moment."));
		return online;
	};
	if (whose.isEmpty()) for (const auto &code : codes) {
		const auto connection = plugin.extended ? connectionIn(code) : QJsonObject();
		if (connection.isEmpty()) continue;
		if (ready()) connectApp(connection);
		return;
	}
	if (whose.isEmpty()) for (const auto &code : codes) {
		const auto name = feedback.supported ? channelIn(code) : QString();
		if (name.isEmpty()) continue;
		if (ready()) addChannel(code, name);
		return;
	}
	for (const auto &code : codes) {
		const auto person = friendsIdIn(code);
		if (person.isEmpty()) continue;
		if (!ready()) return;
		if (!checks.supported) return addFriends(person);
		const auto same = std::find_if(found.cbegin(), found.cend(), [&](const ChatImageScan::Code &one) { return one.text == code; });
		return scannedPerson(*same, camera, whose);
	}
	if (!whose.isEmpty()) return notify(tr("This isn’t a friend’s QR code."));
	for (const auto &code : codes) {
		const auto address = addressIn(code);
		if (address.isEmpty()) continue;
		showLink(address);
		return;
	}
	if (confirm(tr("SZ Chat can’t use this code."), {}, tr("Copy"))) ChatImageScan::copy(codes.first());
}

bool ChatWindow::isCode(const QString &text) {
	const auto words = text.trimmed();
	return !friendsIdIn(words).isEmpty() || !connectionIn(words).isEmpty() || !channelIn(words).isEmpty();
}

void ChatWindow::useCode(const QString &text) {
	reopen();
	if (_state) _state->useCode(text);
}

void ChatWindow::State::useCode(const QString &text) {
	codeSeen.since.start();
	useLater(text);
}

// SZ Chat may just be starting, or something else may be open that has to be answered first.
void ChatWindow::State::useLater(const QString &text) {
	codeSeen.text = text;
	if (codeSeen.since.elapsed() > 60000) {
		codeSeen.text.clear();
		return notify(tr("Couldn’t open the link. Try it again."));
	}
	if (!online || inbox.isEmpty() || dialog || QApplication::activeModalWidget()) return codeSeen.again.start(200);
	codeSeen.text.clear();
	useCodes({ { text, {}, {} } }, false, {});
}

bool ChatWindow::State::pasteCode() {
	const auto data = QGuiApplication::clipboard()->mimeData();
	if (!data) return false;
	const auto words = data->text().trimmed();
	if (words.startsWith(u"szchat://"_q, Qt::CaseInsensitive) || (words.startsWith(u'@') && !friendsIdIn(words).isEmpty())) {
		w->useCode(words);
		return true;
	}
	// A picture copied in a browser may bring its address along. Other words win over their picture.
	const auto path = localFile(data);
	const auto address = data->urls().size() == 1 && data->urls().front() == QUrl(words);
	if (path.isEmpty() ? !data->hasImage() || (!words.isEmpty() && !address) : !pictureFile(path)) return false;
	QThreadPool::globalInstance()->start([this, bytes = picture(data), guard = QPointer<QObject>(this)] {
		const auto result = ChatImageScan::recognize(bytes, false);
		QMetaObject::invokeMethod(qApp, [=, this] {
			if (!guard) return;
			if (!result.places.isEmpty()) useCodes(result.places, false, {});
			else notify(result.failed ? tr("Couldn’t open this picture.") : tr("No readable QR code in this picture. Try a larger or sharper one."));
		}, Qt::QueuedConnection);
	});
	return true;
}

void ChatWindow::State::takesCodes(QLineEdit *field) {
	field->installEventFilter(new PasteKey(field, [this] { return pasteCode(); }));
	// Pasted with the menu or typed. The field may have cut it.
	connect(field, &QLineEdit::textChanged, field, [=, this](const QString &text) {
		if (!text.trimmed().startsWith(u"szchat://"_q, Qt::CaseInsensitive)) return;
		const auto copied = QGuiApplication::clipboard()->text().trimmed();
		if (!copied.startsWith(text.trimmed())) return;
		QTimer::singleShot(0, field, [=, this] {
			field->clear();
			w->useCode(copied);
		});
	});
}

// Offers the code in a picture that is about to be sent.
void ChatWindow::State::lookForCode(const QStringList &paths) {
	if (paths == codeSeen.paths) return;
	codeSeen.paths = paths;
	codeSeen.found.clear();
	codeSeen.use->hide();
	auto pictures = QStringList();
	for (const auto &path : paths) if (pictureFile(path) && pictures.size() < 10) pictures.append(path);
	if (pictures.isEmpty()) return;
	QThreadPool::globalInstance()->start([=, this, guard = QPointer<QObject>(this)] {
		auto found = QList<ChatImageScan::Code>();
		for (const auto &path : pictures) {
			if (const auto bytes = readPicture(path); !bytes.isEmpty()) found = ChatImageScan::recognize(bytes, false).places;
			if (!found.isEmpty()) break;
		}
		if (found.isEmpty()) return;
		QMetaObject::invokeMethod(qApp, [=, this] {
			if (!guard || codeSeen.paths != paths) return;
			codeSeen.found = found;
			codeSeen.use->show();
		}, Qt::QueuedConnection);
	});
}

void ChatWindow::State::showLink(const QString &address) {
	if (dialog && dialog->isVisible()) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"scannedLink"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Web link"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto text = new QPlainTextEdit(address);
	text->setObjectName(u"scannedAddress"_q);
	text->setAccessibleName(tr("Web link"));
	text->setReadOnly(true);
	text->setFrameShape(QFrame::NoFrame);
	text->setWordWrapMode(QTextOption::WrapAnywhere);
	const auto lines = std::clamp(int(address.size()) / 46 + 1, 1, 9);
	text->setFixedHeight(lines * text->fontMetrics().lineSpacing() + st::margin);
	box->addWidget(text);
	const auto choices = new QHBoxLayout();
	choices->addStretch();
	choices->addWidget(control(u"cancelLink"_q, tr("Cancel"), [popup] { popup->reject(); }));
	choices->addWidget(control(u"copyLink"_q, tr("Copy"), [=] {
		ChatImageScan::copy(address);
		popup->accept();
	}));
	choices->addWidget(control(u"openLink"_q, tr("Open"), [=] {
		QDesktopServices::openUrl(QUrl::fromEncoded(address.toLatin1(), QUrl::StrictMode));
		popup->accept();
	}, true));
	box->addLayout(choices);
	popup->show();
}

#else

QPushButton *ChatWindow::State::scanButton() { return nullptr; }
void ChatWindow::State::scanCode(QByteArray, const QString &) {}

#endif
