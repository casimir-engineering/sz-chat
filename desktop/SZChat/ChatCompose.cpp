#include "ChatFind.h"
#include "ChatOutgoing.h"
#include "ChatRows.h"
#include "ChatWindowState.h"
#include "ChatPreview.h"
#include "ChatWords.h"

#include <QtCore/QBuffer>
#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QMimeData>
#include <QtCore/QStandardPaths>
#include <QtCore/QThreadPool>
#include <QtCore/QUrl>
#include <QtGui/QTextCursor>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QScrollBar>

#include <algorithm>

using namespace ChatUi;

namespace {

constexpr auto kChannelText = 8000; // Characters.
constexpr auto kWideAt = QChar(0xFF20); // The @ of a Chinese keyboard.

QStringList localFiles(const QMimeData *data) {
	auto result = QStringList();
	for (const auto &url : data->urls()) {
		if (url.isLocalFile()) result.append(url.toLocalFile());
	}
	return result;
}

// A pasted picture or a voice message has no file yet. It stays until it has surely been sent.
QString outgoingFolder() {
#ifdef SZCHAT_LOCAL_ONLY
	const auto app = u"/SZChat-Local/Outgoing"_q;
#else
	const auto app = u"/SZChat/Outgoing"_q;
#endif
	return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + app;
}

QString outgoingFile(const QString &name) {
	const auto folder = outgoingFolder() + u"/"_q + token();
	if (!QDir().mkpath(folder)) return {};
	QFile::setPermissions(outgoingFolder(), QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner);
	return folder + u"/"_q + name;
}

// A recording that waits. Earlier versions kept it as the file they would send.
bool recorded(const QString &path) {
	return path.startsWith(outgoingFolder()) && (path.endsWith(u".caf"_q) || path.endsWith(u".m4a"_q));
}

QString keepPicture(const QImage &image) {
	const auto path = image.isNull() ? QString() : outgoingFile(u"Picture.png"_q);
	return !path.isEmpty() && image.save(path, "PNG") ? path : QString();
}

void forgetOldFiles() {
	const auto before = QDateTime::currentDateTime().addDays(-30);
	for (const auto &folder : QDir(outgoingFolder()).entryInfoList(QDir::Dirs | QDir::NoDotAndDotDot)) {
		if (folder.lastModified() < before) QDir(folder.absoluteFilePath()).removeRecursively();
	}
}

}

bool ChatUi::pictureFile(const QString &path) {
	static const auto known = QStringList{ u"png"_q, u"jpg"_q, u"jpeg"_q, u"heic"_q, u"webp"_q, u"gif"_q };
	return known.contains(QFileInfo(path).suffix().toLower());
}

QWidget *ChatWindow::State::buildNoticeLine() {
	noticeLine = panel(u"noticeLine"_q);
	const auto row = new QHBoxLayout(noticeLine);
	row->setContentsMargins(st::margin, st::gap, st::inset, st::gap);
	row->setSpacing(st::gap);
	noticeWords = ChatHide::personal(label({}, u"name"_q, true));
	row->addWidget(noticeWords, 1);
	noticeUpdate = control(u"updateFromChat"_q, tr("Update"), [this] { updateNow(); }, true);
	row->addWidget(noticeUpdate);
	noticeLine->hide();
	return noticeLine;
}

void ChatWindow::State::refreshNoticeLine() {
	const auto banner = obj(conversation, "banner");
	const auto text = legible(str(banner, "text"));
	noticeWords->setText(text);
	noticeUpdate->setVisible(str(banner, "kind") == u"update_required" && w->findChild<QPushButton*>(u"appUpdate"_q));
	noticeLine->setVisible(online && !text.isEmpty());
}

QWidget *ChatWindow::State::updateCard() {
	const auto card = panel(u"card"_q);
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	box->setSpacing(st::gap);
	box->addWidget(label(legible(str(obj(inbox, "banner"), "text")), u"name"_q, true));
	if (w->findChild<QPushButton*>(u"appUpdate"_q)) {
		box->addWidget(control(u"updateFromList"_q, tr("Update"), [this] { updateNow(); }, true), 0, Qt::AlignLeft);
	}
	return card;
}

// The page shows how far it is, and has the button that installs the version once it is there.
void ChatWindow::State::updateNow() {
	profile();
	const auto button = w->findChild<QPushButton*>(u"appUpdate"_q);
	if (button && button->isEnabled()) button->click();
}

void ChatWindow::State::buildComposer(QVBoxLayout *chat) {
	forgetOldFiles();
	writer = panel();
	const auto written = new QVBoxLayout(writer);
	written->setContentsMargins(0, 0, 0, 0);
	written->setSpacing(0);
	chat->addWidget(buildCompareLine());
	chat->addWidget(buildNoticeLine());
	chat->addWidget(writer);
	extraBar = panel();
	extraBar->setObjectName(u"extraBar"_q);
	const auto extra = new QHBoxLayout(extraBar);
	extra->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto words = new QVBoxLayout();
	words->setSpacing(st::line);
	extraTitle = new Elided({}, u"section"_q);
	extraText = ChatHide::personal(new Elided({}, u"meta"_q));
	words->addWidget(extraTitle);
	words->addWidget(extraText);
	extraNote = label({}, u"meta"_q, true);
	words->addWidget(extraNote);
	extra->addLayout(words, 1);
	extraChat = ChatHide::personal(control(u"answerDirectly"_q, {}, [this] {
		channelAnswer(obj(drafts.value(draftKey).quote, "person"));
	}));
	extra->addWidget(extraChat);
	const auto drop = iconButton(u"stopExtras"_q, tr("Cancel"), u"close"_q);
	connect(drop, &QPushButton::clicked, this, &State::stopExtras);
	extra->addWidget(drop);
	written->addWidget(extraBar);
	extraBar->hide();

	attachmentBar = panel();
	const auto picking = new QVBoxLayout(attachmentBar);
	picking->setContentsMargins(0, 0, 0, 0);
	picking->setSpacing(st::unit);
	attachmentNote = label({}, u"meta"_q, true);
	attachmentNote->setObjectName(u"filesNote"_q);
	const auto files = new QHBoxLayout();
	picking->addLayout(files);
	attachmentNote->setContentsMargins(st::inset, 0, st::inset, st::gap);
	picking->addWidget(attachmentNote);
	files->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	attachmentPictures = new QHBoxLayout();
	attachmentPictures->setSpacing(st::unit);
	files->addLayout(attachmentPictures);
	attachmentNames = new Elided({}, u"section"_q);
	files->addWidget(attachmentNames, 1);
	attachmentOriginal = new QCheckBox(tr("Original"));
	attachmentOriginal->setObjectName(u"originalPhotos"_q);
	attachmentOriginal->setToolTip(tr("Send in full quality. This can take much longer."));
	attachmentOriginal->setAccessibleDescription(attachmentOriginal->toolTip());
	connect(attachmentOriginal, &QCheckBox::clicked, this, [this](bool on) {
		auto &draft = drafts[draftKey];
		draft.original = on;
		draft.nonce.clear();
	});
	codeSeen.use = control(u"useFoundCode"_q, tr("Use code"), [this] { useCodes(codeSeen.found, false, {}); });
	codeSeen.use->setToolTip(tr("Use the QR code in this picture"));
	codeSeen.use->hide();
	files->addWidget(codeSeen.use);
	files->addWidget(attachmentOriginal);
	const auto clearFiles = iconButton(u"clearFiles"_q, tr("Remove files"), u"close"_q);
	connect(clearFiles, &QPushButton::clicked, this, [this] {
		auto &draft = drafts[draftKey];
		draft.paths.clear();
		draft.original = false;
		draft.nonce.clear();
		refreshComposer();
	});
	files->addWidget(clearFiles);
	written->addWidget(attachmentBar);

	mentions.box = new QListWidget();
	mentions.box->setObjectName(u"mentions"_q);
	mentions.box->setAccessibleName(tr("Members"));
	mentions.box->setFocusPolicy(Qt::NoFocus);
	mentions.box->setIconSize({ st::icon, st::icon });
	mentions.box->hide();
	connect(mentions.box, &QListWidget::itemClicked, this, &State::takeSuggestion);
	written->addWidget(mentions.box);

	written->addWidget(buildWritingBar());

	composerBar = panel(u"composerBar"_q);
	const auto inputs = new QHBoxLayout(composerBar);
	inputs->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	inputs->addWidget(buildWritingButton());
	attach = iconButton(u"attach"_q, tr("Attach files"), u"attach"_q);
	connect(attach, &QPushButton::clicked, this, &State::attachFiles);
	inputs->addWidget(attach);
	composer = new Composer();
	composer->submit = [this] {
		if (mentions.box->isVisible() && mentions.box->currentItem()) takeSuggestion();
		else sendDraft();
	};
	composer->files = [this](const QMimeData *data, bool commit) { return takeFiles(data, commit); };
	composer->installEventFilter(this);
	inputs->addWidget(composer, 1);
	stickers.button = iconButton(u"stickers"_q, tr("Stickers"), u"sticker"_q);
	stickers.button->hide();
	connect(stickers.button, &QPushButton::clicked, this, &State::showStickers);
	inputs->addWidget(stickers.button);
	voice.start = iconButton(u"recordVoice"_q, tr("Record voice message"), u"voice"_q);
	connect(voice.start, &QPushButton::clicked, this, &State::startVoice);
	inputs->addWidget(voice.start);
	sendButton = iconButton(u"send"_q, tr("Send message"), u"send"_q);
	connect(sendButton, &QPushButton::clicked, this, &State::sendDraft);
	inputs->addWidget(sendButton);
	connect(composer, &QPlainTextEdit::textChanged, this, [this] {
		if (filling || draftKey.isEmpty()) return;
		auto &draft = drafts[draftKey];
		draft.text = composer->toPlainText();
		draft.nonce.clear();
		if (writing.key == draftKey && draft.text != writing.asked) stopWriting();
		// Nothing is left of the translation, or it was undone in the field.
		if (draft.text.trimmed().isEmpty() || draft.text == draft.own) draft.forgetOwn();
		refreshComposer();
		suggestMembers();
		tellTyping(composer->toPlainText().isEmpty() ? u"none"_q : u"text"_q);
	});
	connect(composer, &QPlainTextEdit::cursorPositionChanged, this, [this] {
		if (mentions.box->isVisible()) suggestMembers();
	});
	written->addWidget(composerBar);

	closedNote = label({}, u"meta"_q, true);
	closedNote->setObjectName(u"closedNote"_q);
	closedNote->setAlignment(Qt::AlignCenter);
	closedNote->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	closedNote->hide();
	chat->addWidget(closedNote);

	buildVoice(chat);

	picked.bar = panel(u"composerBar"_q);
	const auto picks = new QHBoxLayout(picked.bar);
	picks->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	picked.count = label({}, u"name"_q);
	picks->addWidget(picked.count, 1);
	picked.copy = control(u"copyPicks"_q, tr("Copy"), [this] { copyItems(picked.keys); });
	picked.forward = control(u"forwardPicks"_q, tr("Forward…"), [this] { forward(picked.keys); });
	picked.remove = control(u"deletePicks"_q, tr("Delete…"), [this] { removeItems(picked.keys); });
	picked.translate = control(u"translatePicks"_q, tr("Translate"), [this] {
		const auto keys = picked.keys;
		stopPicking();
		translateMessages(keys);
	});
	for (const auto each : { picked.copy, picked.translate, picked.forward, picked.remove }) picks->addWidget(each);
	picks->addWidget(control(u"stopPicking"_q, tr("Cancel"), [this] { stopPicking(); }));
	picked.bar->hide();
	chat->addWidget(picked.bar);

	thread->setAcceptDrops(true);
	thread->installEventFilter(this);
}

void ChatWindow::State::showDraft(const QString &key) {
	if (draftKey != key) return;
	filling = true;
	composer->setPlainText(drafts.value(key).text);
	composer->moveCursor(QTextCursor::End);
	filling = false;
	refreshComposer();
}

// What was quoted, as the page shows it in the reader’s language. Empty where there is no translation.
QString ChatWindow::State::answered(const Quote &quote) const {
	if (quote.text.isEmpty()) return {};
	for (const auto value : shownItems()) {
		const auto item = value.toObject();
		const auto meaning = translated(item);
		if (meaning.isEmpty() || flag(obj(item, "translation"), "uncertain") || translation.original.contains(itemKey(item))) continue;
		if (quote.item.isEmpty() ? !plainText(item).startsWith(quote.text) : itemKey(item) != quote.item) continue;
		return meaning.left(240);
	}
	return {};
}

void ChatWindow::State::refreshExtras() {
	const auto draft = drafts.value(draftKey);
	const auto editing = !draft.editing.isEmpty();
	extraBar->setVisible(composerBar->isVisibleTo(writer) && (editing || !draft.quote.isEmpty()));
	extraBar->setEnabled(!draft.sending);
	if (editing) {
		extraTitle->setText(tr("Edit message"));
		extraText->setText(ChatWords::preview(plainText(itemWith(draft.editing))));
	} else {
		const auto sender = str(draft.quote, "sender");
		extraTitle->setText(sender.isEmpty() ? tr("Reply") : tr("Reply to %1").arg(legible(sender)));
		// What is sent stays as it was written.
		const auto words = str(draft.quote, "text");
		const auto meaning = answered({ sender, words, str(draft.quote, "item_id"), {} });
		extraText->setText(ChatWords::preview(meaning.isEmpty() ? words : ChatWords::covering(words, meaning)));
	}
	extraText->setAccessibleName(ChatWords::spoken(extraText->text()));
	extraText->setVisible(!extraText->text().isEmpty());
	// Who sent feedback is not in the channel and never sees an answer there.
	const auto outside = !editing && flag(draft.quote, "feedback");
	extraNote->setVisible(outside);
	if (outside) extraNote->setText(tr("The person who sent this feedback can’t see your answer."));
	const auto person = outside ? obj(draft.quote, "person") : QJsonObject();
	extraChat->setVisible(!person.isEmpty());
	if (!person.isEmpty()) extraChat->setText(answerTitle(person));
}

void ChatWindow::State::refreshComposer() {
	if (!draftAccount.isEmpty()) draftTimer.start();
	refreshCompareLine();
	refreshNoticeLine();
	// A linked app sends the signs as they are, unless it says otherwise.
	composer->useStyles(!linkedChat() || channelChat() || can("format"));
	const auto entry = obj(conversation, "composer");
	const auto allowed = online && !draftKey.isEmpty() && (grouped
		? flag(conversation, "can_send") && str(conversation, "state") == u"active"
		: flag(entry, "visible") && flag(entry, "enabled") && obj(conversation, "request").isEmpty());
	const auto recording = !voice.chat.isEmpty();
	const auto draft = drafts.value(draftKey);
	// Such as “You left this group.”, where one would write otherwise.
	closedNote->setText(grouped ? str(conversation, "notice") : QString());
	closedNote->setVisible(!closedNote->text().isEmpty() && picked.keys.isEmpty());
	voice.kept->setVisible(allowed && picked.keys.isEmpty() && !recording && showVoice());
	voice.kept->setEnabled(!draft.sending);
	composerBar->setVisible(allowed && picked.keys.isEmpty() && !recording && !voice.kept->isVisibleTo(w));
	if (!currentCall.isEmpty()) VoicePlayer::get().stop();
	const auto editing = !draft.editing.isEmpty();
	const auto shown = allowed && picked.keys.isEmpty();
	attachmentBar->setVisible(shown && !draft.paths.isEmpty() && !editing && !recording && !voice.kept->isVisibleTo(w));
	auto names = QStringList();
	for (const auto &path : draft.paths) names.push_back(recorded(path)
		? tr("Voice message") : QFileInfo(path).fileName());
	if (attachmentNames->text() != names.join(u" · "_q)) {
		clear(attachmentPictures);
		for (const auto &path : draft.paths) {
			if (attachmentPictures->count() == 4) break;
			if (!pictureFile(path)) continue;
			auto picture = QPixmap::fromImage(ChatPreview::chosen(path, int(st::avatar * w->devicePixelRatioF())));
			if (picture.isNull()) continue;
			picture.setDevicePixelRatio(w->devicePixelRatioF());
			const auto view = new QLabel();
			view->setPixmap(picture);
			view->setAccessibleName(QFileInfo(path).fileName());
			attachmentPictures->addWidget(view);
		}
		attachmentNames->setText(names.join(u" · "_q));
		attachmentOriginal->setProperty("photos", std::any_of(draft.paths.begin(), draft.paths.end(), ChatOutgoing::isPhoto));
	}
	lookForCode(draft.paths);
	attachmentOriginal->setVisible(linkedChat() && !channelChat() && attachmentOriginal->property("photos").toBool());
	attachmentOriginal->setChecked(draft.original);
	// Who can’t get them yet.
	attachmentNote->setText(grouped ? str(conversation, "files_note") : QString());
	attachmentNote->setVisible(!attachmentNote->text().isEmpty());
	attachmentBar->setEnabled(!draft.sending);
	auto prompt = str(entry, "placeholder");
	// Nothing goes out before that. What is written meanwhile waits.
	const auto from = grouped ? QJsonObject() : obj(contact(id), "app");
	if (const auto need = needOf(str(from, "id")); !from.isEmpty() && !need.isEmpty()) prompt = str(need, "title");
	composer->setPlaceholderText(prompt.isEmpty() ? tr("Write a message…") : legible(prompt));
	composer->viewport()->update(); // Qt goes on showing the words that were there before.
	composer->setEnabled(allowed); // Also while a message goes out, so that no letter of the next one is lost.
	attach->setVisible((can("file") || can("photo")) && !editing);
	const auto only = can("photo") && !can("file") ? tr("Attach pictures") : tr("Attach files");
	attach->setToolTip(only);
	attach->setAccessibleName(only);
	attach->setEnabled(allowed && !draft.sending);
	stickers.button->setVisible(canSticker() && !editing);
	stickers.button->setEnabled(allowed);
	sendButton->setEnabled(allowed && !draft.sending
		&& (!draft.text.trimmed().isEmpty() || (!draft.paths.isEmpty() && !editing)));
	const auto speak = can("voice") && ChatVoice::available() && currentCall.isEmpty()
		&& draft.text.isEmpty() && draft.paths.isEmpty();
	voice.start->setVisible(speak);
	voice.start->setEnabled(allowed && !draft.sending);
	sendButton->setVisible(!speak);
	refreshExtras();
	refreshWriting();
}

void ChatWindow::State::attachFiles() {
	if (!attach->isVisible() || !composerBar->isVisible()) return;
	const auto active = chatToken;
	const auto pictures = !can("file");
	const auto files = QFileDialog::getOpenFileNames(w, pictures ? tr("Attach pictures") : tr("Attach files"), {},
		pictures ? tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.webp *.gif)"_q : QString());
	if (active != chatToken || files.isEmpty() || !composerBar->isVisible()) return;
	addFiles(files);
}

bool ChatWindow::State::addFiles(const QStringList &files) {
	auto &draft = drafts[draftKey];
	auto next = draft.paths;
	for (const auto &path : files) {
		const auto file = QFileInfo(path);
		if (!file.isFile() || file.isSymLink() || !file.isReadable() || next.contains(path)) continue;
		if (pictureFile(path) ? !can("photo") && !can("file") : !can("file")) continue;
		next.push_back(path);
	}
	if (next.size() > 100) {
		notify(tr("Select up to 100 files at once."));
		return true;
	}
	if (next == draft.paths) return false;
	draft.paths = next;
	draft.nonce.clear();
	refreshComposer();
	composer->setFocus();
	return true;
}

// The library knows who in the group is in the way.
QString ChatWindow::State::noFiles() const {
	const auto why = grouped ? str(conversation, "files_note") : QString();
	return why.isEmpty() ? tr("You can’t send pictures or files in this chat.") : why;
}

// Without the last step it only says whether these can be sent in this chat.
bool ChatWindow::State::takeFiles(const QMimeData *data, bool commit) {
	const auto draft = drafts.value(draftKey);
	if (!composerBar->isVisible()) return false;
	if (draft.sending) return commit && !localFiles(data).isEmpty(); // Or their addresses would land in the text.
	const auto open = attach->isVisibleTo(writer);
	const auto files = localFiles(data);
	const auto refuse = [&] {
		notify(!draft.editing.isEmpty() ? tr("You can’t add files while you edit a message.")
			: !open ? noFiles()
			: tr("You can only send pictures here, not other files."));
		return true;
	};
	if (!files.isEmpty()) {
		const auto fits = std::count_if(files.cbegin(), files.cend(), [&](const QString &path) {
			return open && QFileInfo(path).isFile() && (can("file") || pictureFile(path));
		});
		if (!commit) return fits > 0;
		const auto folders = std::any_of(files.cbegin(), files.cend(), [](const QString &path) { return QFileInfo(path).isDir(); });
		if (!fits && open && folders) {
			notify(tr("Folders can’t be sent. Compress the folder first."));
			return true;
		}
		if (!fits) return refuse();
		addFiles(files);
		if (fits < files.size()) {
			notify(folders ? tr("Folders can’t be sent. Compress them first.") : tr("You can only send pictures here. The other files were left out."));
		}
		return true;
	}
	// A picture copied in a browser may bring its address along. Words win over their picture.
	const auto words = data->text().trimmed();
	const auto address = data->urls().size() == 1 && data->urls().front() == QUrl(words);
	if (!data->hasImage() || (!words.isEmpty() && !address)) return false;
	if (!commit) return open;
	if (!open) return refuse();
	const auto path = keepPicture(qvariant_cast<QImage>(data->imageData()));
	if (path.isEmpty()) {
		notify(tr("Couldn’t add this picture."));
		return true;
	}
	return addFiles({ path });
}

void ChatWindow::State::startReply(const QJsonObject &item) {
	auto &draft = drafts[draftKey];
	if (!composerBar->isVisible() || draft.sending) return;
	if (!draft.editing.isEmpty()) stopExtras();
	const auto excerpt = plainText(item).toStdU32String();
	const auto mine = str(item, "direction") == u"out";
	auto sender = mine ? tr("You") : str(item, "sender");
	const auto from = obj(item, "feedback");
	if (sender.isEmpty()) sender = from.isEmpty() ? title->text() : tr("Feedback");
	auto &next = drafts[draftKey];
	next.quote = QJsonObject{ { u"item_id"_q, itemKey(item) }, { u"sender"_q, sender },
		{ u"text"_q, QString::fromUcs4(excerpt.data(), std::min(size_t(240), excerpt.size())) } };
	if (!from.isEmpty()) {
		next.quote.insert(u"feedback"_q, true);
		next.quote.insert(u"person"_q, obj(from, "contact"));
	}
	next.nonce.clear();
	refreshComposer();
	composer->setFocus();
}

void ChatWindow::State::startEdit(const QJsonObject &item) {
	auto &draft = drafts[draftKey];
	if (!composerBar->isVisible() || draft.sending) return;
	if (draft.editing.isEmpty() && (!draft.text.trimmed().isEmpty() || !draft.paths.isEmpty())) {
		notify(tr("Send or clear what you were writing first."));
		return;
	}
	draft = {};
	draft.editing = itemKey(item);
	draft.question = editQuestion(item);
	draft.text = plainText(item);
	showDraft(draftKey);
	composer->setFocus();
}

// Whether the message is here and no longer offers this: some apps allow it only for a short time.
bool ChatWindow::State::tooLate(const QString &key, const QString &command) const {
	const auto item = itemWith(key);
	const auto offers = item[u"actions"].toArray();
	return !item.isEmpty() && std::none_of(offers.begin(), offers.end(), [&](const QJsonValue &offer) {
		return offer[u"action"].toString() == command;
	});
}

// The changed text stays in the field, as a message of its own that isn’t sent yet.
void ChatWindow::State::endLateEdit() {
	auto &draft = drafts[draftKey];
	draft.editing.clear();
	draft.question = {};
	draft.nonce.clear();
	draftTimer.start();
	refreshComposer();
	notify(tr("It’s too late to change this message. Your text is still here. You can send it as a new message."));
}

bool ChatWindow::State::readyToEdit() {
	const auto key = draftKey;
	const auto draft = drafts.value(key);
	const auto late = [&] { return linkedChat() && tooLate(draft.editing, u"edit_message"_q); };
	if (late()) {
		endLateEdit();
		return false;
	}
	const auto item = itemWith(draft.editing);
	const auto ask = item.isEmpty() ? draft.question : editQuestion(item);
	if (ask.isEmpty()) return true;
	if (draft.text.trimmed() == plainText(item).trimmed()) {
		stopExtras(); // Nothing was changed.
		return false;
	}
	if (!confirm(str(ask, "title"), str(ask, "body"), str(ask, "confirm_label"))) return false;
	// The question may have stood there for a while.
	const auto now = drafts.value(key);
	if (!online || draftKey != key || now.sending || now.editing != draft.editing || now.text != draft.text) return false;
	if (late()) {
		endLateEdit();
		return false;
	}
	return true;
}

void ChatWindow::State::stopExtras() {
	auto &draft = drafts[draftKey];
	if (draft.sending) return;
	if (!draft.editing.isEmpty()) draft = {};
	draft.quote = {};
	draft.nonce.clear();
	showDraft(draftKey);
	composer->setFocus();
}

// Those of the chosen people whose “@Name” is still in the text, in its order.
static QJsonArray stillIn(const QString &text, QJsonArray chosen) {
	auto result = QJsonArray();
	for (auto at = text.indexOf(u'@'); at >= 0; at = text.indexOf(u'@', at + 1)) {
		auto best = -1;
		auto length = qsizetype(0);
		for (auto i = 0; i < chosen.size(); ++i) {
			const auto name = chosen[i][u"name"].toString();
			if (name.size() <= length || !QStringView(text).mid(at + 1).startsWith(name)) continue;
			best = i;
			length = name.size();
		}
		if (best >= 0) result.append(chosen.takeAt(best));
	}
	return result;
}

// The same as the library takes them.
static QJsonArray mentionedIn(const QString &text, const QJsonArray &chosen, bool group) {
	auto result = QJsonArray();
	for (const auto person : stillIn(text, chosen)) {
		result.append(QJsonObject{ { group ? u"conversation_id"_q : u"id"_q, person[u"id"] }, { u"name"_q, person[u"name"] } });
	}
	return result;
}

// The words at the start of the field are sent. What was written after them stays as it is, with the cursor in it.
void ChatWindow::State::takeOut(qsizetype length) {
	filling = true;
	auto cursor = QTextCursor(composer->document());
	cursor.setPosition(int(length), QTextCursor::KeepAnchor);
	cursor.removeSelectedText();
	composer->document()->clearUndoRedoStacks();
	filling = false;
}

void ChatWindow::State::sendDraft() {
	if (!sendButton->isEnabled() || !(composerBar->isVisible() || voice.kept->isVisible()) || !online) return;
	const auto key = draftKey;
	if (!drafts.value(key).editing.isEmpty() && !readyToEdit()) return;
	auto &draft = drafts[key];
	const auto linked = linkedChat();
	const auto written = !draft.text.trimmed().isEmpty();
	// A photo or file can be an answer without words of its own.
	const auto text = written || (!linked && !draft.quote.isEmpty() && !draft.paths.isEmpty());
	auto body = draft.text;
	if (!linked && text && !draft.quote.isEmpty()) {
		// Ordinary chats carry what is answered in front of the text.
		body = u"> "_q + str(draft.quote, "text").replace(u"\n"_q, u"\n> "_q) + u"\n\n"_q + body;
	}
	const auto limit = grouped ? 4096
		: obj(conversation, "composer")[u"max_text_bytes"].toInt(32768);
	if (body.toUtf8().size() > limit || (channelChat() && body.trimmed().toUcs4().size() > kChannelText)) {
		notify(tr("This message is too long. Shorten it or send it in parts."));
		return;
	}
	// Picked while the group could still take them.
	if (grouped && !draft.paths.isEmpty() && !can("file") && !can("photo")) return notify(noFiles());
	if (!readyToSend(draft.paths)) return;
	if (draft.nonce.isEmpty()) draft.nonce = token();
	const auto nonce = draft.nonce;
	const auto editing = draft.editing;
	if (text && draft.paths.size() > 20) {
		notify(written ? tr("A message can contain up to 20 files. Send more files without text.")
			: tr("A reply can contain up to 20 files."));
		return;
	}
	const auto words = grouped && draft.paths.isEmpty();
	auto args = QJsonObject{{ words ? u"group_id"_q : u"conversation_id"_q, grouped && !words ? u"group:"_q + id : id }};
	auto command = words ? u"send_group_message"_q : u"send_message"_q;
	if (text && (linked ? editing.isEmpty() : grouped && can("mention"))) {
		if (const auto people = mentionedIn(draft.text, draft.mentions, grouped); !people.isEmpty()) args.insert(u"mentions"_q, people);
	}
	if (!editing.isEmpty()) {
		command = u"edit_message"_q;
		args.insert(u"item_id"_q, editing);
		args.insert(u"text"_q, draft.text);
	} else {
		args.insert(u"client_token"_q, nonce);
		const auto quote = linked ? str(draft.quote, "item_id") : QString();
		if (!quote.isEmpty()) args.insert(u"quote_item_id"_q, quote);
		const auto whole = text || !quote.isEmpty();
		if (whole) args.insert(u"text"_q, body);
		if (!draft.paths.isEmpty()) {
			auto files = QJsonArray();
			for (const auto &path : draft.paths) {
				const auto info = QFileInfo(path);
				if (!info.isFile() || info.isSymLink() || !info.isReadable()) {
					notify(tr("%1 is no longer there. Remove it and try again.").arg(info.fileName()));
					return;
				}
				files.append(QJsonObject{
					{ u"path"_q, info.absoluteFilePath() },
					{ u"display_name"_q, info.fileName() },
				});
			}
			args.insert(whole ? u"attachments"_q : u"files"_q, files);
			if (!whole) command = u"send_files"_q;
		}
	}
	if (writing.key == key) stopWriting();
	draft.sending = true;
	const auto sent = draft.text;
	const auto field = composer->toPlainText(); // The same, but for a few signs that the field gives back differently.
	mentions.box->hide();
	// Before the button is switched off, which would pass the focus to the next one.
	if (composerBar->isVisible()) composer->setFocus();
	refreshComposer();
	const auto finish = [=, this](bool ok) {
		if (!drafts.contains(key)) return;
		auto &current = drafts[key];
		current.sending = false;
		const auto open = draftKey == key;
		if (ok && current.nonce == nonce) {
			drafts.remove(key);
			if (open) takeOut(composer->toPlainText().size());
		} else if (ok) {
			// Something was added meanwhile. Keep only what was not sent.
			auto gone = qsizetype(0);
			for (const auto &words : { sent, field }) {
				if (!gone && !words.isEmpty() && current.text.startsWith(words)) gone = words.size();
			}
			if (gone) {
				while (gone < current.text.size() && current.text[gone].isSpace()) ++gone;
			}
			const auto shown = open && composer->toPlainText() == current.text;
			current.text.remove(0, gone);
			current.paths.clear();
			current.original = false;
			current.quote = {};
			// Words of an edited message that were changed once more still belong to it.
			if (gone || current.text.isEmpty()) {
				current.editing.clear();
				current.question = {};
			}
			current.forgetOwn();
			if (shown) takeOut(gone);
			else showDraft(key);
		}
		draftTimer.start();
		if (open) {
			if (ok) {
				if (composer->toPlainText().isEmpty()) tellTyping(u"none"_q);
				if (!editing.isEmpty()) {}
				else if (flag(conversation, "has_later") || !highlighted.isEmpty()) jumpToMessage({});
				else history->verticalScrollBar()->setValue(history->verticalScrollBar()->maximum());
			}
			refreshComposer();
			// Whoever has gone on to write somewhere else, such as in the search, stays there.
			const auto focus = QApplication::focusWidget();
			if (!focus || !(focus->inherits("QLineEdit") || focus->inherits("QPlainTextEdit") || focus->inherits("QTextEdit"))) composer->setFocus();
		}
		refreshList();
		if (ok && editing.isEmpty() && open) showOpenOnly(false); // What was just written isn’t in there.
	};
	const auto slot = args.contains(u"attachments"_q) ? u"attachments"_q : u"files"_q;
	const auto pictures = args.contains(slot) && channelChat();
	if (!pictures && linked && args.contains(slot)) return sendLinked(command, args, slot, draft.original, finish);
	if (!pictures) return void(send(command, args, [=, this](bool ok, QJsonObject error) {
		finish(ok);
		const auto code = str(error, "code");
		if (!ok && linked && !editing.isEmpty() && draftKey == key && drafts.value(key).editing == editing
			&& (code == u"stale" || code == u"not_found")) endLateEdit();
	}));
	channelPictures(draft.paths, [=, this](QJsonArray ready, PictureFolder folder) {
		if (ready.isEmpty()) return finish(false);
		auto fields = args;
		fields.insert(slot, ready);
		send(command, fields, [=](bool ok, QJsonObject) {
			(void)folder;
			finish(ok);
		});
	});
}

void ChatWindow::State::sendLinked(const QString &command, QJsonObject args, const QString &slot, bool original, std::function<void(bool)> done) {
	// One at a time, so that messages stay in their order.
	static auto Line = QThreadPool();
	Line.setMaxThreadCount(1);
	Line.start([=, guard = QPointer<State>(this)]() mutable {
		auto files = args[slot].toArray();
		auto last = ChatOutgoing::File();
		for (auto i = 0; i < files.size(); ++i) {
			auto file = files[i].toObject();
			last = ChatOutgoing::ready({ str(file, "path"), str(file, "display_name") }, original);
			file.insert(u"path"_q, last.path);
			file.insert(u"display_name"_q, last.name);
			files[i] = file;
		}
		if (!files.isEmpty()) args.insert(slot, files);
		QMetaObject::invokeMethod(qApp, [=] {
			if (guard) guard->send(command, args, [=](bool ok, QJsonObject) {
				// Of several, or with words, some may be in the chat already.
				if (!ok && files.size() == 1 && command == u"send_files") ChatOutgoing::forget(last);
				done(ok);
			});
		});
	});
}

void ChatWindow::State::buildVoice(QVBoxLayout *chat) {
	voice.bar = panel(u"composerBar"_q);
	const auto recording = new QHBoxLayout(voice.bar);
	recording->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto dot = ChatHide::plain(new QLabel());
	dot->setObjectName(u"voiceDot"_q);
	dot->setFixedSize(10, 10);
	dot->setStyleSheet(u"background: #e0453a; border-radius: 5px;"_q);
	recording->addWidget(dot);
	voice.time = label({}, u"name"_q);
	voice.time->setMinimumWidth(QFontMetrics(ChatUi::font(st::text, true)).horizontalAdvance(u"00:00"_q));
	recording->addWidget(voice.time);
	voice.meter = new VoiceMeter();
	recording->addWidget(voice.meter, 1);
	recording->addWidget(control(u"discardVoice"_q, tr("Cancel"), [this] { stopVoice(false); }));
	const auto rest = iconButton(u"stopVoice"_q, tr("Pause"), u"pause"_q);
	connect(rest, &QPushButton::clicked, this, [this] { stopVoice(true); });
	recording->addWidget(rest);
	const auto sender = [&](QHBoxLayout *row, const QString &name) {
		const auto send = iconButton(name, tr("Send voice message"), u"send"_q);
		send->setProperty("kind", u"send"_q);
		connect(send, &QPushButton::clicked, this, &State::sendVoice);
		row->addWidget(send);
	};
	sender(recording, u"sendRecording"_q);
	voice.bar->hide();
	chat->addWidget(voice.bar);

	voice.kept = panel(u"composerBar"_q);
	const auto kept = new QHBoxLayout(voice.kept);
	kept->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto drop = iconButton(u"deleteVoice"_q, tr("Delete recording"), u"delete"_q);
	connect(drop, &QPushButton::clicked, this, &State::deleteVoice);
	kept->addWidget(drop);
	voice.strip = new VoiceStrip();
	kept->addWidget(voice.strip, 1);
	const auto more = iconButton(u"continueVoice"_q, tr("Continue recording"), u"voice"_q);
	connect(more, &QPushButton::clicked, this, &State::continueVoice);
	kept->addWidget(more);
	sender(kept, u"sendVoice"_q);
	voice.kept->hide();
	chat->addWidget(voice.kept);

	voice.tick.setInterval(50);
	connect(&voice.tick, &QTimer::timeout, this, [this] {
		voice.time->setText(voiceTime(voice.length + ChatVoice::seconds()));
		voice.meter->add(ChatVoice::level());
		tellTyping(u"voice"_q);
		if (!ChatVoice::running() || !currentCall.isEmpty() || !online) stopVoice(true);
	});
}

// Whether the draft is one recording and nothing else. Then it takes the place of the message field.
bool ChatWindow::State::showVoice() {
	const auto draft = drafts.value(draftKey);
	if (!ChatVoice::available() || draft.paths.size() != 1 || !draft.text.isEmpty() || !draft.quote.isEmpty()
		|| !draft.editing.isEmpty() || !recorded(draft.paths.front())) return false;
	const auto path = draft.paths.front();
	if (voice.strip->path() == path) return true;
	const auto shape = ChatVoice::shape(path);
	if (shape.length <= 0) return false;
	voice.strip->load(path, shape);
	return true;
}

void ChatWindow::State::startVoice() {
	const auto chat = draftKey;
	if (!voice.start->isVisible() || !voice.chat.isEmpty()) return;
	ChatVoice::access([=, this, guard = QPointer<QObject>(this)](bool granted) {
		if (!guard || chat != draftKey || !voice.start->isVisible() || !voice.chat.isEmpty()) return;
		if (!granted) {
			notify(tr("Allow SZ Chat under System Settings › Privacy & Security › Microphone to record voice messages."));
			return;
		}
		voice.before = {};
		voice.length = 0;
		recordVoice();
	});
}

void ChatWindow::State::recordVoice() {
	const auto left = 600 - voice.length;
	if (left < 1) {
		notify(tr("This recording can’t get longer. Send it, then record another."));
		return;
	}
	VoicePlayer::get().stop();
	voice.path = outgoingFile(u"Voice-%1.caf"_q.arg(QDateTime::currentMSecsSinceEpoch()));
	if (voice.path.isEmpty() || !ChatVoice::begin(voice.path, left)) {
		if (!voice.path.isEmpty()) QDir(QFileInfo(voice.path).absolutePath()).removeRecursively();
		notify(tr("Couldn’t start the microphone."));
		return;
	}
	voice.chat = draftKey;
	voice.time->setText(voiceTime(voice.length));
	voice.meter->clear();
	voice.tick.start();
	voice.bar->show();
	refreshComposer();
}

// Leaving the chat or a call ends the recording and keeps it in the chat’s draft.
void ChatWindow::State::stopVoice(bool keep) {
	if (voice.chat.isEmpty()) return;
	voice.tick.stop();
	tellTyping(u"none"_q);
	const auto length = ChatVoice::seconds();
	ChatVoice::end();
	const auto chat = std::exchange(voice.chat, {});
	const auto before = std::exchange(voice.before, {});
	auto path = std::exchange(voice.path, {});
	const auto forget = [](const QString &file) { QDir(QFileInfo(file).absolutePath()).removeRecursively(); };
	voice.bar->hide();
	auto &draft = drafts[chat];
	if (!keep) {
		forget(path);
		if (!before.path.isEmpty()) {
			forget(before.path);
			draft.paths.removeAll(before.path);
		}
	} else if (length >= .5 || !before.path.isEmpty()) {
		if (!before.path.isEmpty()) {
			// One file from now on. If that fails, what was there before stays.
			const auto whole = outgoingFile(u"Voice-%1.caf"_q.arg(QDateTime::currentMSecsSinceEpoch()));
			const auto joined = !whole.isEmpty() && ChatVoice::join({ before, { path } }, whole);
			if (joined) {
				draft.paths.removeAll(before.path);
				forget(before.path);
				forget(path);
				path = whole;
			} else {
				notify(tr("Couldn’t join the two recordings. Both are kept."));
			}
		}
		QFile::setPermissions(path, QFileDevice::ReadOwner | QFileDevice::WriteOwner);
		draft.paths.append(path);
	} else {
		forget(path);
	}
	draft.nonce.clear();
	refreshComposer();
	if (composerBar->isVisible()) composer->setFocus();
}

void ChatWindow::State::continueVoice() {
	if (!voice.kept->isVisible() || !voice.chat.isEmpty() || !currentCall.isEmpty()) return;
	const auto chat = draftKey;
	ChatVoice::access([=, this, guard = QPointer<QObject>(this)](bool granted) {
		if (!guard || chat != draftKey || !voice.kept->isVisible() || !voice.chat.isEmpty()) return;
		if (!granted) {
			notify(tr("Allow SZ Chat under System Settings › Privacy & Security › Microphone to record voice messages."));
			return;
		}
		voice.before = { voice.strip->path(), voice.strip->from(), voice.strip->to() };
		voice.length = voice.strip->length();
		recordVoice();
	});
}

void ChatWindow::State::deleteVoice() {
	if (!voice.kept->isVisible()) return;
	VoicePlayer::get().stop();
	auto &draft = drafts[draftKey];
	for (const auto &path : std::exchange(draft.paths, {})) QDir(QFileInfo(path).absolutePath()).removeRecursively();
	draft.nonce.clear();
	refreshComposer();
	composer->setFocus();
}

void ChatWindow::State::sendVoice() {
	stopVoice(true);
	if (voice.kept->isVisible()) sendDraft();
}

// Turns a recording into the file that every app knows as a voice message, without what was cut off.
bool ChatWindow::State::readyToSend(QStringList &paths) {
	for (auto &path : paths) {
		if (!recorded(path)) continue;
		const auto cut = voice.strip->path() == path && (voice.strip->from() > 0 || voice.strip->to() < 1);
		if (path.endsWith(u".m4a"_q) && !cut) continue;
		VoicePlayer::get().stop();
		const auto file = outgoingFile(u"Voice-%1.m4a"_q.arg(QDateTime::currentMSecsSinceEpoch()));
		const auto part = cut ? ChatVoice::Piece{ path, voice.strip->from(), voice.strip->to() } : ChatVoice::Piece{ path };
		if (file.isEmpty() || !ChatVoice::join({ part }, file)) {
			notify(tr("Couldn’t prepare this recording. Try again."));
			return false;
		}
		QFile::setPermissions(file, QFileDevice::ReadOwner | QFileDevice::WriteOwner);
		QDir(QFileInfo(path).absolutePath()).removeRecursively();
		path = file;
	}
	return true;
}

// The word being written after an @, if the cursor stands in one. What looks like a mail address is none.
static QString mentionWord(const QPlainTextEdit *edit, int *start = nullptr) {
	const auto cursor = edit->textCursor();
	const auto before = edit->toPlainText().left(cursor.position());
	const auto at = std::max(before.lastIndexOf(u'@'), before.lastIndexOf(kWideAt));
	if (cursor.hasSelection() || at < 0) return {};
	const auto last = at ? before[at - 1] : QChar(u' ');
	if (last.unicode() < 128 && (last.isLetterOrNumber() || u"._%+-"_q.contains(last))) return {};
	const auto word = before.mid(at);
	if (word.size() > 40 || word.contains(u'\n') || word.endsWith(u' ')) return {};
	if (start) *start = at;
	return word;
}

// In the person’s own groups: the members, as far as this device knows them, and whoever wrote what is shown.
QJsonArray ChatWindow::State::mentionPeople() const {
	auto result = QJsonArray();
	// Two people can have the same name. The ID tells them apart. Groups had none before library 62.
	const auto known = can("mention");
	auto keys = QSet<QString>();
	const auto add = [&](const QString &name, const QString &key, const QJsonObject &avatar, const QString &mark) {
		const auto person = QJsonObject{ { u"id"_q, known ? key : QString() }, { u"name"_q, name }, { u"avatar"_q, avatar }, { u"mark"_q, mark } };
		if (name.isEmpty() || (known && keys.contains(key)) || result.contains(person)) return;
		keys.insert(key);
		result.append(person);
	};
	const auto guest = grouped && str(conversation, "distribution") == u"owner" && !flag(conversation, "is_creator");
	const auto people = mentions.chat == id ? mentions.list : grouped ? conversation[u"members"].toArray() : QJsonArray();
	for (const auto value : people) {
		const auto person = value.toObject();
		if (flag(person, "self") || flag(person, "left")) continue;
		if (grouped && (known ? !flag(person, "joined") : guest && !flag(person, "creator"))) continue;
		const auto alias = str(person, "alias");
		const auto key = str(person, grouped ? "conversation_id" : "id");
		add(alias.isEmpty() ? str(person, "name") : alias, key, obj(person["avatar"].isObject() || !grouped ? person : contact(key), "avatar"),
			alias.isEmpty() ? QString() : str(person, "name"));
	}
	if (guest) for (const auto value : shownItems()) {
		const auto item = value.toObject();
		if (flag(item, "outgoing")) continue;
		// Someone who is no friend has a mark behind the name there, to tell two of the same name apart.
		const auto name = str(item, "sender");
		const auto key = str(item, "sender_conversation_id");
		const auto plain = key.startsWith(u"member-"_q) ? name.section(u" · "_q, 0, -2) : name;
		if (plain != u"Member") add(plain, key, {}, plain == name ? QString() : name); // It stands there while the name isn’t known.
	}
	return result;
}

void ChatWindow::State::suggestMembers() {
	const auto word = grouped || can("mention") ? mentionWord(composer) : QString();
	mentions.box->hide();
	if (word.isEmpty()) return mentions.chat.clear(); // The next @ asks anew who is in the chat.
	const auto whole = !grouped || flag(conversation, "has_more_members");
	if (whole && mentions.chat != id) {
		mentions.chat = id;
		mentions.known = false;
		mentions.list = {};
		loadMembers(grouped ? u"group:"_q + id : id, 0, {}, [this, chat = id](QJsonArray list, bool ok) {
			if (id != chat) return;
			if (!ok && list.isEmpty()) {
				mentions.chat.clear(); // The next letter asks again.
				return;
			}
			mentions.list = list;
			mentions.known = true;
			suggestMembers();
		});
	}
	const auto known = mentionPeople();
	mentions.box->clear();
	for (const auto value : known) {
		const auto person = value.toObject();
		if (!ListSearch::matches(str(person, "name"), word.mid(1))) continue;
		const auto name = str(person, "name");
		// Of two with the same name, those who aren’t friends show the sign that stands above their messages too.
		const auto same = std::ranges::count_if(known, [&](const QJsonValue &other) { return other[u"name"].toString() == name; }) > 1;
		const auto mark = str(person, "mark");
		const auto item = new QListWidgetItem(same && !mark.isEmpty() ? mark : name, mentions.box);
		item->setData(Qt::UserRole, person);
		if (can("mention")) {
			// Two people can have the same name.
			auto face = Avatar(obj(person, "avatar"), str(person, "name"), st::icon);
			item->setIcon(iconOf(face, w->devicePixelRatioF()));
		}
		if (mentions.box->count() == 30) break;
	}
	if (known.isEmpty() && (!whole || mentions.known)) {
		const auto nobody = new QListWidgetItem(tr("No members found"), mentions.box);
		nobody->setFlags(Qt::NoItemFlags);
	}
	if (!mentions.box->count()) return;
	mentions.box->setCurrentRow(known.isEmpty() ? -1 : 0);
	mentions.box->setFixedHeight(std::min(mentions.box->count(), 5) * mentions.box->sizeHintForRow(0) + st::gap);
	mentions.box->show();
}

void ChatWindow::State::takeSuggestion() {
	const auto item = mentions.box->currentItem();
	auto start = 0;
	const auto word = mentionWord(composer, &start);
	mentions.box->hide();
	if (!item || word.isEmpty()) return;
	auto cursor = composer->textCursor();
	cursor.setPosition(start);
	cursor.setPosition(start + int(word.size()), QTextCursor::KeepAnchor);
	const auto person = item->data(Qt::UserRole).toJsonObject();
	if (!str(person, "id").isEmpty()) {
		// Somebody chosen by mistake and deleted again must not count for another person of that name.
		auto &chosen = drafts[draftKey].mentions;
		chosen = stillIn(composer->toPlainText().remove(start, word.size()), chosen);
		chosen.append(QJsonObject{ { u"id"_q, str(person, "id") }, { u"name"_q, str(person, "name") } });
	}
	const auto spaced = composer->document()->characterAt(start + int(word.size())) == u' ';
	cursor.insertText(u"@"_q + str(person, "name") + (spaced ? QString() : u" "_q));
	if (spaced) cursor.movePosition(QTextCursor::NextCharacter);
	composer->setTextCursor(cursor);
	composer->setFocus();
}
