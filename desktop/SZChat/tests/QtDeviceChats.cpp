#include "../ChatWindow.h"
#include "../FriendsClient.h"

#include <QAbstractButton>
#include <QApplication>
#include <QCheckBox>
#include <QDialog>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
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
	if ((!ring && args.size() != 2) || phone.isEmpty() || app.platformName() != "offscreen") {
		fputs("Usage: QtDeviceChats path | phone_conversation_id [--ring]\n", stderr);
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
