#include "ChatWindowState.h"
#include "ChatPreview.h"
#include "ChatVoice.h"

#include <QtCore/QBuffer>
#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QMimeData>
#include <QtCore/QStandardPaths>
#include <QtCore/QUrl>
#include <QtGui/QTextCursor>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QScrollBar>

#include <algorithm>

using namespace ChatUi;

namespace {

QStringList localFiles(const QMimeData *data) {
	auto result = QStringList();
	for (const auto &url : data->urls()) {
		if (url.isLocalFile()) result.append(url.toLocalFile());
	}
	return result;
}

bool pictureFile(const QString &path) {
	static const auto known = QStringList{ u"png"_q, u"jpg"_q, u"jpeg"_q, u"heic"_q, u"webp"_q, u"gif"_q };
	return known.contains(QFileInfo(path).suffix().toLower());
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

void ChatWindow::State::buildComposer(QVBoxLayout *chat) {
	forgetOldFiles();
	writerHome = chat;
	writer = panel();
	const auto written = new QVBoxLayout(writer);
	written->setContentsMargins(0, 0, 0, 0);
	written->setSpacing(0);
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
	const auto files = new QHBoxLayout(attachmentBar);
	files->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	attachmentPictures = new QHBoxLayout();
	attachmentPictures->setSpacing(st::unit);
	files->addLayout(attachmentPictures);
	attachmentNames = new Elided({}, u"section"_q);
	files->addWidget(attachmentNames, 1);
	const auto clearFiles = iconButton(u"clearFiles"_q, tr("Remove files"), u"close"_q);
	connect(clearFiles, &QPushButton::clicked, this, [this] {
		auto &draft = drafts[draftKey];
		draft.paths.clear();
		draft.nonce.clear();
		refreshComposer();
	});
	files->addWidget(clearFiles);
	written->addWidget(attachmentBar);

	mentions.box = new QListWidget();
	mentions.box->setObjectName(u"mentions"_q);
	mentions.box->setAccessibleName(tr("Members"));
	mentions.box->setFocusPolicy(Qt::NoFocus);
	mentions.box->hide();
	connect(mentions.box, &QListWidget::itemClicked, this, &State::takeSuggestion);
	written->addWidget(mentions.box);

	composerBar = panel(u"composerBar"_q);
	const auto inputs = new QHBoxLayout(composerBar);
	inputs->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	attach = iconButton(u"attach"_q, tr("Attach files"), u"attach"_q);
	connect(attach, &QPushButton::clicked, this, &State::attachFiles);
	inputs->addWidget(attach);
	composer = new Composer();
	composer->submit = [this] {
		if (mentions.box->isVisible()) takeSuggestion();
		else sendDraft();
	};
	composer->files = [this](const QMimeData *data, bool commit) { return takeFiles(data, commit); };
	composer->installEventFilter(this);
	inputs->addWidget(composer, 1);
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
		refreshComposer();
		suggestMembers();
	});
	written->addWidget(composerBar);

	voice.bar = panel(u"composerBar"_q);
	const auto recording = new QHBoxLayout(voice.bar);
	recording->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	voice.time = label({}, u"name"_q);
	recording->addWidget(voice.time, 1);
	recording->addWidget(control(u"discardVoice"_q, tr("Discard"), [this] { stopVoice(false); }));
	recording->addWidget(control(u"stopVoice"_q, tr("Stop"), [this] { stopVoice(true); }, true));
	voice.bar->hide();
	voice.tick.setInterval(200);
	connect(&voice.tick, &QTimer::timeout, this, [this] {
		const auto seconds = voice.since.elapsed() / 1000;
		voice.time->setText(tr("Recording %1").arg(u"%1:%2"_q.arg(seconds / 60).arg(seconds % 60, 2, 10, QChar(u'0'))));
		if (seconds >= 600 || !currentCall.isEmpty() || !online) stopVoice(true);
	});
	chat->addWidget(voice.bar);

	picked.bar = panel(u"composerBar"_q);
	const auto picks = new QHBoxLayout(picked.bar);
	picks->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	picked.count = label({}, u"name"_q);
	picks->addWidget(picked.count, 1);
	picked.copy = control(u"copyPicks"_q, tr("Copy"), [this] { copyItems(picked.keys); });
	picked.forward = control(u"forwardPicks"_q, tr("Forward…"), [this] { forward(picked.keys); });
	picked.remove = control(u"deletePicks"_q, tr("Delete…"), [this] { removeItems(picked.keys); });
	for (const auto each : { picked.copy, picked.forward, picked.remove }) picks->addWidget(each);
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

void ChatWindow::State::refreshExtras() {
	const auto draft = drafts.value(draftKey);
	const auto editing = !draft.editing.isEmpty();
	extraBar->setVisible(composerBar->isVisibleTo(writer) && (editing || !draft.quote.isEmpty()));
	extraBar->setEnabled(!draft.sending);
	if (editing) {
		extraTitle->setText(tr("Edit message"));
		extraText->setText(plainText(itemWith(draft.editing)));
	} else {
		const auto sender = str(draft.quote, "sender");
		extraTitle->setText(sender.isEmpty() ? tr("Reply") : tr("Reply to %1").arg(sender));
		extraText->setText(str(draft.quote, "text"));
	}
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
	const auto entry = obj(conversation, "composer");
	const auto allowed = online && !draftKey.isEmpty() && (!channel.id.isEmpty() ? flag(channelRow(), "can_post") : grouped
		? flag(conversation, "can_send") && str(conversation, "state") == u"active"
		: flag(entry, "visible") && flag(entry, "enabled") && obj(conversation, "request").isEmpty());
	const auto recording = !voice.chat.isEmpty();
	composerBar->setVisible(allowed && picked.keys.isEmpty() && !recording);
	const auto draft = drafts.value(draftKey);
	const auto editing = !draft.editing.isEmpty();
	const auto shown = allowed && picked.keys.isEmpty();
	attachmentBar->setVisible(shown && !draft.paths.isEmpty() && !editing);
	auto names = QStringList();
	for (const auto &path : draft.paths) names.push_back(path.startsWith(outgoingFolder()) && path.endsWith(u".m4a"_q)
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
	}
	attachmentBar->setEnabled(!draft.sending);
	const auto prompt = str(entry, "placeholder");
	composer->setPlaceholderText(prompt.isEmpty() ? tr("Write a message…") : prompt);
	composer->setEnabled(allowed && !draft.sending);
	attach->setVisible((can("file") || can("photo")) && !editing);
	const auto only = !channel.id.isEmpty() ? tr("Attach a picture")
		: can("photo") && !can("file") ? tr("Attach pictures") : tr("Attach files");
	attach->setToolTip(only);
	attach->setAccessibleName(only);
	attach->setEnabled(allowed && !draft.sending);
	sendButton->setEnabled(allowed && !draft.sending
		&& (!draft.text.trimmed().isEmpty() || (!draft.paths.isEmpty() && !editing)));
	const auto speak = can("voice") && ChatVoice::available() && currentCall.isEmpty()
		&& draft.text.isEmpty() && draft.paths.isEmpty();
	voice.start->setVisible(speak);
	voice.start->setEnabled(allowed && !draft.sending);
	sendButton->setVisible(!speak);
	refreshExtras();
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
		voice.path = outgoingFile(u"Voice-%1.m4a"_q.arg(QDateTime::currentMSecsSinceEpoch()));
		if (voice.path.isEmpty() || !ChatVoice::begin(voice.path)) {
			notify(tr("Couldn’t start the microphone."));
			return;
		}
		voice.chat = chat;
		voice.since.start();
		voice.time->setText(tr("Recording %1").arg(u"0:00"_q));
		voice.tick.start();
		voice.bar->show();
		refreshComposer();
	});
}

// Leaving the chat or a call ends the recording and keeps it in the chat’s draft.
void ChatWindow::State::stopVoice(bool keep) {
	if (voice.chat.isEmpty()) return;
	voice.tick.stop();
	ChatVoice::end();
	const auto chat = std::exchange(voice.chat, {});
	const auto path = std::exchange(voice.path, {});
	voice.bar->hide();
	if (keep && voice.since.elapsed() >= 500 && QFileInfo(path).size() > 0) {
		QFile::setPermissions(path, QFileDevice::ReadOwner | QFileDevice::WriteOwner);
		auto &draft = drafts[chat];
		draft.paths.append(path);
		draft.nonce.clear();
	} else {
		QDir(QFileInfo(path).absolutePath()).removeRecursively();
	}
	refreshComposer();
	if (composerBar->isVisible()) composer->setFocus();
}

void ChatWindow::State::attachFiles() {
	if (!attach->isVisible() || !composerBar->isVisible()) return;
	const auto active = chatToken;
	const auto pictures = !can("file");
	if (!channel.id.isEmpty()) {
		const auto key = draftKey;
		const auto file = QFileDialog::getOpenFileName(w, tr("Attach a picture"), {},
			tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.webp *.gif)"_q);
		if (key == draftKey && !file.isEmpty() && composerBar->isVisible()) addFiles({ file });
		return;
	}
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
	// A channel takes one picture at a time. A new one replaces it.
	if (!channel.id.isEmpty() && next.size() > 1) next = { next.last() };
	if (next == draft.paths) return false;
	draft.paths = next;
	draft.nonce.clear();
	refreshComposer();
	composer->setFocus();
	return true;
}

// Without the last step it only says whether these can be sent in this chat.
bool ChatWindow::State::takeFiles(const QMimeData *data, bool commit) {
	const auto draft = drafts.value(draftKey);
	if (!composerBar->isVisible() || draft.sending) return false;
	const auto open = attach->isVisibleTo(writer);
	const auto files = localFiles(data);
	const auto refuse = [&] {
		notify(!draft.editing.isEmpty() ? tr("You can’t add files while you edit a message.")
			: !open ? tr("You can’t send pictures or files in this chat.")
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
	if (sender.isEmpty()) sender = title->text();
	auto &next = drafts[draftKey];
	next.quote = QJsonObject{ { u"item_id"_q, itemKey(item) }, { u"sender"_q, sender },
		{ u"text"_q, QString::fromUcs4(excerpt.data(), std::min(size_t(240), excerpt.size())) } };
	if (str(item, "channel_kind") == u"feedback") {
		next.quote.insert(u"feedback"_q, true);
		next.quote.insert(u"person"_q, obj(item, "reply_to"));
	}
	next.nonce.clear();
	refreshComposer();
	composer->setFocus();
}

void ChatWindow::State::startEdit(const QJsonObject &item) {
	auto &draft = drafts[draftKey];
	if (!composerBar->isVisible() || draft.sending) return;
	if (!draft.text.trimmed().isEmpty() && draft.editing.isEmpty()) {
		notify(tr("Send or clear what you were writing first."));
		return;
	}
	draft = {};
	draft.editing = itemKey(item);
	draft.text = plainText(item);
	showDraft(draftKey);
	composer->setFocus();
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

void ChatWindow::State::sendDraft() {
	if (!sendButton->isEnabled() || !composerBar->isVisible() || !online) return;
	if (!channel.id.isEmpty()) return sendPost();
	const auto key = draftKey;
	auto &draft = drafts[key];
	const auto linked = linkedChat();
	const auto text = !draft.text.trimmed().isEmpty();
	auto body = draft.text;
	if (!linked && text && !draft.quote.isEmpty()) {
		// Ordinary chats carry what is answered in front of the text.
		body = u"> "_q + str(draft.quote, "text").replace(u"\n"_q, u"\n> "_q) + u"\n\n"_q + body;
	}
	const auto limit = grouped ? 4096
		: obj(conversation, "composer")[u"max_text_bytes"].toInt(32768);
	if (body.toUtf8().size() > limit) {
		notify(tr("This message is too long. Shorten it or send it in parts."));
		return;
	}
	if (draft.nonce.isEmpty()) draft.nonce = token();
	const auto nonce = draft.nonce;
	const auto editing = draft.editing;
	if (text && draft.paths.size() > 20) {
		notify(tr("A message can contain up to 20 files. Send more files without text."));
		return;
	}
	auto args = QJsonObject{{ grouped ? u"group_id"_q : u"conversation_id"_q, id }};
	auto command = grouped ? u"send_group_message"_q : u"send_message"_q;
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
		if (!draft.paths.isEmpty() && !grouped) {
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
	draft.sending = true;
	const auto sent = draft.text;
	mentions.box->hide();
	refreshComposer();
	send(command, args, [=, this](bool ok, QJsonObject) {
		if (!drafts.contains(key)) return;
		auto &current = drafts[key];
		current.sending = false;
		if (current.nonce != nonce) {
			// Something was added meanwhile. Keep only what was not sent.
			if (ok) {
				if (!sent.isEmpty() && current.text.startsWith(sent)) current.text = current.text.mid(sent.size()).trimmed();
				current.paths.clear();
				current.quote = {};
				current.editing.clear();
			}
			showDraft(key);
			refreshList();
			return;
		}
		if (ok) drafts.remove(key);
		draftTimer.start();
		if (draftKey == key) {
			if (ok) {
				filling = true;
				composer->clear();
				filling = false;
				if (!editing.isEmpty()) {}
				else if (flag(conversation, "has_later") || !highlighted.isEmpty()) jumpToMessage({});
				else history->verticalScrollBar()->setValue(history->verticalScrollBar()->maximum());
			}
			refreshComposer();
			composer->setFocus();
		}
		refreshList();
	});
}

// The word being written after an @, if the cursor stands in one.
static QString mentionWord(const QPlainTextEdit *edit, int *start = nullptr) {
	const auto cursor = edit->textCursor();
	const auto before = edit->toPlainText().left(cursor.position());
	const auto at = before.lastIndexOf(u'@');
	if (cursor.hasSelection() || at < 0 || (at > 0 && !before[at - 1].isSpace())) return {};
	const auto word = before.mid(at);
	if (word.size() > 40 || word.contains(u'\n') || word.endsWith(u' ')) return {};
	if (start) *start = at;
	return word;
}

void ChatWindow::State::suggestMembers() {
	const auto word = can("mention") ? mentionWord(composer) : QString();
	mentions.box->hide();
	if (word.isEmpty()) return;
	if (mentions.chat != id) {
		mentions.chat = id;
		mentions.list = {};
		loadMembers(id, 0, {}, [this, chat = id](QJsonArray list, bool) {
			if (id != chat) return;
			mentions.list = list;
			suggestMembers();
		});
		return;
	}
	mentions.box->clear();
	for (const auto value : std::as_const(mentions.list)) {
		const auto person = value.toObject();
		const auto name = str(person, "name");
		if (flag(person, "self") || name.isEmpty() || !name.contains(word.mid(1), Qt::CaseInsensitive)) continue;
		mentions.box->addItem(name);
		if (mentions.box->count() == 30) break;
	}
	if (!mentions.box->count()) return;
	mentions.box->setCurrentRow(0);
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
	cursor.insertText(u"@"_q + item->text() + u" "_q);
	composer->setTextCursor(cursor);
	composer->setFocus();
}
