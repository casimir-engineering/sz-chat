#include "ChatWindowState.h"
#include "MacUpdate.h"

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
	connect(back, &QPushButton::clicked, this, &State::closeConversation);
	top->addWidget(back);
	top->addWidget(label(tr("My profile"), u"title"_q));
	top->addStretch();
	notificationsButton = iconButton(u"notificationSettings"_q, tr("Notifications and sounds"), u"notifications"_q);
	connect(notificationsButton, &QPushButton::clicked, this, &State::notificationSettings);
	notificationsButton->hide();
	top->addWidget(notificationsButton);
#ifdef SZCHAT_MAC_UPDATES
	const auto update = button(tr("Check for updates"), u"appUpdate"_q, {});
	top->addWidget(update);
	StartMacUpdates(update, [this](const QString &prompt) {
		const auto busy = [this] { return ringing || !currentCall.isEmpty() || waitingForDial; };
		if (busy()) {
			notify(tr("Finish the call before restarting."));
			return false;
		}
		for (const auto &draft : std::as_const(drafts)) {
			if (draft.sending || !draft.text.isEmpty() || !draft.paths.isEmpty()) {
				notify(tr("Send or clear your drafts before restarting."));
				return false;
			}
		}
		for (auto i = plugin.drafts.cbegin(); i != plugin.drafts.cend(); ++i) {
			if (!i->sending && i->text.isEmpty()) continue;
			auto source = tr("a linked app");
			for (const auto value : std::as_const(plugin.apps)) {
				const auto app = value.toObject();
				if (i.key().startsWith(str(app, "app_id") + u"/"_q)) source = str(app, "name");
			}
			notify(tr("Send or clear your unsent reply in %1 before restarting.").arg(source));
			return false;
		}
		if (assistantComposer && !assistantComposer->toPlainText().isEmpty()) {
			notify(tr("Send or clear your message to the assistant before restarting."));
			return false;
		}
		return confirm(tr("Update SZ Chat"), prompt, tr("Restart")) && !busy();
	}, [this](const QString &message) { notify(message); });
#endif
	column->addLayout(top);
	column->addStretch();
	const auto card = panel(u"card"_q);
	card->setMaximumWidth(st::columnWidth);
	card->setMinimumWidth(st::sideWidth);
	const auto info = new QVBoxLayout(card);
	info->setSpacing(st::gap);
	profileAvatar = new Avatar({}, tr("Me"), st::largeAvatar);
	info->addWidget(profileAvatar, 0, Qt::AlignCenter);
	identity = label({}, u"title"_q, true);
	identity->setAlignment(Qt::AlignCenter);
	info->addWidget(identity);
	idNote = label({}, u"meta"_q, true);
	idNote->setAlignment(Qt::AlignCenter);
	info->addWidget(idNote);
	info->addWidget(label(tr("Display name"), u"section"_q));
	const auto naming = new QHBoxLayout();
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
				notify(tr("Name saved"));
			}
		});
	}, true);
	naming->addWidget(save);
	connect(name, &QLineEdit::returnPressed, save, &QPushButton::click);
	info->addLayout(naming);
	info->addSpacing(st::inset);
	info->addWidget(label(tr("Add a friend"), u"section"_q));
	const auto adding = new QHBoxLayout();
	friendsId = new QLineEdit();
	friendsId->setAccessibleName(tr("Friends ID"));
	friendsId->setObjectName(u"friendsId"_q);
	friendsId->setPlaceholderText(tr("Friends ID"));
	friendsId->setMaxLength(120);
	adding->addWidget(friendsId, 1);
	const auto invite = control(u"add_by_id"_q, tr("Send request"), [this] {
		const auto value = friendsId->text().trimmed();
		if (value.isEmpty() || busy.contains(u"add_by_id"_q)) return;
		busy.insert(u"add_by_id"_q);
		send(u"add_by_id"_q, {{ u"friends_id"_q, value }},
			[=, this](bool ok, QJsonObject result) {
				busy.remove(u"add_by_id"_q);
				if (!ok) return;
				if (friendsId->text().trimmed() == value) friendsId->clear();
				const auto message = str(result, "message");
				notify(message.isEmpty() ? tr("Request sent") : message);
			});
	}, true);
	connect(friendsId, &QLineEdit::returnPressed, invite, &QPushButton::click);
	adding->addWidget(invite);
	info->addLayout(adding);
	const auto links = new QHBoxLayout();
	links->addWidget(control(u"findPeople"_q, tr("Find people nearby"),
		[this] { changeTab(1); }));
	meshButton = control(u"meshSettings"_q, tr("Settings"), [this] { meshSettings(); });
	meshButton->hide();
	links->addWidget(meshButton);
	info->addLayout(links);
	column->addWidget(card, 0, Qt::AlignHCenter);
	column->addStretch();
}

void ChatWindow::State::profile(bool adding) {
	if (!online) return;
	if (profileToken.isEmpty()) {
		closeConversation();
		const auto footer = obj(inbox, "footer");
		name->setText(str(footer, "name"));
		identity->setText(str(footer, "id_label"));
		profileAvatar->setPerson(obj(footer, "avatar"), name->text());
		pages->setCurrentWidget(profilePage);
		profileToken = host->subscribe(u"profile"_q);
		reveal(profilePage);
	}
	if (adding) friendsId->setFocus(Qt::OtherFocusReason);
	else name->setFocus(Qt::OtherFocusReason);
}

namespace {

bool eligible(const QJsonObject &row) {
	const auto key = str(row, "conversation_id");
	return !key.isEmpty() && key != u"you" && !flag(row, "blocked")
		&& !str(row, "drop_label").isEmpty() && obj(row, "waiting").isEmpty();
}

QString consent(bool direct, const QString &creator = {}) {
	if (direct) {
		return u"Everyone must be friends and accept. The creator can then go offline. One original device per member."_q;
	}
	const auto who = creator.isEmpty()
		? u"Your device forwards messages as friends join. Delivery pauses when you’re offline."_q
		: u"Only %1 needs to be your friend. Their device forwards messages as people join. Delivery pauses when they’re offline."_q.arg(creator);
	return who + u"\nMembers see who wrote each message. No past messages are shared. One original device per member."_q;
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
	title->setMaxLength(160);
	box->addWidget(title);
	const auto direct = new QCheckBox(tr("Direct group"));
	direct->setChecked(!ownerGroups);
	direct->setEnabled(ownerGroups);
	box->addWidget(direct);
	const auto explanation = label({}, u"meta"_q, true);
	box->addWidget(explanation);
	const auto filter = new QLineEdit();
	filter->setPlaceholderText(tr("Search friends"));
	filter->setClearButtonEnabled(true);
	box->addWidget(filter);
	const auto contacts = new QListWidget();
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
	connect(filter, &QLineEdit::textChanged, popup, [=](const QString &query) {
		for (auto i = 0; i < contacts->count(); ++i) {
			const auto item = contacts->item(i);
			item->setHidden(!item->text().contains(query.trimmed(), Qt::CaseInsensitive));
		}
	});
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
			if (!key.isEmpty()) open(key, true, fields);
		});
	});
	update();
	popup->show();
}

void ChatWindow::State::renderGroup(QVBoxLayout *inside) {
	const auto state = str(conversation, "state");
	const auto owner = flag(conversation, "is_creator");
	const auto direct = str(conversation, "distribution") != u"owner";
	const auto count = conversation[u"member_count"].toInt();
	const auto headline = owner && !direct
		? tr("%1 of %2 joined").arg(conversation[u"joined_count"].toInt()).arg(count)
		: tr("%1 members").arg(count);
	subtitle->setText(headline);
	if (state == u"active" && !conversation[u"messages"].toArray().isEmpty()) return;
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
	const auto explanation = str(conversation, "unavailable_reason") == u"group_single_device"
		? tr("Each member must use their original device only.")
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
	inside->addWidget(card, 0, Qt::AlignCenter);
}

void ChatWindow::State::groupInfo() {
	if (!grouped || dialog || conversation.isEmpty()) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setWindowTitle(title->text());
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	const auto guest = str(conversation, "distribution") == u"owner"
		&& !flag(conversation, "is_creator");
	box->addWidget(label(guest ? tr("Only you and the creator are shown.")
		: subtitle->text(), u"section"_q, true));
	const auto roster = new QListWidget();
	box->addWidget(roster, 1);
	const auto more = button(tr("Load more"), u"group_members"_q);
	box->addWidget(more);
	const auto append = [=](const QJsonObject &page) {
		for (const auto value : page[u"members"].toArray()) {
			const auto member = value.toObject();
			if (guest && !flag(member, "creator") && !flag(member, "self")) continue;
			const auto role = flag(member, "creator") ? tr("Creator")
				: flag(member, "declined") ? tr("Declined")
				: flag(member, "joined") ? tr("Joined") : tr("Invited");
			roster->addItem(str(member, "name") + u" · "_q + role);
		}
		more->setVisible(!guest && flag(page, "has_more_members"));
	};
	append(conversation);
	const auto key = id;
	connect(more, &QPushButton::clicked, popup, [=, this] {
		const auto offset = roster->count();
		const auto guard = QPointer<QDialog>(popup);
		more->setEnabled(false);
		send(u"group_members"_q, {{ u"group_id"_q, key }, { u"offset"_q, offset }},
			[=](bool ok, QJsonObject page) {
				if (!guard) return;
				more->setEnabled(true);
				if (ok && page[u"member_offset"].toInt(-1) == offset) append(page);
			});
	});
	popup->show();
}
