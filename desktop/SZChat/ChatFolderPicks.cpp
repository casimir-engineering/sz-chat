#include "ChatFind.h"
#include "ChatWindowState.h"

#include <QtGui/QShortcut>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMenu>

// Putting a chat into folders, and what can be done with a folder in the chat list.
using namespace ChatUi;

namespace {

constexpr auto kNew = QLatin1StringView("new");

QJsonArray chatsIn(const QJsonObject &folder) {
	return folder[u"chat_ids"_q].toArray();
}

QJsonObject change(QStringView op, const QString &folder, const QString &chat) {
	return { { u"op"_q, op.toString() }, { u"folder_id"_q, folder }, { u"chat_ids"_q, QJsonArray{ chat } } };
}

QString folderRef(const QString &id) {
	return u"folder:"_q + id;
}

}

QString ChatWindow::State::folderNamed(const QString &name) const {
	for (const auto value : folderState[u"folders"_q].toArray()) {
		if (value[u"name"].toString().compare(name, Qt::CaseInsensitive) == 0) return value[u"id"].toString();
	}
	return {};
}

void ChatWindow::State::applyFolders(const QJsonArray &actions, std::function<void()> then) {
	if (!online || actions.isEmpty()) return;
	const auto request = host->send(u"chat_folders_apply"_q,
		{ { u"revision"_q, folderRevision }, { u"agent"_q, false }, { u"actions"_q, actions } });
	callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
		if (!ok) {
			notify(tr("Couldn’t change the folder. Try again."));
			return loadFolders();
		}
		takeFolders(result);
		refreshList();
		if (then) then();
	});
}

// Nothing is saved before “Done”.
void ChatWindow::State::addToFolder(const QString &chat) {
	if (!online || !supportsFolders || dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"addToFolder"_q);
	popup->setWindowTitle(tr("Add to folder"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(ChatHide::personal(label(str(row(chat), "title"), u"name"_q, true)));
	const auto find = new QLineEdit();
	find->setObjectName(u"findFolder"_q);
	find->setPlaceholderText(tr("Search folders"));
	find->setAccessibleName(find->placeholderText());
	box->addWidget(find);
	const auto list = new QListWidget();
	list->setObjectName(u"folderPicks"_q);
	list->setIconSize({ st::button, st::button });
	const auto fresh = new QListWidgetItem(TelegramUi::icon(u"folder"_q, palette.accent), {}, list);
	fresh->setData(Qt::UserRole, QString(kNew));
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto data = value.toObject();
		const auto key = str(data, "id");
		const auto count = int(chatsIn(data).size());
		const auto item = new QListWidgetItem(list);
		const auto face = std::unique_ptr<Avatar>(folderPicture(key, st::button));
		auto picture = QPixmap(face->size() * w->devicePixelRatioF());
		picture.setDevicePixelRatio(w->devicePixelRatioF());
		picture.fill(Qt::transparent);
		face->render(&picture, {}, {}, QWidget::DrawChildren);
		item->setIcon(QIcon(picture));
		item->setText(str(data, "name") + u'\n' + (!count ? tr("No chats") : count == 1 ? tr("1 chat") : tr("%1 chats").arg(count)));
		item->setData(Qt::UserRole, key);
		item->setData(Qt::UserRole + 2, str(data, "name"));
		item->setFlags((item->flags() & ~Qt::ItemIsUserCheckable) | Qt::ItemIsSelectable);
		item->setCheckState(chatsIn(data).contains(chat) ? Qt::Checked : Qt::Unchecked);
	}
	box->addWidget(list, 1);
	const auto shown = [=] {
		const auto query = find->text().trimmed();
		auto any = false;
		for (auto i = 1; i < list->count(); ++i) {
			const auto item = list->item(i);
			const auto fits = ListSearch::matches(item->data(Qt::UserRole + 2).toString(), query);
			item->setHidden(!fits);
			any |= fits;
		}
		const auto named = !query.isEmpty() && !any;
		fresh->setText(named ? tr("New folder “%1”").arg(query) : tr("New folder"));
		fresh->setData(Qt::UserRole + 2, named ? query : QString());
	};
	connect(find, &QLineEdit::textChanged, popup, shown);
	shown();
	const auto save = [=, this](const QString &made, std::function<void()> then) {
		auto actions = QJsonArray(), back = QJsonArray();
		auto added = QStringList(), removed = QStringList();
		for (auto i = 1; i < list->count(); ++i) {
			const auto key = list->item(i)->data(Qt::UserRole).toString();
			const auto data = folder(key);
			const auto on = list->item(i)->checkState() == Qt::Checked;
			if (data.isEmpty() || on == chatsIn(data).contains(chat)) continue;
			(on ? added : removed).append(str(data, "name"));
			actions.append(change(on ? u"add" : u"remove", key, chat));
			back.append(change(on ? u"remove" : u"add", key, chat));
		}
		if (!made.isEmpty()) {
			added.append(made);
			actions.append(QJsonObject{ { u"op"_q, u"create"_q }, { u"name"_q, made.left(80) }, { u"chat_ids"_q, QJsonArray{ chat } } });
		}
		popup->accept();
		dialog = nullptr; // It goes away a little later, and the next one can open now.
		if (actions.isEmpty()) {
			if (then) then();
			return;
		}
		const auto words = added.isEmpty()
			? (removed.size() == 1 ? tr("Removed from “%1”").arg(removed.first()) : tr("Removed from %1 folders").arg(removed.size()))
			: !removed.isEmpty() ? tr("Folders changed")
			: added.size() == 1 ? tr("Added to “%1”").arg(added.first()) : tr("Added to %1 folders").arg(added.size());
		applyFolders(actions, [=, this] {
			if (then) return then();
			auto undo = back;
			if (const auto id = made.isEmpty() ? QString() : folderNamed(made); !id.isEmpty()) {
				undo.append(QJsonObject{ { u"op"_q, u"delete"_q }, { u"folder_id"_q, id } });
			}
			offer(words, tr("Undo"), [=, this] { applyFolders(undo); });
		});
	};
	// Anywhere on the row, not only on its box.
	const auto pick = [=, this](QListWidgetItem *item) {
		if (!item) return;
		if (item != fresh) return item->setCheckState(item->checkState() == Qt::Checked ? Qt::Unchecked : Qt::Checked);
		const auto name = fresh->data(Qt::UserRole + 2).toString();
		if (!name.isEmpty()) return save(name, nullptr);
		save({}, [=, this] { QTimer::singleShot(0, this, [=, this] { manageFolders(chat); }); });
	};
	connect(list, &QListWidget::itemClicked, popup, pick);
	connect(new QShortcut(Qt::Key_Space, list, nullptr, nullptr, Qt::WidgetShortcut), &QShortcut::activated, popup, [=] { pick(list->currentItem()); });
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelFolders"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	foot->addWidget(cancel);
	const auto done = button(tr("Done"), u"saveFolders"_q, u"primary"_q);
	done->setDefault(true);
	connect(done, &QPushButton::clicked, popup, [=] { save({}, nullptr); });
	foot->addWidget(done);
	box->addLayout(foot);
	find->setFocus();
	popup->show();
}

void ChatWindow::State::folderOptions(const QString &key, QPoint position) {
	if (!online || folder(key).isEmpty()) return;
	const auto menu = new QMenu(w);
	menu->setObjectName(u"folderOptions"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	const auto ref = folderRef(key);
	menu->addAction(kept.pins.contains(ref) ? tr("Unpin") : tr("Pin to top"), this, [=, this] {
		if (!kept.pins.removeOne(ref)) kept.pins.prepend(ref);
		saveKept();
		refreshList();
	});
	menu->addAction(tr("Rename…"), this, [=, this] { renameFolder(key); });
	menu->addAction(tr("Change picture…"), this, [=, this] { changeFolderPicture(key); });
	menu->addSeparator();
	menu->addAction(tr("Delete…"), this, [=, this] { deleteFolder(key); });
	menu->popup(position);
}

void ChatWindow::State::renameFolder(const QString &key) {
	if (!online || dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"renameFolder"_q);
	popup->setWindowTitle(tr("Rename folder"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto name = new QLineEdit(str(folder(key), "name"));
	name->setObjectName(u"newFolderName"_q);
	name->setAccessibleName(tr("Folder name"));
	name->setMaxLength(80);
	name->selectAll();
	box->addWidget(name);
	const auto taken = label({}, u"warning"_q, true);
	taken->setObjectName(u"nameTaken"_q);
	taken->hide();
	box->addWidget(taken);
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelRename"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	foot->addWidget(cancel);
	const auto save = button(tr("Rename"), u"saveRename"_q, u"primary"_q);
	save->setDefault(true);
	foot->addWidget(save);
	box->addLayout(foot);
	connect(name, &QLineEdit::textChanged, popup, [=, this] {
		const auto text = name->text().trimmed();
		const auto other = folderNamed(text);
		const auto clash = !other.isEmpty() && other != key;
		taken->setText(clash ? tr("You already have a folder with this name.") : QString());
		taken->setVisible(clash);
		save->setEnabled(!text.isEmpty() && !clash);
	});
	connect(save, &QPushButton::clicked, popup, [=, this] {
		const auto text = name->text().trimmed();
		popup->accept();
		if (text != str(folder(key), "name")) {
			applyFolders({ QJsonObject{ { u"op"_q, u"rename"_q }, { u"folder_id"_q, key }, { u"name"_q, text } } });
		}
	});
	popup->show();
}

// For as long as “Undo” is offered, the folder is only out of sight. So everything about it can come back.
// If the app is closed before that, it goes with the next start.
void ChatWindow::State::deleteFolder(const QString &key) {
	const auto name = str(folder(key), "name");
	if (name.isEmpty() || !confirm(tr("Delete folder “%1”?").arg(name), tr("Its chats won’t be deleted."), tr("Delete"))) return;
	finishFolder();
	leavingFolder = key;
	saveKept();
	if (currentFolder == key) currentFolder.clear();
	takeFolders(folderState);
	refreshList();
	offer(tr("Folder “%1” deleted").arg(name), tr("Undo"), [=, this] {
		if (leavingFolder != key) return;
		leavingFolder.clear();
		saveKept();
		loadFolders();
	}, [=, this] { if (leavingFolder == key) finishFolder(); });
}

void ChatWindow::State::finishFolder() {
	if (leavingFolder.isEmpty() || !online) return;
	const auto key = std::exchange(leavingFolder, {});
	kept.pins.removeOne(folderRef(key));
	saveKept();
	applyFolders({ QJsonObject{ { u"op"_q, u"delete"_q }, { u"folder_id"_q, key } } });
}

void ChatWindow::State::takeFolders(QJsonObject state) {
	folderRevision = state[u"revision"_q].toInt();
	if (!leavingFolder.isEmpty()) {
		auto left = QJsonArray();
		for (const auto value : state[u"folders"_q].toArray()) {
			if (value[u"id"].toString() != leavingFolder) left.append(value);
		}
		state.insert(u"folders"_q, left);
	}
	folderState = state;
}
