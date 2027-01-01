#include "ChatWindowState.h"
#include "ChatPreview.h"

#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>

#include <memory>

using namespace ChatUi;

namespace {

constexpr auto kPicture = 128; // The pictures are small ones, at most 640 pixels.

}

QString ChatWindow::State::senderKey(const QJsonObject &item) const {
	if (flag(item, "outgoing") || str(item, "direction") == u"out") return {};
	const auto key = str(item, grouped ? "sender_conversation_id" : "sender_id");
	return key == u"you" ? QString() : key;
}

void ChatWindow::State::showPerson(const QString &member, const QString &from, const QJsonObject &place, bool begin, const QString &expectedTagRef) {
	const auto chat = from.isEmpty() ? openRef() : from;
	if (!online || chat.isEmpty() || (dialog && dialog->findChild<QDialog*>(u"personDialog"_q))) return;
	const auto page = pages->currentWidget();
	const auto before = openRef();
	auto fields = QJsonObject{ { u"conversation_id"_q, chat } };
	if (!member.isEmpty()) fields.insert(u"member_id"_q, member);
	const auto below = QPointer<QDialog>(dialog);
	const auto stacked = !below.isNull();
	send(u"person"_q, fields, [=, this](bool ok, QJsonObject person) {
		// The person may have gone on to something else meanwhile.
		if (!ok || openRef() != before || pages->currentWidget() != page || dialog != below || stacked != !below.isNull()) return;
		if (const auto there = str(person, "conversation_id"); begin && !there.isEmpty()) return open(there, false, contact(there));
		const auto name = str(person, "name");
		const auto popup = new QDialog(stacked ? static_cast<QWidget*>(below.data()) : w);
		if (!stacked) dialog = popup;
		popup->setObjectName(u"personDialog"_q);
		popup->setWindowTitle(tr("Profile"));
		popup->setAttribute(Qt::WA_DeleteOnClose);
		popup->setWindowModality(Qt::WindowModal);
		popup->setFixedWidth(st::columnWidth);
		const auto box = new QVBoxLayout(popup);
		box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
		box->setSpacing(st::inset);
		const auto picture = new Avatar(obj(person, "avatar"), name, kPicture);
		picture->setObjectName(u"personPicture"_q);
		const auto path = std::make_shared<QString>();
		const auto face = [=](const QJsonObject &data) {
			picture->setPerson(data, name);
			*path = str(data, "path");
			picture->setFocusPolicy(path->isEmpty() ? Qt::NoFocus : Qt::TabFocus);
			picture->setToolTip(path->isEmpty() ? QString() : tr("Open picture"));
		};
		face(obj(person, "avatar"));
		tappable(picture, [=] { return !path->isEmpty(); }, [=, this, guard = QPointer<QDialog>(popup)] {
			if (guard && !ChatPreview::show(guard, *path, name)) notify(tr("Couldn’t open this picture."));
		});
		const auto leave = [=, this](std::function<void()> next) {
			popup->close();
			if (below) below->close();
			// The windows are gone only after this event.
			QTimer::singleShot(0, this, next);
		};
		const auto write = [=, this](const QString &there) {
			leave([=, this] { open(there, false, contact(there)); });
		};
		// Somebody from a linked app’s own list, without a chat yet: the app is asked for one.
		const auto starting = std::make_shared<bool>(false);
		const auto start = button(tr("Message"), u"startChat"_q, u"primary"_q);
		start->hide();
		const auto state = label({}, u"meta"_q, true);
		state->setObjectName(u"startState"_q);
		state->hide();
		const auto offer = [=](const QJsonObject &now) {
			const auto waits = flag(now, "starting");
			start->setVisible(!waits && flag(now, "can_start"));
			start->setEnabled(true);
			const auto text = waits ? tr("Opening the chat…") : str(now, "error");
			state->setText(text);
			state->setVisible(!text.isEmpty());
			if (!waits) *starting = false;
		};
		connect(start, &QPushButton::clicked, popup, [=, this, guard = QPointer<QDialog>(popup)] {
			start->setEnabled(false);
			askQuietly(u"start_chat"_q, fields, [=, this](bool ok, QJsonObject answer) {
				if (!guard) return;
				if (!ok) return offer({ { u"can_start"_q, true }, { u"error"_q, tr("Couldn’t open the chat. Try again.") } });
				const auto there = str(answer, "conversation_id");
				if (!there.isEmpty()) return write(there);
				offer({ { u"starting"_q, true } });
				*starting = true;
			});
		});
		// A sharper picture, or the chat, may come while this is open.
		const auto again = new QTimer(popup);
		connect(again, &QTimer::timeout, popup, [=, this, seen = plugin.revision, last = std::make_shared<QJsonObject>(obj(person, "avatar"))]() mutable {
			if (!online || seen == plugin.revision) return;
			seen = plugin.revision;
			askQuietly(u"person"_q, fields, [=, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject now) {
				if (!guard || !ok) return;
				if (obj(now, "avatar") != *last) {
					*last = obj(now, "avatar");
					face(*last);
				}
				const auto there = str(now, "conversation_id");
				if (*starting && !there.isEmpty()) return write(there);
				if (there.isEmpty() && start->isEnabled()) offer(now);
			});
		});
		again->start(1000);
		box->addWidget(picture, 0, Qt::AlignCenter);
		const auto heading = ChatHide::personal(label(legible(name), u"title"_q, true));
		heading->setAlignment(Qt::AlignCenter);
		box->addWidget(heading);
		const auto here = str(person, "group_name");
		if (!here.isEmpty() && here != name) {
			const auto line = ChatHide::personal(label(tr("%1 in this group").arg(here), u"meta"_q, true));
			line->setAlignment(Qt::AlignCenter);
			box->addWidget(line);
		}
		const auto field = [&](const QString &title, const QString &value, const QString &key) {
			if (value.isEmpty()) return;
			const auto row = new QHBoxLayout();
			const auto words = new QVBoxLayout();
			words->setSpacing(st::line);
			words->addWidget(label(title, u"meta"_q));
			const auto text = ChatHide::personal(label(value, u"name"_q, true));
			text->setTextInteractionFlags(Qt::TextSelectableByMouse);
			words->addWidget(text);
			row->addLayout(words, 1);
			const auto copy = button(tr("Copy"), u"copy-"_q + key);
			copy->setAccessibleName(tr("Copy %1").arg(title));
			connect(copy, &QPushButton::clicked, copy, [=] {
				QApplication::clipboard()->setText(value);
				copy->setText(tr("Copied"));
				QTimer::singleShot(2000, copy, [=] { copy->setText(tr("Copy")); });
			});
			row->addWidget(copy);
			box->addLayout(row);
		};
		field(tr("Username"), str(person, "username"), u"username"_q);
		field(tr("Phone"), str(person, "phone"), u"phone"_q);
		const auto more = person[u"details"].toArray();
		for (auto i = 0; i < more.size(); ++i) {
			field(str(more[i].toObject(), "label"), str(more[i].toObject(), "value"), u"detail%1"_q.arg(i));
		}
		field(tr("Friends ID"), str(person, "friends_id"), u"friends_id"_q);
		auto theirs = str(person, "conversation_id");
		if (theirs.isEmpty() && member.isEmpty()) theirs = chat;
		const auto tagRef = str(person, "tag_ref");
		if (expectedTagRef.isEmpty() || tagRef == expectedTagRef) {
			if (const auto tags = chatTagsButton(tagRef.isEmpty() ? theirs : tagRef, popup, !tagRef.isEmpty())) {
				box->addWidget(tags, 0, Qt::AlignCenter);
			}
		}
		const auto friendsId = str(person, "friends_id");
		const auto blocked = flag(person, "blocked");
		const auto note = blocked ? tr("You blocked this person.")
			: flag(person, "requested") ? tr("You sent a friend request. They haven’t answered yet.") : QString();
		if (!note.isEmpty()) box->addWidget(label(note, u"meta"_q, true));
		box->addWidget(state);
		const auto choices = new QHBoxLayout();
		choices->addStretch();
		if (!flag(person, "self") && !blocked) {
			if (!theirs.isEmpty()) {
				if (page != thread || theirs != before) choices->addWidget(control(u"messagePerson"_q, tr("Message"), [=, this] {
					leave([=, this] { open(theirs, false, contact(theirs)); });
				}, true));
			} else if (!friendsId.isEmpty() && !flag(person, "requested")) {
				choices->addWidget(control(u"addPerson"_q, tr("Add friend"), [=, this] {
					leave([=, this] { addFriends(friendsId); });
				}, true));
			}
		}
		if (flag(place, "can_remove")) {
			choices->insertWidget(0, control(u"removePerson"_q, tr("Remove from group…"), [=, this] {
				leave([=, this] { removeMember(chat.section(u':', 1), place); });
			}));
		}
		choices->addWidget(start);
		if (theirs.isEmpty() && !blocked) {
			offer(person);
			*starting = flag(person, "starting");
		}
		choices->addWidget(control(u"closePerson"_q, tr("Close"), [=] { popup->close(); }));
		box->addLayout(choices);
		popup->show();
		if (begin && !start->isHidden()) start->click();
	});
}
