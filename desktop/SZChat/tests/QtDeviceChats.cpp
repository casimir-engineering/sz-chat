#include "../ChatWindow.h"
#include "../ChatPreview.h"
#include <QPainter>
#include <QGraphicsView>
#include <QPointer>
#include <QThread>
#include <QThreadPool>
#include "../ChatMesh.h"

#include <QtEndian>
#include <QDateTime>
#include <QSpinBox>
#include "../FriendsClient.h"

#include <QAbstractButton>
#include <QApplication>
#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QDeadlineTimer>
#include <algorithm>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QKeyEvent>
#include <QMenu>
#include <QMessageBox>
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

bool rendered(ChatWindow &window, const QString &direction, const QString &body,
		const QString &area = "history") {
	const auto history = window.findChild<QScrollArea*>(area);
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
	if (group == "plugins") {
		QString link;
		await([&] {
			for (auto b : window.findChildren<QAbstractButton*>()) {
				if (b->isVisible() && b->objectName().startsWith("app-")) {
					link = b->objectName();
					return true;
				}
			}
			return false;
		}, "Link app");
		QTimer::singleShot(60, &window, [&] {
			auto confirm = window.findChild<QMessageBox*>();
			if (!confirm) qFatal("Missing Link app confirmation");
			for (auto b : confirm->buttons()) {
				if (confirm->buttonRole(b) == QMessageBox::AcceptRole) {
					b->click();
					return;
				}
			}
			qFatal("Missing Link app action");
		});
		press(link);
		auto both = [&] { return visible("pluginThread-A") && visible("pluginThread-B"); };
		await(both, "two rooms with the same name");
		auto search = window.findChild<QLineEdit*>("search");
		auto input = window.findChild<QPlainTextEdit*>("pluginComposer");
		search->setText("Violet");
		await([&] { return !visible("pluginThread-A") && visible("pluginThread-B"); }, "folder search");
		press("pluginThread-B");
		await([&] { return rendered(window,"incoming","Violet navigation","pluginHistory"); }, "matched room");
		search->clear();
		await(both, "clear search");
		input->setPlainText("Private draft");
		press("pluginThread-A");
		await([&] { return rendered(window,"incoming","Cobalt mockup","pluginHistory"); }, "first room");
		if (!input->toPlainText().isEmpty()) qFatal("Draft leaked");
		input->setPlainText("Looks good");
		press("pluginSend");
		await([&] { return rendered(window,"outgoing","Looks good","pluginHistory"); }, "queued reply");
		const auto output = qEnvironmentVariable("SZCHAT_HISTORY_SCREENS");
		if (!output.isEmpty()) window.grab().save(output + "/plugins.png");
		press("pluginThread-B");
		await([&] { return rendered(window,"incoming","Violet navigation","pluginHistory"); }, "return to room");
		if (input->toPlainText() != "Private draft" || rendered(window,"outgoing","Looks good","pluginHistory"))
			qFatal("Wrong room after sending");
		report({ { "stage", "plugin_folders" }, { "success", true } });
		client.stop();
		return 0;
	}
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
	// Use the real modal editor and the inbox filter against this isolated
	// account. No key, real message or external network request is required.
	press("manageFolders");
	const auto list = window.findChild<QListWidget*>("folderChats");
	const auto name = window.findChild<QLineEdit*>("folderName");
	const auto folders = window.findChild<QComboBox*>("folderFilter");
	if (!list || !name || !folders || folders->count() != 1) qFatal("Missing folder editor");
	auto checked = 0;
	auto other = QString();
	for (auto i = 0; i < list->count(); ++i) {
		const auto item = list->item(i);
		const auto id = item->data(Qt::UserRole).toString();
		if (id == phone || id == "group:" + group) {
			item->setCheckState(Qt::Checked);
			++checked;
		} else if (!id.startsWith("group:")) {
			other = "chat-" + id;
		}
	}
	if (checked != 2 || other.isEmpty()) qFatal("Folder missing direct or group chats");
	name->setText("Team");
	press("saveFolder");
	await([&] { return folders->findText("Team") > 0; }, "new folder");
	folders->setCurrentIndex(folders->findText("Team"));
	await([&] {
		return visible("group-" + group) && visible("chat-" + phone) && !visible(other);
	}, "mixed membership");
	folders->setCurrentIndex(0);
	await([&] { return visible(other); }, "all chats after filtering");
	press("assistant");
	const auto prompt = window.findChild<QPlainTextEdit*>("assistantComposer");
	if (!prompt || !prompt->isVisible()) qFatal("Missing assistant chat composer");
	const auto agents = window.findChild<QComboBox*>("assistantAgentChooser");
	await([&] { return agents && agents->count() == 2 && !agents->currentData().toString().isEmpty(); }, "default agent");
	const auto check = [&](QString id) {
		const auto field = window.findChild<QCheckBox*>(id);
		if (!field || field->isChecked()) qFatal("Consent missing or already checked: %s", qPrintable(id));
		return field;
	};
	press("assistantSettings");
	const auto credential = window.findChild<QLineEdit*>("assistantKey");
	if (!credential || credential->echoMode() != QLineEdit::Password || !credential->text().isEmpty()) {
		qFatal("Key must be private");
	}
	for (const auto id : {"assistantGrantTitles", "assistantGrantExcerpts", "assistantGrantAll", "assistantGrantFolders"}) check(id);
	credential->setText("test-only-no-network");
	press("assistantSettingsSave");
	await([&] { return !window.findChild<QLineEdit*>("assistantKey"); }, "close assistant settings");
	prompt->setPlainText("Organize work chats");
	press("assistantContext");
	for (const auto id : {"assistantOnceTitles", "assistantOnceExcerpts", "assistantOnceAll", "assistantOnceFolders", "assistantOnceHistory"}) check(id);
	const auto scopes = window.findChild<QListWidget*>("assistantOnceScopes");
	if (!scopes) qFatal("Missing one-prompt scope list");
	auto folderFound = false;
	for (auto i = 0; i < scopes->count(); ++i) {
		auto item = scopes->item(i);
		if (item->checkState() != Qt::Unchecked) qFatal("Preselected context");
		if (item->data(Qt::UserRole).toString().startsWith("folder:") && item->text().contains("Team")) {
			item->setCheckState(Qt::Checked);
			folderFound = true;
		}
	}
	if (!folderFound) qFatal("Saved folder missing from temporary scopes");
	check("assistantOnceTitles")->setChecked(true);
	press("assistantContextSave");
	await([&] { return !window.findChild<QDialog*>(); }, "select context");
	if (prompt->toPlainText() != "Organize work chats") qFatal("Lost assistant draft");
	const auto reply = [&](QJsonArray actions, QJsonArray controls = {}) {
		const auto content = QJsonDocument(QJsonObject{{"reply", "Ready for review."}, {"actions", actions},
			{"controls", controls}}).toJson(QJsonDocument::Compact);
		const auto choice = QJsonObject{{"finish_reason","stop"}, {"message", QJsonObject{{"content", QString::fromUtf8(content)}}}};
		window.setProperty("assistantTestResponse", QJsonDocument(QJsonObject{{"choices", QJsonArray{choice}}}).toJson(QJsonDocument::Compact));
		window.setProperty("assistantTestBody", QByteArray());
		press("assistantSend");
		await([&] { return !window.property("assistantTestBody").toByteArray().isEmpty(); }, "assistant local response");
		const auto bytes = window.property("assistantTestBody").toByteArray();
		if (bytes.contains(phone.toUtf8()) || bytes.contains(group.toUtf8()) || bytes.contains("test-only-no-network")) qFatal("Private identifiers in body");
		const auto turns = QJsonDocument::fromJson(bytes).object()["messages"].toArray();
		if (turns.size() != 2) qFatal("Unexpected assistant history");
		return QJsonDocument::fromJson(turns.last().toObject()["content"].toString().toUtf8()).object();
	};
	const auto body = reply({QJsonObject{{"op","create"}, {"name","Reviewed"}, {"folder",""}, {"chats", QJsonArray{"c1"}}}});
	const auto sharedChats = body["chats"].toArray();
	if (sharedChats.size() != 2 || !body["folders"].toArray().isEmpty()) qFatal("Incorrect one-prompt scope");
	for (const auto &v : sharedChats) {
		if (v.toObject().contains("excerpt") || v.toObject()["title"].toString().isEmpty()) qFatal("Wrong context fields");
	}
	await([&] { return visible("assistantPlanApply"); }, "assistant preview");
	if (folders->findText("Reviewed") >= 0) qFatal("Applied before approval");
	auto settled = QDeadlineTimer(450);
	await([&] { return settled.hasExpired(); }, "assistant animation");
	if (!output.isEmpty() && !window.grab().save(QDir(output).filePath("assistant.png"))) qFatal("Assistant output");
	press("assistantPlanApply");
	await([&] { return folders->findText("Reviewed") > 0 && visible("assistantSend"); }, "approved assistant change");
	prompt->setPlainText("Hello");
	const auto navigation = reply({}, {QJsonObject{{"id","search"}, {"value","local navigation"}, {"chats", QJsonArray()}}});
	if (!navigation["chats"].toArray().isEmpty()) qFatal("One-prompt grant persisted");
	await([&] { return visible("assistantSend"); }, "assistant followup");
	press("assistantPlanApply");
	await([&] { return chats->text() == "local navigation"; }, "controls-only approval");
	chats->clear();
	press("manageFolders");
	await([&] { return visible("undoAssistantFolders"); }, "undo available");
	QTimer::singleShot(50, &window, [&] {
		auto confirm = window.findChild<QMessageBox*>();
		if (!confirm) qFatal("Missing Undo confirmation");
		for (const auto button : confirm->buttons()) {
			if (confirm->buttonRole(button) == QMessageBox::AcceptRole) {
				button->click();
				return;
			}
		}
		qFatal("Missing Undo action");
	});
	press("undoAssistantFolders");
	await([&] { return folders->findText("Reviewed") < 0 && folders->findText("Team") > 0
			&& !window.findChild<QDialog*>(); }, "undo leaves manual folder");
	press("assistant");
	prompt->setPlainText("Keep this draft private");
	agents->setCurrentIndex(agents->findData("__new__"));
	const auto newAgentName = window.findChild<QLineEdit*>("assistantAgentName");
	if (!newAgentName || !prompt->toPlainText().isEmpty()) qFatal("Draft leaked to new agent");
	newAgentName->setText("Private");
	check("assistantGrantAll")->setChecked(true);
	check("assistantGrantTitles")->setChecked(true);
	press("assistantSettingsSave");
	await([&] { return agents->count() == 3 && agents->currentText() == "Private"; }, "new agent selected");
	prompt->setPlainText("New account test");
	window.setProperty("assistantTestBody", QByteArray());
	press("assistantSend");
	await([&] { return window.findChild<QLineEdit*>("assistantKey") != nullptr; }, "agent requires its own key");
	if (!window.property("assistantTestBody").toByteArray().isEmpty()) qFatal("Credential leak");
	press("assistantSettingsCancel");
	await([&] { return !window.findChild<QDialog*>(); }, "close agent");
	agents->setCurrentIndex(0);
	if (!prompt->toPlainText().isEmpty()) qFatal("Draft leaked on switch");
	press("assistantSettings");
	check("assistantGrantAll");
	check("assistantGrantTitles");
	press("assistantSettingsCancel");
	await([&] { return !window.findChild<QDialog*>(); }, "close default agent");
	press("chat-" + phone);
	await([&] { return edit->isVisible(); }, "return from assistant");
	if (edit->toPlainText() == prompt->toPlainText() && !edit->toPlainText().isEmpty()) qFatal("Assistant draft leaked");
	report({ { "stage", "folders_and_assistant_context" }, { "success", true } });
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

// Run in a disposable HOME with qr.png and qr2.png generated by qrencode.
int scanFixture(const QString &base) {
	const auto home = QDir::homePath();
	if (!base.startsWith(home + "/.qttest/") || !QFile::exists(home + "/qr.png")) return 2;
	const auto folder = base + "/SZChat-Local/Friends/received";
	if (!QDir().mkpath(folder)) return 3;
	const auto path = folder + "/Sample.png";
	auto fixture = QImage(2200, 1440, QImage::Format_RGB32);
	fixture.fill(Qt::white);
	QPainter draw(&fixture);
	draw.setFont(QFont("Helvetica", 110));
	draw.drawText(250, 350, "BLUE MOUNTAIN");
	draw.drawImage(QRect(170, 490, 800, 800), QImage(home + "/qr.png"));
	draw.drawImage(QRect(1220, 490, 800, 800), QImage(home + "/qr2.png"));
	draw.end();
	QWidget parent;
	if (!fixture.save(path) || !ChatPreview::show(&parent, path)) return 4;
	auto dialog = QPointer<QDialog>(parent.findChild<QDialog*>("filePreview"));
	if (!dialog || !dialog->findChildren<QPlainTextEdit*>().empty()) return 5;
	QApplication::processEvents();
	auto *canvas = dialog->findChild<QGraphicsView*>();
	if (!canvas || canvas->transform().m11() >= 1) return 6;
	dialog->grab().save(home + "/photo.png");
	if (!click(*dialog, "scanImage")) return 7;
	QDeadlineTimer limit(25000);
	while (dialog->findChildren<QPlainTextEdit*>().isEmpty() && !limit.hasExpired()) {
		QApplication::processEvents();
		QThread::msleep(15);
	}
	for (auto i = 0; i != 6; ++i) QApplication::processEvents();
	dialog->grab().save(home + "/viewer.png");
	for (auto field : dialog->findChildren<QPlainTextEdit*>()) {
		if (!field->isVisible() || field->size().isEmpty()) return 15;
	}
	QStringList codes;
	for (auto *button : dialog->findChildren<QAbstractButton*>("copyQR")) {
		button->click();
		codes << button->property("testCopy").toString();
	}
	if (codes.size() != 2 || !codes.contains("  <b>literal</b> https://example.invalid/?a=2&b=3  ")
		|| !codes.contains("code two")) return 8;
	auto *copy = dialog->findChild<QAbstractButton*>("copyText");
	if (!copy) return 9;
	copy->click();
	if (copy->property("testCopy").toString() != "BLUE MOUNTAIN") return 10;
	for (auto *field : dialog->findChildren<QPlainTextEdit*>()) {
		field->selectAll();
		const auto shortcut = QKeySequence(QKeySequence::Copy)[0];
		auto press = QKeyEvent(QEvent::KeyPress, shortcut.key(), shortcut.keyboardModifiers());
		QApplication::sendEvent(field, &press);
		if (field->property("testCopy").toString() != field->toPlainText()) return 16;
	}
	if (!click(*dialog, "scanImage") || copy->isVisible()) return 11;
	dialog->reject();
	QApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
	if (dialog) return 12;
	if (!ChatPreview::show(&parent, path)) return 13;
	dialog = parent.findChild<QDialog*>("filePreview");
	if (!dialog || !click(*dialog, "scanImage")) return 14;
	dialog->reject();
	QApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
	QThreadPool::globalInstance()->waitForDone();
	QApplication::processEvents();
	puts("Photo fit, on-demand OCR, two exact QR copies, hide and close during recognition passed");
	return 0;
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
	if (args.size() == 2 && args[1] == "--scan") return scanFixture(base);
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
