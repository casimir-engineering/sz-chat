#ifndef SZCHAT_LOCAL_ONLY
#error "Route fixtures require the isolated test build"
#endif

#include "../ChatRoutes.h"
#include "../ChatWindow.h"
#include "../FriendsClient.h"

#include <QtCore/QJsonArray>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtCore/QTemporaryDir>
#include <QtCore/QUrl>
#include <QtGui/QDesktopServices>
#include <QtWidgets/QAbstractButton>
#include <QtWidgets/QApplication>
#include <QtWidgets/QLabel>

class SettingsCapture final : public QObject {
	Q_OBJECT
public:
	QList<QUrl> requests;

public Q_SLOTS:
	void capture(const QUrl &url) { requests.append(url); }
};

namespace {

using namespace ChatUi;

int activations = 0;

void require(bool value, const char *reason) {
	if (!value) qFatal("Route indicator test failed: %s", reason);
}

const auto methods = QStringList{ "lan", "p2p_wifi", "internet", "bluetooth", "relay" };
const auto colors = QList<QColor>{ QColor(0x22a35a), QColor(0x0ea5b0), QColor(0x8b5cf6),
	QColor(0xf59e0b), QColor(0x3983f7) };
const auto connected = QStringLiteral("Nearby and online via VPN");
const auto transferring = QStringLiteral("Sending files");
const auto nearby = QJsonObject{
	{ "label", "Found nearby" }, { "methods", QJsonArray{ "bluetooth", "lan" } },
};

QJsonObject live(bool carrying) {
	auto lanes = QJsonArray();
	for (const auto &method : methods) {
		lanes.append(QJsonObject{ { "method", method }, { "state", carrying ? "carrying" : "idle" } });
	}
	return {
		{ "kind", "local" }, { "method", "lan" }, { "label", connected },
		{ "live_routes", lanes }, { "vpn", QJsonObject{ { "ours", true } } },
		// Simulate a helper also reporting an older transfer sample.
		{ "carried", QJsonArray{ "bluetooth" } }, { "moving", QJsonArray{ "bluetooth" } },
		{ "moving_label", transferring },
	};
}

void testStatus() {
	const auto idle = QColor(Qt::gray);
	const auto offline = QColor(Qt::darkGray);
	for (const auto active : { false, true }) {
		const auto status = routeStatus(live(active), nearby);
		require(status.icons.size() == methods.size(), "One icon per live route, even if also found");
		for (int i = 0; i < methods.size(); ++i) {
			const auto icon = status.icons[i];
			require(icon.method == methods[i] && !icon.found && !icon.offline, "Live route order");
			require(icon.vpn == (icon.method == "internet"), "One shield on the first Internet route");
			require(icon.moving == active, "Live status supersedes stale moving");
			require(routeColor(icon, idle, offline) == (active ? colors[i] : idle), "Route colors");
		}
		require(status.tooltip == (active ? transferring : connected), "Tooltip follows activity");
	}
	auto mixed = live(false);
	mixed["live_routes"] = QJsonArray{
		QJsonObject{ { "method", "lan" }, { "state", "carrying" } },
		QJsonObject{ { "method", "bluetooth" }, { "state", "idle" } },
		QJsonObject{ { "method", "unknown" }, { "state", "carrying" } },
	};
	const auto pair = routeStatus(mixed);
	require(pair.icons.size() == 2 && pair.icons[0].moving && !pair.icons[1].moving
		&& !pair.icons[0].vpn && !pair.icons[1].vpn, "Only active lanes light up; no local VPN badges");
	const auto legacy = routeStatus({
		{ "kind", "online" }, { "method", "internet" }, { "label", "Connected" },
		{ "live_routes", QJsonArray() }, { "vpn", QJsonObject{ { "theirs", true } } },
		{ "carried", QJsonArray{ "relay", "bluetooth" } }, { "moving", QJsonArray{ "bluetooth" } },
	}, nearby);
	require(legacy.icons.size() == 3, "Legacy carried plus newly found routes");
	require(legacy.icons[0].method == "relay" && legacy.icons[0].vpn && !legacy.icons[0].moving,
		"Peer VPN and idle relay");
	require(legacy.icons[1].method == "bluetooth" && legacy.icons[1].moving && !legacy.icons[1].found,
		"Moving Bluetooth outranks nearby discovery");
	require(legacy.icons[2].method == "lan" && legacy.icons[2].found && !legacy.icons[2].moving
		&& legacy.tooltip.contains("Found nearby"), "Discovered LAN is present but idle");
	const auto single = [&](QString kind, QString method, QString expected, bool down) {
		const auto status = routeStatus({ { "kind", kind }, { "method", method }, { "label", "Status" } });
		require(status.icons.size() == 1 && status.icons[0].method == expected
			&& status.icons[0].offline == down, "Single route fallback");
		require(routeColor(status.icons[0], idle, offline) == (down ? offline : idle),
			"Offline color is distinct from idle");
	};
	single("online", "relay", "relay", false);
	single("online", "unknown", "internet", false);
	single("local", "", "lan", false);
	single("connecting", "lan", "internet", true);
	single("offline", "bluetooth", "offline", true);
	for (const auto kind : { "none", "unknown" }) {
		const auto absent = routeStatus({ { "kind", kind }, { "label", "Stale" }, { "method", "lan" } });
		require(absent.icons.isEmpty() && absent.tooltip.isEmpty() && absent.accessible.isEmpty(),
			"Missing or unknown routes do not show stale labels");
	}
}

void flush() {
	QApplication::processEvents();
	QApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
}

#ifdef Q_OS_MACOS
void testSettings(ChatWindow &window, FriendsClient &client) {
	const auto scheme = QStringLiteral("x-apple.systempreferences");
	auto settings = SettingsCapture();
	QDesktopServices::setUrlHandler(scheme, &settings, "capture");
	const auto text = QStringLiteral("Bluetooth access is off for SZ Chat. People nearby without Wi-Fi won’t appear.");
	const auto label = QStringLiteral("Open Privacy Settings");
	const auto denied = [&](QString target) {
		const auto action = QJsonObject{
			{ "action", "open_settings" }, { "settings_target", target },
			{ "label", label }, { "style", "link" },
		};
		Q_EMIT client.snapshot("nearby", "nearby", {
			{ "note", QJsonObject{ { "text", text }, { "action", action } } },
			{ "people", QJsonArray() },
		});
		flush();
	};
	denied("bluetooth_privacy");
	const auto button = window.findChild<QAbstractButton*>("open_settings");
	require(button && button->isVisible() && button->text() == label, "Bluetooth privacy action");
	auto noteVisible = false;
	for (const auto line : window.findChildren<QLabel*>()) {
		if (line->isVisible() && line->text() == text) noteVisible = true;
	}
	require(noteVisible, "Bluetooth denial note");
	const auto before = activations;
	button->click();
	require(settings.requests == QList<QUrl>{
		QUrl("x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth") },
		"Only the Bluetooth privacy pane was requested");
	Q_EMIT qApp->applicationStateChanged(Qt::ApplicationInactive);
	require(activations == before, "Wait until the app is active before retrying");
	Q_EMIT qApp->applicationStateChanged(Qt::ApplicationActive);
	require(activations == before + 1, "Retry discovery on return from Settings");
	Q_EMIT qApp->applicationStateChanged(Qt::ApplicationInactive);
	Q_EMIT qApp->applicationStateChanged(Qt::ApplicationActive);
	require(activations == before + 1, "No repeated discovery on later foreground events");
	denied("unknown_target");
	require(!window.findChild<QAbstractButton*>("open_settings") && settings.requests.size() == 1,
		"Unknown settings targets have no button and open nothing");
	QDesktopServices::unsetUrlHandler(scheme);
	qInfo("Passed Nearby Bluetooth privacy action, intercepted Settings URL and single retry");
}
#endif

void verifyPaint(const QImage &active, const QImage &idle) {
	require(active.size() == idle.size(), "Activity does not shift layout");
	// Inspect pixels changed by a transfer, ignoring matching colors in the avatar and theme.
	auto next = 0;
	for (auto x = 0; x < active.width() && next < colors.size(); ++x) {
		for (auto y = 0; y < active.height(); ++y) {
			if (active.pixel(x, y) == idle.pixel(x, y)) continue;
			const auto pixel = active.pixelColor(x, y);
			const auto expected = colors[next];
			if (qAbs(pixel.red() - expected.red()) < 16
				&& qAbs(pixel.green() - expected.green()) < 16
				&& qAbs(pixel.blue() - expected.blue()) < 16) {
				++next;
				break;
			}
		}
	}
	require(next == colors.size(), "All five active glyph colors painted in route order");
}

} // namespace

// Drive the real widgets only through Friends view updates, without a helper or user profile.
struct FriendsClient::Session {};
FriendsClient::FriendsClient(QObject *parent) : QObject(parent) {}
FriendsClient::~FriendsClient() = default;
bool FriendsClient::isReady() const { return true; }
void FriendsClient::start() { Q_EMIT ready({}); }
void FriendsClient::stop() {}
void FriendsClient::unsubscribe(const QString &) {}
QString FriendsClient::subscribe(const QString &view, QJsonObject) { return view; }
QString FriendsClient::send(const QString &type, QJsonObject) {
	require(type == "activate", "Unexpected command");
	++activations;
	return QString::number(++_counter);
}

int main(int argc, char **argv) {
	qputenv("QT_QPA_PLATFORM", "offscreen");
	auto app = QApplication(argc, argv);
	QStandardPaths::setTestModeEnabled(true);
	auto temp = QTemporaryDir();
	require(temp.isValid(), "Temporary preferences directory");
	QSettings::setDefaultFormat(QSettings::IniFormat);
	QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, temp.path());
	app.setApplicationName("SZ Chat Route Fixture");
	app.setOrganizationName("SZ Chat Tests");
	testStatus();
	auto client = FriendsClient();
	auto window = ChatWindow(&client);
	window.show();
	client.start();
	const auto button = [&](const QString &name) {
		const auto result = window.findChild<QAbstractButton*>(name);
		require(result && result->isVisible(), qPrintable(name));
		return result;
	};
	const auto publishList = [&](QJsonObject route, QJsonObject found = {}) {
		auto row = QJsonObject{ { "conversation_id", "fixture" }, { "title", "Friend" } };
		if (!route.isEmpty()) row.insert("route", route);
		if (!found.isEmpty()) row.insert("found", found);
		Q_EMIT client.snapshot("list", "list", {
			{ "rows", QJsonArray{ row } }, { "footer", QJsonObject{ { "friends_id", "self" } } },
		});
		return row;
	};
	const auto render = [&](QJsonObject route) {
		const auto row = publishList(route);
		Q_EMIT client.snapshot("conversation", "conversation", {
			{ "conversation_id", "fixture" }, { "header", row },
		});
		flush();
		return button("chat-fixture");
	};
	auto tile = render(live(true));
	require(tile->toolTip() == transferring && tile->accessibleDescription().contains(connected)
		&& tile->accessibleDescription().contains(transferring), "Chat row describes active routes");
	tile->click();
	flush();
	const auto header = window.findChild<QWidget*>("headerRoutes");
	require(header && header->isVisible() && header->toolTip() == transferring,
		"Opening the chat shows routes immediately from the list");
	const auto activeHeader = header->grab().toImage();
	const auto activeRow = button("chat-fixture")->grab().toImage();
	auto unshielded = live(true);
	unshielded.remove("vpn");
	tile = render(unshielded);
	require(header->grab().toImage() != activeHeader && tile->grab().toImage() != activeRow,
		"Removing VPN changes the painted indicators in both views");
	tile = render(live(false));
	verifyPaint(activeHeader, header->grab().toImage());
	verifyPaint(activeRow, tile->grab().toImage());
	for (const auto widget : { header, static_cast<QWidget*>(tile) }) {
		require(widget->toolTip() == connected && !widget->accessibleDescription().contains(transferring),
			"Idle indicators drop the stale transfer description");
	}
	tile = render({ { "kind", "online" }, { "method", "relay" }, { "label", "Via relay" } });
	require(header->toolTip() == "Via relay" && tile->toolTip() == "Via relay", "Route changes to relay");
	Q_EMIT client.snapshot("conversation", "conversation", { { "conversation_id", "previous" } });
	flush();
	require(header->toolTip() == "Via relay", "Stale snapshots cannot erase the current route");
	const auto lan = QJsonObject{ { "kind", "local" }, { "method", "lan" }, { "label", "On LAN" } };
	render(lan);
	const auto lanOnly = header->grab().toImage();
	publishList(lan, { { "methods", QJsonArray{ "bluetooth" } }, { "label", "Found via Bluetooth" } });
	flush();
	require(header->toolTip().contains("On LAN") && header->toolTip().contains("Found via Bluetooth")
		&& header->accessibleDescription().contains("Found via Bluetooth") && header->grab().toImage() != lanOnly,
		"List-only Bluetooth discovery augments the open LAN header");
	publishList(lan);
	flush();
	require(header->toolTip() == "On LAN" && header->accessibleDescription() == "On LAN"
		&& header->grab().toImage() == lanOnly, "List-only removal restores the LAN header");
	tile = render({});
	require(header->toolTip().isEmpty() && tile->toolTip().isEmpty()
		&& header->accessibleDescription().isEmpty() && tile->accessibleDescription().isEmpty(),
		"Removing a route clears both indicators");
	button("addFriends")->click();
	Q_EMIT client.snapshot("nearby", "nearby", {
		{ "people", QJsonArray{ QJsonObject{ { "title", "Person" }, { "found", nearby } } } },
	});
	flush();
	const auto found = window.findChild<QWidget*>("nearbyRoutes");
	require(found && found->isVisible() && found->toolTip() == "Found nearby", "Nearby discovery indicators");
	qInfo("Passed Friends route status and offscreen Qt row, header and Nearby updates");
#ifdef Q_OS_MACOS
	testSettings(window, client);
#endif
}

#include "ChatRouteIndicators.moc"
