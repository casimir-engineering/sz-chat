#include "ChatFind.h"
#include "ChatWindowState.h"
#include "ChatTranslator.h"

#include <QtCore/QSettings>
#include <QtWidgets/QApplication>
#include <QtWidgets/QMenu>
#include <QtWidgets/QRadioButton>

using namespace ChatUi;

namespace {

constexpr auto kAtOnce = 40;
constexpr auto kPatience = 10'000;

}

// What was chosen for all chats. The bar and the menus need it before anybody opens the settings.
void ChatWindow::State::loadTranslation(std::function<void(bool)> then) {
	if (!translation.supported) return;
	askQuietly(u"translate_state"_q, {}, [=, this](bool ok, QJsonObject now) {
		if (ok) translation.state = now;
		if (ok) showTranslation();
		// Without it no chat offers a translation. “not_allowed” stays as it is.
		else if (translation.state.isEmpty() && str(now, "code") != u"not_allowed") translation.again.start();
		const auto first = ok && now.contains(u"first"_q) && !flag(now, "first");
		const auto chinese = ok && now.contains(u"chinese"_q) && now[u"chinese"].isNull();
		if (!first && !chinese) {
			if (then) then(ok);
			return;
		}
		// Said once: this app asks who is to translate, so chats may offer it before anybody was chosen. And that only
		// messages with Chinese characters are translated, until the person turns that off.
		auto fields = QJsonObject();
		if (first) fields.insert(u"first"_q, true);
		if (chinese) fields.insert(u"chinese"_q, true);
		if (const auto to = readingLanguage(); str(now, "to").isEmpty() && !to.isEmpty()) fields.insert(u"to"_q, to);
		askQuietly(u"translate_set"_q, fields, [=, this](bool done, QJsonObject next) {
			if (done) translation.state = next;
			if (done) showTranslation();
			if (then) then(true);
		});
	});
}

// Whether the open chat shows translations: ours, or those its linked app sends along.
bool ChatWindow::State::translatedHere() const {
	const auto here = obj(conversation, "translate");
	return flag(here, "on") || flag(here, "given");
}

// Whether somebody is there to translate, or can be offered. An own OpenRouter key is nothing to push people to.
bool ChatWindow::State::canTranslate() const {
	const auto engines = translation.state[u"engines"].toArray();
	return !str(translation.state, "engine").isEmpty() || engines.contains(u"device"_q) || engines.contains(u"relay"_q);
}

// Whether the linked app translated only some of what the open chat shows.
bool ChatWindow::State::restHere() const {
	const auto here = obj(conversation, "translate");
	return flag(here, "given") && flag(here, "rest") && !flag(here, "on") && canTranslate();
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
		if (restHere()) startTranslation(id, false, true);
		else if (translatedHere()) translateChat(id, false);
		else startTranslation(id);
	});
	translation.back = control(u"translateOriginal"_q, tr("Show original"), [this] { translateChat(id, false); });
	translation.back->setAccessibleName(tr("Show original messages"));
	across->addStretch();
	across->addWidget(translation.turn);
	across->addWidget(translation.back);
	across->addStretch();
	const auto more = iconButton(u"translateMore"_q, tr("More about translating this chat"), u"menu"_q);
	connect(more, &QPushButton::clicked, this, [=, this] {
		const auto here = obj(conversation, "translate");
		const auto language = str(here, "language");
		const auto menu = new QMenu(w);
		menu->setObjectName(u"translateBarMenu"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		menu->setProperty("chat", id);
		translation.menu = menu;
		addTranslationChoices(menu);
		menu->addAction(tr("Translate to another language…"), this, [=, this] {
			auto choices = QList<Choice>();
			for (const auto value : translation.state[u"languages"].toArray()) {
				const auto code = value.toString();
				if (code != readingLanguage()) choices.append({ code, fullLanguage(code) });
			}
			if (choices.isEmpty()) return;
			translation.menu = pickFrom(w, more->mapToGlobal(QPoint(more->width() - st::sideMin, more->height())), st::sideMin, choices,
				[this](QString code) { changeTranslation({ { u"to"_q, code } }); });
			translation.menu->setProperty("chat", id);
		})->setObjectName(u"translateOther"_q);
		menu->addAction(tr("Don’t translate %1").arg(spokenLanguage(language)), this, [=, this] {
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
	const auto nobody = flag(translation.state, "first") && str(translation.state, "engine").isEmpty();
	const auto off = !translation.state.isEmpty() && !flag(translation.state, "on") && !nobody;
	const auto on = translatedHere();
	const auto refused = str(here, "engine") == u"device" && translation.notNow.contains(str(here, "language"));
	// Without a way to translate, the button at the top still leads to the settings.
	const auto way = !nobody || on || canTranslate();
	const auto rest = restHere();
	const auto without = withoutAi(id);
	const auto bar = translation.single && !without && way && !off && !str(here, "language").isEmpty() && !flag(here, "hidden") && !refused;
	translation.bar->setVisible(bar);
	if (bar) {
		translation.turn->setText(rest ? tr("Translate the rest") : on ? tr("Show original messages")
			: tr("Translate to %1").arg(fullLanguage(readingLanguage())));
		translation.back->setVisible(rest);
	}
	translateButton->setVisible(translation.supported && !here.isEmpty() && !off && !bar && (!nobody || on || without || !str(here, "language").isEmpty()));
	translateButton->setCheckable(true);
	translateButton->setChecked(on);
	refreshWriting();
	closeTranslating();
}

// What is open about translating goes when the linked app turns out to want none of it.
void ChatWindow::State::closeTranslating() {
	if (translation.menu && withoutAi(translation.menu->property("chat").toString())) translation.menu->close();
	if (translation.question && withoutAi(translation.question->property("chat").toString())) translation.question->reject();
	for (const auto part : w->findChildren<QWidget*>(u"translateAppPart"_q)) {
		if (part->isHidden() || !withoutAi(part->property("chat").toString())) continue;
		part->hide();
		part->window()->adjustSize();
	}
	if (!withoutAi(id)) return;
	if (writing.key == draftKey) stopWriting();
	if (const auto box = translation.asking ? qobject_cast<QDialog*>(QApplication::activeModalWidget()) : nullptr) box->reject();
	const auto menu = qobject_cast<QMenu*>(QApplication::activePopupWidget());
	if (!menu || menu->objectName() != u"messageMenu") return;
	for (const auto entry : menu->actions()) {
		if (entry->objectName().startsWith(u"translate_")) entry->setVisible(false);
	}
}

// What else can be done with the open chat: all chats of its linked app, or only what is still to come.
void ChatWindow::State::addTranslationChoices(QMenu *menu) {
	const auto chat = id;
	if (withoutAi(chat)) return;
	const auto app = appOf(chat);
	if (!app.isEmpty() && translation.state.contains(u"apps"_q)) {
		const auto all = translatesApp(str(app, "app_id"));
		menu->addAction((all ? tr("Stop translating all %1 chats") : tr("Translate all %1 chats")).arg(appTitle(app)), this, [=, this] {
			if (all) translateApp(app, false);
			else startTranslation(chat, true);
		})->setObjectName(u"translateAppChats"_q);
	}
	if (!translatedHere() && !str(translation.state, "engine").isEmpty()) {
		menu->addAction(tr("Translate from the next message on"), this, [=, this] { translateChat(chat, true, true); })
			->setObjectName(u"translateNext"_q);
	}
}

QJsonObject ChatWindow::State::appOf(const QString &chat) const {
	return chat.startsWith(u"app:"_q) ? linkedApp(chat.section(u':', 1, 1)) : QJsonObject();
}

bool ChatWindow::State::withoutAi(const QJsonObject &app) {
	return app[u"ai"].isBool() && !flag(app, "ai");
}

// The chat, its row and its app learn it one after the other, so one of them is enough.
bool ChatWindow::State::withoutAi(const QString &chat) const {
	return chat.startsWith(u"app:"_q) && ((chat == id && withoutAi(obj(conversation, "app"))) || withoutAi(appOf(chat))
		|| withoutAi(obj(row(chat), "app")));
}

// Its name comes from the linked app, however long.
QString ChatWindow::State::appTitle(const QJsonObject &app) const {
	return w->fontMetrics().elidedText(legible(str(app, "name")).simplified(), Qt::ElideRight, st::sideMin / 2);
}

void ChatWindow::State::translateChat(const QString &chat, bool on, bool next, std::function<void()> then) {
	auto fields = QJsonObject{ { u"conversation_id"_q, chat }, { u"on"_q, on } };
	if (next) fields.insert(u"from"_q, u"next"_q);
	send(u"translate_chat"_q, fields, [=, this](bool ok, QJsonObject) {
		if (!ok) return;
		translation.seen.clear();
		watchVisible();
		if (then) then();
	});
}

// What a person has agreed to before, on this computer and in this profile.
bool ChatWindow::State::agreedTo(const QString &what) const {
	return QSettings().value(keptKey("translation")).toStringList().contains(what);
}

void ChatWindow::State::rememberAgreed(const QStringList &what) {
	auto settings = QSettings();
	auto known = settings.value(keptKey("translation")).toStringList();
	known.append(what);
	known.removeDuplicates();
	settings.setValue(keptKey("translation"), known);
}

// A click on “Translate”. In a linked app it asks once whether all its chats are meant, and with `every` only if the
// person never heard who gets the words.
void ChatWindow::State::startTranslation(const QString &chat, bool every, bool rest) {
	// There only what the linked app itself translated is shown again.
	if (withoutAi(chat)) return translateChat(chat, true);
	loadTranslation([=, this](bool ok) {
		if (!ok) return notify(tr("Couldn’t complete that action. Try again."));
		const auto engine = str(translation.state, "engine");
		const auto app = translation.state.contains(u"apps"_q) ? appOf(chat) : QJsonObject();
		const auto key = str(app, "app_id");
		if (engine.isEmpty() || str(translation.state, "to").isEmpty()) {
			if (app.isEmpty()) return firstTranslation([=, this] { translateChat(chat, true); });
			if (every || rest) return askTranslation(app, chat);
			// The linked app may send translations itself. Then nobody has to be chosen.
			return askQuietly(u"translate_chat"_q, { { u"conversation_id"_q, chat }, { u"on"_q, true } }, [=, this](bool done, QJsonObject error) {
				if (done) {
					translation.seen.clear();
					watchVisible();
				} else if (str(error, "code") == u"not_allowed") {
					askTranslation(app, chat);
				} else {
					notify(tr("Couldn’t complete that action. Try again."));
				}
			});
		}
		if (app.isEmpty() || translatesApp(key) || (!every && agreedTo(engine + u"/"_q + key))) return translateChat(chat, true);
		if (every && (engine == u"device" || agreedTo(engine))) return settleTranslation(app, chat, engine, true);
		askTranslation(app, chat);
	});
}

// All chats of the linked app, or only this one. Without a chat there is only the first.
void ChatWindow::State::askTranslation(const QJsonObject &app, const QString &chat) {
	if (!online || translation.question || withoutAi(app)) return;
	const auto engines = translation.state[u"engines"].toArray();
	const auto now = str(translation.state, "engine");
	const auto engine = !now.isEmpty() ? now : engines.contains(u"device"_q) ? u"device"_q : engines.contains(u"relay"_q) ? u"relay"_q : QString();
	if (engine.isEmpty()) return translationSettings();
	const auto popup = new QDialog(dialog && dialog->isVisible() ? static_cast<QWidget*>(dialog) : below());
	translation.question = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"translateQuestion"_q);
	popup->setProperty("chat", u"app:%1:"_q.arg(str(app, "app_id")));
	popup->setWindowTitle(tr("Translate to %1").arg(fullLanguage(readingLanguage())));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(label(popup->windowTitle(), u"name"_q, true));
	auto free = static_cast<QRadioButton*>(nullptr);
	if (engine == u"openrouter" && flag(translation.state, "keeps") && engines.contains(u"relay"_q)) {
		free = new QRadioButton(tr("Free"));
		free->setObjectName(u"translateFree"_q);
		const auto paid = new QRadioButton(tr("With your OpenRouter key"));
		paid->setObjectName(u"translatePaid"_q);
		paid->setChecked(true);
		box->addWidget(free);
		box->addWidget(paid);
	}
	const auto who = label({}, {}, true);
	who->setObjectName(u"translateWho"_q);
	box->addWidget(who);
	box->addWidget(label(tr("New messages arrive translated, older ones when you scroll to them."), {}, true));
	const auto chosen = [=] { return free && free->isChecked() ? u"relay"_q : engine; };
	const auto say = [=, this] {
		const auto one = chosen();
		auto text = QString();
		if (one != u"device" && (one != now || !agreedTo(one))) {
			text = one == u"openrouter" ? tr("What others write goes to OpenRouter and the company behind the model. Your key pays for it.")
				: tr("What others write goes to our server, which translates it and doesn’t keep it.");
		}
		if (free && free->isChecked()) text += u" "_q + tr("Your other translated chats change to it too.");
		who->setText(text);
		who->setVisible(!text.isEmpty());
	};
	say();
	// Its own size hint reckons with a narrower text.
	const auto fit = [=] { popup->setFixedHeight(box->totalHeightForWidth(popup->width())); };
	if (free) connect(free, &QRadioButton::toggled, popup, [=] {
		say();
		fit();
	});
	const auto answer = [=, this](bool every) {
		const auto one = chosen();
		popup->accept();
		if (online) settleTranslation(app, chat, one, every);
	};
	box->addSpacing(st::gap);
	const auto all = button(tr("All %1 chats").arg(appTitle(app)), u"translateAll"_q, u"primary"_q);
	all->setDefault(true);
	connect(all, &QPushButton::clicked, popup, [=] { answer(true); });
	box->addWidget(all);
	if (!chat.isEmpty()) {
		const auto one = button(tr("Only this chat"), u"translateOne"_q);
		connect(one, &QPushButton::clicked, popup, [=] { answer(false); });
		box->addWidget(one);
	}
	const auto cancel = button(tr("Cancel"), u"translateCancel"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	box->addWidget(cancel);
	popup->show();
	fit(); // Only now the feedback button is in it.
	all->setFocus();
}

// Does what was answered. Only what worked is remembered, so a failure asks again.
void ChatWindow::State::settleTranslation(const QJsonObject &app, const QString &chat, const QString &engine, bool every) {
	if (withoutAi(u"app:%1:"_q.arg(str(app, "app_id")))) return;
	const auto now = str(translation.state, "engine");
	if (engine != now || str(translation.state, "to").isEmpty()) {
		auto fields = QJsonObject{ { u"engine"_q, engine }, { u"to"_q, readingLanguage() }, { u"on"_q, true },
			{ u"all"_q, !now.isEmpty() && flag(translation.state, "all") } };
		if (engine != u"device") fields.insert(u"agreed"_q, true);
		return send(u"translate_set"_q, fields, [=, this](bool ok, QJsonObject next) {
			if (!ok) return;
			translation.state = next;
			showTranslation();
			if (str(next, "engine") == engine && !str(next, "to").isEmpty()) settleTranslation(app, chat, engine, every);
		});
	}
	const auto key = str(app, "app_id");
	const auto keep = [=, this] { rememberAgreed({ engine, engine + u"/"_q + key }); };
	if (!every) return translateChat(chat, true, false, keep);
	send(u"translate_app"_q, { { u"app"_q, key }, { u"on"_q, true }, { u"agreed"_q, true } }, [=, this](bool ok, QJsonObject) {
		if (!ok) return;
		translation.seen.clear();
		loadTranslation();
		watchVisible();
		notify(tr("What others write in %1 now appears in %2. You can leave out single chats.").arg(legible(str(app, "name")), fullLanguage(readingLanguage())));
		if (chat.isEmpty()) return keep();
		// One that was turned off before stays off, but this is where the person asked for it.
		glance(u"conversation_preview"_q, { { u"conversation_id"_q, chat } }, [=, this](QJsonObject data) {
			if (flag(obj(data, "translate"), "on")) keep();
			else translateChat(chat, true, false, keep);
		});
	});
}

// One look at a view. Nothing comes back if it takes too long or the profile changes meanwhile.
void ChatWindow::State::glance(const QString &view, const QJsonObject &params, std::function<void(QJsonObject)> done) {
	if (!online) return;
	const auto owner = account;
	const auto token = host->subscribe(view, params);
	const auto wait = new QObject(this);
	const auto end = [=, this] {
		wait->deleteLater();
		if (online) host->unsubscribe(token);
	};
	connect(host, &FriendsClient::snapshot, wait, [=, this](const QString &key, const QString &, const QJsonObject &data) {
		if (key != token) return;
		wait->disconnect();
		host->disconnect(wait);
		end();
		if (online && account == owner) done(data);
	});
	QTimer::singleShot(kPatience, wait, end);
}

// The Mac does it itself where it can. Elsewhere it is our server, or what the person chooses.
void ChatWindow::State::firstTranslation(std::function<void()> then) {
	const auto engines = translation.state[u"engines"].toArray();
	auto choice = QJsonObject{ { u"engine"_q, u"device"_q }, { u"to"_q, readingLanguage() }, { u"on"_q, true }, { u"all"_q, false } };
	if (!engines.contains(u"device"_q)) {
		if (!engines.contains(u"relay"_q)) return translationSettings();
		const auto chat = id;
		translation.asking = true;
		const auto agreed = confirm(tr("Send messages to our server?"), serverNote(), tr("Translate"));
		translation.asking = false;
		if (!agreed || !online || id != chat) return;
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

// All chats of a linked app, later ones too, where no chat is open. Who gets the words is asked until the person agreed.
void ChatWindow::State::translateApp(const QJsonObject &app, bool on) {
	if (on) {
		if (withoutAi(app)) return;
		const auto engine = str(translation.state, "engine");
		const auto nobody = engine.isEmpty() || str(translation.state, "to").isEmpty();
		if (!nobody && !flag(translation.state, "on")) return translationSettings();
		if (!nobody && (engine == u"device" || agreedTo(engine))) return settleTranslation(app, {}, engine, true);
		return askTranslation(app, {});
	}
	send(u"translate_app"_q, { { u"app"_q, str(app, "app_id") }, { u"on"_q, false } }, [this](bool ok, QJsonObject) {
		if (!ok) return;
		translation.seen.clear();
		loadTranslation();
		watchVisible();
	});
}

void ChatWindow::State::translateMessages(const QStringList &keys) {
	if (keys.isEmpty() || !translation.single || withoutAi(id)) return;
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
