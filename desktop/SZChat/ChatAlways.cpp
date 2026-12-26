// Chats that go on notifying while their folder is muted.
#include "ChatFind.h"
#include "ChatRows.h"
#include "ChatWindowState.h"

#include <QtCore/QTimer>
#include <QtGui/QFontMetrics>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QDialog>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMenu>

#include <algorithm>
#include <memory>
#include <optional>

using namespace ChatUi;

namespace {

constexpr auto kSettle = 3000; // By then the library has told what became of it.
constexpr auto kListHeight = 320;

}

// Whether a chat can be told to. Not one that isn’t a chat yet, and not one that only this device mutes.
bool ChatWindow::State::canAlways(const QString &ref) const {
	const auto data = row(ref);
	return folderMute && data.contains(u"muted"_q) && sharesMute(ref)
		&& (ref.startsWith(u"group:"_q) ? str(data, "state") != u"invited" : !pending(data));
}

// The folder it would go on notifying in spite of: the one that mutes it, or else one that it is in. Nothing if there is none.
QString ChatWindow::State::alwaysFolder(const QString &ref) const {
	if (!canAlways(ref)) return {};
	if (const auto name = str(folder(str(row(ref), "folder_muted")), "name"); !name.isEmpty()) return name;
	if (!alwaysAhead) return {};
	auto result = QString();
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto data = value.toObject();
		if (!data[u"chat_ids"_q].toArray().contains(ref)) continue;
		if (const auto outer = str(folder(str(data, "muted_in")), "name"); !outer.isEmpty()) return outer;
		if (flag(data, "muted")) return str(data, "name");
		if (result.isEmpty()) result = str(data, "name");
	}
	return result;
}

void ChatWindow::State::setAlways(const QString &ref, bool on, std::function<void(bool)> done) {
	const auto failed = [=, this] {
		notify(tr("Couldn’t change this. Try again."));
		if (done) done(false);
	};
	if (!online) return failed();
	if (kept.muted.remove(ref)) saveKept(); // It would be muted again with the next start.
	auto fields = QJsonObject{ { u"conversation_id"_q, ref }, { u"muted"_q, false } };
	if (!on) fields.insert(u"with_folder"_q, true);
	else if (alwaysAhead) fields.insert(u"always_notify"_q, true);
	askQuietly(u"set_muted"_q, fields, [=](bool ok, QJsonObject) {
		if (!ok) return failed();
		if (done) done(true);
	});
}

void ChatWindow::State::alwaysMenu(QMenu *menu, const QString &ref) {
	const auto name = alwaysFolder(ref);
	if (name.isEmpty()) return;
	const auto on = flag(row(ref), "always_notify");
	const auto choice = menu->addAction(tr("Always notify"), this, [=, this] { setAlways(ref, !on); });
	choice->setObjectName(u"alwaysNotify"_q);
	choice->setCheckable(true);
	choice->setChecked(on);
	// An entry like the others, so that the menu itself puts it under the words. How far in they stand differs from system to system.
	auto font = menu->font();
	font.setPixelSize(st::small);
	const auto metrics = QFontMetrics(font);
	const auto room = std::max(st::sideMin / 3, st::sideMin - metrics.horizontalAdvance(tr("Even when “%1” is muted").arg(QString())));
	const auto shown = metrics.elidedText(name, Qt::ElideRight, room).replace(u'&', u"&&"_q);
	const auto note = menu->addAction(tr("Even when “%1” is muted").arg(shown));
	note->setObjectName(u"alwaysNote"_q);
	note->setFont(font);
	note->setEnabled(false);
	menu->setProperty("noted", true);
}

// The same on the chat’s page.
void ChatWindow::State::addAlways(QVBoxLayout *box, const QString &ref) {
	const auto view = new QWidget();
	const auto line = new QVBoxLayout(view);
	line->setContentsMargins(0, 0, 0, 0);
	line->setSpacing(st::line);
	const auto check = settingCheck(line, u"infoAlways"_q, tr("Always notify"), false);
	const auto note = ChatHide::personal(label({}, u"meta"_q, true));
	note->setObjectName(u"infoAlwaysNote"_q);
	line->addWidget(note);
	box->addWidget(view);
	// What was clicked is shown until the list tells the same.
	const auto wanted = std::make_shared<std::optional<bool>>();
	info.always = [=, this, guard = QPointer<QWidget>(view)] {
		if (!guard) return;
		const auto name = info.mute && info.mute->isHidden() ? QString() : alwaysFolder(ref);
		const auto on = flag(row(ref), "always_notify");
		if (*wanted == on) wanted->reset();
		const QSignalBlocker quiet(check);
		check->setChecked(wanted->value_or(on));
		if (!name.isEmpty()) note->setText(tr("Even when “%1” is muted").arg(name));
		view->setVisible(!name.isEmpty());
	};
	connect(check, &QCheckBox::toggled, check, [=, this, guard = QPointer<QWidget>(view)](bool on) {
		*wanted = on;
		const auto settle = [=, this] {
			if (!guard) return;
			wanted->reset();
			if (info.always) info.always();
		};
		setAlways(ref, on, [=](bool ok) {
			if (!guard) return;
			if (ok) QTimer::singleShot(kSettle, guard, settle);
			else settle();
		});
	});
	info.always();
}

// Before a folder is muted: which of its chats are to go on. `position` is where its menu was, which comes back afterwards.
void ChatWindow::State::alwaysChats(const QString &key, QPoint position) {
	if (dialogOpen() || !online || folder(key).isEmpty()) return;
	const auto popup = new QDialog(below());
	opened(popup);
	popup->setObjectName(u"alwaysChats"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setWindowTitle(tr("Chats that always notify"));
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(label(tr("Chats that always notify"), u"title"_q, true));
	box->addWidget(ChatHide::personal(label(tr("Even when “%1” is muted.").arg(str(folder(key), "name")), u"meta"_q, true)));
	const auto list = new QListWidget();
	list->setObjectName(u"alwaysList"_q);
	list->setMinimumHeight(kListHeight);
	list->setUniformItemSizes(true);
	for (const auto &ref : alwaysRefs(key)) {
		const auto item = new QListWidgetItem(legible(str(row(ref), "title")), list);
		item->setData(Qt::UserRole, ref);
		item->setFlags(Qt::ItemIsEnabled | Qt::ItemIsUserCheckable);
		item->setCheckState(flag(row(ref), "always_notify") ? Qt::Checked : Qt::Unchecked);
	}
	box->addWidget(list, 1);
	const auto search = ListSearch::above(list, box);
	connect(list, &QListWidget::itemChanged, popup, [=, this](QListWidgetItem *item) {
		const auto ref = item->data(Qt::UserRole).toString();
		const auto on = item->checkState() == Qt::Checked;
		setAlways(ref, on, [=, guard = QPointer<QListWidget>(list)](bool ok) {
			if (ok || !guard) return;
			const QSignalBlocker quiet(guard);
			for (auto i = 0; i != guard->count(); ++i) {
				const auto one = guard->item(i);
				if (one->data(Qt::UserRole).toString() == ref) one->setCheckState(on ? Qt::Unchecked : Qt::Checked);
			}
			guard->viewport()->update();
		});
	});
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	foot->addWidget(control(u"alwaysDone"_q, tr("Done"), [popup] { popup->accept(); }, true));
	box->addLayout(foot);
	connect(popup, &QDialog::accepted, this, [=, this] {
		QTimer::singleShot(0, this, [=, this] {
			if (!online || folder(key).isEmpty()) return;
			const auto menu = new QMenu(w);
			menu->setObjectName(u"muteMenu"_q);
			menu->setAttribute(Qt::WA_DeleteOnClose);
			folderTimes(menu, key, position);
			menu->popup(position);
		});
	});
	popup->show();
	search->setFocus();
}
