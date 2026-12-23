#ifndef SZCHAT_LOCAL_ONLY
#error "Call window fixtures require the isolated test build"
#endif

#include "../ChatMedia.h"
#include "../ChatWindow.h"
#include "../FriendsClient.h"

#include <QtCore/QJsonArray>
#include <QtCore/QSettings>
#include <QtGui/QMouseEvent>
#include <QtGui/QKeyEvent>
#include <QtCore/QStandardPaths>
#include <QtCore/QTemporaryDir>
#include <QtCore/QTimer>
#include <QtWidgets/QAbstractButton>
#include <QtWidgets/QApplication>

namespace {

QString phase = "incoming";
QString route = "lan";
QString offered = "camera";
QString video = "off";
QString listToken, settingsToken, groupToken, lastOpen, focusThread;
QJsonObject lastSend, lastPreferences, readGroup;
int sent = 0;
bool holdReply = false;
QString heldReply;
bool watching = false;
bool deliverScreen = true;
bool textPriority = true;
bool muted = false;
int ends = 0;
int starts = 0;
int stops = 0;
int polls = 0;
int permissions = 0;

void require(bool value, const char *reason) {
	if (!value) qFatal("Window call test failed: %s", reason);
}

void waitFor(std::function<bool()> ready, int timeout = 1800) {
	auto deadline = QDeadlineTimer(timeout);
	while (!ready() && !deadline.hasExpired()) {
		QApplication::processEvents(QEventLoop::AllEvents | QEventLoop::WaitForMoreEvents, 20);
	}
	require(ready(), "Timed out waiting for a simulated call event");
}

}

struct FriendsClient::Session {};
FriendsClient::FriendsClient(QObject *parent) : QObject(parent) {}
FriendsClient::~FriendsClient() = default;
bool FriendsClient::isReady() const { return true; }
void FriendsClient::unsubscribe(const QString &) {}
void FriendsClient::start() {
	Q_EMIT ready({ { "capabilities", QJsonArray{ "calls.direct", "groups", "notifications", "mesh.relay" } } });
}
QString FriendsClient::subscribe(const QString &view, QJsonObject params) {
	const auto token = QString::number(++_counter);
	if (view == "list") listToken = token;
	else if (view == "settings") settingsToken = token;
	else if (view == "profile") {}
	else if (view == "groups") groupToken = token;
	else if (view == "conversation") lastOpen = params["conversation_id"].toString();
	else if (view == "group_conversation") lastOpen = "group:" + params["group_id"].toString();
	else require(false, "Unexpected subscription");
	return token;
}
QString FriendsClient::send(const QString &type, QJsonObject fields) {
	const auto id = QString::number(++_counter);
	if (type == "set_notifications" || type == "mark_group_read") {
		if (type == "set_notifications") lastPreferences = fields;
		else readGroup = fields;
		QTimer::singleShot(0, this, [=, this] { Q_EMIT reply(id, true, {}, {}); });
		return id;
	}
	if (type == "set_focus") {
		focusThread = fields["conversation_id"].toString();
		return id;
	}
	if (type == "send_message" || type == "send_group_message") {
		++sent;
		lastSend = fields;
		if (holdReply) heldReply = id;
		else QTimer::singleShot(0, this, [=, this] { Q_EMIT reply(id, true, {}, {}); });
		return id;
	}
	if (type == "call_end") {
		require(fields["call_id"] == "demo", "End the current call");
		++ends;
		phase = "idle";
	} else if (type == "call_accept") {
		phase = "active";
	} else {
		require(type == "call_poll", "Unexpected request");
		++polls;
	}
	const auto state = QJsonObject{
		{ "state", phase }, { "call_id", "demo" }, { "conversation_id", "fixture" },
		{ "route", route }, { "name", "Fixture" }, { "video_kind", offered },
		{ "video_ready", true }, { "video_send_codec", "hevc" },
		{ "video_receive_codec", "avc" }, { "video_kbps", route == "bluetooth" ? 12 : polls },
		{ "video_frame_bytes", route == "bluetooth" ? 2240 : 0 },
	};
	QTimer::singleShot(0, this, [=, this] { Q_EMIT reply(id, true, state, {}); });
	return id;
}

struct ChatMedia::State {};
ChatMedia::ChatMedia(QObject *parent) : QObject(parent) {}
ChatMedia::~ChatMedia() = default;
bool ChatMedia::supported() { return true; }
void ChatMedia::requestMicrophone(QObject *, std::function<void(bool)> grant) {
	++permissions;
	grant(true);
}
void ChatMedia::startAudio() { ++starts; }
void ChatMedia::setMuted(bool value) { muted = value; }
void ChatMedia::setVideo(QString source) { video = source; }
void ChatMedia::setViewing(bool value) { watching = value; }
void ChatMedia::stop() {
	++stops;
	watching = muted = false;
	video = "off";
}
QJsonObject ChatMedia::poll() { return {}; }
void ChatMedia::receive(const QJsonObject &input) {
	textPriority = input["desktop_text_priority"].toBool(true);
	if (input["desktop_auto_view"].toBool()) {
		require(watching && phase == "active", "Auto-view requires an answered call");
		if (!deliverScreen) return;
		auto image = QImage(320, 180, QImage::Format_RGB32);
		image.fill(QColor(offered == "camera" ? 0x7a352a : 0x3a7492));
		Q_EMIT frame(image, offered, false);
	}
}

int main(int argc, char **argv) {
	qputenv("QT_QPA_PLATFORM", "offscreen");
	auto app = QApplication(argc, argv);
	app.setQuitOnLastWindowClosed(false);
	QStandardPaths::setTestModeEnabled(true);
	auto temp = QTemporaryDir();
	require(temp.isValid(), "Temporary preferences directory");
	QSettings::setDefaultFormat(QSettings::IniFormat);
	QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, temp.path());
	app.setApplicationName("SZ Chat Call Fixture");
	app.setOrganizationName("SZ Chat Tests");
	auto client = FriendsClient();
	auto window = ChatWindow(&client);
	auto ringing = false;
	auto alerts = 0;
	QString callAlert, lastAlert;
	QHash<QString, QJsonObject> shown;
	int posts = 0;
	QObject::connect(&window, &ChatWindow::postAlert, &window, [&](QString token, QJsonObject data) {
		require(!shown.contains(token) && !data.contains("thread") && !data.contains("call_id"), "Opaque, unique token");
		shown.insert(token, data);
		lastAlert = token;
		if (data["kind"] == "call") callAlert = token;
		++posts;
	});
	QObject::connect(&window, &ChatWindow::removeAlert, &window, [&](QString token) { shown.remove(token); });
	QObject::connect(&window, &ChatWindow::ringingChanged, &window, [&](bool now) {
		require(ringing != now, "Ringing transitions exactly once");
		ringing = now;
		if (now) ++alerts;
	});
	const auto visible = [&](const QString &name) {
		const auto button = window.findChild<QAbstractButton*>(name);
		return button && button->isVisible() && button->isEnabled();
	};
	const auto click = [&](const QString &name) {
		require(visible(name), qPrintable(name));
		window.findChild<QAbstractButton*>(name)->click();
		QApplication::processEvents();
	};
	const auto answer = [&] {
		phase = "incoming";
		waitFor([&] { return visible("answerCall"); });
		require(permissions == starts && starts == stops, "No microphone before answer");
		require(ringing, "Incoming call alerts before acceptance");
		click("answerCall");
		require(!ringing, "Consent immediately stops alert");
		waitFor([&] { return visible("callCamera"); });
		require(starts == stops + 1 && permissions == starts, "Answer starts audio once");
	};
	const auto minimize = [&] {
		window.showMinimized();
		const auto next = polls + 3;
		waitFor([&] { return polls >= next; });
		require(window.isMinimized() && !ends && !stops && starts == 1,
			"Audio and polling survive minimized call state changes");
	};
	window.show();
	client.start();
	answer();
	const auto stage = window.findChild<QWidget*>("callStage");
	const auto displayedColor = [&] {
		const auto frame = stage->grab().toImage();
		return frame.pixelColor(frame.width()/2, frame.height()/2);
	};
	waitFor([&] { return watching && displayedColor() == QColor(0x7a352a); });
	require(video == "off", "Automatic incoming camera never enables local capture");
	offered = "screen";
	waitFor([&] { return watching && displayedColor() == QColor(0x3a7492); });
	require(stage && video == "off", "Viewing a screen does not transmit anything");
	const auto displayed = stage->grab().toImage();
	require(displayed.pixelColor(displayed.width()/2, displayed.height()/2) == QColor(0x3a7492),
		"First incoming screen frame painted automatically");
	require(window.findChild<QAbstractButton*>("viewVideo")->text() == "Hide video", "Viewer control matches screen");
	require(!visible("screenTextPriority"), "Receiver has no sender preference");
	click("hideCallControls");
	waitFor([&] { return stage->height() > displayed.height() / displayed.devicePixelRatio(); });
	require(watching && !visible("endCall") && !visible("viewVideo"), "Immersive screen without call controls");
	const auto full = stage->grab().toImage();
	require(full.pixelColor(full.width()/2, full.height()/2) == QColor(0x3a7492), "Screen retained");
	auto mouse = QMouseEvent(QEvent::MouseButtonRelease, QPointF(12, 12), QPointF(12, 12),
		Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
	QApplication::sendEvent(stage, &mouse);
	waitFor([&] { return visible("endCall"); });
	click("hideCallControls");
	auto escape = QKeyEvent(QEvent::KeyPress, Qt::Key_Escape, Qt::NoModifier);
	QApplication::sendEvent(stage, &escape);
	waitFor([&] { return visible("endCall") && stage->grab().toImage() == displayed; });
	require(watching && video == "off", "Escape restores controls without starting capture");
	{
		QWidget other;
		other.show();
		other.activateWindow();
		const auto afterSwitch = polls + 4;
		waitFor([&] { return polls >= afterSwitch; });
		require(watching && stage->grab().toImage() == displayed,
			"Visible presentation continues while another window has focus");
	}
	deliverScreen = false;
	const auto beforePause = polls;
	waitFor([&] { return polls > beforePause + 100 && stage->grab().toImage() != displayed; }, 4500);
	require(watching, "A stalled screen clears stale content without losing viewing");
	deliverScreen = true;
	waitFor([&] { return stage->grab().toImage() == displayed; });
	offered = "camera";
	waitFor([&] { return watching && displayedColor() == QColor(0x7a352a); });
	require(video == "off", "Camera replaces the presentation without starting capture");
	offered = "screen";
	waitFor([&] { return watching && displayedColor() == QColor(0x3a7492); });
	click("viewVideo");
	const auto afterHide = polls + 3;
	waitFor([&] { return polls >= afterHide; });
	require(!watching && stage->grab().toImage() != displayed, "Hide persists through polls");
	offered = "camera";
	waitFor([&] { return window.findChild<QAbstractButton*>("viewVideo")->text() == "View incoming video"; });
	click("muteCall");
	click("callCamera");
	click("viewVideo");
	auto deactivate = QEvent(QEvent::WindowDeactivate);
	QApplication::sendEvent(&window, &deactivate);
	require(!stops && !ends && muted && watching && video == "camera", "Switch apps");
	minimize();
	require(!watching && video == "off" && muted, "Minimize stops camera and viewing only");
	window.showNormal();
	QApplication::processEvents();
	require(!watching && video == "off" && muted, "Restore never resumes video");
	click("callScreen");
	minimize();
	window.showNormal();
	require(!visible("confirmScreen") && video == "off", "Dismiss unconfirmed share");
	click("callScreen");
	const auto priority = window.findChild<QAbstractButton*>("screenTextPriority");
	require(visible("screenTextPriority") && priority->isChecked(), "Text priority defaults on");
	click("confirmScreen");
	click("screenTextPriority");
	waitFor([&] { return !textPriority; });
	require(video == "screen" && !QSettings().value("calls/textPriority", true).toBool(),
		"Priority off without stopping share, saved locally");
	click("screenTextPriority");
	waitFor([&] { return textPriority; });
	require(video == "screen" && QSettings().value("calls/textPriority", false).toBool(),
		"Priority enabled during active share");
	minimize();
	require(video == "screen" && muted && window.windowTitle().contains("Sharing"),
		"Share and indicator survive minimize");
	window.close();
	require(ends == 1 && stops == 1 && video == "off" && !watching
		&& !window.windowTitle().contains("Sharing"), "Close while minimized releases immediately");
	window.showNormal();
	answer();
	click("callCamera");
	click("viewVideo");
	window.hide();
	require(ends == 2 && stops == 2 && !watching && video == "off", "Explicit hide releases");
	window.show();
	answer();
	const auto account = [&](QString id) {
		client.snapshot(listToken, "list", { { "footer", QJsonObject{ { "friends_id", id } } } });
	};
	account("first");
	account("second");
	require(ends == 3 && stops == 3, "Account change ends call");
	// Keep the desktop account running after closing its only window.
	window.close();
	phase = "incoming";
	waitFor([&] { return ringing; });
	const auto before = alerts;
	const auto next = polls + 2;
	waitFor([&] { return polls >= next; });
	require(window.isHidden() && alerts == before && ends == 3 && permissions == 3,
		"Hidden window stays private while incoming alert survives polling");
	require(shown.size() == 1 && shown.value(callAlert)["title"] == "Fixture", "Caller name, one alert across polls");
	client.notification({{ "kind", "call" }, { "thread", "fixture" }, { "key", "call:duplicate" }, { "call", "demo" }});
	require(shown.size() == 1, "A second invitation for the same call cannot duplicate the native alert");
	const auto declined = callAlert;
	window.notificationAction(declined, "decline");
	require(!shown.contains(declined) && window.isHidden(), "Decline without activating hidden window");
	window.reopen();
	require(ends == 4 && !ringing && permissions == 3,
		"Reopen and decline without permission or capture");
	window.showMinimized();
	phase = "incoming";
	waitFor([&] { return ringing; });
	require(window.isMinimized() && alerts == before + 1, "Minimized incoming alert");
	window.notificationAction(declined, "answer");
	require(ringing && permissions == 3, "Expired invitation cannot answer a later call");
	phase = "idle";
	waitFor([&] { return !ringing; });
	require(shown.size() == 1 && shown.value(lastAlert)["kind"] == "missed", "One missed alert on caller cancellation");
	window.reopen();
	require(!visible("answerCall") && !window.isMinimized() && permissions == 3,
		"Caller cancellation clears alert and controls");
	phase = "incoming";
	waitFor([&] { return ringing; });
	client.disconnected("Offline");
	require(!ringing && !visible("answerCall"), "Helper disconnect clears incoming alert");
	require(shown.isEmpty(), "No notices after disconnect");
	phase = "idle";
	client.start();
	client.snapshot(listToken, "list", {
		{ "footer", QJsonObject{{ "friends_id", "test" }} },
		{ "rows", QJsonArray{ QJsonObject{{ "conversation_id", "peer" }, { "title", "Alex" }} } },
	});
	client.snapshot(groupToken, "groups", {{ "groups", QJsonArray{
		QJsonObject{{ "group_id", "room" }, { "title", "Hike" }, { "state", "active" }}
	} }});
	auto message = QJsonObject{{ "kind", "message" }, { "key", "message:one" }, { "thread", "peer" },
		{ "title", "Alex" }, { "body", "See you" }, { "reply", QJsonObject() }};
	client.notification(message);
	client.notification(message);
	message["key"] = "message:burst";
	message["body"] = "Tomorrow";
	client.notification(message);
	waitFor([&] { return shown.size() == 1; });
	require(shown.value(lastAlert)["body"] == "See you\nTomorrow", "Direct message dedupe and grouping");
	window.notificationAction(lastAlert, "reply", "OK");
	window.notificationAction(lastAlert, "reply", "OK");
	QApplication::processEvents();
	require(sent == 1 && lastSend["text"] == "OK" && lastSend["conversation_id"] == "peer", "Exactly one inline reply");
	require(lastOpen.isEmpty(), "A reply never marks unseen helper history read");
	message["key"] = "message:two";
	client.notification(message);
	waitFor([&] { return shown.size() == 1; });
	window.notificationAction(lastAlert, "open");
	waitFor([&] { return focusThread == "peer"; });
	const auto focusedPosts = posts;
	message["key"] = "message:three";
	message["body"] = "Already read";
	client.notification(message);
	require(shown.isEmpty() && focusedPosts == posts, "Focused conversation suppresses notifications");
	window.showMinimized();
	waitFor([&] { return focusThread.isEmpty(); });
	client.notification(message);
	message["key"] = "message:four";
	message["body"] = "Still unread";
	client.notification(message);
	waitFor([&] { return shown.size() == 1; });
	require(shown.value(lastAlert)["body"] == "Still unread", "Replay of a focused message stays suppressed after minimize");
	client.withdrawal("peer");
	require(shown.isEmpty(), "Read elsewhere withdraws delivered alerts");
	message["key"] = "message:five";
	client.notification(message);
	waitFor([&] { return shown.size() == 1; });
	window.notificationAction(lastAlert, "markAsRead");
	require(shown.isEmpty() && window.isMinimized(), "Mark read without navigating");
	message["key"] = "message:reply-original";
	client.notification(message);
	waitFor([&] { return shown.size() == 1; });
	const auto original = lastAlert;
	holdReply = true;
	lastOpen = {};
	window.notificationAction(original, "reply", "While you were typing");
	require(!heldReply.isEmpty() && shown.isEmpty() && window.isMinimized(), "A background reply consumes only its own alert");
	message["key"] = "message:arrives-before-ack";
	client.notification(message);
	waitFor([&] { return shown.size() == 1; });
	const auto unseen = lastAlert;
	client.reply(heldReply, true, {}, {});
	holdReply = false;
	require(shown.contains(unseen) && lastOpen.isEmpty(), "Reply must not read or clear a newer arrival");
	client.withdrawal("peer");
	auto room = QJsonObject{{ "kind", "group" }, { "thread", "group:room" }, { "key", "group:room:one" },
		{ "title", "Hike" }, { "body", "Alex: Ready?" }};
	client.notification(room);
	waitFor([&] { return shown.size() == 1; });
	window.notificationAction(lastAlert, "reply", "Ready");
	require(sent == 3 && lastSend["group_id"] == "room", "Reply routed to group");
	QApplication::processEvents();
	room["key"] = "group:room:two";
	client.notification(room);
	waitFor([&] { return shown.size() == 1; });
	window.notificationAction(lastAlert, "open");
	waitFor([&] { return focusThread == "group:room"; });
	require(lastOpen == "group:room" && shown.isEmpty(), "Group click restores correct conversation");
	route = "bluetooth";
	phase = "incoming";
	waitFor([&] { return ringing; });
	window.notificationAction(callAlert, "answer");
	waitFor([&] { return visible("callCamera"); });
	require(!ringing && permissions == 4 && shown.isEmpty(), "Explicit answer requests microphone once");
	click("callCamera");
	const auto afterBluetooth = polls + 5;
	waitFor([&] { return polls >= afterBluetooth; });
	require(watching && video == "camera", "Bluetooth video works both ways on the lowest video tier");
	click("endCall");
	phase = "incoming";
	waitFor([&] { return ringing; });
	message["key"] = "message:during-ring";
	client.notification(message);
	waitFor([&] { return shown.contains(lastAlert) && shown.value(lastAlert)["kind"] == "message"; });
	window.notificationAction(lastAlert, "open");
	require(ringing && lastOpen == "group:room", "A chat alert does not interrupt an incoming call");
	phase = "idle";
	waitFor([&] { return !ringing && lastOpen == "peer"; });
	require(permissions == 4, "Opening a deferred chat never answers a call");
	auto badge = 0;
	QObject::connect(&window, &ChatWindow::unreadBadge, &window, [&](int count) { badge = count; });
	client.snapshot(settingsToken, "settings", {{ "notifications", QJsonObject{
		{ "enabled", QJsonObject{{ "value", true }} }, { "preview", QJsonObject{{ "value", true }} },
	} }});
	client.snapshot(groupToken, "groups", {{ "groups", QJsonArray{
		QJsonObject{{ "group_id", "room" }, { "title", "Hike" }, { "state", "active" },
			{ "latest_history_id", "h22" }, { "unread_count", 19 }}
	} }});
	require(badge == 1, "Dock badge counts unread chats rather than individual posts");
	click("profile");
	click("notificationSettings");
	click("alertNames");
	require(!visible("alertPreview"), "Names gate message previews");
	click("alertSound");
	click("callSound");
	click("alertBadge");
	click("saveAlerts");
	waitFor([&] { return !visible("saveAlerts") && !badge; });
	require(lastPreferences["enabled"].toBool() && !lastPreferences["preview"].toBool(true),
		"Hide private data at the helper");
	room["key"] = "group:hidden";
	room["history_id"] = "h22";
	client.notification(room);
	waitFor([&] { return shown.contains(lastAlert) && shown.value(lastAlert)["kind"] == "group"; });
	const auto hidden = shown.value(lastAlert);
	require(hidden["title"] == "SZ Chat" && hidden["private"].toBool() && hidden["body"] == "New message"
		&& hidden["avatar"].toObject().isEmpty() && hidden["category"] == "read"
		&& !hidden["sound"].toBool(true), "No identity, message, inline reply or sound in private alerts");
	const auto older = lastAlert;
	room["key"] = "group:newer";
	room["history_id"] = "h23";
	client.notification(room);
	waitFor([&] { return shown.contains(lastAlert) && lastAlert != older; });
	window.notificationAction(older, "markAsRead");
	require(shown.contains(lastAlert), "Newer notifications stay visible after an older group read");
	require(readGroup["group_id"] == "room" && readGroup["through_history_id"] == "h22",
		"Group mark-as-read respects the notified boundary");
	phase = "incoming";
	waitFor([&] { return ringing; });
	require(shown.value(callAlert)["body"] == "Incoming call"
		&& shown.value(callAlert)["title"] == "SZ Chat"
		&& shown.value(callAlert)["category"] == "call" && !shown.value(callAlert)["sound"].toBool(true),
		"Private calls keep actions and respect sound preference");
	window.notificationAction(callAlert, "decline");
	waitFor([&] { return !ringing; });
	qInfo("Desktop call lifecycle, native notification routes, privacy, sound, badge, replies, read, focus, dedupe and cleanup passed");
}
