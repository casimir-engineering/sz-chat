#include "../ChatWindow.h"
#include "../ChatMesh.h"

#include <QtEndian>
#include <QDateTime>
#include <QSpinBox>
#include "../FriendsClient.h"

#include <QAbstractButton>
#include <QApplication>
#include <QCheckBox>
#include <QDialog>
#include <QDeadlineTimer>
#include <algorithm>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QKeyEvent>
#include <QMenu>
#include <QContextMenuEvent>
#include <QDir>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPlainTextEdit>
#include <QScrollArea>
#include <QStandardPaths>
#include <QTimer>

#include <cstdio>

#ifndef SZCHAT_LOCAL_ONLY
#error Only for isolated test helpers.
#endif

namespace {

void report(QJsonObject status) {
	puts(QJsonDocument(status).toJson(QJsonDocument::Compact).constData());
	fflush(stdout);
}

bool click(QWidget &parent, const QString &name) {
	for (auto button : parent.findChildren<QAbstractButton*>(name)) {
		if (button->isVisible() && button->isEnabled()) {
			button->click();
			return true;
		}
	}
	return false;
}

bool rendered(ChatWindow &window, const QString &direction, const QString &body) {
	const auto history = window.findChild<QScrollArea*>("history");
	if (!history || !history->isVisible()) return false;
	for (auto bubble : history->findChildren<QWidget*>(direction)) {
		for (auto label : bubble->findChildren<QLabel*>()) {
			if (label->isVisible() && !label->visibleRegion().isEmpty()
					&& label->text() == body) {
				return true;
			}
		}
	}
	return false;
}

// Run the real window and production call poller without the native notification
// delegate. Never answer or request capture in this two-peer check.
int checkRinging(QApplication &app, const QString &peer) {
	auto client = FriendsClient();
	auto window = ChatWindow(&client);
	auto activation = QString();
	auto previous = QString();
	auto invite = QString();
	auto started = 0;
	auto stopped = 0;
	auto polls = 0;
	auto rendered = false;
	auto done = false;
	auto stage = [&](QString event) {
		report({ { "stage", event }, { "alerts", started }, { "cleared", stopped } });
	};
	auto finish = [&](bool ok, QString event) {
		if (done) return;
		done = true;
		stage(event);
		app.exit(ok ? 0 : 1);
	};
	auto visible = [&](QString name) {
		const auto button = window.findChild<QAbstractButton*>(name);
		return button && button->isVisible() && button->isEnabled();
	};
	QObject::connect(&client, &FriendsClient::ready, &app, [&](QJsonObject hello) {
		if (!hello["capabilities"].toArray().contains("calls.direct")) {
			return finish(false, "no_calls");
		}
		activation = client.send("activate");
	});
	QObject::connect(&client, &FriendsClient::disconnected, &app, [&] {
		finish(false, "disconnected");
	});
	QObject::connect(&window, &ChatWindow::ringingChanged, &app, [&](bool value) {
		if (value) {
			if (started != stopped || ++started > 2 || window.isHidden() != (started == 1)) {
				return finish(false, "unexpected_ring");
			}
			rendered = false;
			polls = 0;
			invite.clear();
			return;
		}
		if (++stopped != started || !rendered) return finish(false, "premature_stop");
		QTimer::singleShot(100, &app, [&] {
			if (visible("answerCall") || visible("endCall")) return finish(false, "stale_controls");
			if (stopped == 1) stage("cancelled");
			else QTimer::singleShot(800, &app, [&] { finish(true, "declined"); });
		});
	});
	QObject::connect(&client, &FriendsClient::reply, &app, [&](QString key, bool ok, QJsonObject data) {
		if (!activation.isEmpty() && key == activation) {
			if (!ok) return finish(false, "activate_failed");
			window.close();
			stage("closed");
			return;
		}
		if (!ok || data["state"] != "incoming") return;
		const auto id = data["call_id"].toString();
		if (id.isEmpty() || data["conversation_id"] != peer || data["route"] != "lan"
				|| (started == 2 && id == previous) || (polls && id != invite) || started != stopped + 1) {
			return finish(false, "wrong_invitation");
		}
		invite = id;
		// A second poll of the same call must not trigger a duplicate alert.
		if (++polls != 2) return;
		window.reopen();
		QTimer::singleShot(40, &app, [&] {
			if (!visible("answerCall") || !visible("endCall")) return finish(false, "missing_controls");
			rendered = true;
			if (started == 1) {
				previous = invite;
				// The same invitation can be polled again until the caller cancels.
				stage("reopened");
			} else {
				stage("ringing");
				if (!click(window, "endCall")) finish(false, "decline_failed");
			}
		});
	});
	QTimer::singleShot(45000, &app, [&] { finish(false, "timeout"); });
	window.show();
	client.start();
	const auto result = app.exec();
	client.stop();
	return result;
}

int checkHistory(const QString &phone, const QString &group) {
	auto client = FriendsClient();
	auto window = ChatWindow(&client);
	auto unread = -1;
	QObject::connect(&client, &FriendsClient::snapshot, &window, [&](QString, QString view, QJsonObject data) {
		if (view != "groups") return;
		for (const auto row : data["groups"].toArray()) {
			if (row[u"group_id"] == group) unread = row[u"unread_count"].toInt(-1);
		}
	});
	window.show();
	client.start();
	const auto await = [&](auto ready, const char *reason) {
		auto deadline = QDeadlineTimer(8000);
		while (!ready() && !deadline.hasExpired()) {
			QApplication::processEvents(QEventLoop::AllEvents | QEventLoop::WaitForMoreEvents, 20);
		}
		if (!ready()) qFatal("History check failed: %s", reason);
	};
	const auto visible = [&](QString name) {
		const auto buttons = window.findChildren<QAbstractButton*>(name);
		return std::any_of(buttons.begin(), buttons.end(), [](auto button) {
			return button->isVisible() && button->isEnabled();
		});
	};
	const auto press = [&](QString name) {
		await([&] { return visible(name); }, qPrintable(name));
		if (!click(window, name)) qFatal("Missing button: %s", qPrintable(name));
		QApplication::processEvents();
	};
	auto field = window.findChild<QLineEdit*>("messageQuery");
	auto edit = window.findChild<QPlainTextEdit*>("composer");
	const auto results = window.findChild<QScrollArea*>("matches");
	if (!field || !edit || !results) qFatal("Chat search controls missing");
	const auto checkInfo = [&](QString body, bool forwarded, bool debug) {
		await([&] { return rendered(window, "incoming", body); }, "incoming routed message");
		const auto history = window.findChild<QScrollArea*>("history");
		auto card = static_cast<QWidget*>(nullptr);
		for (const auto bubble : history->findChildren<QWidget*>("incoming")) {
			for (const auto label : bubble->findChildren<QLabel*>()) {
				if (label->isVisible() && label->text() == body) card = bubble;
			}
		}
		if (!card) qFatal("Message card unavailable");
		const auto pos = card->rect().center();
		auto event = QContextMenuEvent(QContextMenuEvent::Mouse, pos, card->mapToGlobal(pos));
		QApplication::sendEvent(card, &event);
		const auto menu = card->findChild<QMenu*>();
		const auto action = menu ? menu->findChild<QAction*>("messageInfoAction") : nullptr;
		if (!action || !menu->isVisible()) qFatal("No message info menu");
		action->trigger();
		menu->close();
		await([&] { return visible("closeInfo"); }, "visible route dialog");
		const auto route = window.findChild<QLabel*>("messageRoute");
		const auto title = window.findChild<QLabel*>("messageRouteTitle");
		const auto hops = window.findChild<QLabel*>("messageHops");
		const auto privacy = window.findChild<QLabel*>("messageInfoPrivacy");
		const auto nodes = window.findChild<QPlainTextEdit*>("messageNodes");
		const auto more = window.findChild<QAbstractButton*>("moreNodes");
		const auto previous = window.findChild<QAbstractButton*>("previousNodes");
		const auto routeLabel = forwarded ? QString("Final link") : QString("Route");
		if (!route || route->text() != "Local network" || !hops || hops->text() != "1"
				|| !title || title->text() != routeLabel || nodes || more || previous) {
			qFatal("Incorrect route or hops");
		}
		if (debug ? (!privacy || privacy->text() != "Node identities and addresses aren’t saved or shared by diagnostics.") : privacy != nullptr) {
			qFatal("Debug privacy note is incorrect");
		}
		press("closeInfo");
		await([&] { return !window.findChild<QDialog*>("messageInfo"); }, "closed message info");
	};
	await([&] { return unread == 1; }, "group unread after reconnect");
	for (const auto room : { false, true }) {
		const auto prefix = room ? QString("Group ") : QString("Direct ");
		press(room ? "group-" + group : "chat-" + phone);
		await([&] { return rendered(window, "outgoing", prefix + "row 324"); }, "initial history");
		if (room) {
			window.reopen();
			await([&] { return window.isActiveWindow(); }, "group window active");
			await([&] { return unread == 0; }, "focused group marks visible history read");
		}
		checkInfo(prefix + "path", false, true);
		window.reopen();
		edit->setPlainText(prefix + "draft");
		press("findMessages");
		field->setText("row 323");
		auto enter = QKeyEvent(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
		QApplication::sendEvent(field, &enter);
		await([&] { return rendered(window, "highlightedMessage", prefix + "row 323"); },
			"Return opens a result before debounce expires");
		field->setText("obsolete query");
		field->setText("needle");
		press("moreMatches");
		const auto findOldest = [&] {
			for (const auto button : results->findChildren<QAbstractButton*>()) {
				if (button->isVisible() && button->accessibleName().endsWith(", " + prefix + "needle 0")) {
					return button;
				}
			}
			return static_cast<QAbstractButton*>(nullptr);
		};
		await([&] { return findOldest() != nullptr; }, "oldest result on second page");
		results->ensureWidgetVisible(findOldest());
		findOldest()->click();
		await([&] {
			return rendered(window, "highlightedMessage", prefix + "needle 0") && visible("latest");
		}, "centered result and return to latest");
		if (edit->toPlainText() != prefix + "draft") qFatal("Lost the message draft");
		press("exitSearch");
		press("latest");
		await([&] {
			return rendered(window, "outgoing", prefix + "row 324") && !visible("latest");
		}, "latest restored");
		if (edit->toPlainText() != prefix + "draft" || !field->text().isEmpty()) {
			qFatal("Draft or search scope leaked across views");
		}
		report({ { "stage", room ? "group_history" : "direct_history" }, { "success", true } });
	}
	const auto chats = window.findChild<QLineEdit*>("search");
	chats->setText("needle");
	press("allMessages");
	for (auto page = 0; page != 2; ++page) press("moreMatches");
	for (const auto room : { false, true }) {
		const auto prefix = room ? QString("Group ") : QString("Direct ");
		const auto body = prefix + "needle 0";
		const auto result = [&] {
			for (const auto button : results->findChildren<QAbstractButton*>()) {
				if (button->isVisible() && button->accessibleName().endsWith(body)) return button;
			}
			return static_cast<QAbstractButton*>(nullptr);
		};
		await([&] { return result() != nullptr; }, "mixed history match on third page");
		results->ensureWidgetVisible(result());
		result()->click();
		await([&] {
			return rendered(window, "highlightedMessage", body) && visible("latest");
		}, "global result in the correct chat");
		const auto output = qEnvironmentVariable("SZCHAT_HISTORY_SCREENS");
		if (!output.isEmpty()) {
			const auto file = room ? "group.png" : "direct.png";
			if (!window.grab().save(QDir(output).filePath(file))) qFatal("Fixture output");
		}
		if (edit->toPlainText() != prefix + "draft" || field->text() != "needle") {
			qFatal("Mixed results clobbered a draft or current search");
		}
		press("send");
		await([&] {
			return edit->hasFocus() && edit->toPlainText().isEmpty() && !visible("latest")
				&& rendered(window, "outgoing", prefix + "draft");
		}, "send from an older result returns to the newest message and focuses the composer");
	}
	press("exitSearch");
	if (chats->text() != "needle") qFatal("Lost prior chat list filter");
	report({ { "stage", "mixed_history" }, { "success", true } });
	press("profile");
	press("notificationSettings");
	press("alertPreview");
	press("saveAlerts");
	await([&] { return !window.findChild<QDialog*>("alertsDialog"); }, "save preview settings");
	press("notificationSettings");
	if (window.findChild<QCheckBox*>("alertPreview")->isChecked()) qFatal("Preview preference was lost");
	press("cancelAlerts");
	await([&] { return !window.findChild<QDialog*>("alertsDialog"); }, "close notification preferences");
	press("meshSettings");
	const auto popup = [&] { return window.findChild<QDialog*>("meshDialog"); };
	const auto toggle = [&](QString key) {
		const auto box = popup()->findChild<QCheckBox*>(key);
		if (!box) qFatal("Mesh option missing");
		return box;
	};
	const auto number = [&](QString key) {
		const auto box = popup()->findChild<QSpinBox*>(key);
		if (!box) qFatal("Mesh limit missing");
		return box;
	};
	if (!toggle("friends")->isChecked() || !toggle("bitchat")->isChecked()
			|| number("hops")->value() != 4 || number("picture_kib")->value() != 64
			|| number("budget_kib_hour")->value() != 1024) {
		qFatal("Unexpected relay defaults");
	}
	const auto output = qEnvironmentVariable("SZCHAT_HISTORY_SCREENS");
	if (!output.isEmpty() && !popup()->grab().save(QDir(output).filePath("mesh.png"))) {
		qFatal("Mesh fixture output");
	}
	ChatMesh::Receiver receive;
	auto bridge = ChatMesh(&client, [&](ChatMesh::Receiver r) { receive = std::move(r); });
	bridge.setEnabled(true);
	auto packet = QByteArray(46, 'x');
	packet[0] = 1;
	packet[1] = 0x11;
	packet[2] = 6;
	qToBigEndian<quint64>(QDateTime::currentMSecsSinceEpoch(), packet.data() + 3);
	packet[11] = 1;
	qToBigEndian<quint16>(16, packet.data() + 12);
	const auto inspect = [&](QByteArray bytes, int fanout, int ttl) {
		auto delivered = false;
		receive(bytes, fanout, [&](QByteArray forwarded, int delay) {
			if (delivered) qFatal("Double mesh completion");
			delivered = true;
			if (ttl < 0) {
				if (!forwarded.isEmpty() || delay) qFatal("Should not relay");
			} else {
				bytes[2] = char(ttl);
				if (forwarded != bytes || delay < 10 || delay > 70) qFatal("Mesh approval");
			}
		});
		await([&] { return delivered; }, "mesh helper response");
	};
	auto clear = packet;
	clear[1] = 1;
	inspect(clear, 1, -1);
	inspect(packet, 0, -1);
	inspect(packet, 17, -1);
	inspect(packet, 2, 3);
	inspect(packet, 2, -1);
	if (!toggle("debug")->isChecked()) qFatal("Debug session not restored");
	press("debug");
	press("hopsDown");
	press("hopsDown");
	number("picture_kib")->setValue(0);
	number("budget_kib_hour")->setValue(16);
	press("saveMesh");
	await([&] { return !popup(); }, "persist limits");
	packet[45] = 'y';
	inspect(packet, 1, 1);
	press("meshSettings");
	if (number("picture_kib")->value() || number("budget_kib_hour")->value() != 16
			|| number("hops")->value() != 2) qFatal("Mesh limits were lost");
	press("bitchat");
	press("friends");
	if (number("hops")->isEnabled() || number("picture_kib")->isEnabled()
			|| number("budget_kib_hour")->isEnabled()) qFatal("Disabled relay still editable");
	press("saveMesh");
	await([&] { return !popup(); }, "persist switches");
	packet[45] = 'z';
	inspect(packet, 1, -1);
	press("meshSettings");
	if (toggle("friends")->isChecked() || toggle("bitchat")->isChecked()) qFatal("Mesh opt-out failed");
	if (toggle("debug")->isChecked()) qFatal("Debug mode not disabled");
	press("cancelMesh");
	await([&] { return !popup(); }, "close settings");
	chats->clear();
	press("chat-" + phone);
	checkInfo("Direct path", false, false);
	press("group-" + group);
	checkInfo("Group path", false, false);
	report({ { "stage", "message_info_and_group_read" }, { "success", true } });
	const auto stale = receive;
	auto cancelled = 0;
	const auto verifyCancelled = [&](QByteArray data, int delay) {
		if (!data.isEmpty() || delay) qFatal("Stale packet forwarded");
		++cancelled;
	};
	receive(packet, 1, verifyCancelled);
	bridge.setEnabled(false);
	if (receive) qFatal("Mesh listener left running");
	bridge.setEnabled(true);
	stale(packet, 1, verifyCancelled);
	if (cancelled != 2) qFatal("Outstanding mesh decisions survived a restart");
	bridge.setEnabled(false);
	report({ { "stage", "mesh_settings_and_admission" }, { "success", true } });
	client.stop();
	return 0;
}

bool compose(ChatWindow &window, const QString &body) {
	const auto edit = window.findChild<QPlainTextEdit*>("composer");
	if (!edit || !edit->isVisible() || !edit->isEnabled()) return false;
	edit->setPlainText(body);
	return click(window, "send");
}

}

int main(int argc, char **argv) {
	qputenv("QT_QPA_PLATFORM", "offscreen");
	auto app = QApplication(argc, argv);
	QStandardPaths::setTestModeEnabled(true);
	app.setApplicationName("SZ Chat Tests");
	app.setOrganizationName("SZ Chat Tests");
	const auto args = app.arguments();
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	if (args.size() == 2 && args[1] == "path") {
		puts(qPrintable(base));
		return 0;
	}
	const auto phone = args.value(1);
	const auto ring = args.size() == 3 && args[2] == "--ring";
	const auto history = args.size() == 4 && args[2] == "--history";
	if ((!ring && !history && args.size() != 2) || phone.isEmpty() || app.platformName() != "offscreen") {
		fputs("Usage: QtDeviceChats path | phone_conversation_id [--ring | --history group_id]\n", stderr);
		return 2;
	}
	const auto home = QFileInfo(qEnvironmentVariable("HOME")).canonicalFilePath();
	const auto root = QFileInfo(base).canonicalFilePath();
	const auto marker = QFileInfo(base + "/SZChat-Local/Friends/qa-network");
	if (home.isEmpty() || !root.startsWith(home + '/')
			|| !marker.exists() || marker.isSymLink()
			|| marker.canonicalFilePath() != root + "/SZChat-Local/Friends/qa-network") {
		fputs("An isolated test home and seeded qa-network are required.\n", stderr);
		return 2;
	}

	if (history) return checkHistory(phone, args[3]);
	if (ring) {
		app.setQuitOnLastWindowClosed(false);
		return checkRinging(app, phone);
	}

	enum class Step { Activate, Select, Direct, Reply, Group, Invite, Join, Send, Read };
	auto step = Step::Activate;
	auto client = FriendsClient();
	auto window = ChatWindow(&client);
	auto timer = QTimer();
	auto activation = QString();
	auto direct = QJsonObject();
	auto group = QJsonObject();
	auto rows = QJsonArray();
	auto done = false;
	const auto finish = [&](bool success, const QString &reason) {
		if (done) return;
		done = true;
		timer.stop();
		report({ { "success", success }, { "reason", reason }, { "step", int(step) } });
		app.exit(success ? 0 : 1);
	};
	QObject::connect(&client, &FriendsClient::ready, &app, [&](QJsonObject hello) {
		if (!hello["capabilities"].toArray().contains("groups.owner")) {
			return finish(false, "owner_groups_unavailable");
		}
		activation = client.send("activate");
	});
	QObject::connect(&client, &FriendsClient::disconnected, &app, [&] {
		finish(false, "disconnected");
	});
	QObject::connect(&client, &FriendsClient::reply, &app, [&](QString key, bool ok) {
		if (activation.isEmpty() || key != activation) return;
		if (!ok) return finish(false, "activation_failed");
		step = Step::Select;
		report({ { "stage", "ready" }, { "ready", true } });
	});
	QObject::connect(&client, &FriendsClient::snapshot, &app,
			[&](QString, QString view, QJsonObject data) {
		if (view == "list") rows = data["rows"].toArray();
		if (view == "conversation") direct = data;
		if (view == "group_conversation") group = data;
	});
	QObject::connect(&timer, &QTimer::timeout, &app, [&] {
		switch (step) {
		case Step::Activate: break;
		case Step::Select:
			if (rows.isEmpty()) break;
			if (rows.size() != 2) return finish(false, "expected_two_friends");
			if (click(window, "chat-" + phone)) step = Step::Direct;
			break;
		case Step::Direct:
			if (direct["conversation_id"] == phone && compose(window, "Mac direct")) {
				step = Step::Reply;
				report({ { "stage", "direct_sent" } });
			}
			break;
		case Step::Reply:
			if (rendered(window, "outgoing", "Mac direct")
					&& rendered(window, "incoming", "Phone direct")) {
				step = Step::Group;
				report({ { "stage", "direct_received" } });
			}
			break;
		case Step::Group:
			if (click(window, "newGroup")) step = Step::Invite;
			break;
		case Step::Invite: {
			const auto popup = window.findChild<QDialog*>();
			if (!popup || !popup->isVisible()) break;
			const auto title = popup->findChild<QLineEdit*>("groupName");
			const auto mode = popup->findChild<QCheckBox*>();
			const auto contacts = popup->findChild<QListWidget*>();
			if (!title || !mode || mode->isChecked() || !contacts || contacts->count() != 2) {
				return finish(false, "invalid_group_dialog");
			}
			title->setText("Devices");
			auto found = false;
			for (auto i = 0; i != 2; ++i) {
				const auto item = contacts->item(i);
				found |= item->data(Qt::UserRole).toString() == phone;
				item->setCheckState(Qt::Checked);
			}
			if (!found || !click(*popup, "create_group")) return finish(false, "invite_failed");
			step = Step::Join;
		} break;
		case Step::Join:
			if (group.isEmpty()) break;
			if (group["distribution"] != "owner" || !group["is_creator"].toBool()
					|| group["title"] != "Devices" || group["member_count"].toInt() != 3) {
				return finish(false, "invalid_created_group");
			}
			report({ { "stage", "group_created" } });
			step = Step::Send;
			break;
		case Step::Send:
			if (group["joined_count"].toInt() == 3 && group["can_send"].toBool()
					&& group["state"] == "active" && compose(window, "Mac group")) {
				step = Step::Read;
				report({ { "stage", "joined" } });
				report({ { "stage", "group_sent" } });
			}
			break;
		case Step::Read:
			if (rendered(window, "outgoing", "Mac group")
					&& rendered(window, "incoming", "Phone group")
					&& rendered(window, "incoming", "Guest group")) {
				report({ { "stage", "group_received" } });
				timer.stop();
				QTimer::singleShot(1000, &app, [&] { finish(true, "complete"); });
			}
			break;
		}
	});
	QTimer::singleShot(180000, &app, [&] { finish(false, "timeout"); });
	window.resize(1120, 820);
	window.show();
	timer.start(60);
	client.start();
	const auto result = app.exec();
	client.stop();
	return result;
}
