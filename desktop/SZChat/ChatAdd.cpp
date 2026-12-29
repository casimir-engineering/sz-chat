#include "ChatRows.h"
#include "ChatWindowState.h"
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
#include "WinFiles.h"
#endif

#include <QtCore/QUrl>
#include <QtGui/QClipboard>
#include <QtGui/QDesktopServices>
#include <QtWidgets/QApplication>
#include <QtWidgets/QScrollBar>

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

QVBoxLayout *personCard(const QJsonObject &row, QVBoxLayout *parent) {
	const auto tile = panel();
	const auto box = new QVBoxLayout(tile);
	box->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto line = new QHBoxLayout();
	const auto name = str(row, "title");
	const auto app = obj(row, "app");
	const auto face = new Avatar(obj(row, "avatar"), name, st::smallAvatar);
	face->setApp(str(app, "source"), str(app, "name"));
	face->setToolTip(str(app, "name").toHtmlEscaped());
	line->addWidget(face);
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

void ChatWindow::State::buildAddPage() {
	adding.page = panel();
	adding.page->setObjectName(u"addPage"_q);
	pages->addWidget(adding.page);
	const auto column = new QVBoxLayout(adding.page);
	column->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	const auto top = new QHBoxLayout();
	const auto back = iconButton(u"closeAdd"_q, tr("Back"), u"back"_q);
	connect(back, &QPushButton::clicked, this, &State::closeConversation);
	top->addWidget(back);
	top->addWidget(label(tr("Add friends"), u"title"_q));
	top->addStretch();
	column->addLayout(top);
	QVBoxLayout *outer = nullptr;
	adding.scroll = scroll(u"addList"_q, &outer);
	column->addWidget(adding.scroll, 1);
	const auto middle = new QWidget();
	middle->setMaximumWidth(st::columnWidth);
	const auto across = new QHBoxLayout();
	across->addStretch(1);
	across->addWidget(middle, 100);
	across->addStretch(1);
	outer->addLayout(across);
	outer->addStretch();
	const auto box = new QVBoxLayout(middle);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::gap);
	const auto part = [&](QVBoxLayout *&layout) {
		layout = new QVBoxLayout();
		layout->setSpacing(st::unit);
		box->addLayout(layout);
	};
	part(adding.requests);
	box->addWidget(heading(tr("Add by Friends ID")));
	const auto entry = new QHBoxLayout();
	entry->setContentsMargins(st::inset, 0, st::inset, 0);
	friendsId = new QLineEdit();
	friendsId->setAccessibleName(tr("Their Friends ID"));
	friendsId->setObjectName(u"friendsId"_q);
	friendsId->setPlaceholderText(tr("Their Friends ID"));
	friendsId->setMaxLength(120);
	takesCodes(friendsId);
	entry->addWidget(friendsId, 1);
	const auto invite = control(u"add_by_id"_q, tr("Send request"), [this] {
		const auto value = friendsId->text().trimmed();
		if (value.isEmpty() || busy.contains(u"add_by_id"_q)) return;
		busy.insert(u"add_by_id"_q);
		send(u"add_by_id"_q, {{ u"friends_id"_q, value }},
			[=, this](bool ok, QJsonObject result) {
				busy.remove(u"add_by_id"_q);
				if (!ok) return;
				if (friendsId->text().trimmed() == value) friendsId->clear();
				const auto message = str(result, "message");
				notify(message.isEmpty() ? tr("Request sent") : message);
			});
	}, true);
	connect(friendsId, &QLineEdit::returnPressed, invite, &QPushButton::click);
	entry->addWidget(invite);
	box->addLayout(entry);
	box->addWidget(heading(tr("Your Friends ID")));
	const auto mine = new QHBoxLayout();
	mine->setContentsMargins(st::inset, 0, st::inset, 0);
	adding.id = ChatHide::personal(label({}, u"name"_q, true));
	adding.id->setObjectName(u"ownId"_q);
	adding.id->setTextInteractionFlags(Qt::TextSelectableByMouse);
	mine->addWidget(adding.id, 1);
	adding.copy = control(u"copyOwnId"_q, tr("Copy"), [this] {
		QApplication::clipboard()->setText(adding.id->text());
		notify(tr("Friends ID copied"));
	});
	mine->addWidget(adding.copy);
	box->addLayout(mine);
	adding.note = label({}, u"meta"_q, true);
	adding.note->setObjectName(u"ownIdNote"_q);
	adding.note->setContentsMargins(st::inset, 0, st::inset, 0);
	box->addWidget(adding.note);
	part(adding.controls);
	adding.filter = new QLineEdit();
	adding.filter->setObjectName(u"findPerson"_q);
	adding.filter->setAccessibleName(tr("Search people nearby"));
	adding.filter->setPlaceholderText(tr("Search people nearby"));
	adding.filter->setClearButtonEnabled(true);
	adding.filter->setMaxLength(120);
	adding.filter->hide();
	connect(adding.filter, &QLineEdit::textChanged, this, &State::renderPeople);
	box->addWidget(adding.filter);
	part(adding.found);
	box->addStretch();
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		if (!adding.open || pages->currentWidget() == adding.page) return;
		adding.open = false;
		stop(nearbyToken);
		stop(adding.token);
		nearby = {};
		requested.clear();
		adding.drawn = {};
	});
}

// Everything about new people: who asked, adding someone by ID, and who is nearby.
void ChatWindow::State::addFriends(const QString &person) {
	if (!online || (!currentCall.isEmpty() && !compact)) return;
	if (!adding.open) {
		closeConversation();
		adding.filter->clear();
		showOwnId(idReady() ? QJsonObject{ { u"friends_id"_q, account } }
			: QJsonObject{ { u"state"_q, u"setting_up"_q }, { u"note"_q, str(obj(inbox, "footer"), "id_label") } });
		adding.open = true;
		pages->setCurrentWidget(adding.page);
		send(u"activate"_q, {});
		nearbyToken = host->subscribe(u"nearby"_q);
		adding.token = host->subscribe(u"profile"_q);
		renderPeople();
		adding.scroll->verticalScrollBar()->setValue(0);
		reveal(adding.page);
	}
	if (!person.isEmpty()) friendsId->setText(person);
	friendsId->setFocus(Qt::OtherFocusReason);
}

void ChatWindow::State::showOwnId(const QJsonObject &info) {
	const auto ready = str(info, "state") != u"setting_up";
	adding.id->setText(ready ? str(info, "friends_id") : QString());
	adding.id->setVisible(ready);
	adding.copy->setVisible(ready);
	adding.note->setText(str(info, "note"));
	adding.note->setVisible(!adding.note->text().isEmpty());
}

void ChatWindow::State::renderPeople() {
	if (!adding.open) return;
	const auto query = adding.filter->text().trimmed();
	const auto now = QJsonObject{ { u"rows"_q, inbox[u"rows"_q] }, { u"nearby"_q, nearby }, { u"query"_q, query } };
	if (now == adding.drawn) return;
	adding.drawn = now;
	const auto place = adding.scroll->verticalScrollBar()->value();
	for (const auto part : { adding.requests, adding.controls, adding.found }) clear(part);
	auto linked = QSet<QString>();
	auto people = QHash<QString, QJsonObject>();
	auto section = false;
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		if (key.isEmpty() || flag(row, "blocked") || carrier(key)) continue;
		people.insert(key, row);
		if (!pending(row)) continue;
		requested.insert(key);
		if (!section) adding.requests->addWidget(heading(tr("Friend requests")));
		section = true;
		addRequest(row);
	}
	for (const auto value : nearby[u"people"].toArray()) {
		linked.insert(value[u"conversation_id"].toString());
	}
	section = false;
	for (const auto &key : requested) {
		const auto row = people.value(key);
		if (linked.contains(key) || str(row, "drop_label").isEmpty()) continue;
		if (!section) adding.requests->addWidget(heading(tr("New friends")));
		section = true;
		auto info = row;
		info.insert(u"subtitle"_q, tr("Friend"));
		addNearby(info, row, adding.requests);
	}
	addControl(obj(nearby, "visibility"));
	addControl(obj(nearby, "alert"));
	addControl(obj(nearby, "note"));
	section = false;
	auto around = 0;
	for (const auto value : nearby[u"people"].toArray()) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		const auto person = people.value(key);
		if ((!key.isEmpty() && person.isEmpty()) || pending(person)
			|| (++around, !matches(row, query))) continue;
		if (!section) adding.found->addWidget(heading(tr("People nearby")));
		section = true;
		addNearby(row, person, adding.found);
	}
	if (!section && !query.isEmpty()) {
		adding.found->addWidget(heading(tr("No matching people")));
	} else if (!section) {
		const auto empty = str(obj(nearby, "empty"), "title");
		if (!empty.isEmpty()) adding.found->addWidget(heading(empty));
	}
	adding.filter->setVisible(around > 7 || !query.isEmpty());
	for (const auto part : { adding.requests, adding.controls, adding.found }) showAll(part);
	adding.scroll->widget()->layout()->activate();
	adding.scroll->verticalScrollBar()->setValue(place);
}

void ChatWindow::State::addRequest(const QJsonObject &entry) {
	const auto key = str(entry, "conversation_id");
	const auto box = personCard(entry, adding.requests);
	if (flag(entry, "unconfirmed_answer")) {
		box->addWidget(label(tr("Unverified ID. Compare codes before accepting."),
			u"warning"_q, true));
	}
	const auto linked = !obj(entry, "app").isEmpty();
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
				// The page of the request leads on to the new chat.
				if (linked && command == u"accept_request") open(key, false, entry);
				send(command, {{ u"conversation_id"_q, key }},
					[=, this](bool, QJsonObject) { busy.remove(key); });
			}, primary);
		button->setAccessibleName(text + u" "_q + str(entry, "title"));
		actions->addWidget(button);
	};
	actions->addWidget(control(u"compare-"_q + key, linked ? tr("View") : tr("Compare"),
		[=, this] { open(key, false, entry); }));
	if (!incoming(entry)) {
		// What a linked app sent can’t be taken back from here.
		if (!linked) add(u"cancel_request"_q, tr("Withdraw"));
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
		const QJsonObject &entry,
		QVBoxLayout *place) {
	const auto box = personCard(person, place);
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
			if (adding.open) send(command, {});
		}), 0, Qt::AlignLeft);
#ifdef Q_OS_MACOS
	} else if (command == u"open_settings") {
		const auto action = obj(data, "action");
		const auto url = settingsPane(str(action, "settings_target"));
		if (!url.isEmpty()) {
			layout->addWidget(control(command, str(action, "label"), [=, this] {
				if (!adding.open) return;
				returningFromSettings = QDesktopServices::openUrl(url);
				if (!returningFromSettings) notify(tr("Couldn’t open System Settings."));
			}), 0, Qt::AlignLeft);
		}
#elif defined(Q_OS_WIN) || defined(Q_OS_LINUX)
	} else if (command == u"open_settings") {
		const auto action = obj(data, "action");
		const auto target = str(action, "settings_target");
		layout->addWidget(control(command, str(action, "label"), [=, this] {
			if (!adding.open || !WinFiles::openSettings(w, target)) return;
			if (target == u"firewall_allow") send(u"activate"_q, {});
		}), 0, Qt::AlignLeft);
#endif
	}
	if (!layout->count()) delete controlBox;
	else adding.controls->addWidget(controlBox);
}
