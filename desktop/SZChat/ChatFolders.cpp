#include "ChatWindowState.h"

#include <QtWidgets/QCheckBox>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMessageBox>

#include <algorithm>

using namespace ChatUi;

namespace {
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
}

void ChatWindow::State::loadFolders() {
	if (!online || !supportsFolders) return;
	const auto request = host->send(u"chat_folders"_q);
	callbacks.insert(request, [this](bool ok, QJsonObject result) {
		if (!ok) return;
		folderState = result;
		folderRevision = result[u"revision"_q].toInt();
		updateFolderChoices();
		refreshList();
	});
}

void ChatWindow::State::manageFolders() {
	if (!online || !supportsFolders || dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Chat folders"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::sideMin, st::dialogHeight + st::header);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	if (!plugin.apps.isEmpty()) {
		const auto links = new QComboBox();
		links->setObjectName(u"pluginSettings"_q);
		links->addItem(tr("Manage linked apps…"));
		for (const auto value : plugin.apps) {
			const auto a = value.toObject();
			links->addItem((flag(a,"linked") ? tr("Unlink %1") : tr("Link %1"))
				.arg(str(a,"name")) + u" · "_q + str(contact(str(a,"peer_id")), "title"));
		}
		const auto snapshot = plugin.apps;
		connect(links, &QComboBox::activated, popup, [=, this](int i) {
			if (i <= 0) return;
			popup->reject();
			linkApp(snapshot.at(i-1).toObject());
		});
		box->addWidget(links);
	}
	const auto folder = new QComboBox();
	folder->setObjectName(u"folderChoice"_q);
	folder->addItem(tr("New folder"), QString());
	for (const auto &value : folderState[u"folders"_q].toArray()) {
		const auto item = value.toObject();
		folder->addItem(str(item, "name"), str(item, "id"));
	}
	box->addWidget(folder);
	const auto name = new QLineEdit();
	name->setObjectName(u"folderName"_q);
	name->setMaxLength(80);
	name->setPlaceholderText(tr("Folder name"));
	box->addWidget(name);
	const auto filter = new QLineEdit();
	filter->setPlaceholderText(tr("Find chats"));
	filter->setClearButtonEnabled(true);
	box->addWidget(filter);
	const auto chats = new QListWidget();
	chats->setObjectName(u"folderChats"_q);
	chats->setUniformItemSizes(true);
	chats->setSelectionMode(QAbstractItemView::NoSelection);
	const auto append = [&](const QJsonObject &row, bool group) {
		const auto id = str(row, group ? "group_id" : "conversation_id");
		const auto title = str(row, "title");
		if (id.isEmpty() || id == u"you" || title.isEmpty() || (!group && carrier(id))) return;
		auto item = new QListWidgetItem((group ? tr("Group · %1").arg(title) : title), chats);
		item->setData(Qt::UserRole, group ? u"group:"_q + id : id);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(Qt::Unchecked);
	};
	for (const auto &value : inbox[u"rows"_q].toArray()) append(value.toObject(), false);
	for (const auto &value : groupList[u"groups"_q].toArray()) append(value.toObject(), true);
	box->addWidget(chats, 1);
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
				if (guard) guard->accept();
				loadFolders();
			});
		});
	undo->setEnabled(folderState[u"can_undo"_q].toBool());
	footer->addWidget(undo, 1);
	const auto remove = control(u"deleteFolder"_q, tr("Delete folder"), [=, this] {
		const auto id = folder->currentData().toString();
		if (id.isEmpty() || !confirm(tr("Delete this folder?"),
			tr("Chats will stay in your list."), tr("Delete folder"))) return;
		const auto request = host->send(u"chat_folders_apply"_q, {
			{ u"revision"_q, folderRevision }, { u"agent"_q, false },
			{ u"actions"_q, QJsonArray{QJsonObject{{u"op"_q, u"delete"_q}, {u"folder_id"_q, id}}} }
		});
		callbacks.insert(request, [this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { notify(tr("Your folder changed. Refresh and try again.")); return; }
			folderState = result;
			folderRevision = result[u"revision"_q].toInt();
			currentFolder.clear();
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
		QStringList ids;
		for (auto i = 0; i < chats->count(); ++i) {
			const auto item = chats->item(i);
			if (item->checkState() == Qt::Checked) ids.push_back(item->data(Qt::UserRole).toString());
		}
		const auto id = folder->currentData().toString();
		auto actions = QJsonArray();
		if (id.isEmpty()) {
			actions.append(QJsonObject{{u"op"_q, u"create"_q}, {u"name"_q, label}, {u"chat_ids"_q, array(ids)}});
		} else {
			const auto all = folderState[u"folders"_q].toArray();
			const auto existing = std::find_if(all.begin(), all.end(), [id](const QJsonValue &value) {
					return str(value.toObject(), "id") == id;
				});
			if (existing == all.end()) return;
			if (str((*existing).toObject(), "name") != label) {
				actions.append(QJsonObject{{u"op"_q, u"rename"_q}, {u"folder_id"_q, id}, {u"name"_q, label}});
			}
			actions.append(QJsonObject{{u"op"_q, u"set"_q}, {u"folder_id"_q, id}, {u"chat_ids"_q, array(ids)}});
		}
		const auto request = host->send(u"chat_folders_apply"_q, {
			{ u"revision"_q, folderRevision }, { u"agent"_q, false }, { u"actions"_q, actions }
		});
		callbacks.insert(request, [this, guard = QPointer<QDialog>(popup), id](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { notify(tr("Your folder changed. Refresh and try again.")); return; }
			folderState = result;
			folderRevision = result[u"revision"_q].toInt();
			if (!id.isEmpty()) currentFolder = id;
			guard->accept();
			loadFolders();
		});
	}, true);
	footer->addWidget(save);
	box->addLayout(footer);
	const auto update = [=, this] {
		const auto id = folder->currentData().toString();
		const auto list = folderState[u"folders"_q].toArray();
		const auto found = std::find_if(list.begin(), list.end(), [id](const QJsonValue &value) {
			return !id.isEmpty() && str(value.toObject(), "id") == id;
		});
		const auto existing = found == list.end() ? QJsonObject() : (*found).toObject();
		name->setText(str(existing, "name"));
		const auto members = chatIds(existing);
		const auto selected = QSet<QString>(members.cbegin(), members.cend());
		for (auto i = 0; i < chats->count(); ++i) {
			const auto item = chats->item(i);
			item->setCheckState(selected.contains(item->data(Qt::UserRole).toString()) ? Qt::Checked : Qt::Unchecked);
		}
		remove->setEnabled(!id.isEmpty());
	};
	connect(folder, &QComboBox::currentIndexChanged, popup, update);
	connect(filter, &QLineEdit::textChanged, popup, [=](const QString &query) {
		for (auto i = 0; i < chats->count(); ++i) {
			const auto item = chats->item(i);
			item->setHidden(!item->text().contains(query.trimmed(), Qt::CaseInsensitive));
		}
	});
	update();
	popup->show();
}
