#include "ChatPictures.h"
#include "ChatWindowState.h"

#include <QtCore/QDateTime>
#include <QtCore/QLocale>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMenu>
#include <QtWidgets/QMessageBox>

using namespace ChatUi;

namespace {

constexpr auto kPicture = 64;

QStringList chatIds(const QJsonObject &folder) {
	QStringList result;
	for (const auto &value : folder[u"chat_ids"_q].toArray()) {
		const auto id = value.toString();
		if (!id.isEmpty() && !result.contains(id)) result.push_back(id);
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
		folderState = result;
		folderRevision = result[u"revision"_q].toInt();
		if (!currentFolder.isEmpty() && !inArchive() && sourceApp().isEmpty() && folder(currentFolder).isEmpty()) currentFolder.clear();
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

// The way back out of the open folder, or a row for each one. A row stands for the folder’s chats, which aren’t in the
// main list themselves: the newest message among them, its time and what is unread.
void ChatWindow::State::renderFolders(const QString &query, const std::function<void(QWidget*, qint64)> &place) {
	if (!currentFolder.isEmpty()) {
		const auto back = folderRow(u"closeFolder"_q,
			inArchive() ? tr("Archived chats") : str(folder(currentFolder), "name"), palette);
		connect(back, &QAbstractButton::clicked, this, [this] { chooseFolder(); });
		rows->addWidget(back);
		return;
	}
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto data = value.toObject();
		const auto key = str(data, "id");
		auto view = ChatRow{ .key = u"folder-"_q + key, .title = str(data, "name") };
		if (key.isEmpty() || !view.title.contains(query, Qt::CaseInsensitive)) continue;
		view.folder = view.quiet = true;
		view.avatar = obj(data, "avatar");
		view.about = tr("folder settings");
		view.face = [=, this] { openInfo(u"folder:"_q + key); };
		auto newest = qint64();
		for (const auto &ref : chatIds(data)) {
			const auto chat = row(ref);
			const auto isGroup = ref.startsWith(u"group:"_q);
			if (chat.isEmpty() || (!isGroup && carrier(ref)) || kept.archived.contains(ref)) continue;
			const auto unread = std::max(chat[u"unread_count"].toInt(), int(flag(chat, "unread")));
			view.count += unread;
			if (unread && !muted(ref)) view.quiet = false;
			const auto moment = isGroup ? qint64(chat[u"updated_at"].toDouble() * 1000) : chat[u"timestamp_ms"].toInteger();
			const auto text = str(chat, isGroup ? "preview" : "subtitle");
			if (text.isEmpty() || moment <= newest) continue;
			newest = moment;
			// A friend’s own message already starts with their first name.
			const auto title = str(chat, "title");
			const auto said = text.left(std::max(text.indexOf(u": "_q), qsizetype()));
			const auto named = !isGroup && !said.isEmpty() && (title == said || title.startsWith(said + u' '));
			view.detail = named ? text : tr("%1: %2").arg(title, text);
			view.time = isGroup ? timeLabel(moment) : str(chat, "time_label");
		}
		const auto line = rowButton(view, palette);
		connect(line, &QAbstractButton::clicked, this, [=, this] { chooseFolder(key); });
		place(line, newest);
	}
}

void ChatWindow::State::changeFolder(const QString &folder, const QString &chat, bool add) {
	if (!online) return;
	const auto request = host->send(u"chat_folders_apply"_q, {
		{ u"revision"_q, folderRevision }, { u"agent"_q, false },
		{ u"actions"_q, QJsonArray{QJsonObject{{u"op"_q, add ? u"add"_q : u"remove"_q},
			{u"folder_id"_q, folder}, {u"chat_ids"_q, QJsonArray{chat}}}} }
	});
	callbacks.insert(request, [this](bool ok, QJsonObject) {
		if (!ok) notify(tr("Couldn’t change the folder. Try again."));
		loadFolders();
	});
}

void ChatWindow::State::folderMenu(QMenu *menu, const QString &chat) {
	auto entries = QList<Choice>();
	const auto many = folderState[u"folders"_q].toArray().size() > ListSearch::kShort;
	const auto choices = new QMenu(tr("Folders"), menu);
	for (const auto &value : folderState[u"folders"_q].toArray()) {
		const auto folder = value.toObject();
		const auto key = str(folder, "id");
		const auto title = str(folder, "name").replace(u'&', u"&&"_q);
		const auto member = chatIds(folder).contains(chat);
		if (member && key == currentFolder) {
			menu->addAction(tr("Remove from “%1”").arg(title), this,
				[=, this] { changeFolder(key, chat, false); });
		}
		if (many) {
			entries.append({ key, str(folder, "name"), true, member });
			continue;
		}
		const auto choice = choices->addAction(title, this,
			[=, this] { changeFolder(key, chat, !member); });
		choice->setCheckable(true);
		choice->setChecked(member);
	}
	if (many) {
		choices->deleteLater();
		entries.append({ .text = tr("New folder…"), .always = true });
		menu->addAction(tr("Folders…"), this, [=, this, place = QCursor::pos()] {
			pickFrom(w, place, st::sideMin, entries, [=, this](QString key) {
				if (key.isEmpty()) return manageFolders(chat);
				for (const auto &entry : entries) {
					if (entry.id == key) changeFolder(key, chat, !entry.checked);
				}
			});
		})->setObjectName(u"foldersAction"_q);
		return;
	}
	if (!choices->isEmpty()) choices->addSeparator();
	choices->addAction(tr("New folder…"), this, [=, this] { manageFolders(chat); });
	menu->addMenu(choices);
}

void ChatWindow::State::manageFolders(const QString &chat, const QString &only) {
	if (!online || !supportsFolders || dialog || (!only.isEmpty() && folder(only).isEmpty())) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"foldersDialog"_q);
	popup->setWindowTitle(only.isEmpty() ? tr("Chat folders") : tr("Folder settings"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::sideMin, st::dialogHeight + st::header);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	if (only.isEmpty() && !plugin.apps.isEmpty()) {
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
	if (!only.isEmpty()) {
		folder->setCurrentIndex(folder->findData(only));
		folder->hide();
	}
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
	for (const auto &value : inbox[u"rows"_q].toArray()) {
		if (!str(value.toObject(), "conversation_id").startsWith(u"request:"_q)) append(value.toObject(), false);
	}
	for (const auto &value : groupList[u"groups"_q].toArray()) append(value.toObject(), true);
	const auto selectedFolder = [=, this] {
		const auto id = folder->currentData().toString();
		for (const auto &value : folderState[u"folders"_q].toArray()) {
			if (!id.isEmpty() && str(value.toObject(), "id") == id) return value.toObject();
		}
		return QJsonObject();
	};
	const auto members = [=] {
		return folder->currentData().toString().isEmpty()
			? (chat.isEmpty() ? QStringList() : QStringList{ chat }) : chatIds(selectedFolder());
	};
	for (const auto value : plugin.rows) {
		const auto row = value.toObject();
		const auto app = obj(row, "app");
		const auto name = str(row, "title");
		const auto ref = str(row, "conversation_id");
		const auto isChannel = ref.startsWith(u"channel:"_q);
		const auto item = new QListWidgetItem(appIcon(isChannel ? u"!channel"_q : str(app, "source"), str(app, "name")),
			!isChannel && flag(row, "group") ? tr("Group · %1").arg(name) : name, chats);
		item->setData(Qt::UserRole, ref);
		item->setToolTip(str(app, "name").toHtmlEscaped());
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(Qt::Unchecked);
	}
	box->addWidget(chats, 1);
	box->addWidget(label(tr("Chats in a folder no longer show in the main list."), u"meta"_q, true));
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
				folderState = result;
				folderRevision = result[u"revision"_q].toInt();
				tellAssistant(u"(The person has undone all changes.)"_q);
				if (guard) guard->accept();
				loadFolders();
			});
		});
	undo->setEnabled(folderState[u"can_undo"_q].toBool());
	undo->setVisible(only.isEmpty());
	if (!only.isEmpty()) footer->addStretch(1);
	footer->addWidget(undo, 1);
	const auto remove = control(u"deleteFolder"_q, tr("Delete folder"), [=, this] {
		const auto id = folder->currentData().toString();
		if (id.isEmpty() || !confirm(tr("Delete this folder?"),
			tr("Its chats stay. They show in the main list again, unless they’re in another folder."), tr("Delete folder"))) return;
		const auto request = host->send(u"chat_folders_apply"_q, {
			{ u"revision"_q, folderRevision }, { u"agent"_q, false },
			{ u"actions"_q, QJsonArray{QJsonObject{{u"op"_q, u"delete"_q}, {u"folder_id"_q, id}}} }
		});
		callbacks.insert(request, [=, this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { notify(tr("Your folder changed. Refresh and try again.")); return; }
			folderState = result;
			folderRevision = result[u"revision"_q].toInt();
			if (only.isEmpty() || currentFolder == only) currentFolder.clear();
			guard->accept();
			loadFolders();
		});
	});
	remove->setObjectName(u"deleteFolder"_q);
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
			actions.append(QJsonObject{{u"op"_q, u"create"_q}, {u"name"_q, label}, {u"chat_ids"_q, array(ids)}});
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
			{ u"revision"_q, folderRevision }, { u"agent"_q, false }, { u"actions"_q, actions }
		});
		callbacks.insert(request, [=, this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { notify(tr("Your folder changed. Refresh and try again.")); return; }
			auto made = QString();
			for (const auto value : result[u"folders"_q].toArray()) {
				const auto one = str(value.toObject(), "id");
				if (id.isEmpty() && this->folder(one).isEmpty()) made = one;
			}
			folderState = result;
			folderRevision = result[u"revision"_q].toInt();
			if (!id.isEmpty() && only.isEmpty()) currentFolder = id;
			guard->accept();
			if (made.isEmpty() || next->field.isEmpty()) return loadFolders();
			askQuietly(u"set_folder_picture"_q, {{ u"folder_id"_q, made }, { u"picture"_q, next->field }}, [=, this](bool ok, QJsonObject) {
				if (!ok) notify(tr("The folder is ready, but its picture wasn’t saved. Choose it again in the folder’s settings."));
				loadFolders();
			});
		});
	}, true);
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
		const auto id = str(now, "id");
		changePicture(popup, {
			.name = str(now, "name"),
			.own = !obj(now, "avatar").isEmpty(),
			.face = [=, this](int size) { return folderPicture(id, size); },
			.set = [=, this, guard = QPointer<QDialog>(popup)](const QJsonObject &value, std::function<void(bool)> done) {
				askQuietly(u"set_folder_picture"_q, {{ u"folder_id"_q, id }, { u"picture"_q, value }}, [=, this](bool ok, QJsonObject) {
					if (!ok) return done(false);
					loadFolders([=] {
						if (guard) drawPicture();
						done(true);
					});
				});
			},
		});
	});
	const auto update = [=] {
		const auto existing = selectedFolder();
		drawPicture();
		name->setText(str(existing, "name"));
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
	if (!chat.isEmpty()) name->setFocus();
	popup->show();
}
