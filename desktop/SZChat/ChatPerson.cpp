#include "ChatWindowState.h"
#include "ChatPreview.h"

#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>

using namespace ChatUi;

namespace {

constexpr auto kPicture = 128; // The pictures are small ones, usually 256 pixels.

}

QString ChatWindow::State::senderKey(const QJsonObject &item) const {
	if (flag(item, "outgoing") || str(item, "direction") == u"out") return {};
	const auto key = str(item, grouped ? "sender_conversation_id" : "sender_id");
	return key == u"you" ? QString() : key;
}

void ChatWindow::State::showPerson(const QString &member, const QString &from) {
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
		const auto path = str(obj(person, "avatar"), "path");
		if (!path.isEmpty()) {
			picture->setFocusPolicy(Qt::TabFocus);
			picture->setToolTip(tr("Open picture"));
			tappable(picture, [] { return true; }, [=, this, guard = QPointer<QDialog>(popup)] {
				if (guard && !ChatPreview::show(guard, path, name)) notify(tr("Couldn’t open this picture."));
			});
		}
		box->addWidget(picture, 0, Qt::AlignCenter);
		const auto heading = ChatHide::personal(label(name, u"title"_q, true));
		heading->setAlignment(Qt::AlignCenter);
		box->addWidget(heading);
		const auto here = str(person, "group_name");
		if (!here.isEmpty() && here != name) {
			const auto line = ChatHide::personal(label(tr("%1 in this group").arg(here), u"meta"_q, true));
			line->setAlignment(Qt::AlignCenter);
			box->addWidget(line);
		}
		const auto field = [&](const QString &title, const char *key) {
			const auto value = str(person, key);
			if (value.isEmpty()) return;
			const auto row = new QHBoxLayout();
			const auto words = new QVBoxLayout();
			words->setSpacing(st::line);
			words->addWidget(label(title, u"meta"_q));
			const auto text = ChatHide::personal(label(value, u"name"_q, true));
			text->setTextInteractionFlags(Qt::TextSelectableByMouse);
			words->addWidget(text);
			row->addLayout(words, 1);
			const auto copy = button(tr("Copy"), u"copy-"_q + QString::fromLatin1(key));
			copy->setAccessibleName(tr("Copy %1").arg(title));
			connect(copy, &QPushButton::clicked, copy, [=] {
				QApplication::clipboard()->setText(value);
				copy->setText(tr("Copied"));
				QTimer::singleShot(2000, copy, [=] { copy->setText(tr("Copy")); });
			});
			row->addWidget(copy);
			box->addLayout(row);
		};
		field(tr("Username"), "username");
		field(tr("Phone"), "phone");
		field(tr("Friends ID"), "friends_id");
		const auto leave = [=, this](std::function<void()> next) {
			popup->close();
			if (below) below->close();
			// The windows are gone only after this event.
			QTimer::singleShot(0, this, next);
		};
		auto theirs = str(person, "conversation_id");
		if (theirs.isEmpty() && member.isEmpty()) theirs = chat;
		const auto friendsId = str(person, "friends_id");
		const auto blocked = flag(person, "blocked");
		const auto note = blocked ? tr("You blocked this person.")
			: flag(person, "requested") ? tr("You sent a friend request. They haven’t answered yet.") : QString();
		if (!note.isEmpty()) box->addWidget(label(note, u"meta"_q, true));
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
		choices->addWidget(control(u"closePerson"_q, tr("Close"), [=] { popup->close(); }));
		box->addLayout(choices);
		popup->show();
	});
}
