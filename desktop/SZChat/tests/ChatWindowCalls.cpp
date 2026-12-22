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
QString offered = "camera";
QString video = "off";
QString listToken;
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
	Q_EMIT ready({ { "capabilities", QJsonArray{ "calls.direct" } } });
}
QString FriendsClient::subscribe(const QString &view, QJsonObject) {
	require(view == "list", "Only local list requested");
	listToken = QString::number(++_counter);
	return listToken;
}
QString FriendsClient::send(const QString &type, QJsonObject fields) {
	const auto id = QString::number(++_counter);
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
		{ "route", "lan" }, { "name", "Fixture" }, { "video_kind", offered },
		{ "video_ready", true }, { "video_send_codec", "hevc" },
		{ "video_receive_codec", "avc" }, { "video_kbps", polls },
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
	if (input["desktop_auto_screen"].toBool()) {
		require(watching && offered == "screen", "Only an offered screen opens automatically");
		if (!deliverScreen) return;
		auto image = QImage(320, 180, QImage::Format_RGB32);
		image.fill(QColor(0x3a7492));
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
	require(!watching && video == "off", "No automatic camera");
	offered = "screen";
	waitFor([&] { return watching; });
	const auto stage = window.findChild<QWidget*>("callStage");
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
	window.reopen();
	waitFor([&] { return visible("answerCall"); });
	click("endCall");
	require(ends == 4 && !ringing && permissions == 3,
		"Reopen and decline without permission or capture");
	window.showMinimized();
	phase = "incoming";
	waitFor([&] { return ringing; });
	require(window.isMinimized() && alerts == before + 1, "Minimized incoming alert");
	phase = "idle";
	waitFor([&] { return !ringing; });
	window.reopen();
	require(!visible("answerCall") && !window.isMinimized() && permissions == 3,
		"Caller cancellation clears alert and controls");
	phase = "incoming";
	waitFor([&] { return ringing; });
	client.disconnected("Offline");
	require(!ringing && !visible("answerCall"), "Helper disconnect clears incoming alert");
	qInfo("Desktop call window lifecycle and incoming alerts passed");
}
