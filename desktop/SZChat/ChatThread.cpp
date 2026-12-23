#include "ChatWindowState.h"
#include "ChatPreview.h"

#include <QtCore/QFileInfo>
#include <QtGui/QTextCursor>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

void ChatWindow::State::closeConversation() {
	closeSearch();
	stop(jump.token);
	jump = {};
	highlighted.clear();
	stop(chatToken);
	stop(profileToken);
	id.clear();
	draftKey.clear();
	conversation = {};
	grouped = false;
	clear(messages);
	composer->clear();
	attachmentNames->clear();
	pages->setCurrentWidget(welcomePage);
	refreshList();
}

void ChatWindow::State::open(
		const QString &key,
		bool groupMode,
		const QJsonObject &summary) {
	if (!online || key.isEmpty()) return;
	if (key == id && groupMode == grouped && !conversation.isEmpty()) {
		composer->setFocus();
		return;
	}
	closeSearch();
	stop(jump.token);
	jump = {};
	showThread(key, groupMode, summary);
	chatToken = grouped
		? host->subscribe(u"group_conversation"_q, {{ u"group_id"_q, id }})
		: host->subscribe(u"conversation"_q, {{ u"conversation_id"_q, id }});
}

void ChatWindow::State::showThread(
		const QString &key,
		bool groupMode,
		const QJsonObject &summary) {
	highlighted.clear();
	latest->hide();
	findButton->hide();
	stop(profileToken);
	stop(chatToken);
	grouped = groupMode;
	id = key;
	draftKey = (grouped ? u"g/"_q : u"p/"_q) + key;
	conversation = {};
	clear(messages);
	title->setText(str(summary, "title"));
	subtitle->setObjectName(u"headerRoutes"_q);
	subtitle->setRoutes(grouped ? RouteStatus{} : routeStatus(obj(summary, "route"), obj(summary, "found")));
	subtitle->setText(grouped ? tr("Group") : route(summary));
	avatar->setPerson(obj(summary, "avatar"), title->text());
	members->setVisible(grouped);
	filling = true;
	composer->setPlainText(drafts.value(draftKey).text);
	composer->moveCursor(QTextCursor::End);
	filling = false;
	refreshComposer();
	pages->setCurrentWidget(thread);
	focusAlerts();
	refreshList();
	updateDial();
}

void ChatWindow::State::refreshHeaderRoutes() {
	if (id.isEmpty() || grouped) return;
	// Friends publishes sightings on the list, independently of the conversation.
	// A scan can change without a single message or session changing.
	const auto row = contact(id);
	const auto header = conversation.isEmpty() ? row : obj(conversation, "header");
	const auto found = flag(row, "blocked") ? QJsonObject{} : obj(row, "found");
	subtitle->setRoutes(routeStatus(obj(header, "route"), found));
}

void ChatWindow::State::refreshThread(bool jumping) {
	latest->setVisible(flag(conversation, "has_later"));
	focusAlerts();
	findButton->setVisible(grouped
		? groupSearch && (str(conversation, "state") == u"active"
			|| str(conversation, "state") == u"unavailable")
		: obj(conversation, "request").isEmpty());
	if (findButton->isHidden() && !finder.global) closeSearch();
	updateDial();
	const auto header = grouped ? conversation : obj(conversation, "header");
	if (!str(header, "title").isEmpty()) title->setText(str(header, "title"));
	avatar->setPerson(obj(header, "avatar"), title->text());
	const auto first = messages->count() == 0;
	const auto bar = history->verticalScrollBar();
	const auto atEnd = first || bar->maximum() - bar->value() < st::row;
	const auto position = bar->value();
	const auto previous = bar->maximum();
	clear(messages);
	messages->addStretch(1);
	const auto active = chatToken;
	if (flag(conversation, "has_earlier")) {
		messages->addWidget(control(u"earlier"_q, tr("Earlier messages"), [=, this] {
			if (chatToken == active) send(u"load_earlier"_q, {{ u"subscription"_q, active }});
		}), 0, Qt::AlignCenter);
	}
	if (grouped) {
		renderGroup(messages);
	} else {
		refreshHeaderRoutes();
		const auto status = str(header, "subtitle");
		subtitle->setText(status.isEmpty() ? route(header) : status);
		const auto request = obj(conversation, "request");
		if (!request.isEmpty()) {
			const auto card = panel(u"card"_q);
			card->setMaximumWidth(st::columnWidth);
			const auto box = new QVBoxLayout(card);
			box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
			box->setSpacing(st::gap);
			box->addWidget(label(str(request, "title"), u"title"_q, true));
			for (const auto key : { "subtitle", "comparison_code", "code_prompt", "footnote" }) {
				const auto text = str(request, key);
				if (!text.isEmpty()) {
					const auto spec = qstrcmp(key, "comparison_code") == 0 ? u"heading"_q : u"meta"_q;
					box->addWidget(label(text, spec, true));
				}
			}
			const auto controls = new QHBoxLayout();
			box->addLayout(controls);
			for (const auto value : request[u"actions"].toArray()) {
				const auto offer = value.toObject();
				const auto command = str(offer, "action");
				if (command != u"accept_request" && command != u"decline_request"
					&& command != u"cancel_request") continue;
				controls->addWidget(control(command, str(offer, "label"), [=, this] {
					if (chatToken != active || obj(conversation, "request") != request) return;
					send(command, {{ u"conversation_id"_q, id }});
				}, command == u"accept_request"));
			}
			messages->addWidget(card, 0, Qt::AlignCenter);
		}
	}
	refreshComposer();
	const auto key = grouped ? u"messages"_q : u"items"_q;
	const auto data = conversation[key].toArray();
	auto match = QPointer<QWidget>();
	const auto limit = std::clamp(history->viewport()->width() * 3 / 4,
		st::sideMin, st::messageLimit);
	if ((grouped && (str(conversation, "state") == u"active"
			|| str(conversation, "state") == u"unavailable"))
		|| (!grouped && obj(conversation, "request").isEmpty())) {
		for (const auto value : data) {
			const auto item = grouped ? groupItem(value.toObject()) : value.toObject();
			const auto inspect = supportsMesh && !str(item, grouped ? "history_id" : "item_id").isEmpty();
			const auto row = bubble(item, limit, composerBar->isVisible(), inspect,
				[=, this](QString command, QJsonObject offer) {
					if (chatToken == active) onMessageAction(item, command, offer);
				});
			if (!highlighted.isEmpty() && str(item, grouped ? "history_id" : "item_id") == highlighted) {
				row->setObjectName(u"highlightedMessage"_q);
				row->setAttribute(Qt::WA_StyledBackground);
				match = row;
			}
			messages->addWidget(row);
		}
		if (!grouped && data.isEmpty()) {
			messages->addWidget(label(tr("Start the conversation"), u"day"_q),
				0, Qt::AlignCenter);
		}
	}
	if (data.isEmpty()) messages->addStretch(1);
	const auto note = str(obj(conversation, "composer"), "note");
	if (!note.isEmpty()) {
		messages->addWidget(label(note, u"day"_q, true), 0, Qt::AlignCenter);
	}
	messages->activate();
	QTimer::singleShot(0, this, [=, this] {
		if (chatToken != active) return;
		if (jumping && match) {
			const auto height = history->viewport()->height();
			bar->setValue(match->y() - std::max(0, (height - match->height()) / 2));
		} else {
			bar->setValue(jumping || atEnd ? bar->maximum() : position + bar->maximum() - previous);
		}
		markGroupRead();
	});
	if (first && !sidebar->currentIndex() && composerBar->isVisible()) composer->setFocus();
	if (first && !jumping) {
		QTimer::singleShot(48, this, [=, this] {
			if (chatToken == active) bar->setValue(bar->maximum());
		});
	}
}

void ChatWindow::State::onMessageAction(
		const QJsonObject &item,
		const QString &command,
		const QJsonObject &offer) {
	if (command == u"info") {
		messageInfo(item);
		return;
	}
	if (command == u"reply") {
		if (!composerBar->isVisible() || drafts.value(draftKey).sending) return;
		const auto excerpt = str(item, "text").toStdU32String();
		auto quote = QString::fromUcs4(excerpt.data(), std::min(size_t(240), excerpt.size()));
		quote.replace(u"\n"_q, u"\n> "_q);
		composer->setPlainText(u"> "_q + quote + u"\n\n"_q + composer->toPlainText());
		composer->moveCursor(QTextCursor::End);
		composer->setFocus();
		return;
	}
	const auto active = chatToken;
	const auto confirmData = obj(offer, "confirm");
	const auto action = str(offer, "label");
	const auto title = confirmData.isEmpty() ? action : str(confirmData, "title");
	const auto body = confirmData.isEmpty() ? str(obj(item, "file"), "name")
		: str(confirmData, "body");
	if (command != u"open_file" && (!confirm(title, body, action) || active != chatToken)) return;
	const auto available = [&] {
		for (const auto value : conversation[u"items"].toArray()) {
			const auto current = value.toObject();
			if (str(current, "item_id") == str(item, "item_id")
				&& str(current, "transfer_id") == str(item, "transfer_id")
				&& current[u"actions"].toArray().contains(offer)) {
				return true;
			}
		}
		return false;
	};
	if (!available()) {
		notify(tr("This action is no longer available."));
		return;
	}
	if (command == u"open_file") {
		if (!ChatPreview::show(w, str(offer, "path"))) {
			notify(tr("Can’t preview this file."));
		}
		return;
	}
	const auto field = command == u"retry_item" ? u"item_id"_q
		: command == u"cancel_message" ? u"message_id"_q : u"transfer_id"_q;
	const auto target = str(item, field == u"transfer_id" ? "transfer_id" : "item_id");
	if (!target.isEmpty()) send(command, {{ field, target }});
}

void ChatWindow::State::showDraft(const QString &key) {
	if (draftKey != key) return;
	filling = true;
	composer->setPlainText(drafts.value(key).text);
	composer->moveCursor(QTextCursor::End);
	filling = false;
	refreshComposer();
}

void ChatWindow::State::refreshComposer() {
	const auto entry = obj(conversation, "composer");
	const auto allowed = online && !draftKey.isEmpty() && (grouped
		? flag(conversation, "can_send") && str(conversation, "state") == u"active"
		: flag(entry, "visible") && flag(entry, "enabled") && obj(conversation, "request").isEmpty());
	composerBar->setVisible(allowed);
	const auto draft = drafts.value(draftKey);
	attachmentBar->setVisible(allowed && !draft.paths.isEmpty());
	auto files = QStringList();
	for (const auto &path : draft.paths) files.push_back(QFileInfo(path).fileName());
	attachmentNames->setText(files.join(u" · "_q));
	attachmentBar->setEnabled(!draft.sending);
	const auto prompt = str(entry, "placeholder");
	composer->setPlaceholderText(prompt.isEmpty() ? tr("Write a message…") : prompt);
	composer->setEnabled(allowed && !draft.sending);
	attach->setVisible(!grouped);
	attach->setEnabled(allowed && !draft.sending);
	sendButton->setEnabled(allowed && !draft.sending
		&& (!draft.text.trimmed().isEmpty() || !draft.paths.isEmpty()));
}

void ChatWindow::State::attachFiles() {
	if (grouped || !composerBar->isVisible()) return;
	const auto active = chatToken;
	const auto files = QFileDialog::getOpenFileNames(w, tr("Attach files"));
	if (active != chatToken || files.isEmpty() || !composerBar->isVisible()) return;
	auto &draft = drafts[draftKey];
	if (files.size() + draft.paths.size() > 100) {
		notify(tr("Select up to 100 files at once."));
		return;
	}
	for (const auto &path : files) {
		const auto file = QFileInfo(path);
		if (!file.isFile() || file.isSymLink() || !file.isReadable()
			|| draft.paths.contains(path)) continue;
		draft.paths.push_back(path);
	}
	draft.nonce.clear();
	refreshComposer();
}

void ChatWindow::State::sendDraft() {
	if (!sendButton->isEnabled() || !composerBar->isVisible() || !online) return;
	const auto key = draftKey;
	auto &draft = drafts[key];
	const auto limit = grouped ? 4096
		: obj(conversation, "composer")[u"max_text_bytes"].toInt(32768);
	if (draft.text.toUtf8().size() > limit) {
		notify(tr("Message too long. Maximum %1 bytes.").arg(limit));
		return;
	}
	if (draft.nonce.isEmpty()) draft.nonce = token();
	const auto nonce = draft.nonce;
	const auto text = !draft.text.trimmed().isEmpty();
	if (text && draft.paths.size() > 20) {
		notify(tr("A message can contain up to 20 files. Send more files without text."));
		return;
	}
	auto args = QJsonObject{
		{ grouped ? u"group_id"_q : u"conversation_id"_q, id },
		{ u"client_token"_q, nonce },
	};
	if (text) args.insert(u"text"_q, draft.text);
	if (!draft.paths.isEmpty() && !grouped) {
		auto files = QJsonArray();
		for (const auto &path : draft.paths) {
			const auto info = QFileInfo(path);
			if (!info.isFile() || info.isSymLink() || !info.isReadable()) {
				notify(tr("A file is no longer available."));
				return;
			}
			files.append(QJsonObject{
				{ u"path"_q, info.absoluteFilePath() },
				{ u"display_name"_q, info.fileName() },
			});
		}
		args.insert(text ? u"attachments"_q : u"files"_q, files);
	}
	const auto command = grouped ? u"send_group_message"_q
		: text ? u"send_message"_q : u"send_files"_q;
	draft.sending = true;
	const auto sent = draft.text;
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
			}
			showDraft(key);
			refreshList();
			return;
		}
		if (ok) drafts.remove(key);
		if (draftKey == key) {
			if (ok) {
				filling = true;
				composer->clear();
				filling = false;
				if (flag(conversation, "has_later") || !highlighted.isEmpty()) jumpToMessage({});
				else history->verticalScrollBar()->setValue(history->verticalScrollBar()->maximum());
			}
			refreshComposer();
			composer->setFocus();
		}
		refreshList();
	});
}
