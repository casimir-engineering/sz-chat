#include "ChatWindowState.h"
#include "ChatCallEngine.h"
#include "ChatCallPanel.h"

#include <QtWidgets/QApplication>

using namespace ChatUi;

void ChatWindow::notificationAction(QString token, QString action, QString text) {
	_state->handleAlert(token, action, text);
}

void ChatWindow::State::installAlerts() {
	connect(host, &FriendsClient::notification, this, &State::incomingAlert);
	connect(host, &FriendsClient::withdrawal, this, [this](QString target) {
		if (!target.isEmpty()) clearAlerts(target);
	});
	connect(host, &FriendsClient::closing, this, [this] { clearAlerts({}, true); });
	connect(qApp, &QGuiApplication::applicationStateChanged, this, &State::focusAlerts);
	connect(pages, &QStackedWidget::currentChanged, this, &State::focusAlerts);
	connect(layers, &QStackedWidget::currentChanged, this, &State::focusAlerts);
}

void ChatWindow::State::focusAlerts() {
	const auto focused = online && w->isActiveWindow() && w->isVisible() && !w->isMinimized()
		&& qApp->applicationState() == Qt::ApplicationActive
		&& thread->isVisible() && !id.isEmpty() && !QApplication::activeModalWidget();
	const auto target = focused ? ((grouped ? u"group:"_q : QString()) + id) : QString();
	if (focusThread == target) return;
	focusThread = target;
	if (!target.isEmpty()) clearAlerts(target);
	if (online && supportsFocus) {
		host->send("set_focus", {{ "conversation_id", target.isEmpty() ? QJsonValue::Null : QJsonValue(target) }});
	}
}

void ChatWindow::State::clearAlerts(QString target, bool includeCalls) {
	for (auto it = alerts.begin(); it != alerts.end();) {
		if ((!target.isEmpty() && it->thread != target) || (!includeCalls && it->kind == "call")) {
			++it;
			continue;
		}
		const auto token = it.key();
		pendingPreviews.remove(token);
		it = alerts.erase(it);
		Q_EMIT w->removeAlert(token);
	}
}

void ChatWindow::State::incomingAlert(QJsonObject request) {
	if (!online) return;
	const auto kind = str(request, "kind");
	const auto target = str(request, "thread");
	const auto key = str(request, "key");
	if (kind.isEmpty() || target.isEmpty() || key.isEmpty()) return;
	focusAlerts();
	if (kind != "call" && target == focusThread) return;
	const auto identity = target + QChar::Null + key;
	if (kind != "call") {
		if (seenAlerts.contains(identity)) return;
		seenAlerts.append(identity);
		if (seenAlerts.size() > 512) seenAlerts.removeFirst();
	}
	// Like Telegram Desktop's notification tokens, only random identifiers
	// reach the OS. The destination and call id stay in this session.
	auto group = token();
	for (const auto &alert : std::as_const(alerts)) {
		if (alert.thread == target) {
			group = alert.groupToken;
			break;
		}
	}
	const auto preview = str(request, "body").simplified().left(512);
	const auto batch = kind == "message" || kind == "group";
	// The helper sends each entry in a burst so mobile clients can display
	// a history. On Mac deliver one banner and one sound for the burst.
	if (batch) {
		for (auto i = pendingPreviews.begin(); i != pendingPreviews.end(); ++i) {
			const auto pending = alerts.value(i.key());
			if (pending.thread != target || pending.kind != kind) continue;
			if (i->size() >= 3) i->removeFirst();
			i->append(preview);
			return;
		}
	}
	const auto reply = (kind == "message" && request["reply"].isObject()) || kind == "group";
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
			pendingPreviews.remove(previous);
			alerts.erase(oldest);
			Q_EMIT w->removeAlert(previous);
		}
	}
	alerts.insert(handle, Alert{ ++nextAlert, target, group, kind, str(request, "call"), reply });
	auto content = QJsonObject{
		{ "title", str(request, "title").simplified().left(160) },
		{ "body", preview },
		{ "group", group }, { "kind", kind },
		{ "avatar", obj(target.startsWith("group:") ? this->group(target.mid(6)) : contact(target), "avatar") },
		{ "category", kind == "call" ? "call" : reply ? "message"
			: kind == "file" || kind == "missed" ? "read" : "" },
	};
	if (!batch) {
		Q_EMIT w->postAlert(handle, content);
		return;
	}
	pendingPreviews.insert(handle, {preview});
	QTimer::singleShot(120, this, [this, handle, content]() mutable {
		focusAlerts();
		if (!alerts.contains(handle)) return;
		content["body"] = pendingPreviews.take(handle).join(u'\n');
		Q_EMIT w->postAlert(handle, content);
	});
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
				{ "title", call->peer() }, { "body", tr("Missed call") },
				{ "thread", alert.thread },
			});
		}
		return;
	}
}

void ChatWindow::State::readAlert(QString target) {
	clearAlerts(target);
	if (target.startsWith("group:")) return;
	// Friends marks a conversation read on open. Cancel the temporary
	// subscription immediately without replacing the user's current chat.
	host->unsubscribe(host->subscribe("conversation", {{ "conversation_id", target }}));
}

void ChatWindow::State::handleAlert(QString handle, QString action, QString text) {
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
	const auto room = target.startsWith("group:");
	const auto key = room ? target.mid(6) : target;
	const auto row = room ? group(key) : contact(key);
	if (action == "open") {
		w->reopen();
		if (!currentCall.isEmpty() && !call->canCollapse()) return;
		if (!currentCall.isEmpty()) showCall(false);
		changeTab(room ? 2 : 0);
		search->clear();
		if (!row.isEmpty()) {
			open(key, room, row);
			clearAlerts(target);
		}
	} else if (action == "markAsRead") {
		readAlert(target);
	} else if (action == "reply" && alert.reply && !row.isEmpty() && !flag(row, "blocked")
		&& !text.trimmed().isEmpty() && text.toUtf8().size() <= (room ? 4096 : 32768)) {
		// The notification is single-use. Keep editor drafts intact.
		alerts.remove(handle);
		Q_EMIT w->removeAlert(handle);
		send(room ? "send_group_message" : "send_message", {
			{ room ? "group_id" : "conversation_id", key },
			{ "client_token", token() }, { "text", text },
		}, [=, this](bool ok, QJsonObject) {
			if (ok) readAlert(target);
			else {
				w->reopen();
				notify(tr("Reply wasn’t sent."));
			}
		});
	}
}
