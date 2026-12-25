#include "ChatHide.h"
#include "ChatScreen.h"
#include "ChatWindowState.h"

#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>

using namespace ChatUi;

namespace {

constexpr auto kAgain = 3900; // Milliseconds. A friend stops seeing it after six seconds.
const auto kKinds = { u"read"_q, u"typing"_q, u"last_seen"_q };

QJsonObject all(bool on) {
	auto result = QJsonObject();
	for (const auto &kind : kKinds) result.insert(kind, on);
	return result;
}

}

void ChatWindow::State::applyPrivacy(const QJsonObject &settings) {
	presence.settings = settings;
	const auto title = str(settings, "label");
	presence.button->setText(title);
	presence.button->setAccessibleName(title);
	presence.button->setVisible(presence.supported && !title.isEmpty());
}

// The question stays until one of its buttons is clicked: going past it is no answer.
QWidget *ChatWindow::State::privacyCard(const QJsonObject &question) {
	const auto card = panel(u"card"_q);
	card->setAccessibleName(str(question, "text"));
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	box->setSpacing(st::gap);
	box->addWidget(label(str(question, "text"), {}, true));
	const auto buttons = new QHBoxLayout();
	const auto answer = [this](bool on) {
		presence.answering = true;
		savePrivacy(all(on));
		refreshList();
	};
	buttons->addWidget(control(u"privacyAllow"_q, str(question, "allow"), [=] { answer(true); }, true));
	buttons->addWidget(control(u"privacyChoose"_q, str(question, "choose"), [this] { privacySettings(); }));
	buttons->addWidget(control(u"privacyNotNow"_q, str(question, "not_now"), [=] { answer(false); }));
	buttons->addStretch();
	box->addLayout(buttons);
	return card;
}

void ChatWindow::State::savePrivacy(const QJsonObject &choice) {
	send(u"set_privacy"_q, choice, [this](bool ok, QJsonObject) {
		if (ok || !presence.answering) return;
		presence.answering = false;
		refreshList();
	});
}

void ChatWindow::State::privacySettings() {
	if (!online || dialog || presence.settings.isEmpty() || (!currentCall.isEmpty() && !compact)) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"privacyDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(str(presence.settings, "label"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setMinimumWidth(st::sideWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	auto checks = QList<QCheckBox*>();
	for (const auto &kind : kKinds) {
		const auto one = presence.settings[kind].toObject();
		const auto check = settingCheck(box, kind, str(one, "label"), flag(one, "on"));
		check->setAccessibleDescription(str(one, "note"));
		box->addWidget(label(str(one, "note"), u"meta"_q, true));
		box->addSpacing(st::gap);
		checks.append(check);
	}
	box->addWidget(label(str(presence.settings, "note"), u"meta"_q, true));
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto done = button(tr("Done"), u"privacyDone"_q, u"primary"_q);
	done->setDefault(true);
	connect(done, &QPushButton::clicked, popup, &QDialog::accept);
	actions->addWidget(done);
	box->addLayout(actions);
	// The first time all three are one answer, however the person leaves.
	connect(popup, &QDialog::finished, this, [=, this, asked = flag(presence.settings, "asked")] {
		if (!online) return;
		auto choice = QJsonObject();
		for (const auto check : checks) {
			const auto kind = check->objectName();
			if (!asked || flag(presence.settings[kind].toObject(), "on") != check->isChecked()) choice.insert(kind, check->isChecked());
		}
		if (choice.isEmpty()) return;
		if (!asked) presence.answering = true;
		savePrivacy(choice);
		refreshList();
	});
	popup->show();
}

// Friends see that the person is here while a window of the app is in front.
void ChatWindow::State::tellActive() {
	if (!presence.supported || !online) return;
	const auto here = w->isVisible() && !w->isMinimized() && !ChatScreen::away()
		&& qApp->applicationState() == Qt::ApplicationActive;
	if (std::exchange(presence.here, here) == here) return;
	askQuietly(u"set_active"_q, {{ u"active"_q, here }}, [](bool, QJsonObject) {});
}

// What the person does in the open chat: “text”, “voice” or “none”.
void ChatWindow::State::tellTyping(const QString &what) {
	if (!presence.supported || !online || (what != u"none" && (grouped || id.isEmpty()))) return;
	const auto chat = what == u"none" ? presence.chat : id;
	if (chat.isEmpty()) return;
	if (chat == presence.chat && what == presence.doing && presence.since.isValid() && presence.since.elapsed() < kAgain) return;
	presence.chat = what == u"none" ? QString() : chat;
	presence.doing = what;
	presence.since.start();
	askQuietly(u"set_typing"_q, { { u"conversation_id"_q, chat }, { u"what"_q, what } }, [](bool, QJsonObject) {});
}
