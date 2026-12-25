#include "ChatAgent.h"
#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtCore/QBuffer>
#include <QtCore/QFileInfo>
#include <QtCore/QMimeData>
#include <QtCore/QThreadPool>
#include <QtGui/QImageWriter>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtGui/QScreen>
#include <QtWidgets/QDialog>
#include <QtWidgets/QScrollBar>

#include <algorithm>

// Pictures for the Assistant: pasted or dropped, above its field, and in the conversation. They stay in memory only.
using namespace ChatUi;

namespace {

constexpr auto kMost = 6; // For one message.
constexpr auto kSide = 2048; // Enough to read a screenshot.
constexpr auto kFile = 100 * 1024 * 1024;
constexpr auto kLooks = 2; // So many messages go to the model with their pictures.
constexpr auto kModels = 6000; // Milliseconds for the list of models.

// As the model gets it.
QByteArray packed(QImage image) {
	if (image.isNull()) return {};
	if (std::max(image.width(), image.height()) > kSide) image = image.scaled(kSide, kSide, Qt::KeepAspectRatio, Qt::SmoothTransformation);
	auto flat = QImage(image.size(), QImage::Format_RGB32);
	flat.fill(Qt::white);
	{
		image.setDevicePixelRatio(1);
		auto p = QPainter(&flat);
		p.drawImage(0, 0, image);
	}
	auto result = QByteArray();
	auto buffer = QBuffer(&result);
	auto writer = QImageWriter(&buffer, "JPEG");
	writer.setQuality(88);
	return buffer.open(QIODevice::WriteOnly) && writer.write(flat) ? result : QByteArray();
}

QPixmap square(const QByteArray &bytes, int side, qreal scale) {
	const auto size = int(side * scale);
	const auto image = QImage::fromData(bytes).scaled(size, size, Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
	auto result = QPixmap(size, size);
	result.fill(Qt::transparent);
	auto p = QPainter(&result);
	p.setRenderHint(QPainter::Antialiasing);
	auto path = QPainterPath();
	path.addRoundedRect(result.rect(), st::radius * scale, st::radius * scale);
	p.setClipPath(path);
	p.drawImage((size - image.width()) / 2, (size - image.height()) / 2, image);
	p.end();
	result.setDevicePixelRatio(scale);
	return result;
}

QPushButton *tile(const QByteArray &bytes, int side, qreal scale, const QString &name) {
	const auto result = ChatHide::personal(new QPushButton());
	result->setObjectName(name);
	result->setFlat(true);
	result->setCursor(Qt::PointingHandCursor);
	result->setAccessibleName(QObject::tr("Show picture"));
	result->setStyleSheet(u"QPushButton { border: none; background: transparent; padding: 0; margin: 0; min-height: 0; }"_q);
	result->setIcon(QIcon(square(bytes, side, scale)));
	result->setIconSize({ side, side });
	result->setFixedSize(side, side);
	return result;
}

QString counted(int pictures) {
	return pictures == 1 ? QObject::tr("1 picture") : QObject::tr("%1 pictures").arg(pictures);
}

}

// What the model gets for each message. Only the newest ones with pictures still show them, and none if it can’t see.
QJsonArray ChatUi::turnsForModel(const QList<AssistantTurn> &turns, bool sees) {
	auto shown = QSet<qsizetype>();
	for (auto i = turns.size(); sees && i-- > 0 && shown.size() < kLooks;) if (!turns.at(i).pictures.isEmpty()) shown.insert(i);
	auto result = QJsonArray();
	for (auto i = qsizetype(); i != turns.size(); ++i) {
		const auto &turn = turns.at(i);
		auto content = QJsonValue(turn.told);
		if (shown.contains(i)) {
			auto parts = QJsonArray{ QJsonObject{ { u"type"_q, u"text"_q },
				{ u"text"_q, turn.told.trimmed().isEmpty() ? u"(The person sent this without any words.)"_q : turn.told } } };
			for (const auto &picture : turn.pictures) {
				parts.append(QJsonObject{ { u"type"_q, u"image_url"_q },
					{ u"image_url"_q, QJsonObject{ { u"url"_q, u"data:image/jpeg;base64,"_q + QString::fromLatin1(picture.toBase64()) } } } });
			}
			content = parts;
		} else if (const auto count = int(turn.pictures.size()) + turn.gone) {
			content = (turn.told + u"\n\n(%1 sent with this message can’t be seen any more.)"_q
				.arg(count == 1 ? u"1 picture"_q : u"%1 pictures"_q.arg(count))).trimmed();
		}
		result.append(QJsonObject{ { u"role"_q, turn.user ? u"user"_q : u"assistant"_q }, { u"content"_q, content } });
	}
	return result;
}

// Without the last step it only says whether these can be added.
bool ChatWindow::State::takePictures(const QMimeData *data, bool commit) {
	const auto path = talkFile();
	if (path.isEmpty()) return false;
	auto files = QStringList();
	for (const auto &url : data->urls()) if (url.isLocalFile()) files.append(url.toLocalFile());
	auto image = QImage();
	if (files.isEmpty()) {
		// A picture copied in a browser may bring its address along. Words win over their picture.
		const auto text = data->text().trimmed();
		const auto address = data->urls().size() == 1 && data->urls().front() == QUrl(text);
		if (!data->hasImage() || (!text.isEmpty() && !address)) return false;
		if (!commit) return true;
		image = qvariant_cast<QImage>(data->imageData());
	} else {
		const auto fine = std::ranges::all_of(files, [](const QString &file) { return QFileInfo(file).isFile() && pictureFile(file); });
		if (!commit) return fine;
		if (!fine) {
			notify(tr("Only pictures can be added here."));
			return true;
		}
	}
	const auto count = files.isEmpty() ? 1 : int(files.size());
	if (talk.pending.value(path).size() + talk.reading + count > kMost) {
		notify(tr("Add up to %1 pictures to one message.").arg(kMost));
		return true;
	}
	talk.reading += count;
	QThreadPool::globalInstance()->start([=, this, app = QPointer<QObject>(qApp), guard = QPointer<State>(this)] {
		auto made = QList<QByteArray>();
		if (files.isEmpty()) made.append(packed(image));
		for (const auto &file : files) made.append(QFileInfo(file).size() > kFile ? QByteArray() : packed(ChatPreview::chosen(file, kSide)));
		if (app) QMetaObject::invokeMethod(app, [=, this] {
			if (!guard) return;
			talk.reading -= count;
			const auto after = talk.reading ? talk.after : std::exchange(talk.after, false);
			for (const auto &one : made) if (!one.isEmpty()) talk.pending[path].append(one);
			showPending();
			if (made.contains(QByteArray())) return notify(count == 1 ? tr("Couldn’t read this picture.") : tr("Couldn’t read some of these pictures."));
			if (talkFile() != path) return;
			if (after && !talk.reading) return submitAssistantPrompt();
			modelSees([=, this](bool sees) {
				if (!sees && talkFile() == path && !talk.pending.value(path).isEmpty() && !agent->working()) saySightless();
			});
		}, Qt::QueuedConnection);
	});
	assistantComposer->setFocus();
	return true;
}

// Those of the next message, above the field.
void ChatWindow::State::showPending() {
	const auto path = talkFile();
	const auto pictures = path.isEmpty() ? QList<QByteArray>() : talk.pending.value(path);
	clear(talk.pictures);
	for (auto i = qsizetype(); i != pictures.size(); ++i) {
		const auto &bytes = pictures.at(i);
		const auto show = tile(bytes, st::avatar, w->devicePixelRatioF(), u"assistantPending"_q);
		connect(show, &QPushButton::clicked, this, [=, this] { lookAt(bytes); });
		talk.pictures->addWidget(show);
		const auto drop = iconButton(u"assistantDropPicture"_q, tr("Remove picture"), u"close"_q);
		setIcon(drop, u"close"_q, palette);
		connect(drop, &QPushButton::clicked, this, [=, this] {
			auto &left = talk.pending[path];
			if (i < left.size()) left.removeAt(i);
			if (left.isEmpty()) {
				talk.pending.remove(path);
				if (std::exchange(talk.sightless, false) && !agent->working()) assistantProblem({});
			}
			showPending();
			assistantComposer->setFocus();
		});
		talk.pictures->addWidget(drop);
	}
	talk.pictures->addStretch(1);
	talk.picturesLine->setVisible(!pictures.isEmpty());
}

void ChatWindow::State::saySightless() {
	assistantProblem(tr("This agent’s model can’t look at pictures. Choose another model for it, or remove the pictures."),
		tr("Agent settings"), [this] { agent->settings(); });
	talk.sightless = true;
}

// Also yes where that isn’t known, as OpenRouter says it then.
void ChatWindow::State::modelSees(std::function<void(bool)> done) {
	const auto model = assistantModel;
	const auto once = std::make_shared<std::function<void(bool)>>(std::move(done));
	const auto answer = [=, this] {
		const auto say = std::exchange(*once, nullptr);
		if (!say) return;
		for (const auto value : assistantModels) {
			const auto entry = value.toObject();
			if (str(entry, "id") != model) continue;
			const auto takes = obj(entry, "architecture")[u"input_modalities"_q].toArray();
			return say(takes.isEmpty() || takes.contains(u"image"_q));
		}
		say(true);
	};
	QTimer::singleShot(kModels, this, answer);
	loadModels([=](bool) { answer(); });
}

// Those of a message that was sent.
void ChatWindow::State::appendPictures(const AssistantTurn &turn) {
	if (turn.pictures.isEmpty() && !turn.gone) return;
	const auto line = panel();
	const auto across = new QHBoxLayout(line);
	across->setContentsMargins(0, 0, 0, 0);
	across->setSpacing(st::unit);
	across->addStretch(1);
	if (turn.gone) {
		const auto note = label(tr("%1, not kept after SZ Chat was closed").arg(counted(turn.gone)), u"meta"_q);
		note->setObjectName(u"assistantPicturesGone"_q);
		across->addWidget(note);
	}
	for (const auto &bytes : turn.pictures) {
		const auto show = tile(bytes, 2 * st::avatar, w->devicePixelRatioF(), u"assistantSentPicture"_q);
		connect(show, &QPushButton::clicked, this, [=, this] { lookAt(bytes); });
		across->addWidget(show);
	}
	assistantMessages->addWidget(line);
}

void ChatWindow::State::lookAt(const QByteArray &bytes) {
	const auto image = QImage::fromData(bytes);
	if (image.isNull()) return;
	const auto popup = new QDialog(w);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"assistantLook"_q);
	popup->setWindowTitle(tr("Picture"));
	popup->setWindowModality(Qt::WindowModal);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto scale = w->devicePixelRatioF();
	const auto most = (w->screen()->availableSize() * 0.7 * scale);
	auto still = QPixmap::fromImage(image.width() > most.width() || image.height() > most.height()
		? image.scaled(most, Qt::KeepAspectRatio, Qt::SmoothTransformation) : image);
	still.setDevicePixelRatio(scale);
	const auto view = ChatHide::personal(new QLabel());
	view->setPixmap(still);
	view->setAlignment(Qt::AlignCenter);
	view->setAccessibleName(tr("Picture"));
	box->addWidget(view, 1);
	const auto bottom = new QHBoxLayout();
	bottom->addStretch(1);
	bottom->addWidget(control(u"assistantLookClose"_q, tr("Close"), [popup] { popup->accept(); }));
	box->addLayout(bottom);
	popup->show();
}
