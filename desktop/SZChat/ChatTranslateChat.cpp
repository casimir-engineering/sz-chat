#include "ChatFind.h"
#include "ChatWindowState.h"
#include "ChatTranslator.h"

#include <QtCore/QSettings>
#include <QtWidgets/QMenu>
#include <QtWidgets/QWidgetAction>

using namespace ChatUi;

namespace {

constexpr auto kAtOnce = 40;

}

// What was chosen for all chats. The bar and the menus need it before anybody opens the settings.
void ChatWindow::State::loadTranslation(std::function<void(bool)> then) {
	if (!translation.supported) return;
	askQuietly(u"translate_state"_q, {}, [=, this](bool ok, QJsonObject now) {
		if (ok) translation.state = now;
		if (ok) showTranslation();
		if (then) then(ok);
	});
}

// The language messages are translated to.
QString ChatWindow::State::readingLanguage() const {
	auto known = QStringList();
	for (const auto value : translation.state[u"languages"].toArray()) known.append(value.toString());
	const auto to = str(translation.state, "to");
	return to.isEmpty() ? ownLanguage(known) : to;
}

void ChatWindow::State::buildTranslateBar(QVBoxLayout *chat) {
	translation.bar = panel(u"translateBar"_q);
	const auto across = new QHBoxLayout(translation.bar);
	across->setContentsMargins(st::inset, 0, st::inset, 0);
	translation.turn = control(u"translateTurn"_q, {}, [this] {
		if (flag(obj(conversation, "translate"), "on")) return turnTranslation(false);
		const auto menu = new QMenu(w);
		menu->setObjectName(u"translateHow"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		offerTranslation(menu);
		menu->popup(translation.turn->mapToGlobal(QPoint(0, translation.turn->height())));
	});
	across->addStretch();
	across->addWidget(translation.turn);
	across->addStretch();
	const auto more = iconButton(u"translateMore"_q, tr("More about translating this chat"), u"menu"_q);
	connect(more, &QPushButton::clicked, this, [=, this] {
		const auto here = obj(conversation, "translate");
		const auto language = str(here, "language");
		const auto menu = new QMenu(w);
		menu->setObjectName(u"translateBarMenu"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		menu->addAction(tr("Translate to another language…"), this, [=, this] {
			auto choices = QList<Choice>();
			for (const auto value : translation.state[u"languages"].toArray()) {
				const auto code = value.toString();
				if (code != readingLanguage()) choices.append({ code, fullLanguage(code) });
			}
			if (choices.isEmpty()) return;
			pickFrom(w, more->mapToGlobal(QPoint(more->width() - st::sideMin, more->height())), st::sideMin, choices,
				[this](QString code) { changeTranslation({ { u"to"_q, code } }); });
		})->setObjectName(u"translateOther"_q);
		menu->addAction(tr("Never translate %1").arg(spokenLanguage(language)), this, [=, this] {
			auto never = translation.state[u"never"].toArray();
			never.append(language);
			changeTranslation({ { u"never"_q, never } });
		});
		menu->addAction(tr("Hide this bar in this chat"), this, [=, this] {
			send(u"translate_chat"_q, { { u"conversation_id"_q, id }, { u"hide"_q, true } });
		});
		menu->popup(more->mapToGlobal(QPoint(more->width() - menu->sizeHint().width(), more->height())));
	});
	across->addWidget(more);
	translation.bar->hide();
	chat->addWidget(translation.bar);
}

void ChatWindow::State::changeTranslation(const QJsonObject &fields) {
	send(u"translate_set"_q, fields, [this](bool ok, QJsonObject now) {
		if (!ok) return;
		translation.state = now;
		translation.original.clear();
		translation.seen.clear();
		refreshThread();
		watchVisible();
	});
}

void ChatWindow::State::showTranslation() {
	const auto here = obj(conversation, "translate");
	const auto off = !translation.state.isEmpty() && !flag(translation.state, "on");
	const auto on = flag(here, "on");
	const auto refused = str(here, "engine") == u"device" && translation.notNow.contains(str(here, "language"));
	const auto bar = translation.single && !off && !str(here, "language").isEmpty() && !flag(here, "hidden") && !refused;
	translation.bar->setVisible(bar);
	if (bar) translation.turn->setText(on ? tr("Show original messages") : tr("Translate to %1").arg(fullLanguage(readingLanguage())));
	translateButton->setVisible(translation.supported && !here.isEmpty() && !off && !bar);
	translateButton->setCheckable(true);
	translateButton->setChecked(on);
}

// The two ways to turn it on, and who gets the messages then.
void ChatWindow::State::offerTranslation(QMenu *menu) {
	const auto engine = str(obj(conversation, "translate"), "engine");
	menu->addAction(tr("All messages"), this, [this] { turnTranslation(true); })->setObjectName(u"translateAllMessages"_q);
	menu->addAction(tr("From the next message on"), this, [this] { turnTranslation(true, true); })->setObjectName(u"translateNext"_q);
	const auto app = linkedChat() ? linkedApp(id.section(u':', 1, 1)) : QJsonObject();
	if (!app.isEmpty() && translation.state.contains(u"apps"_q) && !translatesApp(str(app, "app_id"))) {
		menu->addAction(tr("All %1 chats").arg(str(app, "name")), this, [=, this] { translateApp(app, true); })->setObjectName(u"translateAppChats"_q);
	}
	const auto who = engine == u"openrouter" ? tr("Messages others write here will go to OpenRouter and the company behind the model.")
		: engine == u"relay" ? tr("Messages others write here will be sent to our server, which translates them and doesn’t keep them.") : QString();
	if (who.isEmpty()) return;
	const auto note = label(who, u"meta"_q, true);
	note->setContentsMargins(st::inset, 0, st::inset, st::gap);
	note->setFixedWidth(st::sideMin);
	const auto line = new QWidgetAction(menu);
	line->setDefaultWidget(note);
	menu->addAction(line);
}

void ChatWindow::State::turnTranslation(bool on, bool next) {
	auto fields = QJsonObject{ { u"conversation_id"_q, id }, { u"on"_q, on } };
	if (next) fields.insert(u"from"_q, u"next"_q);
	send(u"translate_chat"_q, fields, [this](bool ok, QJsonObject) {
		if (!ok) return;
		translation.seen.clear();
		watchVisible();
	});
}

// The Mac does it itself where it can. Elsewhere it is our server, or what the person chooses.
void ChatWindow::State::firstTranslation(std::function<void()> then) {
	const auto engines = translation.state[u"engines"].toArray();
	auto choice = QJsonObject{ { u"engine"_q, u"device"_q }, { u"to"_q, readingLanguage() }, { u"on"_q, true }, { u"all"_q, false } };
	if (!engines.contains(u"device"_q)) {
		if (!engines.contains(u"relay"_q)) return translationSettings();
		const auto chat = id;
		if (!confirm(tr("Send messages to our server?"), serverNote(), tr("Translate")) || !online || id != chat) return;
		choice.insert(u"engine"_q, u"relay"_q);
		choice.insert(u"agreed"_q, true);
	}
	send(u"translate_set"_q, choice, [=, this](bool ok, QJsonObject now) {
		if (!ok) return;
		translation.state = now;
		then();
	});
}

bool ChatWindow::State::translatesApp(const QString &app) const {
	return !app.isEmpty() && flag(translation.state, "on") && translation.state[u"apps"].toArray().contains(app);
}

// All chats of a linked app, later ones too. Others wrote those words, so who gets them is asked every time.
void ChatWindow::State::translateApp(const QJsonObject &app, bool on) {
	const auto name = str(app, "name");
	const auto engine = str(translation.state, "engine");
	if (on && (engine.isEmpty() || str(translation.state, "to").isEmpty())) {
		return firstTranslation([=, this] { translateApp(app, true); });
	}
	if (on && !flag(translation.state, "on")) return translationSettings();
	auto fields = QJsonObject{ { u"app"_q, str(app, "app_id") }, { u"on"_q, on } };
	if (on && engine != u"device") {
		if (!confirm(tr("Translate all %1 chats?").arg(name), engine == u"openrouter"
			? tr("Messages others write in all your %1 chats, also in new ones, will go to OpenRouter and the company behind the model.").arg(name)
			: tr("Messages others write in all your %1 chats, also in new ones, will be sent to our server, which translates them and doesn’t keep them.").arg(name),
			tr("Translate")) || !online) return;
		fields.insert(u"agreed"_q, true);
	}
	send(u"translate_app"_q, fields, [=, this](bool ok, QJsonObject) {
		if (!ok) return;
		translation.seen.clear();
		loadTranslation();
		watchVisible();
		if (on) notify(tr("What others write in %1 now appears in %2. You can leave out single chats.").arg(name, fullLanguage(readingLanguage())));
	});
}

void ChatWindow::State::translateMessages(const QStringList &keys) {
	if (keys.isEmpty() || !translation.single) return;
	if (translation.state.isEmpty()) {
		return loadTranslation([=, this](bool ok) {
			if (ok) translateMessages(keys);
			else notify(tr("Couldn’t translate this. Try again."));
		});
	}
	const auto chat = id;
	if (str(translation.state, "engine").isEmpty() || str(translation.state, "to").isEmpty()) {
		return firstTranslation([=, this] { if (id == chat) translateMessages(keys); });
	}
	auto ids = QJsonArray();
	for (const auto &key : keys.mid(0, kAtOnce)) {
		ids.append(key);
		translation.original.remove(key);
	}
	const auto guard = QPointer<State>(this);
	send(u"translate_message"_q, { { u"conversation_id"_q, chat }, { u"item_ids"_q, ids } }, [=, this](bool ok, QJsonObject answer) {
		if (!ok) return;
		if (answer[u"nothing"].toArray().size() == ids.size()) {
			notify(ids.size() == 1 ? tr("There is nothing to translate in this message.") : tr("There is nothing to translate in these messages."));
		}
		translateNext(answer);
		auto from = QStringList();
		for (const auto value : answer[u"languages"].toArray()) from.append(value.toString());
		if (from.isEmpty() || str(translation.state, "engine") != u"device") return;
		const auto to = readingLanguage();
		ChatTranslator::ready(from, to, [=, this](QStringList here) {
			if (!guard) return;
			auto missing = from;
			missing.removeIf([&](const QString &each) { return here.contains(each); });
			if (missing.isEmpty()) return;
			getTranslationLanguage(missing.first(), to, [=, this](bool there) { if (there && id == chat) translateMessages(keys); });
		});
	});
}

// Apple asks the person itself. A no is remembered, and nothing offers this language again but the menu of a message.
void ChatWindow::State::getTranslationLanguage(const QString &from, const QString &to, std::function<void(bool)> done) {
	const auto guard = QPointer<State>(this);
	ChatTranslator::download(w, from, to, [=, this] {
		ChatTranslator::ready({ from }, to, [=, this](QStringList here) {
			if (!guard) return;
			if (here.isEmpty()) translation.notNow.insert(from);
			else translation.notNow.remove(from);
			QSettings().setValue(u"translate/notNow"_q, QStringList(translation.notNow.values()));
			refreshThread();
			done(!here.isEmpty());
		});
	});
}
