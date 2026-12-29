#include "ChatPreview.h"
#include "ChatPictures.h"
#include "ChatRows.h"
#include "ChatWindowState.h"
#include "MacUpdate.h"
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
#include "WinApp.h"
#endif

#include <QtWidgets/QCheckBox>
#include <QtWidgets/QListWidget>

using namespace ChatUi;

void ChatWindow::State::showProfile() {
	profilePage = panel();
	pages->addWidget(profilePage);
	const auto column = new QVBoxLayout(profilePage);
	column->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	const auto top = new QHBoxLayout();
	const auto back = iconButton(u"closeProfile"_q, tr("Back"), u"back"_q);
	connect(back, &QPushButton::clicked, this, [this] { if (!backToSettings()) closeConversation(); });
	top->addWidget(back);
	top->addWidget(label(tr("My profile"), u"title"_q));
	top->addStretch();
	notificationsButton = iconButton(u"notificationSettings"_q, tr("Notifications and sounds"), u"notifications"_q);
	connect(notificationsButton, &QPushButton::clicked, this, &State::notificationSettings);
	notificationsButton->hide();
	top->addWidget(notificationsButton);
#if defined(SZCHAT_MAC_UPDATES) || defined(SZCHAT_WIN_UPDATES)
	const auto update = button(tr("Check for updates"), u"appUpdate"_q, {});
	top->addWidget(update);
#endif
	column->addLayout(top);
#if defined(SZCHAT_MAC_UPDATES) || defined(SZCHAT_WIN_UPDATES)
	// Only now does the button know its window, which gets a menu item for it on the Mac.
	StartMacUpdates(update, [this](const QString &prompt) {
		const auto busy = [this] { return ringing || !currentCall.isEmpty() || waitingForDial; };
		if (busy()) {
			notify(tr("Finish the call before restarting."));
			return false;
		}
		for (const auto &draft : std::as_const(drafts)) {
			if (draft.sending) {
				notify(tr("A message is still being sent. Try again in a moment."));
				return false;
			}
		}
		if (assistantComposer && !assistantComposer->toPlainText().isEmpty()) {
			notify(tr("Send or clear your message to the assistant before restarting."));
			return false;
		}
		return confirm(tr("Update SZ Chat"), prompt, tr("Restart")) && !busy();
	}, [this](const QString &message) { notify(message); });
#endif
	column->addStretch();
	const auto card = panel(u"card"_q);
	card->setMaximumWidth(st::columnWidth);
	card->setMinimumWidth(st::sideWidth);
	const auto info = new QVBoxLayout(card);
	info->setSpacing(st::gap);
	profileAvatar = new Avatar({}, tr("Me"), st::largeAvatar);
	own.change = new PictureButton(profileAvatar, tr("Change picture"));
	own.change->setObjectName(u"ownPicture"_q);
	connect(own.change, &QAbstractButton::clicked, this, [this] {
		if (ownPhoto.isEmpty() || own.change->onSign()) return changeOwnPicture();
		const auto anew = ChatPreview::Choice{ u"changePhoto"_q, tr("Change picture"), [this](QDialog *over, const QString &) {
			over->close();
			QTimer::singleShot(0, this, [this] { changeOwnPicture(); });
		} };
		if (!ChatPreview::show(w, ownPhoto, str(obj(profileData, "name"), "value"), {}, { anew })) notify(tr("Couldn’t open this picture."));
	});
	info->addWidget(own.change, 0, Qt::AlignCenter);
	own.heading = ChatHide::personal(label({}, u"heading"_q, true));
	own.heading->setAlignment(Qt::AlignCenter);
	own.heading->hide();
	info->addWidget(own.heading);
	identity = label({}, u"meta"_q, true);
	identity->setAlignment(Qt::AlignCenter);
	info->addWidget(identity);
	idNote = label({}, u"meta"_q, true);
	idNote->setAlignment(Qt::AlignCenter);
	info->addWidget(idNote);
	buildOwnRow(info);
	own.naming = new QWidget();
	own.naming->hide();
	const auto naming = new QHBoxLayout(own.naming);
	naming->setContentsMargins(0, 0, 0, 0);
	name = new QLineEdit();
	name->setObjectName(u"name"_q);
	name->setAccessibleName(tr("Display name"));
	name->setPlaceholderText(tr("Your name"));
	name->setMaxLength(40);
	naming->addWidget(name, 1);
	const auto save = control(u"saveName"_q, tr("Save"), [this] {
		const auto value = name->text().trimmed();
		send(u"set_name"_q, {{ u"name"_q, value }}, [=, this](bool ok, QJsonObject) {
			if (ok && name->text().trimmed() == value) {
				name->setModified(false);
				own.naming->hide();
				notify(tr("Name saved"));
			}
		});
	}, true);
	naming->addWidget(save);
	connect(name, &QLineEdit::returnPressed, save, &QPushButton::click);
	info->addWidget(own.naming);
	const auto links = new QHBoxLayout();
	links->addWidget(control(u"profileAdd"_q, tr("Add friends"), [this] { addFriends(); }));
	links->addWidget(control(u"devices"_q, tr("Devices"), [this] { devicesPage(); }));
	meshButton = control(u"meshSettings"_q, tr("Settings"), [this] { meshSettings(); });
	meshButton->hide();
	links->addWidget(meshButton);
	translationSettingsButton = control(u"translationSettings"_q, tr("Translation"), [this] { translationSettings(); });
	translationSettingsButton->hide();
	links->addWidget(translationSettingsButton);
	presence.button = control(u"privacySettings"_q, {}, [this] { privacySettings(); });
	presence.button->hide();
	languagesButton = control(u"languages"_q, tr("Languages"), [this] { languagesPage(); });
	languagesButton->hide();
	links->addWidget(languagesButton);
	info->addLayout(links);
	const auto more = new QHBoxLayout();
	more->addStretch();
	filesButton = control(u"filesSettings"_q, tr("Photos and files"), [this] { filesPage(); });
	filesButton->hide();
	more->addWidget(filesButton);
	more->addWidget(presence.button);
	more->addStretch();
	info->addLayout(more);
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
	const auto start = settingCheck(info, u"startWithWindows"_q, tr("Open SZ Chat when I sign in to Windows"), WinApp::startsAtSignIn());
	connect(start, &QCheckBox::clicked, this, [](bool on) { WinApp::setStartsAtSignIn(on); });
#endif
	const auto across = new QHBoxLayout();
	across->addStretch(1);
	across->addWidget(card, 100);
	across->addStretch(1);
	column->addLayout(across);
	column->addStretch();
	column->addWidget(control(u"openNotices"_q, tr("Open-source licenses"), [this] { noticesPage(); }), 0, Qt::AlignCenter);
}

void ChatWindow::State::profile() {
	if (!online) return;
	if (profileToken.isEmpty()) {
		closeConversation();
		const auto footer = obj(inbox, "footer");
		name->setText(str(footer, "name"));
		identity->setText(str(footer, "id_label"));
		profileAvatar->setPerson(obj(footer, "avatar"), name->text());
		own.heading->setText(legible(name->text()));
		own.heading->setVisible(!name->text().isEmpty());
		pages->setCurrentWidget(profilePage);
		profileToken = host->subscribe(u"profile"_q);
		reveal(profilePage);
		own.naming->hide();
	}
}

namespace {

QString consent(bool direct, const QString &creator = {}) {
	if (direct) {
		return QObject::tr("Everyone must be friends and accept. The creator can then go offline.");
	}
	const auto who = creator.isEmpty()
		? QObject::tr("Your device forwards messages as friends join. Delivery pauses when you’re offline.")
		: u"Only %1 needs to be your friend. Their device forwards messages as people join. Delivery pauses when they’re offline."_q.arg(creator);
	return who + u'\n'
		+ QObject::tr("Members see who wrote each message. No past messages are shared.");
}

}

void ChatWindow::State::newGroup() {
	if (!online || !groups || dialog || (!currentCall.isEmpty() && !compact)) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("New group"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto title = new QLineEdit();
	title->setObjectName(u"groupName"_q);
	title->setPlaceholderText(tr("Group name"));
	title->setMaxLength(80);
	const auto naming = new QHBoxLayout();
	naming->setSpacing(st::inset);
	const auto next = std::make_shared<NextPicture>();
	const auto picture = new Avatar({}, {}, st::avatar);
	const auto change = new PictureButton(picture, tr("Choose a picture"));
	change->setObjectName(u"newGroupPicture"_q);
	change->setChange(true, palette);
	change->setVisible(changesGroups);
	next->plain = [=, this](Avatar *view) {
		const auto name = title->text().trimmed();
		view->setIcon({}, {}, {});
		view->setPerson({}, name);
		if (name.isEmpty()) view->setIcon(u"group"_q, palette.accent, TelegramUi::contrastText(palette.accent));
	};
	next->changed = [=] { next->show(picture); };
	next->changed();
	connect(title, &QLineEdit::textChanged, popup, [=] { next->changed(); });
	connect(change, &QAbstractButton::clicked, popup, [=, this] { pickPicture(popup, title->text().trimmed(), next, true); });
	naming->addWidget(change);
	naming->addWidget(title, 1);
	box->addLayout(naming);
	const auto direct = new QCheckBox(tr("Direct group"));
	direct->setChecked(!ownerGroups);
	direct->setEnabled(ownerGroups);
	box->addWidget(direct);
	const auto explanation = label({}, u"meta"_q, true);
	box->addWidget(explanation);
	const auto contacts = new QListWidget();
	contacts->setObjectName(u"newGroupMembers"_q);
	contacts->setUniformItemSizes(true);
	contacts->setSelectionMode(QAbstractItemView::NoSelection);
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto person = value.toObject();
		if (!eligible(person)) continue;
		const auto item = new QListWidgetItem(str(person, "title"), contacts);
		item->setData(Qt::UserRole, str(person, "conversation_id"));
		item->setCheckState(Qt::Unchecked);
	}
	box->addWidget(contacts, 1);
	ListSearch::above(contacts, box, tr("Search friends"));
	const auto bottom = new QHBoxLayout();
	const auto count = label({}, u"meta"_q);
	bottom->addWidget(count, 1);
	const auto create = button(tr("Send invitations"), u"create_group"_q, u"primary"_q);
	bottom->addWidget(create);
	box->addLayout(bottom);
	const auto selected = [=] {
		auto ids = QJsonArray();
		for (auto i = 0; i < contacts->count(); ++i) {
			const auto item = contacts->item(i);
			if (item->checkState() == Qt::Checked) ids.append(item->data(Qt::UserRole).toString());
		}
		return ids;
	};
	const auto update = [=] {
		const auto size = selected().size();
		const auto caption = title->text().trimmed();
		const auto mode = direct->isChecked();
		explanation->setText(consent(mode));
		count->setText(mode ? tr("%1 selected · Choose 2–7").arg(size)
			: tr("%1 selected · Choose 2 or more").arg(size));
		create->setEnabled(size >= 2 && (!mode || size <= 7)
			&& !caption.isEmpty() && caption.toUcs4().size() <= 80);
		create->setProperty("nonce", token());
	};
	connect(direct, &QCheckBox::toggled, popup, update);
	connect(contacts, &QListWidget::itemChanged, popup, update);
	connect(title, &QLineEdit::textChanged, popup, update);
	connect(create, &QPushButton::clicked, popup, [=, this] {
		if (!online || dialog != popup) return;
		const auto ids = selected();
		auto eligibleIds = QSet<QString>();
		for (const auto value : inbox[u"rows"].toArray()) {
			if (eligible(value.toObject())) eligibleIds.insert(value[u"conversation_id"].toString());
		}
		for (const auto value : ids) {
			if (!eligibleIds.contains(value.toString())) {
				notify(tr("The friend list changed. Start again."));
				popup->reject();
				return;
			}
		}
		auto fields = QJsonObject{
			{ u"title"_q, title->text().trimmed() },
			{ u"conversation_ids"_q, ids },
			{ u"client_token"_q, create->property("nonce").toString() },
		};
		if (!direct->isChecked()) fields.insert(u"distribution"_q, u"owner"_q);
		popup->setEnabled(false);
		const auto guard = QPointer<QDialog>(popup);
		send(u"create_group"_q, fields, [=, this](bool ok, QJsonObject result) {
			if (!guard) return;
			guard->setEnabled(true);
			if (!ok) return;
			const auto key = str(result, "group_id");
			guard->accept();
			if (key.isEmpty()) return;
			open(key, true, fields);
			// The invitations are out, with or without it.
			if (!next->field.isEmpty()) askQuietly(u"change_group"_q, {{ u"group_id"_q, key }, { u"picture"_q, next->field }}, [this](bool ok, QJsonObject) {
				if (!ok) notify(tr("The group is ready, but its picture wasn’t saved. Click the picture above the chat to choose it again."));
			});
		});
	});
	update();
	popup->show();
}

void ChatWindow::State::addPeople(const QJsonObject &group) {
	if (!online || dialog) return;
	const auto key = str(group, "group_id");
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"addPeopleDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Add people"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	auto taken = QSet<QString>();
	for (const auto value : group[u"cannot_add"].toArray()) taken.insert(value.toString());
	for (const auto value : group[u"members"].toArray()) {
		if (!flag(value.toObject(), "left")) taken.insert(str(value.toObject(), "conversation_id"));
	}
	const auto friends = new QListWidget();
	friends->setObjectName(u"addPeopleList"_q);
	friends->setUniformItemSizes(true);
	friends->setSelectionMode(QAbstractItemView::NoSelection);
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto person = value.toObject();
		if (!eligible(person) || taken.contains(str(person, "conversation_id"))) continue;
		const auto item = new QListWidgetItem(str(person, "title"), friends);
		item->setData(Qt::UserRole, str(person, "conversation_id"));
		item->setCheckState(Qt::Unchecked);
	}
	const auto nobody = !friends->count();
	const auto why = str(group, "cannot_add_note");
	if (!nobody) box->addWidget(label(tr("They get an invitation, and see only what is written after they join."), u"meta"_q, true));
	if (!why.isEmpty()) box->addWidget(label(why, u"meta"_q, true));
	else if (nobody) box->addWidget(label(tr("All your friends are in this group or invited already."), u"meta"_q, true));
	box->addWidget(friends, 1);
	if (nobody) {
		friends->hide();
		box->addStretch();
	}
	ListSearch::above(friends, box, tr("Search friends"));
	const auto bottom = new QHBoxLayout();
	bottom->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelAdd"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	bottom->addWidget(cancel);
	const auto go = button(tr("Send invitation"), u"sendInvitations"_q, u"primary"_q);
	go->setEnabled(false);
	go->setVisible(!nobody);
	bottom->addWidget(go);
	box->addLayout(bottom);
	const auto chosen = [=] {
		auto ids = QJsonArray();
		for (auto i = 0; i < friends->count(); ++i) {
			if (friends->item(i)->checkState() == Qt::Checked) ids.append(friends->item(i)->data(Qt::UserRole).toString());
		}
		return ids;
	};
	connect(friends, &QListWidget::itemChanged, popup, [=] {
		const auto count = chosen().size();
		go->setEnabled(count > 0);
		go->setText(count < 2 ? tr("Send invitation") : tr("Send %1 invitations").arg(count));
	});
	connect(go, &QPushButton::clicked, popup, [=, this] {
		if (!online || dialog != popup) return;
		popup->setEnabled(false);
		// Where nobody could be added, the library says who was in the way, and the choice stays.
		send(u"change_members"_q, {{ u"group_id"_q, key }, { u"add"_q, chosen() }}, [guard = QPointer<QDialog>(popup)](bool ok, QJsonObject) {
			if (!guard) return;
			guard->setEnabled(true);
			if (ok) guard->accept();
		});
	});
	popup->show();
}

void ChatWindow::State::removeMember(const QString &group, const QJsonObject &member) {
	const auto question = obj(member, "remove_confirm");
	const auto person = str(member, "conversation_id");
	if (!online || person.isEmpty() || question.isEmpty()) return;
	if (!confirm(str(question, "title"), str(question, "body"), str(question, "confirm_label"), {}, nullptr, str(question, "cancel_label"))) return;
	send(u"change_members"_q, {{ u"group_id"_q, group }, { u"remove"_q, QJsonArray{ person } }});
}

void ChatWindow::State::leaveGroup(const QJsonObject &group) {
	const auto question = obj(obj(group, "leave"), "confirm");
	if (!online || question.isEmpty()) return;
	if (!confirm(str(question, "title"), str(question, "body"), str(question, "confirm_label"), {}, nullptr, str(question, "cancel_label"))) return;
	send(u"leave_group"_q, {{ u"group_id"_q, str(group, "group_id") }});
}

QString ChatWindow::State::groupHeadline(const QJsonObject &group) {
	const auto count = group[u"member_count"].toInt();
	return flag(group, "is_creator") && str(group, "distribution") == u"owner"
		? tr("%1 of %2 joined").arg(group[u"joined_count"].toInt()).arg(count)
		: tr("%1 members").arg(count);
}

void ChatWindow::State::renderGroup(QVBoxLayout *inside) {
	const auto state = str(conversation, "state");
	const auto owner = flag(conversation, "is_creator");
	const auto direct = str(conversation, "distribution") != u"owner";
	sayUnderName(groupHeadline(conversation));
	if (state == u"active" && !conversation[u"messages"].toArray().isEmpty()) return;
	if (state == u"unavailable" && !str(conversation, "notice").isEmpty()) return;
	const auto card = panel(u"card"_q);
	card->setMaximumWidth(st::columnWidth);
	const auto summary = new QVBoxLayout(card);
	summary->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	summary->setSpacing(st::gap);
	const auto title = state == u"invited" ? tr("Group invitation")
		: state == u"active" ? tr("Start the conversation")
		: state == u"waiting" && direct ? tr("Waiting for everyone to join")
		: state == u"waiting" && owner ? tr("Waiting for the first friend to join")
		: state == u"waiting" ? tr("Waiting for the creator")
		: state == u"declined" ? tr("Invitation declined") : tr("Group unavailable");
	summary->addWidget(label(title, u"title"_q, true));
	const auto explanation = str(conversation, "unavailable_reason") == u"group_needs_update"
		? tr("Works again once everyone has updated SZ Chat.")
		: consent(direct, owner ? QString() : str(conversation, "creator_name"));
	summary->addWidget(label(explanation, u"meta"_q, true));
	if (state == u"invited") {
		const auto controls = new QHBoxLayout();
		summary->addLayout(controls);
		const auto active = chatToken;
		for (const auto accept : { false, true }) {
			const auto command = accept ? u"accept_group"_q : u"decline_group"_q;
			controls->addWidget(control(command, accept ? tr("Join group") : tr("Decline"),
				[=, this] {
					if (!accept && !confirm(tr("Decline invitation?"), title, tr("Decline"))) return;
					if (chatToken == active && str(conversation, "state") == u"invited") {
						send(command, {{ u"group_id"_q, id }});
					}
				}, accept));
		}
	}
	// As wide as it may be, and as high as its text needs there.
	const auto row = new QWidget();
	const auto middle = new QHBoxLayout(row);
	middle->setContentsMargins(0, 0, 0, 0);
	middle->addStretch(1);
	middle->addWidget(card, 1000);
	middle->addStretch(1);
	inside->addWidget(row, 0, Qt::AlignVCenter);
}
