#include "ChatFind.h"
#include "ChatWindowState.h"

#include <QtGui/QShortcut>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMenu>
#include <QtWidgets/QStyledItemDelegate>

// Putting a chat into folders, and what can be done with a folder in the chat list.
using namespace ChatUi;

namespace {

constexpr auto kNew = QLatin1StringView("new");
constexpr auto kFolder = Qt::UserRole + 4; // The row is one of the person’s folders.
const auto kTab = u"tab:"_q; // A place that is a tab, not a folder.

QJsonArray chatsIn(const QJsonObject &folder) {
	return folder[u"chat_ids"_q].toArray();
}

QJsonObject change(QStringView op, const QString &folder, const QStringList &chats) {
	return { { u"op"_q, op.toString() }, { u"folder_id"_q, folder }, { u"chat_ids"_q, QJsonArray::fromStringList(chats) } };
}

QString folderRef(const QString &id) {
	return u"folder:"_q + id;
}

// Draws the small folder in front of a folder’s name, as in the chat list. Other rows stay as they are.
class FolderMark final : public QStyledItemDelegate {
public:
	FolderMark(QWidget *parent, QColor ink) : QStyledItemDelegate(parent), _ink(ink) {
	}

	void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override {
		QStyledItemDelegate::paint(p, option, index);
		if (!marked(index)) return;
		auto view = option;
		initStyleOption(&view, index);
		const auto style = view.widget->style();
		const auto box = style->subElementRect(QStyle::SE_ItemViewItemText, &view, view.widget);
		const auto line = view.fontMetrics.lineSpacing();
		const auto lines = int(view.text.count(QChar::LineSeparator) + view.text.count(u'\n')) + 1;
		const auto left = box.left() + style->pixelMetric(QStyle::PM_FocusFrameHMargin, &view, view.widget) + 1;
		drawFolder(*p, { left, box.top() + (box.height() - lines * line) / 2 + line / 2 }, _ink);
	}

protected:
	void initStyleOption(QStyleOptionViewItem *option, const QModelIndex &index) const override {
		QStyledItemDelegate::initStyleOption(option, index);
		if (!marked(index)) return;
		const auto space = QChar(QChar::Nbsp);
		const auto wide = std::max(1, option->fontMetrics.horizontalAdvance(space));
		option->text.prepend(QString((st::icon + wide - 1) / wide, space));
	}

private:
	static bool marked(const QModelIndex &index) {
		return index.data(kFolder).toBool();
	}

	QColor _ink;

};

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
			foldersFailed(result, tr("Couldn’t change the folder. Try again."));
			return loadFolders();
		}
		takeFolders(result);
		refreshList();
		if (then) then();
	});
}

// Some things the library says better, such as that a name is taken.
void ChatWindow::State::foldersFailed(const QJsonObject &error, const QString &otherwise) {
	const auto code = str(error, "code");
	const auto words = str(error, "message");
	const auto clear = code == u"folder_loop" || code == u"name_taken" || code == u"not_found";
	notify(clear && !words.isEmpty() ? words : otherwise);
}

QString ChatWindow::State::deletedNote(const QString &key) const {
	for (const auto value : folderState[u"folders"_q].toArray()) {
		if (nestedFolders && value[u"parent_id"].toString() == key) return tr("Its chats and the folders inside won’t be deleted.");
	}
	return tr("Its chats won’t be deleted.");
}

// The folders in the person’s order, each with where it is.
void ChatWindow::State::listFolders(QListWidget *list, const std::function<bool(const QString&)> &fits) {
	list->setIconSize({ st::button, st::button });
	list->setItemDelegate(new FolderMark(list, palette.muted));
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto data = value.toObject();
		const auto key = str(data, "id");
		if (!fits(key)) continue;
		const auto count = int(chatsIn(data).size());
		const auto item = new QListWidgetItem(list);
		const auto face = std::unique_ptr<Avatar>(folderPicture(key, st::button));
		item->setIcon(iconOf(*face, w->devicePixelRatioF()));
		const auto inner = std::ranges::count_if(folderState[u"folders"_q].toArray(), [&](const QJsonValue &other) { return other[u"parent_id"].toString() == key; });
		const auto chats = !count && inner ? (inner == 1 ? tr("1 folder") : tr("%1 folders").arg(inner))
			: !count ? tr("No chats") : count == 1 ? tr("1 chat") : tr("%1 chats").arg(count);
		const auto outer = [&] {
			const auto app = str(linkedApp(tabOf(key)), "name");
			const auto path = folderPath(parentOf(key));
			return app.isEmpty() ? path : path.isEmpty() ? app : app + u" › "_q + path;
		}();
		item->setText(str(data, "name") + u'\n' + (outer.isEmpty() ? chats : tr("In %1 · %2").arg(outer, chats)));
		item->setData(Qt::UserRole, key);
		item->setData(Qt::UserRole + 2, str(data, "name"));
		item->setData(kFolder, true);
		item->setData(Qt::AccessibleTextRole, tr("Folder %1").arg(QString(item->text()).replace(u'\n', u", "_q)));
	}
}

// Nothing is saved before “Done”.
void ChatWindow::State::addToFolder(const QStringList &chats) {
	if (chats.isEmpty() || !online || !supportsFolders || dialog) return;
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
	box->addWidget(ChatHide::personal(label(chats.size() == 1 ? str(row(chats.first()), "title") : tr("%1 chats").arg(chats.size()), u"name"_q, true)));
	const auto find = new QLineEdit();
	find->setObjectName(u"findFolder"_q);
	find->setPlaceholderText(tr("Search folders"));
	find->setAccessibleName(find->placeholderText());
	box->addWidget(find);
	const auto list = new QListWidget();
	list->setObjectName(u"folderPicks"_q);
	// Which of the chats are in it.
	const auto within = [=, this](const QString &key) {
		const auto members = chatsIn(folder(key));
		auto result = QStringList();
		for (const auto &chat : chats) if (members.contains(chat)) result.append(chat);
		return result;
	};
	const auto fresh = new QListWidgetItem(TelegramUi::icon(u"folder"_q, palette.accent), {}, list);
	fresh->setData(Qt::UserRole, QString(kNew));
	listFolders(list, [](const QString &) { return true; });
	for (auto i = 1; i < list->count(); ++i) {
		const auto item = list->item(i);
		item->setFlags((item->flags() & ~Qt::ItemIsUserCheckable) | Qt::ItemIsSelectable);
		const auto has = within(item->data(Qt::UserRole).toString()).size();
		const auto state = !has ? Qt::Unchecked : has == chats.size() ? Qt::Checked : Qt::PartiallyChecked;
		item->setCheckState(state);
		item->setData(Qt::UserRole + 3, int(state));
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
			const auto state = list->item(i)->checkState();
			const auto on = state == Qt::Checked;
			if (data.isEmpty() || int(state) == list->item(i)->data(Qt::UserRole + 3).toInt()) continue;
			auto those = within(key);
			if (on) {
				const auto before = std::exchange(those, chats);
				those.removeIf([&](const QString &chat) { return before.contains(chat); });
			}
			if (those.isEmpty()) continue;
			(on ? added : removed).append(str(data, "name"));
			actions.append(change(on ? u"add" : u"remove", key, those));
			back.append(change(on ? u"remove" : u"add", key, those));
		}
		if (!made.isEmpty()) {
			added.append(made);
			auto action = QJsonObject{ { u"op"_q, u"create"_q }, { u"name"_q, made.left(80) }, { u"chat_ids"_q, QJsonArray::fromStringList(chats) } };
			if (const auto here = tabHere(); !here.isEmpty()) action.insert(u"tab"_q, here);
			actions.append(action);
		}
		popup->accept();
		if (chats.size() > 1) stopChoosing();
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
		save({}, [=, this] { QTimer::singleShot(0, this, [=, this] { manageFolders(chats); }); });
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
	if (nestedFolders) {
		menu->addSeparator();
		menu->addAction(tr("New folder inside…"), this, [=, this] { manageFolders({}, {}, key); });
		menu->addAction(tr("Move to folder…"), this, [=, this] { moveFolder(key); });
	}
	menu->addSeparator();
	menu->addAction(tr("Select"), this, [=, this] { choose(ref); });
	menu->addAction(tr("Delete…"), this, [=, this] { deleteFolder(key); });
	menu->popup(position);
}

void ChatWindow::State::moveFolder(const QString &key) {
	const auto name = str(folder(key), "name");
	const auto from = parentOf(key);
	// It can’t go into itself, and it is already where it is.
	auto fits = [=, this](const QString &other) { return other != from && !inside(other, key); };
	if (!online || dialog || name.isEmpty()) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"moveFolder"_q);
	popup->setWindowTitle(tr("Move “%1” to").arg(name));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto title = ChatHide::personal(label(tr("Move “%1” to").arg(name), u"name"_q, true));
	box->addWidget(title);
	const auto list = new QListWidget();
	list->setObjectName(u"folderPlaces"_q);
	const auto home = tabOf(key);
	const auto add = [&](const QJsonObject &app, const QString &to) {
		const auto name = str(app, "name");
		const auto item = app.isEmpty() ? new QListWidgetItem(TelegramUi::icon(u"feedback"_q, palette.accent), tr("Chats"), list)
			: new QListWidgetItem(appIcon(str(app, "source"), name), name, list);
		item->setData(Qt::UserRole, to);
	};
	if (tabFolders && appTabs->count() > 1) {
		if (!from.isEmpty() || !home.isEmpty()) add({}, kTab + kChats);
		for (const auto value : plugin.apps) {
			const auto app = value.toObject();
			const auto key = str(app, "app_id");
			if (flag(app, "linked") && (!from.isEmpty() || home != key)) add(app, kTab + key);
		}
	} else if (!from.isEmpty()) {
		// Out of its folder it goes where its own chats belong.
		add(linkedApp(chatsFrom(key)), QString());
	}
	listFolders(list, fits);
	box->addWidget(list, 1);
	const auto nowhere = !list->count();
	if (nowhere) {
		list->hide();
		box->addWidget(label(tr("There is no other folder yet."), u"meta"_q, true));
		box->addStretch();
	}
	ListSearch::above(list, box, tr("Search folders"));
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelMove"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	foot->addWidget(cancel);
	const auto go = button(tr("Move"), u"moveHere"_q, u"primary"_q);
	go->setDefault(true);
	go->setEnabled(false);
	go->setVisible(!nowhere);
	foot->addWidget(go);
	box->addLayout(foot);
	const auto move = [=, this] {
		const auto chosen = list->selectedItems();
		if (chosen.isEmpty() || dialog != popup) return;
		const auto to = chosen.first()->data(Qt::UserRole).toString();
		const auto where = [=](const QString &outer) {
			auto action = QJsonObject{ { u"op"_q, u"place"_q }, { u"folder_id"_q, key } };
			if (outer.startsWith(kTab)) action.insert(u"tab"_q, outer.mid(kTab.size()));
			else if (!outer.isEmpty()) action.insert(u"parent_id"_q, outer);
			return action;
		};
		// Where it was among the others there, for “Undo”.
		auto index = 0;
		for (const auto value : folderState[u"folders"_q].toArray()) {
			const auto other = value[u"id"].toString();
			if (other == key) break;
			if (parentOf(other) == from) ++index;
		}
		// Without a choice of the person before, it follows its chats again. After another tab the library needs the one it was in.
		const auto was = str(folder(key), "tab");
		auto back = where(!from.isEmpty() || !tabFolders ? from : !was.isEmpty() ? kTab + was
			: !to.startsWith(kTab) ? QString() : kTab + (home.isEmpty() ? QString(kChats) : home));
		back.insert(u"index"_q, index);
		const auto place = tr("“%1” moved to “%2”").arg(name, folder(to).isEmpty() ? chosen.first()->text() : str(folder(to), "name"));
		popup->accept();
		applyFolders({ where(to) }, [=, this] { offer(place, tr("Undo"), [=, this] { applyFolders({ back }); }); });
	};
	connect(list, &QListWidget::itemSelectionChanged, popup, [=] { go->setEnabled(!list->selectedItems().isEmpty()); });
	connect(list, &QListWidget::itemDoubleClicked, popup, move);
	connect(go, &QPushButton::clicked, popup, move);
	if (list->count() == 1) list->setCurrentRow(0);
	popup->show();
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
	const auto top = new QHBoxLayout();
	top->setSpacing(st::inset);
	const auto picture = folderPicture(key, st::avatar);
	const auto change = new PictureButton(picture, tr("Change picture"));
	change->setObjectName(u"renamePicture"_q);
	change->setChange(true, palette);
	connect(change, &QAbstractButton::clicked, popup, [=, this] {
		changeFolderPicture(key, popup, [=, this, guard = QPointer<QDialog>(popup)] {
			if (!guard) return;
			picture->setPerson(obj(folder(key), "avatar"), str(folder(key), "name"));
			picture->setIcon(u"folder"_q, palette.accent, TelegramUi::contrastText(palette.accent));
		});
	});
	top->addWidget(change);
	top->addWidget(name, 1);
	box->addLayout(top);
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
	name->setFocus();
	popup->show();
}

// For as long as “Undo” is offered, the folder is only out of sight. So everything about it can come back.
// If the app is closed before that, it goes with the next start.
void ChatWindow::State::deleteFolder(const QString &key) {
	const auto name = str(folder(key), "name");
	if (name.isEmpty() || !confirm(tr("Delete folder “%1”?").arg(name), deletedNote(key), tr("Delete"))) return;
	finishFolder();
	if (nestedFolders) {
		// The library can bring it back as it was.
		if (currentFolder == key) currentFolder = outOf(key);
		applyFolders({ QJsonObject{ { u"op"_q, u"delete"_q }, { u"folder_id"_q, key } } }, [=, this] {
			offer(tr("Folder “%1” deleted").arg(name), tr("Undo"), [=, this] {
				applyFolders({ QJsonObject{ { u"op"_q, u"restore"_q }, { u"folder_id"_q, key } } });
			}, [=, this] {
				if (!folder(key).isEmpty() || !kept.pins.removeOne(folderRef(key))) return;
				saveKept();
			});
		});
		return;
	}
	leavingFolder = key;
	saveKept();
	if (currentFolder == key) currentFolder = outOf(key);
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
	const auto tab = tabApp();
	folderRevision = state[u"revision"_q].toInt();
	if (!leavingFolder.isEmpty()) {
		auto left = QJsonArray();
		for (const auto value : state[u"folders"_q].toArray()) {
			if (value[u"id"].toString() != leavingFolder) left.append(value);
		}
		state.insert(u"folders"_q, left);
	}
	folderState = state;
	if (currentFolder.isEmpty() || inArchive() || !sourceApp().isEmpty() || !folder(currentFolder).isEmpty()) return;
	// The open folder is gone, but not the tab it was in.
	currentFolder = tab.isEmpty() ? QString() : u"app:"_q + tab;
}
