#include "ChatRows.h"
#include "ChatWindowState.h"

#include <QtWidgets/QApplication>
#include <QtWidgets/QMenu>

#include <algorithm>

// Doing one thing with several chats or folders of the list.
using namespace ChatUi;

namespace {

constexpr auto kBack = 8; // How many deleted folders the library can bring back.

bool isFolder(const QString &ref) {
	return ref.startsWith(u"folder:"_q);
}

}

void ChatWindow::State::buildChosen(QVBoxLayout *left) {
	chosen.bar = panel(u"composerBar"_q);
	const auto box = new QVBoxLayout(chosen.bar);
	box->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	box->setSpacing(0);
	const auto top = new QHBoxLayout();
	chosen.count = label({}, u"name"_q);
	chosen.count->setObjectName(u"chosenCount"_q);
	top->addWidget(chosen.count, 1);
	top->addWidget(control(u"stopChoosing"_q, tr("Cancel"), [this] { stopChoosing(); }));
	box->addLayout(top);
	const auto line = new QHBoxLayout();
	const auto add = [&](const QString &name, const QString &text, const QString &icon, std::function<void()> run) {
		const auto result = iconButton(name, text, icon);
		connect(result, &QPushButton::clicked, this, std::move(run));
		line->addWidget(result);
		return result;
	};
	chosen.folder = add(u"folderChosen"_q, tr("Add to folder"), u"folder"_q, [this] { addToFolder(chosen.refs); });
	chosen.pin = add(u"pinChosen"_q, {}, u"pinned"_q, [this] { pinChosen(); });
	chosen.mute = add(u"muteChosen"_q, {}, u"mute"_q, [this] { muteChosen(); });
	chosen.read = add(u"readChosen"_q, tr("Mark as read"), u"ticks"_q, [this] { readChosen(); });
	chosen.archive = add(u"archiveChosen"_q, {}, u"archive"_q, [this] { archiveChosen(); });
	chosen.remove = add(u"deleteChosen"_q, tr("Delete"), u"delete"_q, [this] { deleteChosen(); });
	// These two fill their whole picture, the others don’t.
	for (const auto each : { chosen.mute, chosen.archive }) each->setIconSize({ st::title, st::title });
	line->addStretch();
	box->addLayout(line);
	chosen.bar->hide();
	left->addWidget(chosen.bar);
}

bool ChatWindow::State::canPin(const QString &ref) const {
	if (isFolder(ref)) return !folder(ref.mid(7)).isEmpty();
	const auto data = row(ref);
	return !data.isEmpty() && ref != u"you" && str(data, "state") != u"invited" && !pending(data);
}

bool ChatWindow::State::unreadChat(const QString &ref) const {
	const auto data = row(ref);
	return flag(data, "unread") || data[u"unread_count"].toInt() > 0;
}

void ChatWindow::State::choose(const QString &ref) {
	if (!chosen.refs.removeOne(ref)) chosen.refs.append(ref);
	refreshList();
}

void ChatWindow::State::stopChoosing() {
	if (chosen.refs.isEmpty()) return;
	chosen.refs.clear();
	refreshList();
}

bool ChatWindow::State::chooses(const QString &ref) {
	if (chosen.refs.isEmpty() && !(QApplication::keyboardModifiers() & Qt::ControlModifier)) return false;
	choose(ref);
	return true;
}

void ChatWindow::State::refreshChosen() {
	const auto &refs = chosen.refs;
	chosen.bar->setVisible(online && !refs.isEmpty());
	if (refs.isEmpty()) return;
	const auto folders = std::ranges::count_if(refs, isFolder);
	const auto chats = !folders;
	const auto say = [&](QPushButton *button, const QString &text) {
		button->setAccessibleName(text);
		button->setToolTip(text);
	};
	chosen.count->setText(tr("%1 selected").arg(refs.size()));
	say(chosen.pin, std::ranges::all_of(refs, [this](const QString &ref) { return kept.pins.contains(ref); }) ? tr("Unpin") : tr("Pin to top"));
	say(chosen.mute, std::ranges::all_of(refs, [this](const QString &ref) { return muted(ref); }) ? tr("Unmute") : tr("Mute"));
	say(chosen.archive, std::ranges::all_of(refs, [this](const QString &ref) { return kept.archived.contains(ref); }) ? tr("Unarchive") : tr("Archive"));
	chosen.folder->setVisible(chats && supportsFolders);
	chosen.mute->setVisible(chats);
	chosen.archive->setVisible(chats);
	chosen.read->setVisible(chats && std::ranges::any_of(refs, [this](const QString &ref) { return unreadChat(ref); }));
	chosen.remove->setVisible(chats ? std::ranges::all_of(refs, [this](const QString &ref) { return deletable(ref); })
		: folders == refs.size() && (nestedFolders || folders == 1));
}

// The same as the bar, in words.
void ChatWindow::State::chosenMenu(QPoint position) {
	const auto menu = new QMenu(w);
	menu->setObjectName(u"chosenMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	for (const auto each : { chosen.folder, chosen.pin, chosen.mute, chosen.read, chosen.archive, chosen.remove }) {
		if (each->isHidden()) continue;
		const auto more = each == chosen.folder || each == chosen.remove;
		menu->addAction(more ? each->accessibleName() + u"…"_q : each->accessibleName(), each, [=] { each->click(); });
	}
	menu->popup(position);
}

void ChatWindow::State::pinChosen() {
	const auto refs = std::exchange(chosen.refs, {});
	auto fresh = refs;
	fresh.removeIf([this](const QString &ref) { return kept.pins.contains(ref); });
	if (fresh.isEmpty()) kept.pins.removeIf([&](const QString &ref) { return refs.contains(ref); });
	else kept.pins = fresh + kept.pins;
	saveKept();
	refreshList();
}

void ChatWindow::State::muteChosen() {
	const auto refs = chosen.refs;
	if (!std::ranges::all_of(refs, [this](const QString &ref) { return muted(ref); })) {
		return muteAt(chosen.mute, refs, [this] { stopChoosing(); });
	}
	for (const auto &ref : refs) setMuted(ref, false);
	stopChoosing();
}

void ChatWindow::State::readChosen() {
	const auto refs = std::exchange(chosen.refs, {});
	for (const auto &ref : refs) if (unreadChat(ref)) readAlert(Alert{ 0, ref });
	refreshList();
}

void ChatWindow::State::archiveChosen() {
	const auto refs = std::exchange(chosen.refs, {});
	const auto before = kept.archived;
	const auto on = !std::ranges::all_of(refs, [&](const QString &ref) { return before.contains(ref); });
	for (const auto &ref : refs) {
		if (on) kept.archived.insert(ref);
		else kept.archived.remove(ref);
	}
	saveKept();
	refreshList();
	const auto count = int(refs.size());
	offer(on ? (count == 1 ? tr("1 chat archived") : tr("%1 chats archived").arg(count))
		: count == 1 ? tr("1 chat unarchived") : tr("%1 chats unarchived").arg(count), tr("Undo"), [=, this] {
		for (const auto &ref : refs) {
			if (before.contains(ref)) kept.archived.insert(ref);
			else kept.archived.remove(ref);
		}
		saveKept();
		refreshList();
	});
}

void ChatWindow::State::deleteChosen() {
	const auto refs = chosen.refs;
	if (refs.isEmpty()) return;
	const auto count = int(refs.size());
	if (isFolder(refs.first())) {
		if (count == 1) {
			stopChoosing();
			return deleteFolder(refs.first().mid(7));
		}
		const auto holds = std::ranges::any_of(folderState[u"folders"_q].toArray(), [&](const QJsonValue &folder) {
			return refs.contains(u"folder:"_q + folder[u"parent_id"].toString()) && !refs.contains(u"folder:"_q + folder[u"id"].toString());
		});
		if (!confirm(tr("Delete %1 folders?").arg(count), holds ? tr("Their chats and the other folders in them won’t be deleted.")
			: tr("Their chats won’t be deleted."), tr("Delete"))) return;
		stopChoosing();
		finishFolder();
		while (refs.contains(u"folder:"_q + currentFolder)) currentFolder = outOf(currentFolder);
		auto actions = QJsonArray(), back = QJsonArray();
		for (const auto &ref : refs) {
			actions.append(QJsonObject{ { u"op"_q, u"delete"_q }, { u"folder_id"_q, ref.mid(7) } });
			back.prepend(QJsonObject{ { u"op"_q, u"restore"_q }, { u"folder_id"_q, ref.mid(7) } });
		}
		return applyFolders(actions, [=, this] {
			const auto gone = [=, this] {
				kept.pins.removeIf([&](const QString &ref) { return refs.contains(ref) && folder(ref.mid(7)).isEmpty(); });
				saveKept();
			};
			if (count <= kBack) return offer(tr("%1 folders deleted").arg(count), tr("Undo"), [=, this] { applyFolders(back); }, gone);
			notify(tr("%1 folders deleted").arg(count));
			gone();
		});
	}
	if (count == 1) {
		stopChoosing();
		return deleteChat(refs.first());
	}
	const auto people = std::ranges::any_of(refs, [this](const QString &ref) { return !ref.startsWith(u"group:"_q) && !linkedRef(ref); });
	const auto text = (people ? tr("The messages are deleted on your devices. The others keep their copies, and anything you sent that is still waiting to go won’t be sent.")
			: tr("The messages are deleted on your devices. The others keep their copies."))
		+ u"\n\n"_q + tr("A chat comes back when somebody writes.");
	if (!confirm(tr("Delete %1 chats?").arg(count), text, tr("Delete"))) return;
	stopChoosing();
	for (const auto &ref : refs) forgetChat(ref);
}
