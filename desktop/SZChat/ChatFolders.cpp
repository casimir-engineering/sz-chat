#include "ChatPictures.h"
#include "ChatRows.h"
#include "ChatWindowState.h"
#include "ChatWords.h"

#include <QtCore/QDateTime>
#include <QtCore/QLocale>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMenu>
#include <QtWidgets/QMessageBox>

using namespace ChatUi;

namespace {

constexpr auto kPicture = 64;

// `below` adds those of the folders in it.
QStringList chatIds(const QJsonObject &folder, bool below = false) {
	QStringList result;
	for (const auto &value : folder[below && folder.contains(u"all_chat_ids"_q) ? u"all_chat_ids"_q : u"chat_ids"_q].toArray()) {
		const auto id = value.toString();
		if (!id.isEmpty() && !result.contains(id)) result.push_back(id);
	}
	return result;
}

// The linked app that all of these are from.
template <typename Chats>
QString commonApp(const Chats &chats) {
	auto result = QString();
	for (const auto &chat : chats) {
		const auto app = chat.startsWith(u"app:"_q) ? chat.section(u':', 1, 1) : QString();
		if (app.isEmpty() || (!result.isEmpty() && app != result)) return {};
		result = app;
	}
	return result;
}

QJsonArray array(const QStringList &items) {
	auto result = QJsonArray();
	for (const auto &item : items) result.append(item);
	return result;
}

// As the other rows of the list say it. Groups come without a label.
QString timeLabel(qint64 moment) {
	const auto when = QDateTime::fromMSecsSinceEpoch(moment);
	const auto days = when.date().daysTo(QDate::currentDate());
	const auto english = QLocale::c();
	return !days ? when.toString(u"HH:mm"_q)
		: days == 1 ? QObject::tr("Yesterday")
		: (days > 1 && days < 7) ? english.toString(when.date(), u"dddd"_q)
		: english.toString(when.date(), u"d MMM"_q);
}
}

void ChatWindow::State::loadFolders(std::function<void()> then) {
	if (!online || !supportsFolders) return;
	const auto request = host->send(u"chat_folders"_q);
	callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
		foldersKnown = true;
		if (!ok) {
			refreshList();
			if (then) then();
			return;
		}
		const auto folders = result[u"folders"_q].toArray();
		const auto left = std::ranges::any_of(folders, [this](const QJsonValue &folder) { return folder[u"id"].toString() == leavingFolder; });
		takeFolders(result);
		if (left && !noticeOver) finishFolder();
		refreshList();
		if (then) then();
	});
}

Avatar *ChatWindow::State::folderPicture(const QString &id, int size) const {
	const auto data = folder(id);
	const auto result = new Avatar(obj(data, "avatar"), str(data, "name"), size);
	result->setIcon(u"folder"_q, palette.accent, TelegramUi::contrastText(palette.accent));
	return result;
}

bool ChatWindow::State::inArchive() const {
	return currentFolder == kArchive;
}

QJsonObject ChatWindow::State::folder(const QString &id) const {
	for (const auto value : folderState[u"folders"_q].toArray()) {
		if (!id.isEmpty() && value[u"id"].toString() == id) return value.toObject();
	}
	return {};
}

QString ChatWindow::State::parentOf(const QString &id) const {
	return nestedFolders ? str(folder(id), "parent_id") : QString();
}

bool ChatWindow::State::inside(QString folder, const QString &outer) const {
	for (auto step = folderState[u"folders"_q].toArray().size(); !folder.isEmpty() && step-- >= 0; folder = parentOf(folder)) {
		if (folder == outer) return true;
	}
	return outer.isEmpty();
}

int ChatWindow::State::loudChats(const QString &key) const {
	auto result = 0;
	for (const auto &ref : chatIds(folder(key), true)) {
		const auto data = row(ref);
		if (data.isEmpty() || muted(ref)) continue;
		const auto elsewhere = [&](const QJsonValue &value) {
			const auto other = value.toObject();
			return !flag(other, "muted") && str(other, "muted_in").isEmpty() && !inside(str(other, "id"), key)
				&& chatIds(other).contains(ref);
		};
		if (flag(data, "always_notify") || std::ranges::any_of(folderState[u"folders"_q].toArray(), elsewhere)) ++result;
	}
	return result;
}

// The linked app that every chat in a folder is from, also the chats this device doesn’t show at the moment.
QString ChatWindow::State::chatsFrom(const QString &folder) const {
	return commonApp(chatIds(this->folder(folder), true));
}

// A folder stands where the person put it, together with the folders in it. If they never said, it is in the tab of the app
// that all its chats are from, or else in Chats.
QString ChatWindow::State::tabOf(QString folder) const {
	for (auto step = folderState[u"folders"_q].toArray().size(); step-- > 0;) {
		const auto outer = parentOf(folder);
		if (outer.isEmpty()) break;
		folder = outer;
	}
	const auto chosen = tabFolders ? str(this->folder(folder), "tab") : QString();
	if (chosen == kChats) return {};
	const auto app = chosen.isEmpty() ? chatsFrom(folder) : chosen;
	return linkedApp(app).isEmpty() ? QString() : app;
}

// These changes, and before them what keeps folders in their tab. One that the person never put into a tab is where its chats
// say, and without this a friend’s chat would take it out of the app’s tab. An empty one still goes by its first chats.
// `fresh`: made a moment ago by the same plan, so nobody has seen them anywhere yet.
QJsonArray ChatWindow::State::staying(const QJsonArray &actions, const QSet<QString> &fresh) const {
	if (!tabFolders || appTabs->count() < 2) return actions;
	struct One {
		QString parent;
		QSet<QString> chats;
	};
	const auto set = [](const QStringList &list) { return QSet<QString>(list.cbegin(), list.cend()); };
	const auto folders = folderState[u"folders"_q].toArray();
	auto now = QHash<QString, One>();
	for (const auto value : folders) {
		const auto id = value[u"id"].toString();
		now.insert(id, { parentOf(id), set(chatIds(value.toObject())) });
	}
	const auto below = [&](const QString &top) {
		auto result = QSet<QString>(), seen = QSet<QString>();
		auto next = QStringList{ top };
		while (!next.isEmpty()) {
			const auto id = next.takeLast();
			if (seen.contains(id) || !now.contains(id)) continue;
			seen.insert(id);
			result.unite(now[id].chats);
			for (auto i = now.cbegin(); i != now.cend(); ++i) if (i->parent == id) next.append(i.key());
		}
		return result;
	};
	auto before = QHash<QString, QSet<QString>>();
	for (const auto value : folders) {
		const auto id = value[u"id"].toString();
		if (parentOf(id).isEmpty()) before.insert(id, below(id));
	}
	auto placed = fresh, emptied = QSet<QString>();
	for (auto i = qsizetype(); i != actions.size(); ++i) {
		const auto action = actions.at(i).toObject();
		const auto op = str(action, "op"), parent = str(action, "parent_id");
		const auto chats = set(chatIds(action));
		const auto id = op == u"create" ? u"new %1"_q.arg(i) : str(action, "folder_id");
		if (op == u"create") {
			now.insert(id, { parent, chats });
			continue;
		}
		if (!now.contains(id)) continue;
		if (op == u"place") {
			now[id].parent = parent;
			placed.insert(id);
		} else if (op == u"add") now[id].chats.unite(chats);
		else if (op == u"remove") now[id].chats.subtract(chats);
		else if (op == u"set") now[id].chats = chats;
		else if (op == u"delete") {
			// The folders in it go where it is.
			const auto outer = now.take(id).parent;
			for (auto &one : now) {
				if (one.parent != id) continue;
				one.parent = outer;
				if (outer.isEmpty()) emptied.insert(id);
			}
		}
	}
	const auto home = [this](const QSet<QString> &chats) {
		const auto app = commonApp(chats);
		return linkedApp(app).isEmpty() ? QString() : app;
	};
	auto result = QJsonArray();
	auto index = -1;
	for (const auto value : folders) {
		const auto data = value.toObject();
		const auto id = str(data, "id");
		if (!parentOf(id).isEmpty()) continue;
		++index;
		const auto all = set(chatIds(data, true));
		if (!str(data, "tab").isEmpty() || all.isEmpty() || placed.contains(id)) continue;
		const auto here = home(all);
		if (now.contains(id) ? home((all - before[id]) + below(id)) == here : !emptied.contains(id)) continue;
		// The library takes 512 at once.
		if (result.size() + actions.size() >= 512) break;
		result.append(QJsonObject{ { u"op"_q, u"place"_q }, { u"folder_id"_q, id }, { u"tab"_q, here.isEmpty() ? QString(kChats) : here }, { u"index"_q, index } });
	}
	for (const auto action : actions) result.append(action);
	return result;
}

// The app whose tab is open, also while one of the folders in it is.
QString ChatWindow::State::tabApp() const {
	const auto app = sourceApp();
	return !app.isEmpty() ? app : currentFolder.isEmpty() || inArchive() ? QString() : tabOf(currentFolder);
}

// The open tab, as the library takes it for a folder made here. Without a linked app there is nothing to say.
QString ChatWindow::State::tabHere() const {
	const auto app = tabApp();
	return !tabFolders || appTabs->count() < 2 ? QString() : app.isEmpty() ? QString(kChats) : app;
}

// Where the way back out of a folder leads.
QString ChatWindow::State::outOf(const QString &folder) const {
	const auto outer = parentOf(folder);
	if (!outer.isEmpty()) return outer;
	const auto app = tabOf(folder);
	return app.isEmpty() ? QString() : u"app:"_q + app;
}

QString ChatWindow::State::folderPath(const QString &id) const {
	auto names = QStringList();
	for (auto one = id; !one.isEmpty() && names.size() < folderState[u"folders"_q].toArray().size(); one = parentOf(one)) {
		names.prepend(str(folder(one), "name"));
	}
	return names.join(u" › "_q);
}

// The way back out of the open folder, and a row for each folder in it. A row stands for the folder’s chats, which
// aren’t in the list themselves: the newest message among them, its time and what is unread.
void ChatWindow::State::renderFolders(const QString &query, const std::function<void(QWidget*, qint64, int, bool)> &place) {
	const auto app = sourceApp();
	const auto top = currentFolder.isEmpty() || !app.isEmpty(); // Not in a folder.
	if (!top) {
		const auto outer = parentOf(currentFolder);
		const auto back = folderRow(u"closeFolder"_q,
			inArchive() ? tr("Archived chats") : str(folder(currentFolder), "name"),
			outer.isEmpty() ? str(linkedApp(tabApp()), "name") : str(folder(outer), "name"), palette);
		connect(back, &QAbstractButton::clicked, this, [this] { chooseFolder(inArchive() ? QString() : outOf(currentFolder)); });
		rows->addWidget(back);
		if (inArchive() || !nestedFolders) return;
		back->setContextMenuPolicy(Qt::CustomContextMenu);
		connect(back, &QWidget::customContextMenuRequested, this, [=, this, key = currentFolder](QPoint position) {
			folderOptions(key, back->mapToGlobal(position));
		});
	}
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto data = value.toObject();
		const auto key = str(data, "id");
		auto view = ChatRow{ .key = u"folder-"_q + key, .title = str(data, "name") };
		if (key.isEmpty() || !view.title.contains(query, Qt::CaseInsensitive)) continue;
		// A search finds those further down as well.
		if (!top && (query.isEmpty() ? parentOf(key) != currentFolder : key == currentFolder || !inside(key, currentFolder))) continue;
		if (top && query.isEmpty() && !parentOf(key).isEmpty()) continue;
		if (!app.isEmpty() && tabOf(key) != app) continue;
		if (top && app.isEmpty() && query.isEmpty() && !tabOf(key).isEmpty()) continue;
		view.folder = true;
		view.muted = folderMute && (flag(data, "muted") || !str(data, "muted_in").isEmpty());
		view.avatar = obj(data, "avatar");
		view.about = tr("folder settings");
		view.face = [=, this] { openInfo(u"folder:"_q + key); };
		auto newest = qint64();
		for (const auto &ref : chatIds(data, true)) {
			const auto chat = row(ref);
			const auto isGroup = ref.startsWith(u"group:"_q);
			if (chat.isEmpty() || (!isGroup && carrier(ref)) || kept.archived.contains(ref)) continue;
			if (isGroup ? str(chat, "state") != u"invited" : !pending(chat)) {
				view.unreads.add(std::max(chat[u"unread_count"].toInt(), int(flag(chat, "unread"))), muted(ref));
			}
			const auto moment = isGroup ? qint64(chat[u"updated_at"].toDouble() * 1000) : chat[u"timestamp_ms"].toInteger();
			const auto text = ChatWords::preview(str(chat, isGroup ? "preview" : "subtitle"));
			if (text.isEmpty() || moment <= newest) continue;
			newest = moment;
			// A friend’s own message already starts with their first name.
			const auto title = str(chat, "title");
			const auto said = text.left(std::max(text.indexOf(u": "_q), qsizetype()));
			const auto named = !isGroup && !said.isEmpty() && (title == said || title.startsWith(said + u' '));
			view.detail = named ? text : tr("%1: %2").arg(title, text);
			view.time = isGroup ? timeLabel(moment) : str(chat, "time_label");
		}
		const auto pin = int(kept.pins.indexOf(u"folder:"_q + key));
		view.pinned = pin >= 0;
		const auto ref = u"folder:"_q + key;
		view.choosing = !chosen.refs.isEmpty();
		view.chosen = chosen.refs.contains(ref);
		const auto line = rowButton(view, palette);
		connect(line, &QAbstractButton::clicked, this, [=, this] {
			if (!chooses(ref)) chooseFolder(key);
		});
		if (query.isEmpty() && (pin >= 0 || !top)) {
			letDrag(line, ref, pin < 0 ? u"folders"_q : top ? u"pins"_q : u"pinnedFolders"_q);
		}
		line->setContextMenuPolicy(Qt::CustomContextMenu);
		connect(line, &QWidget::customContextMenuRequested, this, [=, this](QPoint position) {
			if (chosen.refs.contains(ref)) chosenMenu(line->mapToGlobal(position));
			else folderOptions(key, line->mapToGlobal(position));
		});
		place(line, newest, pin, view.unreads != Unread());
	}
}

void ChatWindow::State::changeFolder(const QString &folder, const QString &chat, bool add) {
	applyFolders({ QJsonObject{ { u"op"_q, add ? u"add"_q : u"remove"_q }, { u"folder_id"_q, folder },
		{ u"chat_ids"_q, QJsonArray{ chat } } } });
}

void ChatWindow::State::folderMenu(QMenu *menu, const QString &chat) {
	const auto here = folder(currentFolder);
	if (chatIds(here).contains(chat)) {
		const auto name = str(here, "name");
		menu->addAction(tr("Remove from “%1”").arg(QString(name).replace(u'&', u"&&"_q)), this, [=, this, key = currentFolder] {
			applyFolders({ QJsonObject{ { u"op"_q, u"remove"_q }, { u"folder_id"_q, key }, { u"chat_ids"_q, QJsonArray{ chat } } } },
				[=, this] {
					offer(tr("Removed from “%1”").arg(name), tr("Undo"), [=, this] { changeFolder(key, chat, true); });
				});
		});
	}
	menu->addAction(tr("Add to folder…"), this, [=, this] { addToFolder({ chat }); })->setObjectName(u"foldersAction"_q);
}

void ChatWindow::State::changeFolderPicture(const QString &id, QWidget *over, std::function<void()> then) {
	const auto now = folder(id);
	if (now.isEmpty()) return;
	changePicture(over ? over : w, {
		.name = str(now, "name"),
		.own = !obj(now, "avatar").isEmpty(),
		.face = [=, this](int size) { return folderPicture(id, size); },
		.set = [=, this](const QJsonObject &value, std::function<void(bool)> done) {
			askQuietly(u"set_folder_picture"_q, {{ u"folder_id"_q, id }, { u"picture"_q, value }}, [=, this](bool ok, QJsonObject) {
				if (!ok) return done(false);
				loadFolders([=] {
					if (then) then();
					done(true);
				});
			});
		},
	});
}

void ChatWindow::State::manageFolders(const QStringList &with, const QString &only, QString outer) {
	// In an app’s tab it offers the chats of that app. Without one of them an older library wouldn’t have it there.
	const auto tab = with.isEmpty() && only.isEmpty() && outer.isEmpty() ? sourceApp() : QString();
	const auto fresh = !outer.isEmpty() || !tab.isEmpty(); // Only to make one in there.
	if (outer.isEmpty() && with.isEmpty()) outer = currentFolder;
	if (!nestedFolders || folder(outer).isEmpty()) outer.clear();
	if (!online || !supportsFolders || dialog || (!only.isEmpty() && folder(only).isEmpty())) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"foldersDialog"_q);
	popup->setWindowTitle(fresh ? tr("New folder") : only.isEmpty() ? tr("Chat folders") : tr("Folder settings"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::sideMin, st::dialogHeight + st::header);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	if (only.isEmpty() && !fresh && !plugin.apps.isEmpty()) {
		const auto links = new LongCombo();
		links->setObjectName(u"pluginSettings"_q);
		links->addItem(tr("Manage linked apps…"));
		for (const auto value : plugin.apps) {
			const auto a = value.toObject();
			const auto from = str(contact(str(a,"peer_id")), "title");
			links->addItem((flag(a,"linked") ? tr("Unlink %1") : tr("Link %1"))
				.arg(str(a,"name")) + (from.isEmpty() ? QString() : u" · "_q + from));
		}
		const auto snapshot = plugin.apps;
		connect(links, &QComboBox::activated, popup, [=, this](int i) {
			if (i <= 0) return;
			popup->reject();
			linkApp(snapshot.at(i-1).toObject());
		});
		box->addWidget(links);
	}
	const auto folder = new LongCombo();
	folder->setObjectName(u"folderChoice"_q);
	folder->addItem(tr("New folder"), QString());
	for (const auto &value : folderState[u"folders"_q].toArray()) {
		const auto item = value.toObject();
		folder->addItem(str(item, "name"), str(item, "id"));
	}
	box->addWidget(folder);
	const auto goes = label(tr("It goes into “%1”.").arg(str(this->folder(outer), "name")), u"meta"_q, true);
	goes->setObjectName(u"newFolderPlace"_q);
	box->addWidget(goes);
	if (!only.isEmpty()) folder->setCurrentIndex(folder->findData(only));
	folder->setVisible(only.isEmpty() && !fresh);
	const auto top = new QHBoxLayout();
	top->setSpacing(st::inset);
	const auto picture = new Avatar({}, {}, kPicture);
	const auto change = new PictureButton(picture, tr("Change picture"));
	change->setObjectName(u"folderPicture"_q);
	change->setChange(true, palette);
	top->addWidget(change);
	const auto next = std::make_shared<NextPicture>();
	next->plain = [this](Avatar *view) {
		view->setPerson({}, {});
		view->setIcon(u"folder"_q, palette.accent, TelegramUi::contrastText(palette.accent));
	};
	const auto name = new QLineEdit();
	name->setObjectName(u"folderName"_q);
	name->setMaxLength(80);
	name->setPlaceholderText(tr("Folder name"));
	top->addWidget(name, 1);
	box->addLayout(top);
	const auto quiet = label({}, u"meta"_q, true);
	quiet->setObjectName(u"folderQuiet"_q);
	box->addWidget(quiet);
	const auto chats = new QListWidget();
	chats->setObjectName(u"folderChats"_q);
	chats->setUniformItemSizes(true);
	chats->setSelectionMode(QAbstractItemView::NoSelection);
	chats->setIconSize({ st::inset, st::inset });
	const auto append = [=, this](const QJsonObject &row, bool group) {
		const auto id = str(row, group ? "group_id" : "conversation_id");
		const auto title = str(row, "title");
		if (id.isEmpty() || id == u"you" || title.isEmpty() || (!group && carrier(id))) return;
		auto item = new QListWidgetItem((group ? tr("Group · %1").arg(title) : title), chats);
		item->setData(Qt::UserRole, group ? u"group:"_q + id : id);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(Qt::Unchecked);
	};
	// In an app’s tab its own chats come first.
	const auto needsChat = !tab.isEmpty() && !tabFolders;
	const auto linkedChats = [&](bool here) {
		for (const auto value : plugin.rows) {
			const auto row = value.toObject();
			const auto app = obj(row, "app");
			const auto name = str(row, "title");
			const auto ref = str(row, "conversation_id");
			const auto isChannel = ref.startsWith(u"channel:"_q);
			if (here != (!tab.isEmpty() && !isChannel && str(app, "id") == tab)) continue;
			const auto item = new QListWidgetItem(appIcon(isChannel ? u"!channel"_q : str(app, "source"), str(app, "name")),
				!isChannel && flag(row, "group") ? tr("Group · %1").arg(name) : name, chats);
			item->setData(Qt::UserRole, ref);
			item->setToolTip(str(app, "name").toHtmlEscaped());
			item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
			item->setCheckState(Qt::Unchecked);
		}
	};
	if (!tab.isEmpty()) linkedChats(true);
	if (!needsChat) {
		for (const auto &value : inbox[u"rows"_q].toArray()) {
			if (!str(value.toObject(), "conversation_id").startsWith(u"request:"_q)) append(value.toObject(), false);
		}
		for (const auto &value : groupList[u"groups"_q].toArray()) append(value.toObject(), true);
		linkedChats(false);
	}
	const auto selectedFolder = [=, this] {
		const auto id = folder->currentData().toString();
		for (const auto &value : folderState[u"folders"_q].toArray()) {
			if (!id.isEmpty() && str(value.toObject(), "id") == id) return value.toObject();
		}
		return QJsonObject();
	};
	const auto members = [=] {
		return folder->currentData().toString().isEmpty()
			? with : chatIds(selectedFolder());
	};
	box->addWidget(chats, 1);
	const auto from = str(linkedApp(!tab.isEmpty() ? tab : !outer.isEmpty() ? tabOf(outer) : !only.isEmpty() ? tabOf(only)
		: with.isEmpty() ? QString() : tabApp()), "name");
	box->addWidget(label(needsChat ? tr("Choose at least one chat. Chats in a folder no longer show under “%1”.").arg(from)
		: !from.isEmpty() && with.isEmpty() ? tr("Chats in a folder no longer show in the main list or under “%1”.").arg(from)
		: !from.isEmpty() ? tr("Chats in a folder no longer show under “%1”.").arg(from)
		: tr("Chats in a folder no longer show in the main list."), u"meta"_q, true));
	ListSearch::above(chats, box, tr("Find chats"));
	const auto footer = new QHBoxLayout();
	const auto undo = control(u"undoAssistantFolders"_q,
		tr("Undo assistant changes (%1)").arg(folderState[u"undo_count"_q].toInt()),
		[=, this] {
			if (!online || folderState[u"undo_count"_q].toInt() <= 0
				|| !confirm(tr("Undo all assistant changes?"),
					tr("Restore folders and settings changed by assistants. Keep your later edits."),
					tr("Undo changes"))) return;
			const auto request = host->send(u"chat_folders_undo"_q,
				{{ u"revision"_q, folderRevision }});
			callbacks.insert(request, [this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject result) {
				if (!ok) {
					notify(tr("Couldn’t undo changes. Reopen Folders and try again."));
					return;
				}
				takeFolders(result);
				tellAssistant(u"(The person has undone all changes.)"_q);
				if (guard) guard->accept();
				loadFolders();
			});
		});
	undo->setEnabled(folderState[u"can_undo"_q].toBool());
	if (!only.isEmpty() || fresh || folderState[u"undo_count"_q].toInt() <= 0) {
		undo->hide();
		footer->addStretch(1);
	}
	footer->addWidget(undo, 1);
	const auto remove = control(u"deleteFolder"_q, tr("Delete folder"), [=, this] {
		const auto id = folder->currentData().toString();
		if (id.isEmpty() || !confirm(tr("Delete folder “%1”?").arg(str(selectedFolder(), "name")),
			deletedNote(id), tr("Delete folder"))) return;
		const auto above = outOf(id);
		const auto request = host->send(u"chat_folders_apply"_q, {
			{ u"revision"_q, folderRevision }, { u"agent"_q, false },
			{ u"actions"_q, staying({ QJsonObject{{u"op"_q, u"delete"_q}, {u"folder_id"_q, id}} }) }
		});
		callbacks.insert(request, [=, this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { notify(tr("Your folder changed. Refresh and try again.")); return; }
			takeFolders(result);
			if (only.isEmpty() || currentFolder == id) currentFolder = above;
			guard->accept();
			loadFolders();
		});
	});
	remove->setObjectName(u"deleteFolder"_q);
	if (fresh) remove->hide();
	footer->addWidget(remove);
	const auto save = control(u"saveFolder"_q, tr("Save"), [=, this] {
		const auto label = name->text().trimmed();
		if (label.isEmpty() || label.toUcs4().size() > 80) {
			name->setFocus();
			return;
		}
		const auto before = members();
		QStringList ids, added, removed;
		for (auto i = 0; i < chats->count(); ++i) {
			const auto item = chats->item(i);
			const auto member = item->data(Qt::UserRole).toString();
			const auto checked = item->checkState() == Qt::Checked;
			if (checked) ids.push_back(member);
			if (checked && !before.contains(member)) added.push_back(member);
			if (!checked && before.contains(member)) removed.push_back(member);
		}
		const auto id = folder->currentData().toString();
		auto actions = QJsonArray();
		if (id.isEmpty()) {
			auto made = QJsonObject{{u"op"_q, u"create"_q}, {u"name"_q, label}, {u"chat_ids"_q, array(ids)}};
			if (!outer.isEmpty()) made.insert(u"parent_id"_q, outer);
			else if (const auto here = tabHere(); !here.isEmpty()) made.insert(u"tab"_q, here);
			actions.append(made);
		} else {
			const auto existing = selectedFolder();
			if (existing.isEmpty()) return;
			if (str(existing, "name") != label) {
				actions.append(QJsonObject{{u"op"_q, u"rename"_q}, {u"folder_id"_q, id}, {u"name"_q, label}});
			}
			// Name only what changed. The folder can hold chats that aren’t listed here, such as
			// those of an app that is unlinked for now.
			if (!added.isEmpty()) {
				actions.append(QJsonObject{{u"op"_q, u"add"_q}, {u"folder_id"_q, id}, {u"chat_ids"_q, array(added)}});
			}
			if (!removed.isEmpty()) {
				actions.append(QJsonObject{{u"op"_q, u"remove"_q}, {u"folder_id"_q, id}, {u"chat_ids"_q, array(removed)}});
			}
			if (actions.isEmpty()) {
				popup->accept();
				return;
			}
		}
		const auto request = host->send(u"chat_folders_apply"_q, {
			{ u"revision"_q, folderRevision }, { u"agent"_q, false }, { u"actions"_q, staying(actions) }
		});
		callbacks.insert(request, [=, this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) return foldersFailed(result, tr("Your folder changed. Refresh and try again."));
			auto made = QString();
			for (const auto value : result[u"folders"_q].toArray()) {
				const auto one = str(value.toObject(), "id");
				if (id.isEmpty() && this->folder(one).isEmpty()) made = one;
			}
			takeFolders(result);
			if (!id.isEmpty() && only.isEmpty()) currentFolder = id;
			guard->accept();
			if (made.isEmpty() || next->field.isEmpty()) return loadFolders();
			askQuietly(u"set_folder_picture"_q, {{ u"folder_id"_q, made }, { u"picture"_q, next->field }}, [=, this](bool ok, QJsonObject) {
				if (!ok) notify(tr("The folder is ready, but its picture wasn’t saved. Choose it again in the folder’s settings."));
				loadFolders();
			});
		});
	}, true);
	if (needsChat) {
		const auto ready = [=] {
			auto any = false;
			for (auto i = 0; i < chats->count() && !any; ++i) any = chats->item(i)->checkState() == Qt::Checked;
			save->setEnabled(any);
		};
		connect(chats, &QListWidget::itemChanged, popup, ready);
		ready();
	}
	footer->addWidget(save);
	box->addLayout(footer);
	const auto drawPicture = [=, this] {
		const auto existing = selectedFolder();
		if (existing.isEmpty()) return next->show(picture);
		picture->setPerson(obj(existing, "avatar"), str(existing, "name"));
		picture->setIcon(u"folder"_q, palette.accent, TelegramUi::contrastText(palette.accent));
	};
	next->changed = drawPicture;
	connect(change, &QAbstractButton::clicked, popup, [=, this] {
		const auto now = selectedFolder();
		if (now.isEmpty()) return pickPicture(popup, name->text().trimmed(), next);
		changeFolderPicture(str(now, "id"), popup, [=, guard = QPointer<QDialog>(popup)] {
			if (guard) drawPicture();
		});
	});
	const auto update = [=, this] {
		const auto existing = selectedFolder();
		drawPicture();
		goes->setVisible(existing.isEmpty() && !outer.isEmpty());
		name->setText(str(existing, "name"));
		quiet->setText(folderMuteWords(existing));
		quiet->setVisible(!quiet->text().isEmpty());
		const auto list = members();
		const auto selected = QSet<QString>(list.cbegin(), list.cend());
		for (auto i = 0; i < chats->count(); ++i) {
			const auto item = chats->item(i);
			item->setCheckState(selected.contains(item->data(Qt::UserRole).toString()) ? Qt::Checked : Qt::Unchecked);
		}
		remove->setEnabled(!existing.isEmpty());
	};
	connect(folder, &QComboBox::currentIndexChanged, popup, update);
	update();
	if (!with.isEmpty()) name->setFocus();
	popup->show();
}
