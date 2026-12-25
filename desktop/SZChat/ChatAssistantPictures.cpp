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
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QScrollBar>

#include <algorithm>

// Pictures and files for the Assistant: pasted, dropped or chosen, above its field, and in the conversation. They stay in memory only.
using namespace ChatUi;

namespace {

constexpr auto kMost = 6; // Pictures for one message.
constexpr auto kFiles = 10; // For one message, with its pictures.
constexpr auto kRows = 4; // Files on show above the field.
constexpr auto kSide = 2048; // Enough to read a screenshot.
constexpr auto kFile = 100 * 1024 * 1024;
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

// A file, and what goes along of it.
QWidget *fileCard(const QString &name, const QString &note, int width, bool sent) {
	const auto result = new QWidget();
	const auto box = new QVBoxLayout(result);
	box->setContentsMargins(0, st::line, 0, st::line);
	box->setSpacing(st::line);
	const auto title = ChatHide::personal(label({}, u"name"_q));
	title->ensurePolished();
	title->setText(title->fontMetrics().elidedText(legible(name.simplified()), Qt::ElideMiddle, width));
	title->setToolTip(u"<span>"_q + name.toHtmlEscaped() + u"</span>"_q);
	if (sent) title->setAlignment(Qt::AlignRight);
	box->addWidget(title);
	if (!note.isEmpty()) {
		const auto words = label(note, u"meta"_q);
		words->ensurePolished();
		// Without a fixed width it would break into as many lines as it can. On one line it needs neither.
		const auto broken = !sent || words->sizeHint().width() > width;
		if (sent && broken) words->setFixedWidth(width);
		if (sent) words->setAlignment(Qt::AlignRight);
		words->setWordWrap(broken);
		box->addWidget(words);
	}
	return result;
}

QString counted(int pictures) {
	return pictures == 1 ? QObject::tr("1 picture") : QObject::tr("%1 pictures").arg(pictures);
}

}

void ChatUi::leaveBehind(AssistantTurn &turn) {
	turn.away = !turn.pictures.isEmpty();
	for (auto &file : turn.files) if (file.inside && file.inside->kind != FileInside::Kind::Closed) file.inside = nullptr;
}

QJsonArray ChatUi::turnsForModel(const QList<AssistantTurn> &turns, const ModelTakes &takes) {
	auto last = qsizetype(-1);
	for (auto i = qsizetype(); i != turns.size(); ++i) if (!turns.at(i).files.isEmpty()) last = i;
	auto result = QJsonArray();
	for (auto i = qsizetype(); i != turns.size(); ++i) {
		const auto &turn = turns.at(i);
		const auto shown = !turn.away && takes.pictures.value_or(true) ? turn.pictures : QList<QByteArray>();
		auto told = turn.told;
		if (const auto count = int(turn.pictures.size() - shown.size()) + turn.gone) {
			told = (told + u"\n\n(%1 sent with this message can’t be seen any more.)"_q.arg(count == 1 ? u"1 picture"_q : u"%1 pictures"_q.arg(count))).trimmed();
		}
		auto content = QJsonValue(told);
		if (!shown.isEmpty() || !turn.files.isEmpty()) {
			auto parts = QJsonArray{ textPart(told.trimmed().isEmpty() ? u"(The person sent this without any words.)"_q : told) };
			for (const auto &picture : shown) {
				parts.append(QJsonObject{ { u"type"_q, u"image_url"_q },
					{ u"image_url"_q, QJsonObject{ { u"url"_q, u"data:image/jpeg;base64,"_q + QString::fromLatin1(picture.toBase64()) } } } });
			}
			const auto shares = fileShares(turn.files, takes);
			for (auto j = qsizetype(); j != shares.size(); ++j) for (const auto part : fileParts(turn.files.at(j), shares.at(j))) parts.append(part);
			// Most models keep what comes again and again for a while by themselves, which costs less. These want to be told how far.
			if (i == last && takes.model.startsWith(u"anthropic/")) {
				auto end = textPart(u"(This was the last file.)"_q);
				end.insert(u"cache_control"_q, QJsonObject{ { u"type"_q, u"ephemeral"_q } });
				parts.append(end);
			}
			content = parts;
		}
		result.append(QJsonObject{ { u"role"_q, turn.user ? u"user"_q : u"assistant"_q }, { u"content"_q, content } });
	}
	return result;
}

// Without the last step it only says whether these can be added.
bool ChatWindow::State::takeAdded(const QMimeData *data, bool commit) {
	if (talkFile().isEmpty()) return false;
	auto files = QStringList();
	for (const auto &url : data->urls()) if (url.isLocalFile()) files.append(url.toLocalFile());
	if (!files.isEmpty()) {
		if (commit) addToTalk(files);
		return true;
	}
	// A picture copied in a browser may bring its address along. Words win over their picture.
	const auto text = data->text().trimmed();
	const auto address = data->urls().size() == 1 && data->urls().front() == QUrl(text);
	if (!data->hasImage() || (!text.isEmpty() && !address)) return false;
	if (commit) addToTalk({}, qvariant_cast<QImage>(data->imageData()));
	return true;
}

void ChatWindow::State::attachToTalk() {
	const auto path = talkFile();
	if (path.isEmpty()) return;
	const auto files = QFileDialog::getOpenFileNames(w, tr("Attach files"));
	if (talkFile() == path && !files.isEmpty()) addToTalk(files);
}

// These files, or this picture.
void ChatWindow::State::addToTalk(const QStringList &given, const QImage &image) {
	const auto path = talkFile();
	auto files = given;
	files.removeIf([](const QString &file) { return !QFileInfo(file).isFile(); });
	const auto folders = files.size() < given.size();
	const auto now = talk.pending.value(path);
	const auto room = std::max<qsizetype>(0, kFiles - now.pictures.size() - now.files.size() - talk.reading);
	const auto asked = given.isEmpty() ? 1 : files.size(), count = std::min<qsizetype>(asked, room);
	const auto many = tr("A message can have up to %1 files. The others weren’t added.").arg(kFiles);
	if (!count) return notify(asked ? many : tr("Folders can’t be added here. Add the files in them."));
	files = files.mid(0, count);
	talk.reading += int(count);
	QThreadPool::globalInstance()->start([=, this, app = QPointer<QObject>(qApp), guard = QPointer<State>(this)] {
		auto made = AssistantAdded();
		auto unread = 0;
		const auto picture = [&](const QByteArray &bytes) { if (bytes.isEmpty()) ++unread; else made.pictures.append(bytes); };
		if (given.isEmpty()) picture(packed(image));
		for (const auto &file : files) {
			if (!pictureFile(file)) made.files.append(assistantFile(file));
			else picture(QFileInfo(file).size() > kFile ? QByteArray() : packed(ChatPreview::chosen(file, kSide)));
		}
		if (app) QMetaObject::invokeMethod(app, [=, this] {
			if (!guard) return;
			talk.reading -= int(count);
			const auto after = talk.reading ? talk.after : std::exchange(talk.after, false);
			auto &pending = talk.pending[path];
			const auto fit = made.pictures.mid(0, std::max<qsizetype>(0, kMost - pending.pictures.size()));
			pending.pictures += fit;
			pending.files += made.files;
			if (pending.empty()) talk.pending.remove(path);
			showPending();
			if (unread) return notify(count == 1 ? tr("Couldn’t read this picture.") : tr("Couldn’t read some of these pictures."));
			if (fit.size() < made.pictures.size()) return notify(tr("A message can have up to %1 pictures. The others weren’t added.").arg(kMost));
			if (count < asked) return notify(many);
			if (folders) return notify(tr("Folders can’t be added here. Add the files in them."));
			if (talkFile() != path) return;
			if (after && !talk.reading) return submitAssistantPrompt();
			if (!fit.isEmpty()) modelTakes([=, this](ModelTakes takes) {
				if (!takes.pictures.value_or(true) && talkFile() == path && !talk.pending.value(path).pictures.isEmpty() && !agent->working()) saySightless();
			});
		}, Qt::QueuedConnection);
	});
	assistantComposer->setFocus();
}

// Those of the next message, above the field.
void ChatWindow::State::showPending() {
	const auto path = talkFile();
	const auto now = path.isEmpty() ? AssistantAdded() : talk.pending.value(path);
	clear(talk.added);
	talk.addedLine->setVisible(!now.empty());
	if (now.empty()) return;
	const auto dropped = [=, this] {
		const auto left = talk.pending.value(path);
		if (left.empty()) talk.pending.remove(path);
		if (left.pictures.isEmpty() && std::exchange(talk.sightless, false) && !agent->working()) assistantProblem({});
		showPending();
		assistantComposer->setFocus();
	};
	if (!now.pictures.isEmpty()) {
		const auto line = panel();
		const auto across = new QHBoxLayout(line);
		across->setContentsMargins(0, 0, 0, 0);
		across->setSpacing(st::unit);
		for (auto i = qsizetype(); i != now.pictures.size(); ++i) {
			const auto &bytes = now.pictures.at(i);
			const auto show = tile(bytes, st::avatar, w->devicePixelRatioF(), u"assistantPending"_q);
			connect(show, &QPushButton::clicked, this, [=, this] { lookAt(bytes); });
			across->addWidget(show);
			const auto drop = iconButton(u"assistantDropPicture"_q, tr("Remove picture"), u"close"_q);
			setIcon(drop, u"close"_q, palette);
			connect(drop, &QPushButton::clicked, this, [=, this] {
				auto &left = talk.pending[path].pictures;
				if (i < left.size()) left.removeAt(i);
				dropped();
			});
			across->addWidget(drop);
		}
		across->addStretch(1);
		talk.added->addWidget(line);
	}
	if (!now.files.isEmpty()) {
		const auto takes = takesNow();
		if (!takes) modelTakes([=, this](ModelTakes) { if (talkFile() == path) showPending(); });
		const auto shares = takes ? fileShares(now.files, *takes) : QList<FileShare>();
		auto rows = talk.added;
		// More of them would leave no room for the conversation.
		if (now.files.size() > kRows) {
			const auto view = scroll(u"assistantPendingFiles"_q, &rows);
			view->setFixedHeight(kRows * st::avatar);
			talk.added->addWidget(view);
		}
		for (auto i = qsizetype(); i != now.files.size(); ++i) {
			const auto line = panel();
			const auto across = new QHBoxLayout(line);
			across->setContentsMargins(0, 0, 0, 0);
			across->setSpacing(st::gap);
			const auto card = fileCard(now.files.at(i).name, i < shares.size() ? shares.at(i).note : QString(), st::columnWidth, false);
			card->setObjectName(u"assistantPendingFile"_q);
			across->addWidget(card, 1);
			const auto drop = iconButton(u"assistantDropFile"_q, tr("Remove file"), u"close"_q);
			setIcon(drop, u"close"_q, palette);
			connect(drop, &QPushButton::clicked, this, [=, this] {
				auto &left = talk.pending[path].files;
				if (i < left.size()) left.removeAt(i);
				dropped();
			});
			across->addWidget(drop);
			rows->addWidget(line);
		}
	}
	talk.added->addWidget(label(tr("What you attach goes to OpenRouter and the company that runs the model, also with your next questions."), u"meta"_q, true));
}

void ChatWindow::State::saySightless() {
	assistantProblem(tr("This agent’s model can’t look at pictures. Choose another model for it, or remove the pictures."),
		tr("Agent settings"), [this] { agent->settings(); });
	talk.sightless = true;
}

// Empty as long as the list of models isn’t here yet.
std::optional<ModelTakes> ChatWindow::State::takesNow() const {
	auto result = ModelTakes{ .model = assistantModel };
	if (assistantModels.isEmpty()) return talk.listless ? std::optional(result) : std::nullopt;
	for (const auto value : assistantModels) {
		const auto entry = value.toObject();
		if (str(entry, "id") != assistantModel) continue;
		const auto takes = obj(entry, "architecture")[u"input_modalities"_q].toArray();
		if (!takes.isEmpty()) {
			result.pictures = takes.contains(u"image"_q);
			result.pdf = takes.contains(u"file"_q);
		}
		result.context = entry[u"context_length"].toInteger();
		break;
	}
	return result;
}

// Where it isn’t known, OpenRouter says it then.
void ChatWindow::State::modelTakes(std::function<void(ModelTakes)> done) {
	const auto once = std::make_shared<std::function<void(ModelTakes)>>(std::move(done));
	const auto answer = [=, this] {
		const auto say = std::exchange(*once, nullptr);
		if (!say) return;
		talk.listless = assistantModels.isEmpty();
		say(*takesNow());
	};
	QTimer::singleShot(kModels, this, answer);
	loadModels([=](bool) { answer(); });
}

// Those of a message that was sent.
void ChatWindow::State::appendAdded(const AssistantTurn &turn) {
	if (!turn.pictures.isEmpty() || turn.gone) {
		const auto line = panel();
		const auto across = new QHBoxLayout(line);
		across->setContentsMargins(0, 0, 0, 0);
		across->setSpacing(st::unit);
		across->addStretch(1);
		const auto say = [&](const QString &words, const QString &name) {
			const auto note = label(words, u"meta"_q);
			note->setObjectName(name);
			across->addWidget(note);
		};
		if (turn.gone) say(tr("%1, not kept after SZ Chat was closed").arg(counted(turn.gone)), u"assistantPicturesGone"_q);
		if (turn.away) say(turn.pictures.size() == 1 ? tr("Add it again to ask about it.") : tr("Add them again to ask about them."), u"assistantPicturesAway"_q);
		for (const auto &bytes : turn.pictures) {
			const auto show = tile(bytes, 2 * st::avatar, w->devicePixelRatioF(), u"assistantSentPicture"_q);
			connect(show, &QPushButton::clicked, this, [=, this] { lookAt(bytes); });
			across->addWidget(show);
		}
		assistantMessages->addWidget(line);
	}
	if (turn.files.isEmpty()) return;
	const auto takes = takesNow();
	const auto shares = fileShares(turn.files, takes.value_or(ModelTakes()));
	for (auto i = qsizetype(); i != turn.files.size(); ++i) {
		const auto &file = turn.files.at(i);
		const auto line = panel();
		const auto across = new QHBoxLayout(line);
		across->setContentsMargins(0, 0, 0, 0);
		across->addStretch(1);
		// These don’t depend on the model.
		const auto known = takes || !file.inside || file.inside->kind == FileInside::Kind::Closed;
		const auto card = fileCard(file.name, known ? shares.at(i).note : QString(), st::sideMin, true);
		card->setObjectName(u"assistantSentFile"_q);
		across->addWidget(card);
		assistantMessages->addWidget(line);
	}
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
