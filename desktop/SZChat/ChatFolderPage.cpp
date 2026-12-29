#include "ChatFind.h"
#include "ChatFolderTree.h"
#include "ChatWindowState.h"

#include <QtGui/QAccessible>
#include <QtGui/QShortcut>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QScrollArea>

// The page “Chat folders” with everything that a drag there changes, and the one with the linked apps.
using namespace ChatUi;

namespace {

int placeIn(const QJsonArray &folders, const QString &id) {
	for (auto i = 0; i < folders.size(); ++i) if (folders[i][u"id"].toString() == id) return i;
	return -1;
}

// After a move the folders above have other chats in them. The library counts the same way, a moment later.
void recount(QJsonArray &folders) {
	auto inner = QHash<QString, QList<int>>();
	for (auto i = 0; i < folders.size(); ++i) inner[folders[i][u"parent_id"].toString()].append(i);
	const auto chats = [&](const auto &self, int at, int left) -> QStringList {
		auto result = QStringList();
		for (const auto value : folders[at][u"chat_ids"].toArray()) result.append(value.toString());
		if (left) for (const auto next : inner.value(folders[at][u"id"].toString())) result += self(self, next, left - 1);
		return result;
	};
	for (auto i = 0; i < folders.size(); ++i) {
		auto one = folders[i].toObject();
		if (!one.contains(u"all_chat_ids"_q)) continue;
		auto all = chats(chats, i, int(folders.size()));
		all.removeDuplicates();
		one.insert(u"all_chat_ids"_q, QJsonArray::fromStringList(all));
		folders[i] = one;
	}
}

void say(QObject *about, const QString &text) {
	auto event = QAccessibleAnnouncementEvent(about, text);
	QAccessible::updateAccessibility(&event);
}

}

void ChatWindow::State::opened(QDialog *popup) {
	dialog = popup;
	if (!folderDialog) return;
	connect(popup, &QObject::destroyed, this, [this] { if (folderDialog && !dialog) dialog = folderDialog; });
}

void ChatWindow::State::undoAssistantFolders(std::function<void()> then) {
	if (!online || folderState[u"undo_count"_q].toInt() <= 0
		|| !confirm(tr("Undo all assistant changes?"),
			tr("Restore folders and settings changed by assistants. Keep your later edits."),
			tr("Undo changes"))) return;
	const auto request = host->send(u"chat_folders_undo"_q, {{ u"revision"_q, folderRevision }});
	callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
		if (!ok) return notify(tr("Couldn’t undo changes. Reopen Folders and try again."));
		takeFolders(result);
		tellAssistant(u"(The person has undone all changes.)"_q);
		if (then) then();
		loadFolders();
	});
}

void ChatWindow::State::folderPage() {
	if (!online || !supportsFolders || dialog) return;
	const auto popup = new QDialog(w);
	dialog = folderDialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"folderPage"_q);
	popup->setWindowTitle(tr("Chat folders"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight + st::header * 2);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::inset, st::inset, st::inset, st::inset);
	box->setSpacing(st::gap);
	const auto made = control(u"newFolder"_q, tr("New folder"), [this] { manageFolders({}, {}, {}, true); });
	made->setAutoDefault(false);
	box->addWidget(made, 0, Qt::AlignLeft);
	const auto none = label(tr("Folders keep chats together that belong together."), u"meta"_q, true);
	none->setObjectName(u"noFolders"_q);
	box->addWidget(none);
	const auto area = new QScrollArea();
	area->setObjectName(u"folderArea"_q);
	area->setFrameShape(QFrame::NoFrame);
	area->setWidgetResizable(true);
	area->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	area->setFocusPolicy(Qt::NoFocus);
	folderTree = ChatHide::plain(new FolderTree(area, &palette));
	const auto holder = panel();
	const auto inner = new QVBoxLayout(holder);
	inner->setContentsMargins(0, 0, 0, 0);
	inner->addWidget(folderTree);
	inner->addStretch();
	area->setWidget(holder);
	folderTree->edit = [this](const QString &key) { manageFolders({}, key); };
	folderTree->menu = [this](const QString &key, QPoint at) { folderOptions(key, at); };
	folderTree->move = [this](const QString &key, const TreePlace &to) { dropFolder(key, to); };
	connect(folderTree, &QObject::destroyed, this, [this, tree = folderTree] {
		if (folderTree != tree) return;
		folderTree = nullptr;
		noticeShown = nullptr;
		folderPageChanged = nullptr;
		folderBack = nullptr;
	});
	box->addWidget(area, 1);
	const auto search = new ListSearch(area, [=, this, tree = folderTree](const QString &query) {
		return ListSearch::Count{ int(folderState[u"folders"_q].toArray().size()), tree->search(query) };
	});
	search->setPlaceholderText(tr("Search folders"));
	search->setAccessibleName(tr("Search folders"));
	box->insertWidget(box->indexOf(area), search);
	const auto undo = control(u"undoAssistantFolders"_q, {}, [this] { undoAssistantFolders(nullptr); });
	undo->setAutoDefault(false);
	box->addWidget(undo, 0, Qt::AlignLeft);
	// What the main window says, which is behind this one.
	const auto told = panel(u"told"_q);
	const auto telling = new QHBoxLayout(told);
	telling->setContentsMargins(st::gap, 0, st::gap, 0);
	const auto words = ChatHide::personal(label({}, u"meta"_q, true));
	words->setObjectName(u"folderNotice"_q);
	telling->addWidget(words, 1);
	const auto action = control(u"folderNoticeAction"_q, {}, [this] { noticeAction->click(); });
	action->setAutoDefault(false);
	telling->addWidget(action);
	auto keep = told->sizePolicy();
	keep.setHorizontalPolicy(QSizePolicy::Expanding);
	keep.setRetainSizeWhenHidden(true); // It covers nothing and moves nothing.
	told->setSizePolicy(keep);
	told->setMinimumHeight(st::entry);
	told->hide();
	const auto last = new QHBoxLayout(); // The feedback button joins them.
	last->addWidget(told, 1);
	box->addLayout(last);
	noticeShown = [=, this] {
		const auto shown = !notice->parentWidget()->isHidden();
		words->setText(shown ? notice->text() : QString());
		action->setText(noticeAction->text());
		action->setVisible(shown && !noticeAction->isHidden());
		told->setVisible(shown);
		if (shown) say(words, words->text());
	};
	const auto back = new QShortcut(QKeySequence::Undo, popup);
	connect(back, &QShortcut::activated, popup, [this] {
		if (!notice->parentWidget()->isHidden() && !noticeAction->isHidden()) noticeAction->click();
		else if (const auto run = std::exchange(folderBack, nullptr)) run();
	});
	const auto state = [=, this] {
		none->setVisible(folderState[u"folders"_q].toArray().isEmpty());
		const auto count = folderState[u"undo_count"_q].toInt();
		undo->setText(tr("Undo assistant changes (%1)").arg(count));
		undo->setVisible(count > 0);
		undo->setEnabled(folderState[u"can_undo"_q].toBool());
		search->refresh();
	};
	folderPageChanged = state;
	showFolderPage();
	made->setFocus();
	popup->show();
	loadFolders();
}

void ChatWindow::State::showFolderPage() {
	// While a move is on its way, an answer from before it would show the old order again.
	if (!folderTree || placing) return;
	auto tabs = QList<TreeTab>();
	if (tabFolders && appTabs->count() > 1) {
		tabs.append({ {}, tr("Chats") });
		for (const auto value : plugin.apps) {
			const auto app = value.toObject();
			if (flag(app, "linked")) tabs.append({ str(app, "app_id"), str(app, "name") });
		}
	} else {
		tabs.append(TreeTab());
	}
	auto folders = QList<TreeFolder>();
	const auto known = [this](const QString &ref) {
		return !row(ref).isEmpty() && (ref.startsWith(u"group:"_q) || !carrier(ref));
	};
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto data = value.toObject();
		const auto id = str(data, "id");
		if (id.isEmpty()) continue;
		auto refs = QSet<QString>();
		for (const auto ref : data[data.contains(u"all_chat_ids"_q) ? u"all_chat_ids"_q : u"chat_ids"_q].toArray()) {
			if (known(ref.toString())) refs.insert(ref.toString());
		}
		const auto count = refs.size();
		const auto quiet = folderMute && (flag(data, "muted") || !str(data, "muted_in").isEmpty());
		const auto chats = !count ? tr("No chats") : count == 1 ? tr("1 chat") : tr("%1 chats").arg(count);
		const auto face = std::unique_ptr<Avatar>(folderPicture(id, st::button));
		face->setFolder();
		folders.append({ .id = id, .name = str(data, "name"), .parent = folder(parentOf(id)).isEmpty() ? QString() : parentOf(id),
			.tab = tabs.size() > 1 ? tabOf(id) : QString(), .chats = quiet ? tr("%1 · Muted").arg(chats) : chats,
			.path = folderPath(parentOf(id)), .picture = iconOf(*face, w->devicePixelRatioF()), .marked = face->marked(), .avatar = obj(data, "avatar") });
	}
	folderTree->setFolders(std::move(folders), std::move(tabs), nestedFolders);
	if (folderPageChanged) folderPageChanged();
}

void ChatWindow::State::dropFolder(const QString &id, const TreePlace &to) {
	if (!online) return notify(tr("Couldn’t move the folder. Try again."));
	folderBack = nullptr;
	if (!noticeAction->isHidden()) dismiss.start(0); // It would undo a move with this one behind it.
	if (!placing) return sendPlace(id, to, true);
	nextPlaces.append({ id, to });
	shiftFolder(id, to);
	placing = false;
	showFolderPage();
	placing = true;
}

// Shows the folder there at once, and gives what the library needs for it and for the way back.
std::pair<QJsonObject, QJsonObject> ChatWindow::State::shiftFolder(const QString &id, const TreePlace &to) {
	const auto headed = tabFolders && appTabs->count() > 1;
	const auto from = parentOf(id), home = tabOf(id), was = str(folder(id), "tab");
	const auto tabKey = [](const QString &tab) { return tab.isEmpty() ? QString(kChats) : tab; };
	auto action = QJsonObject{ { u"op"_q, u"place"_q }, { u"folder_id"_q, id } };
	auto back = action;
	auto folders = folderState[u"folders"_q].toArray();
	const auto at = placeIn(folders, id);
	auto one = folders.takeAt(at).toObject();
	auto before = 0;
	for (auto i = 0; i < at; ++i) if (parentOf(folders[i][u"id"].toString()) == from) ++before;
	back.insert(u"index"_q, before);
	const auto there = [&](const QString &key) { return !key.isEmpty() && !folder(key).isEmpty() && parentOf(key) == to.parent; };
	auto siblings = 0, index = -1, place = int(folders.size());
	for (auto i = 0; i < folders.size(); ++i) {
		const auto other = folders[i][u"id"].toString();
		if (parentOf(other) != to.parent) continue;
		if (other == to.before) {
			index = siblings;
			place = i;
			break;
		}
		++siblings;
		if (other == to.after && !there(to.before)) {
			index = siblings;
			place = i + 1;
			break;
		}
		// The top folders of all tabs are counted together.
		if (to.parent.isEmpty() && headed && tabOf(other) != to.tab) continue;
		index = siblings;
		place = i + 1;
	}
	action.insert(u"index"_q, index < 0 ? siblings : index);
	const auto changes = headed && to.parent.isEmpty() && (!from.isEmpty() || home != to.tab);
	if (!to.parent.isEmpty()) action.insert(u"parent_id"_q, to.parent);
	else if (changes) action.insert(u"tab"_q, tabKey(to.tab));
	if (!from.isEmpty()) back.insert(u"parent_id"_q, from);
	else if (tabFolders && !was.isEmpty()) back.insert(u"tab"_q, was);
	else if (changes) back.insert(u"tab"_q, tabKey(home));
	if (to.parent.isEmpty()) one.remove(u"parent_id"_q);
	else one.insert(u"parent_id"_q, to.parent);
	if (changes) one.insert(u"tab"_q, tabKey(to.tab));
	folders.insert(place, one);
	recount(folders);
	folderState.insert(u"folders"_q, folders);
	return { action, back };
}

bool ChatWindow::State::canPlace(const QString &id, const TreePlace &to) const {
	return !folder(id).isEmpty() && (to.parent.isEmpty() || (!folder(to.parent).isEmpty() && !inside(to.parent, id)));
}

void ChatWindow::State::sendPlace(const QString &id, const TreePlace &to, bool again) {
	if (!canPlace(id, to)) {
		nextPlaces.clear();
		placing = false;
		showFolderPage();
		return notify(tr("Your folders have just changed. Try again."));
	}
	const auto from = parentOf(id), home = tabOf(id);
	const auto was = folderState;
	const auto words = !to.parent.isEmpty() && to.parent != from ? tr("Moved to “%1”").arg(str(folder(to.parent), "name"))
		: to.parent.isEmpty() && home != to.tab && tabFolders && appTabs->count() > 1
			? tr("Moved to “%1”").arg(to.tab.isEmpty() ? tr("Chats") : str(linkedApp(to.tab), "name"))
		: to.parent != from ? tr("Moved out of “%1”").arg(str(folder(from), "name"))
		: tr("Order changed");
	const auto [action, back] = shiftFolder(id, to);
	const auto shown = std::exchange(folderState, was);
	const auto actions = staying({ action }); // It counts with the state from before.
	folderState = shown;
	for (const auto &[next, there] : std::as_const(nextPlaces)) if (canPlace(next, there)) shiftFolder(next, there);
	placing = false;
	showFolderPage();
	placing = true;
	refreshList();
	const auto request = host->send(u"chat_folders_apply"_q, {
		{ u"revision"_q, folderRevision }, { u"agent"_q, false }, { u"actions"_q, actions } });
	callbacks.insert(request, [=, this, back = back](bool ok, QJsonObject result) {
		if (!ok) {
			const auto conflict = str(result, "code") == u"conflict";
			if (conflict && again && online) return loadFolders([=, this] { sendPlace(id, to, false); });
			nextPlaces.clear();
			placing = false;
			if (folderRevision == was[u"revision"_q].toInt()) folderState = was;
			showFolderPage();
			refreshList();
			notify(conflict ? tr("Your folders have just changed. Try again.") : tr("Couldn’t move the folder. Try again."));
			return loadFolders();
		}
		takeFolders(result);
		placing = false;
		if (!nextPlaces.isEmpty()) {
			const auto [next, there] = nextPlaces.takeFirst();
			return sendPlace(next, there, true);
		}
		showFolderPage();
		refreshList();
		// The page can be closed by then.
		folderBack = [=, this] {
			folderBack = nullptr;
			applyFolders({ back });
		};
		offer(words, tr("Undo"), folderBack);
	});
}

void ChatWindow::State::linkedApps() {
	if (!online || dialog || plugin.apps.isEmpty()) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"linkedApps"_q);
	popup->setWindowTitle(tr("Linked apps"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	// These ask something in a window of their own, once this one is really gone. Until then it counts as open.
	const auto leave = [=, this](std::function<void()> run) {
		leaveSettings(); // Or they would come back in between.
		connect(popup, &QObject::destroyed, this, std::move(run), Qt::QueuedConnection);
		popup->reject();
	};
	for (const auto value : plugin.apps) {
		const auto app = value.toObject();
		const auto name = str(app, "name"), key = str(app, "app_id");
		const auto linked = flag(app, "linked");
		const auto row = new QHBoxLayout();
		row->setSpacing(st::inset);
		const auto picture = new QLabel();
		picture->setPixmap(appIcon(str(app, "source"), name).pixmap(QSize(st::button, st::button), w->devicePixelRatioF()));
		row->addWidget(picture, 0, Qt::AlignTop);
		const auto lines = new QVBoxLayout();
		lines->setSpacing(st::line);
		lines->addWidget(ChatHide::personal(new Elided(name, u"name"_q)));
		if (const auto from = str(contact(str(app, "peer_id")), "title"); !from.isEmpty()) {
			lines->addWidget(ChatHide::personal(new Elided(tr("From %1").arg(from), u"meta"_q)));
		}
		if (linked && translation.state.contains(u"apps"_q) && !withoutAi(app)) {
			const auto part = new QWidget();
			part->setObjectName(u"translateAppPart"_q);
			part->setProperty("chat", u"app:%1:"_q.arg(key));
			const auto both = new QVBoxLayout(part);
			both->setContentsMargins(0, 0, 0, 0);
			both->setSpacing(st::line);
			const auto all = new QCheckBox(tr("Translate all chats"));
			all->setObjectName(u"translateApp-"_q + key);
			all->setChecked(translatesApp(key));
			connect(all, &QCheckBox::clicked, popup, [=, this](bool on) { leave([=, this] { translateApp(app, on); }); });
			both->addWidget(all);
			both->addWidget(label(tr("What others write there is shown in %1.").arg(fullLanguage(readingLanguage())), u"meta"_q, true));
			lines->addWidget(part);
		}
		row->addLayout(lines, 1);
		const auto change = button(linked ? tr("Unlink") : tr("Link"), u"linkApp-"_q + key);
		change->setAutoDefault(false);
		change->setAccessibleName(linked ? tr("Unlink %1").arg(name) : tr("Link %1").arg(name));
		connect(change, &QPushButton::clicked, popup, [=, this] { leave([=, this] { linkApp(app); }); });
		row->addWidget(change, 0, Qt::AlignTop);
		box->addLayout(row);
	}
	if (const auto can = std::unique_ptr<QPushButton>(scanButton())) {
		const auto scan = button(tr("Scan QR code"), u"scanApp"_q);
		scan->setAutoDefault(false);
		connect(scan, &QPushButton::clicked, popup, [=, this] { leave([this] { scanCode(); }); });
		box->addWidget(scan, 0, Qt::AlignLeft);
	}
	popup->show();
}
