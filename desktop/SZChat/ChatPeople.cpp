#include "ChatPreview.h"
#include "ChatWindowState.h"
#include "MacUpdate.h"
#ifdef Q_OS_WIN
#include "WinApp.h"
#endif

#include <QtCore/QBuffer>
#include <QtGui/QPainter>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QFileDialog>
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
#if defined(SZCHAT_MAC_UPDATES) || defined(SZCHAT_WIN_UPDATES)
	const auto update = button(tr("Check for updates"), u"appUpdate"_q, {});
	top->addWidget(update);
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
	const auto links = new QHBoxLayout();
	links->addWidget(control(u"profileAdd"_q, tr("Add friends"), [this] { addFriends(); }));
	links->addWidget(control(u"devices"_q, tr("Devices"), [this] { devicesPage(); }));
	meshButton = control(u"meshSettings"_q, tr("Settings"), [this] { meshSettings(); });
	meshButton->hide();
	links->addWidget(meshButton);
	translationSettingsButton = control(u"translationSettings"_q, tr("Translation"), [this] { translationSettings(); });
	translationSettingsButton->hide();
	links->addWidget(translationSettingsButton);
	info->addLayout(links);
#ifdef Q_OS_WIN
	const auto start = settingCheck(info, u"startWithWindows"_q, tr("Open SZ Chat when I sign in to Windows"), WinApp::startsAtSignIn());
	connect(start, &QCheckBox::clicked, this, [](bool on) { WinApp::setStartsAtSignIn(on); });
#endif
	const auto across = new QHBoxLayout();
	across->addStretch(1);
	across->addWidget(card, 100);
	across->addStretch(1);
	column->addLayout(across);
	column->addStretch();
}

void ChatWindow::State::profile() {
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
	name->setFocus(Qt::OtherFocusReason);
}

namespace {

bool eligible(const QJsonObject &row) {
	const auto key = str(row, "conversation_id");
	return !key.isEmpty() && key != u"you" && !flag(row, "blocked")
		&& !str(row, "drop_label").isEmpty() && obj(row, "waiting").isEmpty();
}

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
	box->addWidget(title);
	const auto direct = new QCheckBox(tr("Direct group"));
	direct->setChecked(!ownerGroups);
	direct->setEnabled(ownerGroups);
	box->addWidget(direct);
	const auto explanation = label({}, u"meta"_q, true);
	box->addWidget(explanation);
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

// The name and picture, for who may change them.
void ChatWindow::State::groupChanges(QDialog *popup, QVBoxLayout *box) {
	const auto offered = conversation[u"features"].toArray();
	const auto key = id;
	const auto change = [=, this](const QString &field, const QJsonValue &value, std::function<void()> done) {
		send(u"change_group"_q, {{ u"group_id"_q, key }, { field, value }}, [=, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject) {
			if (ok && guard) done();
		});
	};
	if (!changesGroups) return;
	const auto row = new QHBoxLayout();
	box->addLayout(row);
	if (offered.contains(u"rename"_q)) {
		const auto editing = new QWidget();
		const auto line = new QHBoxLayout(editing);
		line->setContentsMargins(0, 0, 0, 0);
		const auto name = new QLineEdit();
		name->setObjectName(u"newGroupName"_q);
		name->setPlaceholderText(tr("Group name"));
		name->setAccessibleName(tr("Group name"));
		name->setMaxLength(80);
		line->addWidget(name, 1);
		const auto save = control(u"saveGroupName"_q, tr("Save"), [=, this] {
			const auto said = name->text().trimmed();
			if (said.isEmpty()) return;
			if (said == title->text()) return editing->hide();
			change(u"title"_q, said, [=] {
				popup->setWindowTitle(said);
				editing->hide();
			});
		}, true);
		connect(name, &QLineEdit::textChanged, save, [=] { save->setEnabled(!name->text().trimmed().isEmpty()); });
		connect(name, &QLineEdit::returnPressed, save, &QPushButton::click);
		line->addWidget(save);
		editing->hide();
		box->addWidget(editing);
		row->addWidget(control(u"renameGroup"_q, tr("Rename group"), [=, this] {
			editing->setVisible(editing->isHidden());
			name->setText(title->text());
			name->selectAll();
			name->setFocus();
		}));
	}
	if (offered.contains(u"picture"_q)) {
		const auto remove = button(tr("Remove picture"), u"removeGroupPicture"_q);
		row->addWidget(control(u"groupPicture"_q, tr("Change picture"), [=, this] {
			const auto file = QFileDialog::getOpenFileName(popup, tr("Change picture"), {},
				tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.webp)"_q);
			if (file.isEmpty()) return;
			// A photo from a camera is larger than a group’s picture may be. Both sides stay above what is shown.
			auto photo = QByteArray();
			auto buffer = QBuffer(&photo);
			buffer.open(QBuffer::WriteOnly);
			auto picked = ChatPreview::chosen(file, 1024);
			if (picked.isNull()) return notify(tr("Couldn’t open this picture. Choose another one."));
#ifdef Q_OS_WIN
			// The library cuts pictures to size on a Mac. Here it takes them in their final size only.
			constexpr auto side = 256;
			picked = picked.scaled(side, side, Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
			picked = picked.copy((picked.width() - side) / 2, (picked.height() - side) / 2, side, side);
#endif
			auto flat = QImage(picked.size(), QImage::Format_RGB32);
			flat.fill(Qt::white);
			QPainter(&flat).drawImage(flat.rect(), picked);
			flat.save(&buffer, "JPG", 92);
			change(u"picture"_q, QJsonObject{
				{ u"kind"_q, u"image"_q },
				{ u"data_base64"_q, QString::fromLatin1(photo.toBase64()) }
			}, [=] { remove->show(); });
		}));
		connect(remove, &QPushButton::clicked, popup, [=] {
			change(u"picture"_q, QJsonObject{ { u"kind"_q, u"none"_q } }, [=] { remove->hide(); });
		});
		row->addWidget(remove);
		remove->setVisible(str(obj(conversation, "avatar"), "kind") == u"image");
	}
	row->addStretch();
}

void ChatWindow::State::groupInfo() {
	if (linkedChat()) return chatMembers();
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
	groupChanges(popup, box);
	const auto roster = new QListWidget();
	box->addWidget(roster, 1);
	const auto profile = [this](QListWidgetItem *item) {
		const auto member = item->data(Qt::UserRole).toString();
		if (!member.isEmpty()) showPerson(member);
	};
	connect(roster, &QListWidget::itemClicked, popup, profile);
	connect(roster, &QListWidget::itemActivated, popup, profile);
	const auto more = button(tr("Load more"), u"group_members"_q);
	box->addWidget(more);
	const auto append = [=](const QJsonObject &page) {
		for (const auto value : page[u"members"].toArray()) {
			const auto member = value.toObject();
			if (guest && !flag(member, "creator") && !flag(member, "self")) continue;
			const auto role = flag(member, "creator") ? tr("Creator")
				: flag(member, "declined") ? tr("Declined")
				: flag(member, "joined") ? tr("Joined") : tr("Invited");
			const auto item = new QListWidgetItem(str(member, "name") + u" · "_q + role, roster);
			if (!flag(member, "self")) item->setData(Qt::UserRole, str(member, "conversation_id"));
		}
		more->setVisible(!guest && flag(page, "has_more_members"));
	};
	append(conversation);
	const auto search = ListSearch::above(roster, box, tr("Find members"));
	if (!guest) search->expect(conversation[u"member_count"].toInt());
	search->loadMore = [=] {
		if (!more->isHidden() && more->isEnabled()) more->click();
	};
	const auto key = id;
	connect(more, &QPushButton::clicked, popup, [=, this] {
		const auto offset = roster->count();
		const auto guard = QPointer<QDialog>(popup);
		more->setEnabled(false);
		send(u"group_members"_q, {{ u"group_id"_q, key }, { u"offset"_q, offset }},
			[=](bool ok, QJsonObject page) {
				if (!guard) return;
				more->setEnabled(true);
				if (!ok || page[u"member_offset"].toInt(-1) != offset) return;
				append(page);
				search->refresh();
			});
	});
	popup->show();
}
