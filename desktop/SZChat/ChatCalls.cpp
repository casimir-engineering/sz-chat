#include "ChatWindowState.h"
#include "ChatRows.h"

#include "ChatCallEngine.h"
#include "ChatCallPanel.h"

#include <QtWidgets/QApplication>

using namespace ChatUi;

namespace {

bool canHost(const QJsonObject &group, const QString &id) {
	return flag(group, "is_creator") && str(group, "group_id") == id && str(group, "state") == u"active";
}

bool eligibleCaller(const QJsonObject &contact) {
	const auto id = str(contact, "conversation_id");
	return !id.isEmpty() && id != u"you" && !flag(contact, "blocked")
		&& ChatUi::settled(contact)
		&& str(contact, "kind") != u"you" && str(contact, "kind") != u"group"
		&& !str(contact, "drop_label").isEmpty();
}

}

void ChatWindow::State::installCalls(QVBoxLayout *layout, QWidget *content) {
	engine = new ChatCallEngine(host, this);
	strip = panel(u"voiceStrip"_q);
	strip->setFixedHeight(st::callBar);
	strip->setStyleSheet(uR"(
		QWidget#voiceStrip { background: #155979; }
		QLabel { color: white; }
		QPushButton { color: white; background: rgba(255,255,255,24); }
		QPushButton:hover { background: rgba(255,255,255,43); }
	)"_q);
	strip->hide();
	const auto controls = new QHBoxLayout(strip);
	controls->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	stripTitle = new Elided({}, u"name"_q);
	controls->addWidget(stripTitle, 1);
	stripMute = control(u"stripMute"_q, tr("Mute"), [this] {
		engine->setMuted(!flag(engine->state(), "muted"));
	});
	controls->addWidget(stripMute);
	controls->addWidget(control(u"resumeCall"_q, tr("Show call"), [this] {
		showCall(true);
	}));
	const auto stop = control(u"stripEnd"_q, tr("End call"), [this] { endCall(); });
	stop->setStyleSheet(u"background:#c43340;color:white;"_q);
	controls->addWidget(stop);
	layout->addWidget(strip);
	layers = new QStackedWidget();
	layout->addWidget(layers, 1);
	layers->addWidget(content);
	call = new ChatCallPanel();
	call->setTextPriority = [this](bool enabled) { engine->setTextPriority(enabled); };
	engine->canPresentVideo = [this] {
		// A presentation can stay alongside another app. A focus change
		// alone should not revoke the viewer or restart its decoder.
		const auto state = QApplication::applicationState();
		return !compact && call->isVisible() && w->isVisible() && !w->isMinimized()
			&& (state == Qt::ApplicationActive || state == Qt::ApplicationInactive);
	};
	layers->addWidget(call);
	stripTimer.setInterval(1000);
	connect(&stripTimer, &QTimer::timeout, this, &State::updateStrip);
	connect(engine, &ChatCallEngine::stateChanged, this, &State::updateCalls);
	connect(engine, &ChatCallEngine::error, this, [this](QString text) {
		if (currentCall.isEmpty() || compact) notify(text);
		else call->setError(text);
	});
	connect(engine, &ChatCallEngine::localFrame, call, &ChatCallPanel::setLocalFrame);
	connect(engine, &ChatCallEngine::tileFrame, call, &ChatCallPanel::setTileFrame);
	connect(engine, &ChatCallEngine::remoteFrame, call, &ChatCallPanel::setRemoteFrame);
	call->focusSource = [this](QString id) {
		if (!currentCall.isEmpty() && currentCall == str(engine->state(), "call_id")
				&& !w->isHidden() && !w->isMinimized()) engine->focusSource(id);
	};
	call->perform = [this](ChatCallPanel::Action action) {
		const auto state = engine->state();
		if (currentCall.isEmpty() || currentCall != str(state, "call_id")) return;
		using Action = ChatCallPanel::Action;
		if ((w->isHidden() || w->isMinimized()) && (action == Action::Answer
			|| action == Action::CameraOn || action == Action::ScreenOn
			|| action == Action::View || action == Action::Unmute)) return;
		switch (action) {
		case Action::Answer: engine->answer(); break;
		case Action::End: endCall(); break;
		case Action::Mute: engine->setMuted(true); break;
		case Action::Unmute: engine->setMuted(false); break;
		case Action::CameraOn: engine->setCamera(true); break;
		case Action::CameraOff: engine->setCamera(false); break;
		case Action::ScreenOn: engine->setScreen(true); break;
		case Action::ScreenOff: engine->setScreen(false); break;
		case Action::View: engine->setViewing(true); break;
		case Action::Hide: engine->setViewing(false); break;
		case Action::Chats: showCall(false); break;
		}
	};
}

void ChatWindow::State::updateDial() {
	if (!dial) return;
	const auto state = engine->state();
	const auto eligible = online && !id.isEmpty() && (grouped
		? flag(state, "groups") && canHost(conversation, id)
		: !linkedChat() && eligibleCaller(contact(id)) && obj(conversation, "request").isEmpty());
	dial->setVisible(eligible && flag(state, "available") && currentCall.isEmpty());
	dial->setEnabled(!flag(state, "busy") && !waitingForDial);
}

void ChatWindow::State::updateStrip() {
	const auto muted = flag(engine->state(), "muted");
	const auto offer = str(engine->state(), "video_kind");
	const auto detail = flag(engine->state(), "reconnecting") || flag(engine->state(), "interrupted") ? tr("Reconnecting…")
		: offer == u"screen" ? tr("Shared screen available")
		: offer == u"camera" ? tr("Video available")
		: muted ? tr("Microphone muted") : tr("Voice call");
	stripTitle->setText(tr("%1 · %2 · %3").arg(call->peer(), call->duration(), detail));
	const auto action = muted ? tr("Unmute") : tr("Mute");
	stripMute->setText(action);
	stripMute->setAccessibleName(action);
}

void ChatWindow::State::showCall(bool full) {
	compact = !full && !currentCall.isEmpty() && call->canCollapse();
	if (!compact && !currentCall.isEmpty()) {
		// A form opened during the call stays. One that was open before waits with its text.
		if (feedback.sheet && feedback.sheet->isVisible() && layers->currentWidget() != call) {
			feedback.held = true;
			feedback.sheet->hide();
		}
		leaveCompare();
		if (dialog && dialog->isVisible()) {
			heldDialog = dialog;
			dialog->hide();
		}
		layers->setCurrentWidget(call);
	} else {
		layers->setCurrentIndex(0);
		if (heldDialog && online) {
			heldDialog->show();
			heldDialog.clear();
		}
		if (std::exchange(feedback.held, false) && feedback.sheet) feedback.sheet->show();
	}
	strip->setVisible(compact);
	if (compact) {
		updateStrip();
		stripTimer.start();
	} else {
		stripTimer.stop();
	}
}

void ChatWindow::State::suspendCallVideo() {
	if (!currentCall.isEmpty()) call->suspendVideo();
}

void ChatWindow::State::setRinging(bool value) {
	if (ringing == value) return;
	ringing = value;
	if (!value) finishRing(false);
	Q_EMIT w->ringingChanged(value);
	if (value) QApplication::alert(w, 3000);
}

void ChatWindow::State::endCall() {
	setRinging(false);
	if (!engine) return;
	if (currentCall.isEmpty() && !flag(engine->state(), "busy")) return;
	currentCall.clear();
	call->setCall({});
	showCall(false);
	engine->end();
	updateDial();
}

void ChatWindow::State::updateCalls(const QJsonObject &state) {
	const auto key = str(state, "call_id");
	const auto phase = str(state, "state");
	const auto pause = flag(state, "busy") || phase == u"incoming" || phase == u"outgoing" || phase == u"active";
	if (pause != relayPausedForCall) {
		relayPausedForCall = pause;
		refreshBitchatContext();
		mesh.setEnabled(!pause && online && flag(meshOptions, "bitchat"));
	}
	const auto title = !flag(state, "screen") ? tr("SZ Chat")
		: flag(state, "video_paused") ? tr("Screen sharing paused · SZ Chat")
		: tr("Sharing screen · SZ Chat");
	if (w->windowTitle() != title) w->setWindowTitle(title);
	const auto incoming = phase == u"incoming";
	if (ringing && (!incoming || key != currentCall || flag(state, "busy"))) {
		if (flag(state, "available") && !flag(state, "busy")
			&& (phase == u"idle" || (incoming && key != currentCall))) {
			// Answered or declined on another of the person's devices, it wasn't missed.
			const auto reason = str(state, "reason");
			finishRing(reason != u"answered_elsewhere" && reason != u"declined_elsewhere");
		}
		setRinging(false);
	}
	if (!key.isEmpty() && (phase == u"active" || phase == u"outgoing" || incoming)) {
		const auto changed = key != currentCall;
		currentCall = key;
		// Closing a Mac window keeps the app running. Let a later invitation
		// wait behind the closed window until the user explicitly reopens it.
		if (!online || (w->isHidden() && !incoming)) {
			endCall();
			return;
		}
		auto display = state;
		const auto row = flag(state, "conference") ? QJsonObject() : contact(str(state, "conversation_id"));
		if (!str(row, "title").isEmpty()) display.insert(u"name"_q, str(row, "title"));
		if (str(display, "name").isEmpty()) display.insert(u"name"_q, tr("Friend"));
		call->setCall(display, obj(row, "avatar"));
		if (changed || (compact && !call->canCollapse())) {
			showCall(true);
		}
		if (incoming && !flag(state, "busy") && !ringing) {
			setRinging(true);
			const auto groupCall = flag(state, "conference");
			const auto target = (groupCall ? u"group:"_q : QString()) + str(state, "conversation_id");
			const auto name = str(display, "name");
			const auto caller = str(state, "host_name");
			incomingAlert({
				{ "kind", "call" }, { "key", "call:" + key }, { "call", key },
				{ "thread", target }, { "title", legible(name) },
				{ "body", groupCall ? (caller.isEmpty() ? tr("Incoming group call") : tr("%1 is calling the group").arg(caller))
					: tr("Incoming voice call") },
			});
		}
		if (compact) updateStrip();
	} else if (!currentCall.isEmpty()) {
		currentCall.clear();
		call->setCall({});
		showCall(false);
		notify(tr("Call ended"));
	}
	if (currentCall.isEmpty() && !deferredAlertThread.isEmpty()) {
		// Closing the window also ends a call. Recheck visibility after
		// that event before honoring a notification clicked during a call.
		QTimer::singleShot(0, this, &State::openDeferredAlert);
	}
	updateDial();
}

void ChatWindow::State::beginCall() {
	if (!online || !currentCall.isEmpty() || waitingForDial) return;
	const auto key = id;
	const auto room = grouped;
	const auto user = room ? conversation : contact(key);
	if (room ? !canHost(user, key) : !eligibleCaller(user)) return;
	const auto session = chatToken;
	waitingForDial = true;
	updateDial();
	const auto consent = confirm(tr("Call %1?").arg(str(user, "title")),
		room && flag(engine->state(), "group_media_available")
			? tr("Invite joined members? Anyone can share a camera or screen. Others can continue over a direct connection when you leave.")
			: room ? tr("This Mac mixes audio. Only you can share your camera or screen.")
			: tr("Your microphone starts when they answer and stays on when minimized."),
		tr("Call"));
	waitingForDial = false;
	updateDial();
	if (consent && online && w->isVisible() && !w->isMinimized()
		&& session == chatToken && currentCall.isEmpty() && key == id
		&& room == grouped && dial->isEnabled()
		&& str(user, "title") == str(room ? conversation : contact(key), "title")
		&& (room ? canHost(conversation, key) : eligibleCaller(contact(key)))) {
		if (room) engine->startGroup(key);
		else engine->start(key);
	}
}
