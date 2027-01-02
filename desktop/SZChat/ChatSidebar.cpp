#include "ChatWindowState.h"
#include "ChatRows.h"
#include "ChatWords.h"
#include "TelegramUi.h"

#include <QtCore/QFileInfo>
#include <QtWidgets/QScrollBar>

#include <algorithm>
#include <limits>
#include <utility>

using namespace ChatUi;

QJsonObject ChatWindow::State::contact(QString id) const {
	for (const auto value : inbox[u"rows"].toArray()) {
		if (value[u"conversation_id"].toString() == id) return value.toObject();
	}
	for (const auto value : plugin.rows) {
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

void ChatWindow::State::refreshList() {
	if (dragged) {
		listWaits = true;
		return;
	}
	if (rows->count() && handsOn(list)) {
		listWaits = true;
		return waitForHands();
	}
	listWaits = false;
	const auto pos = list->verticalScrollBar()->value();
	clear(rows);
	const auto footer = obj(inbox, "footer");
	auto display = str(footer, "name");
	if (display.isEmpty()) display = tr("My profile");
	selfName->setText(display);
	selfId->setText(str(footer, "id_label"));
	self->setPerson(obj(footer, "avatar"), display);
	auto requests = 0;
	for (const auto row : inbox[u"rows"].toArray()) {
		if (incoming(row.toObject())) ++requests;
	}
	addButton->setEnabled(online);
	addButton->setAccessibleName(!requests ? tr("Add friends")
		: requests == 1 ? tr("Add friends, 1 request") : tr("Add friends, %1 requests").arg(requests));
	addButton->setToolTip(addButton->accessibleName());
	addCount->setText(TelegramUi::unread(requests));
	addCount->setFixedWidth(requests < 10 ? st::inset : st::inset + st::gap);
	addCount->move(st::button - addCount->width(), 0);
	addCount->setVisible(requests);
	createButton->setEnabled(online && groups);
	menuSettings->setVisible(!meshOptions.isEmpty());
	menuApps->setVisible(online && !plugin.apps.isEmpty());
	updateTabs();
	folderButton->setText(tabApp().isEmpty() ? tr("Folders") : tr("New folder"));
	folderButton->setVisible(supportsFolders && (nestedFolders || tabApp().isEmpty() || !sourceApp().isEmpty()));
	assistantButton->setVisible(supportsFolders && tabApp().isEmpty());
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
	} else {
		if (str(obj(inbox, "banner"), "kind") == u"update_required" && !str(obj(inbox, "banner"), "text").isEmpty()) {
			rows->addWidget(updateCard());
		}
		if (!obj(inbox, "removed").isEmpty()) {
			const auto card = removedCard();
			card->layout()->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
			rows->addWidget(card);
		}
		const auto question = obj(inbox, "privacy_question");
		if (question.isEmpty()) presence.answering = false;
		else if (presence.supported && !presence.answering && !presence.settings.isEmpty()) rows->addWidget(privacyCard(question));
		for (const auto value : inbox[u"join_requests"].toArray()) {
			const auto request = value.toObject();
			auto view = ChatRow{ u"joinRequest"_q, str(request, "title"), str(request, "subtitle") };
			view.unread = str(request, "code").isEmpty();
			const auto tile = rowButton(view, palette);
			connect(tile, &QAbstractButton::clicked, this, [this] { devicesPage(); });
			rows->addWidget(tile);
		}
		// What has gone meanwhile can’t be chosen any longer.
		chosen.refs.removeIf([this](const QString &ref) { return !canPin(ref); });
		renderNeeds();
		renderConnections();
		renderChats();
	}
	refreshChosen();
	rows->addStretch();
	showAll(rows);
	rows->activate();
	list->verticalScrollBar()->setValue(pos);
	renderPeople();
	if (info.mute) {
		info.mute->setText(muted(info.ref) ? tr("Unmute") : tr("Mute"));
		info.mute->setAccessibleName(info.mute->text());
	}
	if (info.quiet) {
		info.quiet->setText(muteWords(info.ref));
		info.quiet->setVisible(!info.quiet->text().isEmpty());
	}
	if (info.always) info.always();
}

void ChatWindow::State::renderChats() {
	const auto app = sourceApp();
	const auto inFolder = app.isEmpty() && !currentFolder.isEmpty();
	const auto within = tabApp();
	const auto query = search->text().trimmed();
	// Which chats and folders the main list has isn’t known before the folders and the linked apps are.
	if (((supportsFolders && !foldersKnown) || (plugin.enabled && !plugin.known)) && obj(inbox, "removed").isEmpty()) return;
	struct Line {
		qint64 moment = 0;
		QWidget *tile = nullptr;
		int pin = 0; // Its place among the pinned ones, or their number.
		int rank = 0;
	};
	QList<Line> lines, folderLines;
	const auto pins = kept.pins.size();
	const auto sorted = kept.unreadFirst && query.isEmpty();
	const auto line = [&](QWidget *tile, qint64 moment, int pin, bool unread, const QString &ref) {
		if (sorted && unread) amongUnread.insert(ref);
		return !sorted ? Line{ moment, tile, pin < 0 ? int(pins) : pin }
			: Line{ moment, tile, std::max(pin, 0), pin >= 0 ? 0 : amongUnread.contains(ref) ? 1 : 2 };
	};
	QSet<QString> folderMembers;
	{
		const auto open = inFolder ? QJsonArray{ folder(currentFolder) } : folderState[u"folders"_q].toArray();
		for (const auto value : open) {
			if (!app.isEmpty() && tabOf(value[u"id"].toString()) != app) continue;
			// A search in an open folder finds the chats further down as well.
			const auto below = !query.isEmpty() && value.toObject().contains(u"all_chat_ids"_q);
			for (const auto member : value[below ? u"all_chat_ids" : u"chat_ids"].toArray()) folderMembers.insert(member.toString());
		}
		renderFolders(query, [&](QWidget *tile, qint64 moment, int pin, bool unread) {
			folderLines.append(line(tile, moment, pin, unread, tile->objectName()));
		});
	}
	auto count = 0;
	auto archive = ChatRow{ .key = u"archived"_q, .title = tr("Archived chats") };
	archive.icon = u"archive"_q;
	auto archived = QStringList();
	archive.folder = archive.quiet = true;
	const auto found = !query.isEmpty() && !folderLines.isEmpty();
	const auto subfolders = inFolder && !folderLines.isEmpty();
	if (!query.isEmpty() || subfolders) {
		// The folders in an open one stand in the person’s order, the pinned ones first.
		if (subfolders) std::ranges::stable_sort(folderLines, {}, &Line::pin);
		for (const auto &line : std::exchange(folderLines, {})) rows->addWidget(line.tile);
	}
	if (currentFolder.isEmpty()) {
		for (const auto value : plugin.apps) {
			const auto app = value.toObject();
			if (flag(app,"linked") || !str(app,"name").contains(query, Qt::CaseInsensitive)) continue;
			const auto source = control(u"app-"_q + str(app,"app_id"), tr("Link %1…").arg(str(app,"name")),
				[=, this] { linkApp(app); });
			ChatHide::personal(source)->setIcon(appIcon(str(app,"source"), str(app,"name")));
			rows->addWidget(source);
			++count;
		}
	}
	if (!query.isEmpty()) {
		const auto find = control(u"allMessages"_q, tr("Search all messages"),
			[this] { findMessages(true); });
		setIcon(find, u"search"_q, palette);
		rows->addWidget(find);
	}
	// Newest first. The library sorts people already, so one without a time stays below the one before.
	auto above = std::numeric_limits<qint64>::max();
	const auto add = [&](QJsonObject summary, bool isGroup) {
		const auto key = str(summary, isGroup ? "group_id" : "conversation_id");
		if (key.isEmpty() || (!isGroup && carrier(key))) return;
		const auto ref = isGroup ? u"group:"_q + key : key;
		if (!matches(summary, query) && !tagMatches(ref, query)) return;
		// Gone from the list until somebody writes. The search still finds it, and Contacts has the person.
		if (query.isEmpty() && flag(summary, "chat_deleted") && !drafts.contains((isGroup ? u"g/"_q : u"p/"_q) + key)) return;
		const auto from = obj(summary, "app");
		const auto linked = linkedRef(ref);
		const auto isChannel = linked && !ref.startsWith(u"app:"_q);
		if (!app.isEmpty()) {
			if (str(from, "id") != app && (query.isEmpty() || !folderMembers.contains(ref))) return;
		} else if (inArchive()) {
			if (!kept.archived.contains(ref)) return;
		} else if (!currentFolder.isEmpty()) {
			if (!folderMembers.contains(ref)) return;
		} else if (linked && !isChannel && query.isEmpty()) {
			return; // They have their app’s tab. Searching finds them here too.
		}
		const auto when = summary.value(isGroup ? u"updated_at"_q : u"timestamp_ms"_q);
		const auto moment = when.isDouble() || isGroup ? qint64(when.toDouble() * (isGroup ? 1000 : 1)) : above;
		if (!isGroup) above = moment;
		++count;
		const auto invited = isGroup && str(summary, "state") == u"invited";
		// Archived chats show only there, whatever folder they are in. A search finds them all the same.
		if (app.isEmpty() && !inArchive() && query.isEmpty() && kept.archived.contains(ref) && !invited && !pending(summary)) {
			const auto unread = std::max(summary[u"unread_count"].toInt(), int(flag(summary, "unread")));
			archive.count += unread;
			if (unread && !muted(ref)) archive.quiet = false;
			archived.append(str(summary, "title"));
			return;
		}
		// The same in an app’s tab. What is archived isn’t in its folder, so it stays in the tab’s list.
		if (!app.isEmpty() && query.isEmpty() && folderMembers.contains(ref) && !kept.archived.contains(ref) && !pending(summary)) return;
		// A chat in a folder shows there. One that still waits for an answer shows here too.
		if (app.isEmpty() && currentFolder.isEmpty() && query.isEmpty() && folderMembers.contains(ref)
			&& !invited && !pending(summary)) return;
		auto detail = str(summary, isGroup ? "preview" : "subtitle");
		if (invited) detail = tr("Group invitation");
		if (isGroup && detail.isEmpty()) {
			detail = tr("%1 members").arg(summary[u"member_count"].toInt());
		}
		const auto draft = drafts.value((isGroup ? u"g/"_q : u"p/"_q) + key);
		if (!draft.text.isEmpty()) detail = tr("Draft · %1").arg(draft.text);
		else if (!draft.paths.isEmpty()) detail = tr("Draft · %1").arg(voiceName(QFileInfo(draft.paths.first()).fileName())
			? tr("Voice message") : QFileInfo(draft.paths.first()).fileName());
		if (const auto call = linked ? callWords(detail) : QString(); !call.isEmpty()) detail = call;
		detail = ChatWords::preview(detail);
		auto view = ChatRow{
			(isGroup ? u"group-"_q : u"chat-"_q) + key,
			str(summary, "title"), detail, str(summary, "time_label"),
			obj(summary, "avatar"), linked ? RouteStatus() : routeStatus(obj(summary, "route"), obj(summary, "found")),
			invited || flag(summary, "unread") || summary[u"unread_count"].toInt() > 0,
			grouped == isGroup && id == key, isGroup || (!isChannel && flag(summary, "group"))
		};
		view.mentioned = flag(summary, "mentioned") && !invited;
		if (linked) view.count = summary[u"unread_count"].toInt();
		if (within.isEmpty() || str(from, "id") != within) {
			view.source = str(from, "source");
			view.app = str(from, "name");
		}
		if (isChannel) {
			view.source = u"!channel"_q;
			view.app = view.title;
			view.appOnly = true;
		}
		// Where the row speaks of something else, a sign would seem to belong to that.
		if (draft.text.isEmpty() && draft.paths.isEmpty() && obj(summary, "waiting").isEmpty()) {
			const auto newest = str(summary, "newest_state");
			view.sign = newest == u"delivered" ? u"sent"_q : newest;
		}
		if (const auto now = obj(summary, "presence"); !str(now, "typing").isEmpty()) {
			view.detail = str(now, "short");
			view.sign.clear();
		}
		const auto pin = kept.pins.indexOf(ref);
		view.pinned = pin >= 0;
		view.muted = muted(ref);
		// Who still waits for an answer has nothing to show but the request.
		if (key != u"you" && !invited && !incoming(summary) && !key.startsWith(u"request:"_q)) {
			view.about = isChannel ? tr("channel info") : view.group ? tr("group info") : tr("contact info");
			view.face = [=, this] { openInfo(ref); };
		}
		const auto ordinary = key != u"you" && !invited && !pending(summary);
		view.choosing = ordinary && !chosen.refs.isEmpty();
		view.chosen = view.choosing && chosen.refs.contains(ref);
		const auto tile = rowButton(view, palette);
		if (ordinary && pin >= 0 && query.isEmpty()) letDrag(tile, ref, u"pins"_q);
		connect(tile, &QAbstractButton::clicked, this, [=, this] {
			if (ordinary && chooses(ref)) return;
			const auto live = row(ref);
			if (!live.isEmpty()) open(key, isGroup, live);
		});
		if (ordinary) {
			tile->setContextMenuPolicy(Qt::CustomContextMenu);
			connect(tile, &QWidget::customContextMenuRequested, this, [=, this](QPoint position) {
				if (chosen.refs.contains(ref)) chosenMenu(tile->mapToGlobal(position));
				else chatMenu(ref, tile->mapToGlobal(position));
			});
		}
		lines.append(line(tile, moment, int(pin), view.unread || view.count > 0 || incoming(summary), ref));
	};
	for (const auto value : groupList[u"groups"].toArray()) add(value.toObject(), true);
	for (const auto value : inbox[u"rows"].toArray()) add(value.toObject(), false);
	above = std::numeric_limits<qint64>::max();
	for (const auto value : plugin.rows) add(value.toObject(), false);
	lines += folderLines;
	std::stable_sort(lines.begin(), lines.end(), [](const Line &a, const Line &b) {
		return a.rank != b.rank ? a.rank < b.rank : a.pin != b.pin ? a.pin < b.pin : a.moment > b.moment;
	});
	if (currentFolder.isEmpty() && !archived.isEmpty()) {
		archive.detail = archived.mid(0, 4).join(u", "_q);
		const auto line = rowButton(archive, palette);
		connect(line, &QAbstractButton::clicked, this, [this] { chooseFolder(kArchive); });
		rows->addWidget(line);
	}
	for (const auto &line : lines) rows->addWidget(line.tile);
	if (sorted && !app.isEmpty() && plugin.more && askedOlder < 10 && olderFrom != plugin.rows.size()) {
		// Unread chats may be among the older ones.
		olderFrom = int(plugin.rows.size());
		++askedOlder;
		askQuietly(u"load_earlier"_q, {{ u"subscription"_q, listToken }}, [](bool, QJsonObject) {});
	}
	if (!app.isEmpty() && plugin.more) {
		rows->addWidget(control(u"moreChats"_q, tr("Earlier chats"), [this] {
			send(u"load_earlier"_q, {{ u"subscription"_q, listToken }});
		}));
	}
	if (count || !lines.isEmpty() || found || subfolders || inbox.isEmpty()) return;
	if (!query.isEmpty()) {
		rows->addWidget(heading(tr("No matching chats")));
	} else if (inArchive()) {
		rows->addWidget(heading(tr("No archived chats")));
	} else if (!app.isEmpty() || !currentFolder.isEmpty()) {
		rows->addWidget(heading(tr("No chats here yet")));
	} else {
		rows->addWidget(heading(tr("Start a conversation")));
		rows->addWidget(control(u"addFriend"_q, tr("Add friends"),
			[this] { addFriends(); }));
		if (const auto existing = existingButton()) {
			rows->addWidget(heading(tr("Already use SZ Chat on another device?")));
			if (!joining()) {
				existing->setText(tr("Link it"));
				existing->setAccessibleName(existing->text());
			}
			rows->addWidget(existing);
		}
	}
}
