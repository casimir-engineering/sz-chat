#include "ChatWindowState.h"

#include <QtCore/QUrl>
#include <QtGui/QDesktopServices>
#include <QtWidgets/QScrollBar>

#include <algorithm>

using namespace ChatUi;

namespace {

#ifdef Q_OS_MACOS
QUrl settingsPane(const QString &target) {
	if (target == u"bluetooth_privacy") {
		return QUrl(u"x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth"_q);
	} else if (target == u"local_network_privacy") {
		return QUrl(u"x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork"_q);
	} else if (target == u"bluetooth") {
		return QUrl(u"x-apple.systempreferences:com.apple.BluetoothSettings"_q);
	} else if (target == u"wifi") {
		return QUrl(u"x-apple.systempreferences:com.apple.wifi-settings-extension"_q);
	}
	return {};
}
#endif

bool incoming(const QJsonObject &row) {
	return !flag(row, "blocked") && (str(row, "request_direction") == u"incoming"
		|| str(obj(row, "waiting"), "kind") == u"request");
}

bool pending(const QJsonObject &row) {
	return incoming(row) || str(row, "request_direction") == u"outgoing";
}

bool matches(const QJsonObject &row, const QString &query) {
	return query.isEmpty() || str(row, "title").contains(query, Qt::CaseInsensitive)
		|| str(row, "subtitle").contains(query, Qt::CaseInsensitive);
}

QLabel *heading(const QString &text) {
	const auto result = label(text, u"section"_q, true);
	result->setContentsMargins(st::inset, st::inset, st::inset, st::gap);
	return result;
}

QVBoxLayout *personCard(const QJsonObject &row, QVBoxLayout *parent) {
	const auto tile = panel();
	const auto box = new QVBoxLayout(tile);
	box->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto line = new QHBoxLayout();
	const auto name = str(row, "title");
	line->addWidget(new Avatar(obj(row, "avatar"), name, st::smallAvatar));
	const auto info = new QVBoxLayout();
	info->setSpacing(st::line);
	info->addWidget(new Elided(name, u"name"_q));
	const auto found = routeStatus({}, obj(row, "found"));
	if (!found.icons.isEmpty()) {
		const auto line = new Elided(found.tooltip, u"meta"_q);
		line->setObjectName(u"nearbyRoutes"_q);
		line->setRoutes(found, true);
		info->addWidget(line);
		tile->setAccessibleDescription(str(row, "accessibility_label"));
	}
	const auto subtitle = str(row, "subtitle");
	if (!subtitle.isEmpty() && subtitle != found.tooltip) {
		info->addWidget(label(subtitle, u"meta"_q, true));
	}
	line->addLayout(info, 1);
	box->addLayout(line);
	parent->addWidget(tile);
	return box;
}

}

QJsonObject ChatWindow::State::contact(QString id) const {
	for (const auto value : inbox[u"rows"].toArray()) {
		if (value[u"conversation_id"].toString() == id) return value.toObject();
	}
	return {};
}

QJsonObject ChatWindow::State::group(QString id) const {
	for (const auto value : groupList[u"groups"].toArray()) {
		if (value[u"group_id"].toString() == id) return value.toObject();
	}
	return {};
}

void ChatWindow::State::changeTab(int index) {
	closeSearch();
	tabs->select(index, index != tab && TelegramUi::motionEnabled());
	if (index == tab) return;
	const auto before = TelegramUi::motionEnabled() ? list->grab() : QPixmap();
	const auto back = index < tab;
	tab = index;
	search->clear();
	search->setPlaceholderText(index == 1 ? tr("Search people")
		: index == 2 ? tr("Search groups") : tr("Search chats"));
	stop(nearbyToken);
	nearby = {};
	requested.clear();
	folderFilter->setVisible(supportsFolders && index == 0);
	folderButton->setVisible(supportsFolders && index == 0);
	assistantButton->setVisible(supportsFolders && index == 0);
	if (index == 1 && online) {
		send(u"activate"_q, {});
		nearbyToken = host->subscribe(u"nearby"_q);
	}
	refreshList();
	list->verticalScrollBar()->setValue(0);
	rows->activate();
	list->widget()->adjustSize();
	TelegramUi::slide(list, before, back);
}

void ChatWindow::State::refreshList() {
	const auto pos = list->verticalScrollBar()->value();
	clear(rows);
	const auto footer = obj(inbox, "footer");
	auto display = str(footer, "name");
	if (display.isEmpty()) display = tr("My profile");
	selfName->setText(display);
	selfId->setText(str(footer, "id_label"));
	self->setPerson(obj(footer, "avatar"), display);
	auto requests = 0;
	auto invitations = 0;
	for (const auto row : inbox[u"rows"].toArray()) {
		if (incoming(row.toObject())) ++requests;
	}
	for (const auto row : groupList[u"groups"].toArray()) {
		if (row[u"state"].toString() == u"invited") ++invitations;
	}
	tabs->updateCounts(requests, invitations);
	createButton->setEnabled(online && groups);
	folderFilter->setVisible(supportsFolders && tab == 0);
	folderButton->setVisible(supportsFolders && tab == 0);
	assistantButton->setVisible(supportsFolders && tab == 0);
	if (!online) {
		rows->addWidget(heading(retries ? tr("Offline. Reconnecting…") : tr("Connecting…")));
		if (retries > 1) {
			const auto help = label(tr("If this doesn’t go away, quit SZ Chat, close any other copy of it and open it again."),
				u"meta"_q, true);
			help->setContentsMargins(st::inset, 0, st::inset, st::gap);
			help->setToolTip(offlineReason);
			rows->addWidget(help);
		}
		if (retries) {
			rows->addWidget(control(u"reconnect"_q, tr("Reconnect now"),
				[this] { host->start(); }));
		}
	} else if (tab == 1) {
		renderNearby();
	} else {
		renderChats();
	}
	rows->addStretch();
	rows->activate();
	list->verticalScrollBar()->setValue(pos);
}

void ChatWindow::State::renderChats() {
	if (tab == 0 && !sourceApp().isEmpty()) {
		renderPluginThreads();
		return;
	}
	const auto query = search->text().trimmed();
	QSet<QString> folderMembers;
	if (tab == 0 && !currentFolder.isEmpty()) {
		for (const auto &value : folderState[u"folders"_q].toArray()) {
			const auto folder = value.toObject();
			if (str(folder, "id") != currentFolder) continue;
			for (const auto &member : folder[u"chat_ids"_q].toArray()) folderMembers.insert(member.toString());
			break;
		}
	}
	auto count = 0;
	if (tab == 0 && currentFolder.isEmpty()) {
		for (const auto value : plugin.apps) {
			const auto app = value.toObject();
			if (!str(app,"name").contains(query, Qt::CaseInsensitive)) continue;
			const auto linked = flag(app,"linked");
			const auto key = str(app,"app_id");
			const auto text = linked ? tr("%1 · %2 chats").arg(str(app,"name")).arg(app["thread_count"].toInt())
				: tr("Link %1…").arg(str(app,"name"));
			const auto source = control(u"app-"_q + key, text, [=,this] {
				if (!linked) linkApp(app);
				else folderFilter->setCurrentIndex(folderFilter->findData(u"app:"_q + key));
			});
			rows->addWidget(source);
			++count;
		}
	}
	if (tab == 0 && !query.isEmpty()) {
		const auto find = control(u"allMessages"_q, tr("Search all messages"),
			[this] { findMessages(true); });
		setIcon(find, u"search"_q, palette);
		rows->addWidget(find);
	}
	const auto add = [&](QJsonObject summary, bool isGroup) {
		if (!matches(summary, query)) return;
		const auto key = str(summary, isGroup ? "group_id" : "conversation_id");
		if (key.isEmpty() || (!isGroup && carrier(key))) return;
		if (tab == 0 && !currentFolder.isEmpty()) {
			const auto member = isGroup ? u"group:"_q + key : key;
			if (!folderMembers.contains(member)) return;
		}
		const auto invited = isGroup && str(summary, "state") == u"invited";
		auto detail = str(summary, isGroup ? "preview" : "subtitle");
		if (invited) detail = tr("Group invitation");
		if (isGroup && detail.isEmpty()) {
			detail = tr("%1 members").arg(summary[u"member_count"].toInt());
		}
		const auto draft = drafts.value((isGroup ? u"g/"_q : u"p/"_q) + key);
		if (!draft.text.isEmpty()) detail = tr("Draft · %1").arg(draft.text);
		const auto routes = routeStatus(obj(summary, "route"), obj(summary, "found"));
		const auto tile = rowButton({
			(isGroup ? u"group-"_q : u"chat-"_q) + key,
			str(summary, "title"), detail, str(summary, "time_label"),
			obj(summary, "avatar"), routes, invited || flag(summary, "unread") || summary[u"unread_count"].toInt() > 0,
			grouped == isGroup && id == key, isGroup
		}, palette);
		connect(tile, &QAbstractButton::clicked, this, [=, this] {
			const auto live = isGroup ? group(key) : contact(key);
			if (!live.isEmpty()) open(key, isGroup, live);
		});
		rows->addWidget(tile);
		++count;
	};
	if (tab == 2 && groups) {
		rows->addWidget(control(u"createGroup"_q, tr("New group"),
			[this] { newGroup(); }));
	}
	for (const auto value : groupList[u"groups"].toArray()) add(value.toObject(), true);
	if (tab == 0) {
		for (const auto value : inbox[u"rows"].toArray()) add(value.toObject(), false);
	}
	if (count || inbox.isEmpty()) return;
	if (!query.isEmpty()) {
		rows->addWidget(heading(tab == 0 ? tr("No matching chats") : tr("No matching groups")));
	} else if (tab == 2) {
		rows->addWidget(heading(groups ? tr("No groups yet")
			: tr("Update Friends to use groups.")));
	} else {
		rows->addWidget(heading(tr("Start a conversation")));
		rows->addWidget(control(u"addFriend"_q, tr("Add by Friends ID"),
			[this] { profile(true); }));
		rows->addWidget(control(u"findNearby"_q, tr("Find people nearby"),
			[this] { changeTab(1); }));
	}
}

void ChatWindow::State::renderNearby() {
	const auto query = search->text().trimmed();
	auto linked = QSet<QString>();
	auto people = QHash<QString, QJsonObject>();
	auto section = false;
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		if (key.isEmpty() || flag(row, "blocked")) continue;
		people.insert(key, row);
		if (!pending(row)) continue;
		requested.insert(key);
		if (!matches(row, query)) continue;
		if (!section) rows->addWidget(heading(tr("Friend requests")));
		section = true;
		addRequest(row);
	}
	for (const auto value : nearby[u"people"].toArray()) {
		linked.insert(value[u"conversation_id"].toString());
	}
	section = false;
	for (const auto &key : requested) {
		const auto row = people.value(key);
		if (linked.contains(key) || !matches(row, query)
			|| str(row, "drop_label").isEmpty()) continue;
		if (!section) rows->addWidget(heading(tr("New friends")));
		section = true;
		auto info = row;
		info.insert(u"subtitle"_q, tr("Friend"));
		addNearby(info, row);
	}
	addControl(obj(nearby, "visibility"));
	addControl(obj(nearby, "alert"));
	addControl(obj(nearby, "note"));
	section = false;
	for (const auto value : nearby[u"people"].toArray()) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		const auto person = people.value(key);
		if ((!key.isEmpty() && person.isEmpty()) || pending(person)
			|| !matches(row, query)) continue;
		if (!section) rows->addWidget(heading(tr("People nearby")));
		section = true;
		addNearby(row, person);
	}
	if (!section && query.isEmpty()) {
		const auto empty = str(obj(nearby, "empty"), "title");
		if (!empty.isEmpty()) rows->addWidget(heading(empty));
	}
}

void ChatWindow::State::addRequest(const QJsonObject &entry) {
	const auto key = str(entry, "conversation_id");
	const auto box = personCard(entry, rows);
	if (flag(entry, "unconfirmed_answer")) {
		box->addWidget(label(tr("Unverified ID. Compare codes before accepting."),
			u"warning"_q, true));
	}
	const auto actions = new QHBoxLayout();
	box->addLayout(actions);
	const auto add = [&](QString command, QString text, bool primary = false) {
		const auto button = control(command + u"-"_q + key, text,
			[=, this] {
				if (busy.contains(key) || contact(key) != entry) return;
				if (command == u"accept_request" && flag(entry, "unconfirmed_answer")) {
					open(key, false, entry);
					return;
				}
				busy.insert(key);
				send(command, {{ u"conversation_id"_q, key }},
					[=, this](bool, QJsonObject) { busy.remove(key); });
			}, primary);
		button->setAccessibleName(text + u" "_q + str(entry, "title"));
		actions->addWidget(button);
	};
	actions->addWidget(control(u"compare-"_q + key, tr("Compare"),
		[=, this] { open(key, false, entry); }));
	if (!incoming(entry)) {
		add(u"cancel_request"_q, tr("Withdraw"));
		return;
	}
	for (const auto value : entry[u"actions"].toArray()) {
		const auto action = value.toObject();
		const auto command = str(action, "action");
		if (!obj(action, "arm").isEmpty() || !obj(action, "confirm").isEmpty()) continue;
		if (command == u"decline_request") add(command, tr("Decline"));
		if (command == u"accept_request" && !flag(entry, "unconfirmed_answer")) {
			add(command, tr("Accept"), true);
		}
	}
}

void ChatWindow::State::addNearby(
		const QJsonObject &person,
		const QJsonObject &entry) {
	const auto box = personCard(person, rows);
	const auto line = box->itemAt(0)->layout();
	const auto key = str(entry, "conversation_id");
	const auto handle = str(person, "nearby_id");
	if (!key.isEmpty() && !str(entry, "drop_label").isEmpty()) {
		line->addWidget(control(u"open-"_q + key, tr("Chat"), [=, this] {
			const auto live = contact(key);
			if (!str(live, "drop_label").isEmpty()) open(key, false, live);
		}));
	} else if (!handle.isEmpty() && key.isEmpty()
		&& str(obj(person, "action"), "action") == u"send_request") {
		line->addWidget(control(u"send_request-"_q + handle, tr("Invite"),
			[=, this] {
				if (busy.contains(handle) || !nearby[u"people"].toArray().contains(person)) return;
				busy.insert(handle);
				send(u"send_request"_q, {{ u"nearby_id"_q, handle }},
					[=, this](bool ok, QJsonObject) {
						busy.remove(handle);
						if (ok) notify(tr("Request sent"));
					});
			}, true));
	} else if (!str(person, "status_label").isEmpty()) {
		box->addWidget(label(str(person, "status_label"), u"meta"_q, true));
	}
}

void ChatWindow::State::addControl(const QJsonObject &data) {
	if (data.isEmpty()) return;
	const auto command = str(obj(data, "action"), "action");
	const auto show = command == u"start_visibility";
	const auto hide = command == u"stop_visibility";
	const auto controlBox = panel(u"notice"_q);
	const auto layout = new QVBoxLayout(controlBox);
	layout->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	auto title = str(data, "title");
	auto body = str(data, "body");
	if (body.isEmpty()) body = str(data, "text");
	if (show || hide) {
		title = hide ? tr("Visible nearby · %1").arg(str(data, "remaining_label"))
			: tr("Profile visibility");
		body = hide ? tr("People nearby can see your name and photo.")
			: tr("People nearby will see your name and photo.");
	}
	if (!title.isEmpty()) layout->addWidget(label(title, u"name"_q, true));
	if (!body.isEmpty()) layout->addWidget(label(body, u"meta"_q, true));
	if (show || hide || command == u"activate") {
		const auto text = show ? tr("Show for 5 min")
			: hide ? tr("Stop") : str(obj(data, "action"), "label");
		layout->addWidget(control(command, text, [=, this] {
			if (tab == 1) send(command, {});
		}), 0, Qt::AlignLeft);
#ifdef Q_OS_MACOS
	} else if (command == u"open_settings") {
		const auto action = obj(data, "action");
		const auto url = settingsPane(str(action, "settings_target"));
		if (!url.isEmpty()) {
			layout->addWidget(control(command, str(action, "label"), [=, this] {
				if (tab != 1) return;
				returningFromSettings = QDesktopServices::openUrl(url);
				if (!returningFromSettings) notify(tr("Couldn’t open System Settings."));
			}), 0, Qt::AlignLeft);
		}
#endif
	}
	if (!layout->count()) delete controlBox;
	else rows->addWidget(controlBox);
}
