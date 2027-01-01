#include "ChatScreen.h"
#include "ChatWindowState.h"
#include "ChatCallEngine.h"
#include "ChatCallPanel.h"
#include "ChatPreview.h"
#include "ChatWords.h"

#include <QtWidgets/QApplication>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QScrollBar>
#include <QtCore/QSettings>
#include <algorithm>

using namespace ChatUi;
using ChatPreview::kAlertPhoto;

void ChatWindow::notificationAction(QString token, QString action, QString text) {
	_state->handleAlert(token, action, text);
}

void ChatWindow::State::installAlerts() {
	const auto prefs = QSettings();
	const auto unwanted = prefs.value(u"translate/notNow"_q).toStringList();
	translation.notNow = QSet<QString>(unwanted.begin(), unwanted.end());
	notifications.names = prefs.value(u"alerts/names"_q, true).toBool();
	notifications.sound = prefs.value(u"alerts/sound"_q, true).toBool();
	notifications.calls = prefs.value(u"alerts/calls"_q, true).toBool();
	notifications.badge = prefs.value(u"alerts/badge"_q, true).toBool();
	connect(host, &FriendsClient::notification, this, &State::incomingAlert);
	connect(host, &FriendsClient::withdrawal, this, &State::withdrawAlerts);
	connect(host, &FriendsClient::snapshot, this, [this](QString token, QString, QJsonObject data) {
		if (alertLooks.contains(token)) foundInAlert(token, data);
	});
	connect(host, &FriendsClient::closing, this, [this] {
		clearAlerts({}, true);
	});
	// The only one that is told: ChatScreen knows one listener.
	ChatScreen::watch(this, [this] {
		focusAlerts();
		if (ChatScreen::away()) leaveCompare();
	});
	connect(qApp, &QGuiApplication::applicationStateChanged, this, [this](Qt::ApplicationState state) {
		if (state == Qt::ApplicationActive) openDeferredAlert();
		focusAlerts();
	});
	connect(qApp, &QApplication::focusChanged, this, &State::focusAlerts);
	connect(history->verticalScrollBar(), &QScrollBar::valueChanged, this, &State::markGroupRead);
	connect(pages, &QStackedWidget::currentChanged, this, &State::focusAlerts);
	connect(layers, &QStackedWidget::currentChanged, this, &State::focusAlerts);
}

void ChatWindow::State::focusAlerts() {
	watchSeen();
	tellActive();
	refreshBitchatContext();
	const auto focused = online && w->isActiveWindow() && w->isVisible() && !w->isMinimized()
		&& qApp->applicationState() == Qt::ApplicationActive && !ChatScreen::away()
		&& !flag(conversation, "has_later") && thread->isVisible() && !id.isEmpty() && !QApplication::activeModalWidget();
	const auto target = focused ? ((grouped ? u"group:"_q : QString()) + id) : QString();
	if (focusThread == target) return;
	focusThread = target;
	if (target.isEmpty()) readThrough.clear();
	else markGroupRead();
	if (!target.isEmpty()) clearAlerts(target);
	if (online && supportsFocus) {
		host->send("set_focus", {{ "conversation_id", target.isEmpty() ? QJsonValue::Null : QJsonValue(target) }});
	}
}

void ChatWindow::State::markGroupRead() {
	if (!supportsMesh || !online || !grouped || !thread->isVisible()
			|| focusThread != u"group:"_q + id || flag(conversation, "has_later")
			|| str(conversation, "group_id") != id) return;
	const auto bar = history->verticalScrollBar();
	if (bar->value() != bar->maximum()) return;
	const auto items = conversation[u"messages"].toArray();
	if (items.isEmpty()) return;
	// A line such as “Leo left” isn’t a message. Read is up to the last message before it.
	auto through = QString();
	for (auto i = items.size(); i-- > 0 && through.isEmpty();) {
		const auto item = items[i].toObject();
		if (str(item, "kind") != u"event") through = str(item, "history_id");
	}
	const auto latest = str(conversation, "latest_history_id");
	if (through.isEmpty() || readThrough == through
			|| (through != latest && !latest.startsWith(u'e'))
			|| conversation[u"unread_count"].toInt() <= 0) return;
	readThrough = through;
	host->send(u"mark_group_read"_q, {
		{ u"group_id"_q, id }, { u"through_history_id"_q, through },
	});
}

void ChatWindow::State::clearAlerts(QString target, bool includeCalls, quint64 through) {
	for (auto it = alerts.begin(); it != alerts.end();) {
		if ((!target.isEmpty() && it->thread != target)
				|| (through && it->sequence > through) || (!includeCalls && it->kind == "call")) {
			++it;
			continue;
		}
		const auto token = it.key();
		pendingAlerts.remove(token);
		endAlertLook(token);
		it = alerts.erase(it);
		Q_EMIT w->removeAlert(token);
	}
}

// The library's notification of a missed call is a message to an app that doesn't know them.
static QString kindOf(const QJsonObject &request) {
	return str(request, "event") == u"missed_call" ? u"missed"_q : str(request, "kind");
}

QString ChatWindow::State::alertText(const QJsonObject &request) const {
	const auto kind = kindOf(request);
	const auto names = notifications.names;
	if (kind == u"call") return names ? str(request, "body").simplified().left(512) : tr("Incoming call");
	if (kind == u"missed") return names && !str(request, "body").isEmpty() ? str(request, "body").simplified().left(512) : tr("Missed call");
	if (kind == u"join" && names) return tr("Approve it only if you’re setting it up now.");
	if (names && notifications.preview) return ChatWords::dotted(str(request, "body")).simplified().left(512);
	if (kind == u"needs_you") return tr("A linked app needs you.");
	if (kind == u"file") return tr("New file");
	if (kind == u"message" || kind == u"group") return tr("New message");
	return tr("New notification");
}

QString ChatWindow::State::alertBody(const Alert &alert) const {
	if (alert.lines.isEmpty()) return {};
	if (!notifications.names || !notifications.preview) return alert.lines.last().second;
	auto shown = QStringList();
	for (const auto &line : alert.lines.last(std::min(qsizetype(3), alert.lines.size()))) shown.append(line.second);
	return shown.join(u'\n');
}

// A message was taken back. Its words go from the alert that carries them, and the chat's other alerts stay.
void ChatWindow::State::withdrawAlerts(const QJsonObject &what) {
	const auto target = str(what, "thread");
	if (target.isEmpty()) return;
	if (!what.contains(u"keys")) return clearAlerts(target);
	const auto keys = what[u"keys"].toArray();
	auto left = QList<QJsonObject>();
	for (const auto value : what[u"left"].toArray()) left.append(value.toObject());
	const auto known = [&](const QString &key) {
		return std::any_of(alerts.cbegin(), alerts.cend(), [&](const Alert &alert) {
			return alert.thread == target && std::any_of(alert.lines.cbegin(), alert.lines.cend(),
				[&](const auto &line) { return line.first == key; });
		});
	};
	for (auto it = alerts.begin(); it != alerts.end();) {
		auto &alert = *it;
		auto lines = decltype(alert.lines)();
		auto touched = false;
		for (const auto &line : std::as_const(alert.lines)) {
			if (alert.thread != target || !keys.contains(line.first)) {
				lines.append(line);
				continue;
			}
			touched = true;
			// One notification for several messages goes on without this one, under its old name or a new one.
			const auto rest = std::find_if(left.begin(), left.end(), [&](const QJsonObject &request) {
				const auto key = str(request, "key");
				return kindOf(request) == alert.kind && (key == line.first || !known(key));
			});
			if (rest == left.end()) continue;
			lines.append({ str(*rest, "key"), alertText(*rest) });
			left.erase(rest);
		}
		if (!touched) {
			++it;
			continue;
		}
		const auto handle = it.key();
		if (lines.isEmpty()) {
			pendingAlerts.remove(handle);
			endAlertLook(handle);
			it = alerts.erase(it);
			Q_EMIT w->removeAlert(handle);
			continue;
		}
		const auto before = alertBody(alert);
		alert.lines = lines;
		const auto body = alertBody(alert);
		// Its photo may be the one that was taken back.
		const auto shown = !alert.photoKey.isEmpty();
		if (shown) {
			alert.photoKey.clear();
			alert.content.remove(u"photo"_q);
			alert.content.remove(u"photo_body"_q);
		}
		endAlertLook(handle);
		if ((shown || body != before) && !pendingAlerts.contains(handle)) {
			alert.content[u"body"] = body;
			auto content = alert.content;
			content[u"sound"] = false;
			content[u"update"] = true;
			Q_EMIT w->postAlert(handle, content);
		}
		++it;
	}
}

void ChatWindow::State::incomingAlert(QJsonObject request) {
	if (!online) return;
	const auto kind = kindOf(request);
	const auto target = str(request, "thread");
	const auto key = str(request, "key");
	if (kind.isEmpty() || target.isEmpty() || key.isEmpty()) return;
	const auto identity = target + QChar::Null + key;
	const auto callId = str(request, "call");
	if (kind == "call") {
		if (callId.isEmpty() || std::any_of(alerts.cbegin(), alerts.cend(), [&](const Alert &alert) {
			return alert.kind == "call" && alert.call == callId;
		})) return;
	} else {
		if (seenAlerts.contains(identity)) return;
		// Remember events even while the conversation is visible. A later
		// replay must not announce a message the user was already reading.
		seenAlerts.append(identity);
		if (seenAlerts.size() > 512) seenAlerts.removeFirst();
	}
	focusAlerts();
	// What the library itself keeps muted it doesn’t announce, except when somebody mentions the person there.
	if (kind != "call" && (!notifications.enabled || target == focusThread || (kind != u"missed" && kept.muted.contains(target)))) return;
	// Like Telegram Desktop's notification tokens, only random identifiers
	// reach the OS. The destination and call id stay in this session.
	auto group = token();
	for (const auto &alert : std::as_const(alerts)) {
		if (alert.thread == target) {
			group = alert.groupToken;
			break;
		}
	}
	const auto showName = notifications.names;
	auto through = str(request, "history_id");
	if (through.isEmpty() && kind == u"group") through = str(this->group(target.mid(6)), "latest_history_id");
	if (through.startsWith(u'e')) through.clear();
	const auto preview = alertText(request);
	const auto batch = kind == "message" || kind == "group";
	// The helper sends each entry in a burst so mobile clients can display
	// a history. On Mac deliver one banner and one sound for the burst.
	if (batch) {
		for (const auto &waiting : std::as_const(pendingAlerts)) {
			const auto pending = alerts.find(waiting);
			if (pending == alerts.end() || pending->thread != target || pending->kind != kind) continue;
			pending->through = through;
			pending->lines.append({ key, preview });
			return;
		}
	}
	const auto reply = showName && !carrier(target) && ((kind == "message" && request["reply"].isObject()) || kind == "group");
	const auto handle = token();
	// Notification Center can silently age items out without a dismissal.
	// Bound the in-memory routing table while preserving a ringing call.
	if (alerts.size() >= 128) {
		auto oldest = alerts.end();
		for (auto it = alerts.begin(); it != alerts.end(); ++it) {
			if (it->kind != "call" && (oldest == alerts.end() || it->sequence < oldest->sequence))
				oldest = it;
		}
		if (oldest != alerts.end()) {
			const auto previous = oldest.key();
			pendingAlerts.remove(previous);
			endAlertLook(previous);
			alerts.erase(oldest);
			Q_EMIT w->removeAlert(previous);
		}
	}
	alerts.insert(handle, Alert{ ++nextAlert, target, group, kind, callId, reply, through, {{ key, preview }} });
	if (reply) {
		replyThreads.append({ handle, target });
		if (replyThreads.size() > 128) replyThreads.removeFirst();
	}
	auto content = QJsonObject{
		{ "title", showName ? legible(str(request, "title").simplified()).left(160) : tr("SZ Chat") },
		{ "sound", kind == u"call" ? notifications.calls : kind != u"missed" && notifications.sound },
		{ "private", !showName },
		{ "body", preview },
		{ "group", group }, { "kind", kind },
		{ "avatar", showName
			? obj(target.startsWith("group:") ? this->group(target.mid(6)) : contact(target), "avatar")
			: QJsonObject() },
		{ "channel", showName && target.startsWith(u"channel:"_q) },
		{ "category", kind == "call" ? "call" : reply ? "message"
			: kind == "file" || kind == "missed" || batch ? "read" : "" },
	};
	alerts[handle].content = content;
	if (!batch && kind != u"file") {
		Q_EMIT w->postAlert(handle, content);
		return;
	}
	pendingAlerts.insert(handle);
	if (!batch) return lookForPhoto(handle);
	QTimer::singleShot(120, this, [this, handle] { lookForPhoto(handle); });
}

void ChatWindow::State::showAlert(const QString &handle) {
	if (!pendingAlerts.contains(handle)) return;
	focusAlerts();
	pendingAlerts.remove(handle);
	const auto alert = alerts.find(handle);
	if (alert == alerts.end()) return;
	alert->content[u"body"] = alertBody(*alert);
	Q_EMIT w->postAlert(handle, alert->content);
}

void ChatWindow::State::endAlertLook(const QString &handle) {
	for (auto it = alertLooks.begin(); it != alertLooks.end();) {
		if (it->handle != handle) {
			++it;
			continue;
		}
		const auto token = it.key();
		it = alertLooks.erase(it);
		if (online) host->unsubscribe(token);
	}
}

// Holds a new notification for a moment, so that a photo is in it from the start.
void ChatWindow::State::lookForPhoto(const QString &handle) {
	constexpr auto kAnswer = 400;
	constexpr auto kComing = 2500;
	constexpr auto kLate = 60'000; // A large photo comes to a notification that is already in the list.
	const auto alert = alerts.constFind(handle);
	if (alert == alerts.cend() || !notifications.names || !notifications.preview) return showAlert(handle);
	const auto group = alert->thread.startsWith(u"group:"_q);
	const auto look = group
		? host->subscribe(u"group_conversation"_q, {{ u"group_id"_q, alert->thread.mid(6) }})
		: host->subscribe(u"conversation_preview"_q, {{ u"conversation_id"_q, alert->thread }});
	if (look.isEmpty()) return showAlert(handle);
	alertLooks.insert(look, { handle, alert->thread });
	QTimer::singleShot(kAnswer, this, [this, handle] {
		const auto alert = alerts.constFind(handle);
		if (alert != alerts.cend() && !alert->content[u"photo_coming"_q].toBool()) showAlert(handle);
	});
	QTimer::singleShot(kComing, this, [this, handle] { showAlert(handle); });
	QTimer::singleShot(kLate, this, [this, handle] { endAlertLook(handle); });
}

void ChatWindow::State::foundInAlert(const QString &token, const QJsonObject &chat) {
	const auto look = alertLooks.value(token);
	const auto alert = alerts.find(look.handle);
	if (alert == alerts.end() || !notifications.names || !notifications.preview) return endAlertLook(look.handle);
	const auto group = look.thread.startsWith(u"group:"_q);
	if (group ? str(chat, "group_id") != look.thread.mid(6) : str(chat, "conversation_id") != look.thread) return;
	const auto items = chat[group ? u"messages"_q : u"items"_q].toArray();
	const auto isPhoto = [](const QJsonObject &item) {
		const auto coming = str(obj(item, "coming"), "kind");
		return !flag(item, "sticker") && (coming.isEmpty() ? str(item, "media") : coming) == u"photo";
	};
	auto waits = false;
	for (auto i = alert->lines.size(); i-- > 0;) {
		const auto key = alert->lines.at(i).first;
		const auto name = group ? u"h"_q + key.section(u':', 2, 2) : key.section(u':', 1);
		auto photo = QJsonObject();
		auto others = false; // More photos with it: the words say how many.
		for (const auto value : items) {
			const auto item = value.toObject();
			if (flag(item, "outgoing") || str(item, "direction") == u"out") continue;
			if (str(item, group ? "history_id" : "item_id") == name) photo = item;
			else if (!photo.isEmpty() && isPhoto(item)) others = true;
		}
		if (photo.isEmpty() || !isPhoto(photo)) continue;
		// The small one is there earlier, and for a photo that is too large to load.
		auto path = QString();
		for (const auto &one : { filePath(photo), str(obj(photo, "thumbnail"), "path"), str(obj(photo, "coming"), "path") }) {
			if (path.isEmpty() && !ChatPreview::thumbnail(one, kAlertPhoto).isNull()) path = one;
		}
		if (path.isEmpty()) {
			waits = true;
			continue;
		}
		alert->photoKey = key;
		alert->content[u"photo"_q] = path;
		// Only what the photo doesn't say: who sent it to a group, and the words below it.
		const auto sender = legible(str(photo, "sender").simplified());
		if (alert->lines.size() == 1 && !others && (!group || !sender.isEmpty())) {
			const auto words = legible(ChatWords::dotted(quoted(photo).body).simplified()).left(512);
			alert->content[u"photo_body"_q] = sender.isEmpty() || words.isEmpty() ? sender + words
				: tr("%1: %2").arg(sender, words);
		}
		alert->content.remove(u"photo_coming"_q);
		endAlertLook(look.handle);
		if (pendingAlerts.contains(look.handle)) return showAlert(look.handle);
		alert->content[u"body"] = alertBody(*alert);
		auto content = alert->content;
		content[u"sound"] = false;
		content[u"update"] = true;
		Q_EMIT w->postAlert(look.handle, content);
		return;
	}
	if (waits) {
		alert->content[u"photo_coming"_q] = true;
		return;
	}
	alert->content.remove(u"photo_coming"_q);
	const auto handle = look.handle;
	endAlertLook(handle);
	showAlert(handle);
}

void ChatWindow::State::finishRing(bool missed) {
	for (auto it = alerts.begin(); it != alerts.end(); ++it) {
		if (it->kind != "call") continue;
		const auto alert = *it;
		const auto handle = it.key();
		alerts.erase(it);
		Q_EMIT w->removeAlert(handle);
		if (missed) {
			incomingAlert({
				{ "kind", "missed" }, { "key", "missed:" + alert.call },
				{ "title", legible(call->peer()) }, { "body", tr("Missed call") },
				{ "thread", alert.thread },
			});
		}
		return;
	}
}

void ChatWindow::State::readAlert(const Alert &alert) {
	const auto target = alert.thread;
	const auto through = alert.through;
	clearAlerts(target, false, through.isEmpty() ? 0 : alert.sequence);
	if (target.startsWith(u"group:")) {
		if (!supportsMesh) return;
		auto fields = QJsonObject{{ u"group_id"_q, target.mid(6) }};
		if (!through.isEmpty()) fields.insert(u"through_history_id"_q, through);
		send(u"mark_group_read"_q, fields);
		return;
	}
	if (linkedRef(target)) {
		send(u"mark_read"_q, {{ u"conversation_id"_q, target }});
		return;
	}
	// Friends marks a conversation read on open. Cancel the temporary
	// subscription immediately without replacing the user's current chat.
	host->unsubscribe(host->subscribe("conversation", {{ "conversation_id", target }}));
}

bool ChatWindow::State::openAlertThread(const QString &target) {
	if (!currentCall.isEmpty() && !call->canCollapse()) return false;
	if (target == u"join") {
		if (!online || dialog) return false;
		if (!currentCall.isEmpty()) showCall(false);
		devicesPage();
		return true;
	}
	if (target.startsWith(u"needs:"_q)) {
		if (!online || dialog) return false;
		if (!currentCall.isEmpty()) showCall(false);
		const auto app = target.mid(6);
		search->clear();
		if (!tabApp().isEmpty() && tabApp() != app) chooseFolder();
		list->verticalScrollBar()->setValue(0);
		answerNeed(app);
		return true;
	}
	const auto room = target.startsWith("group:");
	const auto key = room ? target.mid(6) : target;
	const auto row = room ? group(key) : contact(key);
	if (row.isEmpty()) {
		// Somebody accepted in a linked app and has no chat yet: they stand in its contacts.
		const auto app = target.startsWith(u"request:"_q) ? target.section(u':', 1, -2) : QString();
		if (app.isEmpty() || !online || dialog || linkedApp(app).isEmpty()) return false;
		if (!currentCall.isEmpty()) showCall(false);
		contacts();
		book.tab = app;
		renderContacts();
		clearAlerts(target);
		return true;
	}
	if (!currentCall.isEmpty()) showCall(false);
	closeSearch();
	search->clear();
	if (!room && carrier(key)) {
		for (const auto value : plugin.apps) {
			const auto a = value.toObject();
			if (!flag(a,"linked") || str(a,"peer_id") != key) continue;
			chooseFolder(u"app:"_q + str(a,"app_id"));
			clearAlerts(target);
			return true;
		}
	}
	const auto app = str(obj(row, "app"), "id");
	if (target.startsWith(u"app:") && sourceApp() != app) {
		if (!folder(currentFolder)[u"chat_ids"].toArray().contains(target)) chooseFolder(u"app:"_q + app);
	} else if (app != tabApp() && !tabApp().isEmpty()) {
		chooseFolder();
	}
	open(key, room, row);
	if (flag(conversation, "has_later")) jumpToMessage();
	clearAlerts(target);
	return true;
}

void ChatWindow::State::openDeferredAlert() {
	if (deferredAlertThread.isEmpty() || !online || !currentCall.isEmpty()
		|| !w->isVisible() || w->isMinimized()) return;
	const auto target = std::exchange(deferredAlertThread, {});
	if (!openAlertThread(target)) deferredAlertThread = target;
}

static bool isTooLong(const QString &thread, const QString &text) {
	if (thread.startsWith(u"channel:"_q)) return text.toUcs4().size() > 8000; // Characters, as in its message box.
	return text.toUtf8().size() > (thread.startsWith(u"group:"_q) ? 4096 : 32768);
}

void ChatWindow::State::replyFromAlert(const QString &handle, const QString &text) {
	if (text.trimmed().isEmpty()) return;
	auto reply = Reply{ {}, text, token() };
	for (auto &known : replyThreads) {
		if (known.alert != handle) continue;
		if (std::exchange(known.answered, true)) return;
		reply.thread = known.thread;
	}
	// Consume only this notification. The helper's read operation covers
	// the whole chat, including messages the banner never showed.
	if (alerts.remove(handle)) Q_EMIT w->removeAlert(handle);
	const auto room = reply.thread.startsWith(u"group:");
	const auto key = room ? reply.thread.mid(6) : reply.thread;
	const auto row = room ? group(key) : contact(key);
	if (!online || row.isEmpty() || flag(row, "blocked") || isTooLong(reply.thread, text)) {
		keepReply(reply);
		return;
	}
	sendingReplies.insert(reply.nonce, reply);
	send(room ? "send_group_message" : "send_message", {
		{ room ? "group_id" : "conversation_id", key },
		{ "client_token", reply.nonce }, { "text", text },
	}, [=, this](bool ok, QJsonObject) {
		if (sendingReplies.remove(reply.nonce) && !ok) keepReply(reply);
	});
}

// An unsent reply goes to its chat's draft, after anything already written there.
void ChatWindow::State::keepReply(const Reply &reply) {
	const auto room = reply.thread.startsWith(u"group:");
	const auto key = room ? reply.thread.mid(6) : reply.thread;
	const auto row = room ? group(key) : contact(key);
	w->reopen();
	if (key.isEmpty() || flag(row, "blocked") || (online && row.isEmpty())) {
		const auto box = new QMessageBox(w);
		box->setOption(QMessageBox::Option::DontUseNativeDialog);
		box->setAttribute(Qt::WA_DeleteOnClose);
		box->setTextFormat(Qt::PlainText);
		box->setTextInteractionFlags(Qt::TextSelectableByMouse);
		box->setText(tr("Your reply wasn’t sent"));
		box->setInformativeText((key.isEmpty() ? tr("SZ Chat was closed before your reply went out. Copy it if you still need it:")
				: tr("You can’t send messages to this chat right now. Copy your reply if you still need it:"))
			+ u"\n\n"_q + reply.text);
		box->open();
		return;
	}
	const auto place = (room ? u"g/"_q : u"p/"_q) + key;
	auto &draft = drafts[place];
	// The same token prevents a second copy if the reply did go out after all.
	draft.nonce = draft.text.isEmpty() && draft.paths.isEmpty() ? reply.nonce : QString();
	draft.text += (draft.text.isEmpty() ? QString() : u"\n"_q) + reply.text;
	showDraft(place);
	refreshList();
	if (!online || !openAlertThread(reply.thread)) deferredAlertThread = reply.thread;
	const auto name = str(row, "title");
	const auto tooLong = isTooLong(reply.thread, reply.text);
	notify(name.isEmpty() ? tr("Your reply wasn’t sent. It’s in the message box of the chat you were answering.")
		: tooLong ? tr("Your reply to %1 is too long. It’s in the message box so you can shorten it.").arg(name)
		: tr("Your reply to %1 wasn’t sent. It’s in the message box so you can try again.").arg(name));
}

void ChatWindow::State::handleAlert(QString handle, QString action, QString text) {
	if (action == "reply") {
		replyFromAlert(handle, text);
		return;
	}
	if (!online || !alerts.contains(handle)) return;
	const auto alert = alerts.value(handle);
	if (action == "dismiss") {
		if (alert.kind != "call") alerts.remove(handle);
		return;
	}
	if (alert.kind == "call") {
		const auto state = engine->state();
		if (!ringing || alert.call != currentCall || str(state, "call_id") != currentCall
			|| str(state, "state") != "incoming" || flag(state, "busy")) return;
		if (action == "decline") {
			endCall();
		} else if (action == "open" || action == "answer") {
			w->reopen();
			showCall(true);
			if (action == "answer" && ringing && alert.call == currentCall) engine->answer();
		}
		return;
	}
	const auto target = alert.thread;
	if (action == "open") {
		alerts.remove(handle);
		Q_EMIT w->removeAlert(handle);
		deferredAlertThread.clear();
		w->reopen();
		if (!openAlertThread(target)) deferredAlertThread = target;
	} else if (action == "markAsRead") {
		readAlert(alert);
	}
}
