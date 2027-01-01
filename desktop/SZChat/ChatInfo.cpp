#include "ChatPictures.h"
#include "ChatPreview.h"
#include "ChatRows.h"
#include "ChatWindowState.h"

#include <QtWidgets/QListWidget>
#include <QtWidgets/QMenu>

using namespace ChatUi;

namespace {

constexpr auto kPicture = 132;
constexpr auto kMember = Qt::UserRole + 40; // What the library says about them. Clear of the roles of ListSearch.

QHBoxLayout *centered(QVBoxLayout *box) {
	const auto row = new QHBoxLayout();
	row->setSpacing(st::gap);
	row->setAlignment(Qt::AlignCenter);
	box->addLayout(row);
	return row;
}

QLabel *line(QVBoxLayout *box, const QString &text, const QString &kind) {
	const auto result = label(text, kind, true);
	result->setAlignment(Qt::AlignCenter);
	box->addWidget(result);
	return result;
}

}

// The page behind the picture of a friend, a group or a channel. The chat or page it was opened over stays as it is below.
void ChatWindow::State::buildInfo() {
	info.page = panel();
	info.page->setObjectName(u"infoPage"_q);
	pages->addWidget(info.page);
	const auto box = new QVBoxLayout(info.page);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	header->setFixedHeight(st::header);
	const auto top = new QHBoxLayout(header);
	top->setContentsMargins(st::gap, 0, st::inset, 0);
	const auto back = iconButton(u"infoBack"_q, tr("Back"), u"back"_q);
	connect(back, &QPushButton::clicked, this, &State::closeInfo);
	top->addWidget(back);
	info.title = label({}, u"title"_q);
	top->addWidget(info.title, 1);
	box->addWidget(header);
	const auto across = new QHBoxLayout();
	across->setContentsMargins(st::margin, st::margin, st::margin, st::inset);
	const auto column = new QWidget();
	column->setMaximumWidth(st::columnWidth);
	info.box = new QVBoxLayout(column);
	info.box->setContentsMargins(0, 0, 0, 0);
	info.box->setSpacing(0);
	across->addStretch(1);
	across->addWidget(column, 1000);
	across->addStretch(1);
	box->addLayout(across, 1);
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		focusAlerts();
		watchVisible();
		if (pages->currentWidget() == info.page) return;
		stop(info.token);
		stop(info.preview);
		info.ref.clear();
		info.update = info.translate = {};
		info.always = {};
		clear(info.box);
	});
}

void ChatWindow::State::closeInfo() {
	if (pages->currentWidget() != info.page) return;
	pages->setCurrentWidget(info.from ? info.from.data() : welcomePage);
	if (pages->currentWidget() == thread && composerBar->isVisible()) composer->setFocus();
}

void ChatWindow::State::openChat(const QString &ref) {
	const auto isGroup = ref.startsWith(u"group:"_q);
	const auto live = row(ref);
	if (!live.isEmpty()) open(isGroup ? ref.mid(6) : ref, isGroup, live);
}

// What a click on the picture of a chat, a folder or a channel opens.
void ChatWindow::State::openInfo(const QString &ref) {
	if (!online || dialog) return;
	const auto key = ref.section(u':', 1);
	const auto folder = ref.startsWith(u"folder:"_q);
	const auto isChannel = ref.startsWith(u"channel:"_q);
	const auto isGroup = ref.startsWith(u"group:"_q);
	if (folder) return manageFolders({}, key);
	const auto isPerson = !isGroup && !isChannel && !flag(row(ref), "group") && (ref != openRef() || !flag(conversation, "group"));
	// Oneself, people in a linked app and those who haven’t answered yet have less to show.
	const auto isFriend = isPerson && ref != u"you" && !linkedRef(ref) && !ref.startsWith(u"request:"_q)
		&& !contact(ref).isEmpty() && !pending(contact(ref));
	if (isPerson && !isFriend) return showPerson({}, ref);
	if (pages->currentWidget() != info.page) info.from = pages->currentWidget();
	else if (info.ref == ref) return;
	stopVoice(true);
	stop(info.token);
	stop(info.preview);
	info.ref = ref;
	info.update = info.translate = {};
	info.always = {};
	clear(info.box);
	const auto content = new QWidget();
	const auto box = new QVBoxLayout(content);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::gap);
	info.box->addWidget(content);
	info.title->setText(isChannel ? tr("Channel info") : isFriend ? tr("Contact info") : tr("Group info"));
	if (isChannel) channelInfo(box, ref);
	else if (isFriend) friendInfo(box, ref);
	else groupInfo(box, ref);
	pages->setCurrentWidget(info.page);
	info.page->setFocus();
}

void ChatWindow::State::channelInfo(QVBoxLayout *box, const QString &ref) {
	auto name = str(row(ref), "title");
	if (name.isEmpty()) name = title->text();
	const auto picture = new Avatar({}, name, kPicture);
	picture->setApp(u"!channel"_q, name, true);
	box->addWidget(picture, 0, Qt::AlignCenter);
	ChatHide::personal(line(box, name, u"heading"_q));
	const auto choices = centered(box);
	choices->addWidget(control(u"infoMessage"_q, tr("Message"), [=, this] { openChat(ref); }, true));
	addMute(choices);
	addDelete(choices);
	choices->addWidget(control(u"infoRemove"_q, tr("Remove from chats…"), [=, this] { removeChannel(ref); }));
	addMuteWords(box);
	box->addStretch();
}

void ChatWindow::State::addMute(QHBoxLayout *choices) {
	info.mute = control(u"infoMute"_q, muted(info.ref) ? tr("Unmute") : tr("Mute"),
		[this] {
			if (muted(info.ref)) setMuted(info.ref, false);
			else muteAt(info.mute, { info.ref });
		});
	choices->addWidget(info.mute);
}

// Below the buttons, so that none of them moves away when it comes.
void ChatWindow::State::addMuteWords(QVBoxLayout *box) {
	info.quiet = label(muteWords(info.ref), u"meta"_q, true);
	info.quiet->setObjectName(u"infoQuiet"_q);
	info.quiet->setAlignment(Qt::AlignCenter);
	info.quiet->setVisible(!info.quiet->text().isEmpty());
	box->addWidget(info.quiet);
	addAlways(box, info.ref);
}

void ChatWindow::State::addDelete(QHBoxLayout *choices) {
	if (!deletable(info.ref)) return;
	choices->addWidget(control(u"infoDelete"_q, tr("Delete chat…"), [this] { deleteChat(info.ref); }));
}

void ChatWindow::State::groupInfo(QVBoxLayout *box, const QString &ref) {
	const auto linked = !ref.startsWith(u"group:"_q);
	const auto key = linked ? ref : ref.mid(6);
	const auto here = ref == openRef() && !conversation.isEmpty();
	const auto name = [this] { return str(info.data, "title"); };
	const auto picture = new Avatar({}, {}, kPicture);
	const auto change = new PictureButton(picture, tr("Change picture"));
	change->setObjectName(u"groupPicture"_q);
	box->addWidget(change, 0, Qt::AlignCenter);
	const auto heading = ChatHide::personal(line(box, {}, u"heading"_q));
	if (const auto tags = chatTagsButton(ref)) box->addWidget(tags, 0, Qt::AlignCenter);
	const auto summary = line(box, {}, u"meta"_q);
	const auto choices = centered(box);
	const auto message = control(u"infoMessage"_q, tr("Message"), [=, this] { openChat(ref); }, true);
	choices->addWidget(message);
	addMute(choices);
	addMuteWords(box);

	const auto apply = [=, this](const QString &field, const QJsonValue &value, std::function<void(bool)> done) {
		askQuietly(u"change_group"_q, {{ u"group_id"_q, key }, { field, value }}, [=](bool ok, QJsonObject) { done(ok); });
	};
	const auto anew = [=, this] {
		if (dialog) return;
		const auto now = obj(info.data, "avatar");
		changePicture(w, {
			.name = name(),
			.group = true,
			.own = str(now, "kind") == u"image",
			.face = [=](int size) { return new Avatar(now, name(), size); },
			.set = [=](const QJsonObject &value, std::function<void(bool)> done) { apply(u"picture"_q, value, std::move(done)); },
		});
	};
	const auto photo = [this] {
		const auto now = obj(info.data, "avatar");
		return str(now, "kind") == u"image" ? str(now, "path") : QString();
	};
	const auto changes = [=, this] {
		return changesGroups && !linked && info.data[u"features"].toArray().contains(u"picture"_q);
	};
	connect(change, &QAbstractButton::clicked, this, [=, this] {
		if (photo().isEmpty() || change->onSign()) {
			if (changes()) anew();
			return;
		}
		auto choices = QList<ChatPreview::Choice>();
		if (changes()) choices.append({ u"changePhoto"_q, tr("Change picture…"), [=, this](QDialog *over, const QString &) {
			over->close();
			QTimer::singleShot(0, this, anew);
		} });
		if (!ChatPreview::show(w, photo(), name(), {}, choices)) notify(tr("Couldn’t open this picture."));
	});
	const auto editing = new QWidget();
	const auto fields = new QHBoxLayout(editing);
	fields->setContentsMargins(0, 0, 0, 0);
	const auto field = new QLineEdit();
	field->setObjectName(u"newGroupName"_q);
	field->setPlaceholderText(tr("Group name"));
	field->setAccessibleName(tr("Group name"));
	field->setMaxLength(80);
	fields->addWidget(field, 1);
	const auto save = control(u"saveGroupName"_q, tr("Save"), [=, this] {
		const auto said = field->text().trimmed();
		if (said.isEmpty()) return;
		if (said == name()) return editing->hide();
		send(u"change_group"_q, {{ u"group_id"_q, key }, { u"title"_q, said }}, [guard = QPointer<QWidget>(editing)](bool ok, QJsonObject) {
			if (ok && guard) guard->hide();
		});
	}, true);
	connect(field, &QLineEdit::textChanged, save, [=] { save->setEnabled(!field->text().trimmed().isEmpty()); });
	connect(field, &QLineEdit::returnPressed, save, &QPushButton::click);
	fields->addWidget(save);
	editing->hide();
	const auto rename = control(u"renameGroup"_q, tr("Rename group"), [=] {
		editing->setVisible(editing->isHidden());
		field->setText(name());
		field->selectAll();
		field->setFocus();
	});
	choices->addWidget(rename);
	const auto going = centered(box);
	const auto leave = control(u"leaveGroup"_q, {}, [this] { leaveGroup(info.data); });
	leave->hide();
	going->addWidget(leave);
	addDelete(going);
	box->addWidget(editing);
	addTranslate(box, ref);
	// Why something isn’t offered here.
	const auto reasons = line(box, {}, u"meta"_q);
	reasons->setObjectName(u"groupNotes"_q);
	reasons->hide();
	const auto add = control(u"addPeople"_q, tr("Add people…"), [this] { addPeople(info.data); });
	add->hide();
	box->addWidget(add, 0, Qt::AlignCenter);

	const auto fill = linked ? std::function<void(QJsonObject)>() : groupMembers(box, key);
	info.update = [=, this](const QJsonObject &data) {
		info.data = data;
		const auto title = str(data, "title");
		picture->setPerson(obj(data, "avatar"), title);
		const auto from = obj(data, "app");
		picture->setApp(str(from, "source"), str(from, "name"));
		heading->setText(legible(title));
		if (!linked) summary->setText(groupHeadline(data));
		const auto features = linked ? QJsonArray() : data[u"features"].toArray();
		const auto offered = changesGroups ? features : QJsonArray();
		change->setAccessibleName(photo().isEmpty() ? tr("Change picture") : tr("Show picture"));
		change->setChange(offered.contains(u"picture"_q), palette, !photo().isEmpty());
		rename->setVisible(offered.contains(u"rename"_q));
		if (rename->isHidden()) editing->hide();
		const auto why = str(data, "unavailable_reason");
		const auto over = !linked && (why == u"left" || why == u"removed" || why == u"ended");
		if (info.mute) info.mute->setVisible(!over);
		if (info.always) info.always();
		message->setText(over ? tr("Open chat") : tr("Message")); // Nobody can write there any more.
		message->setAccessibleName(message->text());
		const auto last = features.contains(u"leave"_q) ? obj(data, "leave") : QJsonObject();
		leave->setText(str(last, "label"));
		leave->setAccessibleName(leave->text());
		leave->setVisible(!leave->text().isEmpty());
		add->setVisible(features.contains(u"add"_q));
		auto notes = QStringList();
		if (!linked) for (const auto key : { "notice", "members_note", "files_note" }) {
			if (const auto text = str(data, key); !text.isEmpty() && !notes.contains(text)) notes.push_back(text);
		}
		reasons->setText(notes.join(u'\n'));
		reasons->setVisible(!notes.isEmpty());
		if (fill && data.contains(u"members"_q)) fill(data);
		if (!linked && info.translate) info.translate(obj(data, "translate"));
	};
	if (linked) {
		auto data = row(ref);
		if (here && data.isEmpty()) data = obj(conversation, "header");
		if (here && !conversation.contains(u"member_count"_q)) summary->setText(underName);
		info.update(data);
		chatMembers(box, ref, summary);
	} else {
		info.update(here ? conversation : row(ref));
		info.token = host->subscribe(u"group_conversation"_q, {{ u"group_id"_q, key }});
	}
}

// Fills the list with each new state of the group. It is left alone while nobody changed.
std::function<void(QJsonObject)> ChatWindow::State::groupMembers(QVBoxLayout *box, const QString &key) {
	const auto note = label(tr("Only you and the creator are shown."), u"meta"_q, true);
	note->setAlignment(Qt::AlignCenter);
	note->hide();
	box->addWidget(note);
	const auto roster = new QListWidget();
	roster->setObjectName(u"memberList"_q);
	box->addWidget(roster, 1);
	const auto profile = [=, this](QListWidgetItem *item) {
		const auto member = item->data(Qt::UserRole).toString();
		if (!member.isEmpty()) showPerson(member, u"group:"_q + key, item->data(kMember).toJsonObject());
	};
	roster->setContextMenuPolicy(Qt::CustomContextMenu);
	connect(roster, &QWidget::customContextMenuRequested, roster, [=, this](QPoint position) {
		const auto item = roster->itemAt(position);
		const auto member = item ? item->data(kMember).toJsonObject() : QJsonObject();
		if (!flag(member, "can_remove")) return;
		const auto menu = new QMenu(roster);
		menu->setObjectName(u"memberMenu"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		menu->addAction(tr("Remove from group…"), this, [=, this] { removeMember(key, member); });
		menu->popup(roster->viewport()->mapToGlobal(position));
	});
	connect(roster, &QListWidget::itemClicked, roster, profile);
	connect(roster, &QListWidget::itemActivated, roster, profile);
	const auto more = button(tr("Load more"), u"group_members"_q);
	more->hide();
	box->addWidget(more);
	// Those who left are counted, but not shown.
	const auto had = std::make_shared<int>(0);
	const auto append = [=](const QJsonObject &page, bool guest) {
		for (const auto value : page[u"members"].toArray()) {
			const auto member = value.toObject();
			++*had;
			if (flag(member, "left")) continue;
			if (guest && !flag(member, "creator") && !flag(member, "self")) continue;
			const auto role = flag(member, "creator") ? tr("Creator")
				: flag(member, "declined") ? tr("Declined")
				: flag(member, "joined") ? tr("Joined")
				: flag(member, "needs_update") ? tr("Needs to update SZ Chat first") : tr("Invited");
			const auto item = new QListWidgetItem(str(member, "name") + u" · "_q + role, roster);
			if (!flag(member, "self")) item->setData(Qt::UserRole, str(member, "conversation_id"));
			item->setData(kMember, member);
		}
		more->setVisible(!guest && flag(page, "has_more_members"));
	};
	const auto search = ListSearch::above(roster, box, tr("Find members"));
	search->loadMore = [=] {
		if (!more->isHidden() && more->isEnabled()) more->click();
	};
	connect(more, &QPushButton::clicked, roster, [=, this] {
		const auto offset = *had;
		more->setEnabled(false);
		send(u"group_members"_q, {{ u"group_id"_q, key }, { u"offset"_q, offset }},
			[=, guard = QPointer<QListWidget>(roster)](bool ok, QJsonObject page) {
				if (!guard) return;
				more->setEnabled(true);
				if (!ok || page[u"member_offset"].toInt(-1) != *had) return;
				append(page, false);
				search->refresh();
			});
	});
	return [=, shown = std::make_shared<QJsonArray>()](const QJsonObject &data) {
		const auto people = data[u"members"].toArray();
		if (*shown == people) return;
		*shown = people;
		const auto guest = str(data, "distribution") == u"owner" && !flag(data, "is_creator");
		note->setVisible(guest && str(data, "notice").isEmpty());
		roster->clear();
		*had = 0;
		append(data, guest);
		if (!guest) search->expect(data[u"member_count"].toInt());
		search->refresh();
	};
}
