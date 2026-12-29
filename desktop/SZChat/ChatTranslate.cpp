#include "ChatFind.h"
#include "ChatWindowState.h"
#include "ChatModels.h"
#include "ChatSecret.h"
#include "ChatTranslator.h"

#include <QtCore/QJsonDocument>
#include <QtCore/QLocale>
#include <QtCore/QSettings>
#include <QtCore/QSignalBlocker>
#include <QtGui/QGuiApplication>
#include <QtGui/QScreen>
#include <QtNetwork/QNetworkReply>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QFormLayout>
#include <QtWidgets/QMenu>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QWidgetAction>

using namespace ChatUi;

#if !defined(Q_OS_MACOS) && !defined(Q_OS_WIN) && !defined(Q_OS_LINUX)
namespace ChatSecret {

bool kept() {
	return false;
}

Result read(const QString &, QString *) {
	return Result::Closed;
}

Result write(const QString &, const QString &) {
	return Result::Closed;
}

Result seal(const QString &, const QByteArray &, QByteArray *) {
	return Result::Closed;
}

Result unseal(const QString &, const QByteArray &, QByteArray *) {
	return Result::Closed;
}

Result forget(const QString &) {
	return Result::Closed;
}

}
#endif

#ifndef Q_OS_MACOS
namespace ChatTranslator {

bool offered() {
	return false;
}

void answer(const QJsonObject &job, std::function<void(QJsonObject)> done) {
	done({ { u"job"_q, job[u"job"] }, { u"error"_q, u"failed"_q } });
}

void ready(const QStringList &, const QString &, std::function<void(QStringList)> done) {
	done({});
}

void download(QWidget *, const QString &, const QString &, std::function<void()> done) {
	done();
}

}
#endif

namespace {

constexpr auto kSeen = 40; // The most messages the library takes at once.
constexpr auto kReply = 1024 * 1024;

bool plainKey(const QString &key) {
	return !key.isEmpty() && std::all_of(key.begin(), key.end(), [](QChar c) { return c.unicode() > 32 && c.unicode() < 127; });
}

QString languageName(const QString &code) {
	static const auto names = QHash<QString, const char*>{
		{ u"en"_q, QT_TRANSLATE_NOOP("QObject", "English") },
		{ u"zh-Hans"_q, QT_TRANSLATE_NOOP("QObject", "Simplified Chinese") },
		{ u"zh-Hant"_q, QT_TRANSLATE_NOOP("QObject", "Traditional Chinese") },
		{ u"fr"_q, QT_TRANSLATE_NOOP("QObject", "French") },
		{ u"de"_q, QT_TRANSLATE_NOOP("QObject", "German") },
		{ u"es"_q, QT_TRANSLATE_NOOP("QObject", "Spanish") },
		{ u"it"_q, QT_TRANSLATE_NOOP("QObject", "Italian") },
		{ u"pt"_q, QT_TRANSLATE_NOOP("QObject", "Portuguese") },
		{ u"nl"_q, QT_TRANSLATE_NOOP("QObject", "Dutch") },
		{ u"ja"_q, QT_TRANSLATE_NOOP("QObject", "Japanese") },
		{ u"ko"_q, QT_TRANSLATE_NOOP("QObject", "Korean") },
		{ u"ru"_q, QT_TRANSLATE_NOOP("QObject", "Russian") },
		{ u"vi"_q, QT_TRANSLATE_NOOP("QObject", "Vietnamese") },
		{ u"th"_q, QT_TRANSLATE_NOOP("QObject", "Thai") },
		{ u"ar"_q, QT_TRANSLATE_NOOP("QObject", "Arabic") },
		{ u"hi"_q, QT_TRANSLATE_NOOP("QObject", "Hindi") },
	};
	const auto name = names.value(code);
	return name ? QObject::tr(name) : code;
}

QString engineNote(const QString &engine) {
	return engine == u"device" ? QObject::tr("Messages stay on your device. You’re asked before a language is downloaded.")
		: engine == u"openrouter" ? QObject::tr("You choose the model and pay with your own key. Messages go to OpenRouter and the company behind the model.")
		: engine == u"relay" ? QObject::tr("Free. Messages are sent to our server, which translates them and doesn’t keep them.")
		: QString();
}

}

namespace ChatUi {

QString serverNote() {
	return QObject::tr("The messages you translate and the chats you turn on, including what others wrote to you, go to our server, encrypted on the way. It translates them for free and doesn’t keep them.");
}

// Chinese in either script is one language to its readers.
QString spokenLanguage(const QString &code) {
	return code.startsWith(u"zh") ? QObject::tr("Chinese") : languageName(code);
}

QString fullLanguage(const QString &code) {
	return languageName(code);
}

// The first of the person’s own languages that is on the list.
QString ownLanguage(const QStringList &known) {
	for (const auto &language : QLocale::system().uiLanguages()) {
		if (language.startsWith(u"zh")) {
			const auto old = language.contains(u"Hant") || language.contains(u"TW") || language.contains(u"HK") || language.contains(u"MO");
			return old ? u"zh-Hant"_q : u"zh-Hans"_q;
		}
		const auto base = language.section(u'-', 0, 0);
		if (known.contains(base)) return base;
	}
	return u"en"_q;
}

}

QString ChatWindow::State::translationKey() {
	if (translation.owner == account) return translation.key;
	translation.key.clear();
	translation.owner.clear();
	const auto found = ChatSecret::read(account, &translation.key);
	translation.passing = found == ChatSecret::Result::Closed;
	// A closed store may be open the next time.
	if (!translation.passing) translation.owner = account;
	return translation.key;
}

bool ChatWindow::State::keepKey(const QString &key) {
	if (!plainKey(key)) {
		notify(tr("Check your OpenRouter key."));
		return false;
	}
	translation.passing = ChatSecret::write(account, key) != ChatSecret::Result::Done;
	translation.key = key;
	translation.owner = account;
	if (translation.passing && ChatSecret::kept()) notify(tr("Couldn’t save your key. It works until you quit SZ Chat."));
	return true;
}

void ChatWindow::State::forgetTranslationKey(const QString &owner) {
	const auto gone = ChatSecret::forget(owner);
	if (translation.owner == owner) {
		translation.key.clear();
		// Until it is certain that nothing is left, the store is asked again.
		if (gone == ChatSecret::Result::Closed) translation.owner.clear();
	}
}

// Asks without a notice when it fails: nobody did anything.
void ChatWindow::State::askQuietly(const QString &command, const QJsonObject &fields, Handler done) {
	if (!online) return;
	const auto key = host->send(command, fields);
	translation.quiet.insert(key);
	callbacks.insert(key, std::move(done));
}

void ChatWindow::State::translationMenu() {
	const auto here = obj(conversation, "translate");
	if (here.isEmpty()) return;
	const auto menu = new QMenu(w);
	menu->setObjectName(u"translateMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	const auto chat = id;
	const auto on = translatedHere();
	menu->setProperty("chat", chat);
	if (withoutAi(chat)) {
		menu->addAction(on ? tr("Show original messages") : tr("Show translated messages"), this, [=, this] { translateChat(chat, !on); })
			->setObjectName(u"translateThis"_q);
		menu->popup(translateButton->mapToGlobal(QPoint(0, translateButton->height())));
		return translateButton->setChecked(on);
	}
	translation.menu = menu;
	if (translation.single) {
		if (restHere()) {
			menu->addAction(tr("Translate the rest"), this, [=, this] { startTranslation(chat, false, true); })->setObjectName(u"translateRest"_q);
		}
		menu->addAction(on ? tr("Show original messages") : tr("Translate this chat"), this, [=, this] {
			if (on) translateChat(chat, false);
			else startTranslation(chat);
		})->setObjectName(u"translateThis"_q);
		addTranslationChoices(menu);
	} else {
		const auto entry = menu->addAction(tr("Translate this chat"), this, [=, this] {
			send(u"translate_chat"_q, { { u"conversation_id"_q, chat }, { u"on"_q, !on } }, [this](bool ok, QJsonObject) {
				if (ok) translation.seen.clear();
				if (ok) watchVisible();
			});
		});
		entry->setObjectName(u"translateChat"_q);
		entry->setCheckable(true);
		entry->setChecked(on);
		const auto engine = str(here, "engine");
		const auto who = engine == u"openrouter" ? tr("Messages others write here go to OpenRouter and the company behind the model.")
			: engine == u"relay" ? tr("Messages others write here are sent to our server, which translates them and doesn’t keep them.") : QString();
		if (!who.isEmpty()) {
			const auto note = label(who, u"meta"_q, true);
			note->setContentsMargins(st::inset, 0, st::inset, st::gap);
			note->setFixedWidth(st::sideMin);
			const auto line = new QWidgetAction(menu);
			line->setDefaultWidget(note);
			menu->addAction(line);
		}
	}
	menu->addSeparator();
	menu->addAction(tr("Translation settings…"), this, &State::translationSettings);
	menu->popup(translateButton->mapToGlobal(QPoint(0, translateButton->height())));
	// Only shows the menu. What is on follows from the chat.
	translateButton->setChecked(on);
}

// Tells the library which messages are on screen. It translates no others.
void ChatWindow::State::watchVisible() {
	if (!translation.supported) return;
	translation.timer.start(150);
}

void ChatWindow::State::reportVisible() {
	const auto front = online && !id.isEmpty() && pages->currentWidget() == thread && w->isVisible() && !w->isMinimized()
		&& qApp->applicationState() == Qt::ApplicationActive;
	const auto here = front && flag(obj(conversation, "translate"), "on");
	auto keys = QJsonArray();
	auto seen = QStringList();
	if (here) {
		const auto view = history->viewport();
		for (auto i = messages->count(); i-- > 0 && keys.size() < kSeen;) {
			const auto line = messages->itemAt(i)->widget();
			const auto key = line ? line->property("item").toString() : QString();
			if (key.isEmpty() || !QRect(line->mapTo(view, QPoint()), line->size()).intersects(view->rect())) continue;
			for (const auto &each : keysOf(line)) {
				const auto item = itemWith(each);
				keys.append(each);
				seen.append(each + u'\n' + quoted(item).body + voiceWords(item));
			}
		}
	}
	const auto chat = here ? id : QString();
	if (chat == translation.chat && seen == translation.seen) return;
	const auto before = std::exchange(translation.chat, chat);
	translation.seen = seen;
	if (keys.isEmpty() && before.isEmpty()) return;
	askQuietly(u"translate_visible"_q, { { u"conversation_id"_q, chat.isEmpty() ? before : chat }, { u"item_ids"_q, keys } },
		[this](bool ok, QJsonObject answer) { if (ok) translateNext(answer); });
}

// Does the piece of work the library handed out, and then the one that its answer holds.
void ChatWindow::State::translateNext(const QJsonObject &answer) {
	auto job = obj(answer, "job");
	if (job.isEmpty()) return;
	// The same work once more, after a connection that didn’t come about.
	const auto after = job.take(u"after"_q).toInt();
	if (after > 0) {
		QTimer::singleShot(std::min(after, 5) * 1000, this, [=, this, closed = translation.closed] {
			if (closed == translation.closed) return translateNext({ { u"job"_q, job } });
			// The words can be out of a chat that is closed to this by now, and the work doesn’t say which.
			askQuietly(u"translate_result"_q, { { u"job"_q, job[u"job"] }, { u"error"_q, u"failed"_q } },
				[this](bool ok, QJsonObject next) { if (ok) translateNext(next); });
		});
		return;
	}
	const auto guard = QPointer<State>(this);
	const auto done = [=, this](QJsonObject result) {
		if (!guard) return;
		askQuietly(u"translate_result"_q, result, [this](bool ok, QJsonObject next) { if (ok) translateNext(next); });
	};
	if (str(job, "engine") == u"device") return ChatTranslator::answer(job, done);
	if (str(job, "engine") == u"openrouter") return translateOnline(job, done);
	done({ { u"job"_q, job[u"job"] }, { u"error"_q, u"failed"_q } });
}

void ChatWindow::State::translateOnline(const QJsonObject &job, std::function<void(QJsonObject)> done) {
	const auto give = [=](const QString &field, const QJsonValue &value, int wait = 0) {
		auto result = QJsonObject{ { u"job"_q, job[u"job"] }, { field, value } };
		if (wait > 0) result.insert(u"retry_after"_q, wait);
		done(result);
	};
	const auto key = translationKey();
	if (key.isEmpty()) return give(u"error"_q, u"key"_q);
	const auto read = [=](const QByteArray &bytes) {
		const auto choices = QJsonDocument::fromJson(bytes).object()[u"choices"].toArray();
		const auto content = choices.isEmpty() ? QString() : str(obj(choices.first().toObject(), "message"), "content");
		if (content.isEmpty()) give(u"error"_q, u"failed"_q);
		else give(u"content"_q, content);
	};
	const auto body = QJsonDocument(obj(job, "body")).toJson(QJsonDocument::Compact);
#ifdef SZCHAT_LOCAL_ONLY
	w->setProperty("translateTestBody", body);
	const auto status = w->property("translateTestStatus").toInt();
	const auto test = w->property("translateTestResponse").toByteArray();
	QTimer::singleShot(0, this, [=] {
		if (status == 401) give(u"error"_q, u"key"_q);
		else read(test);
	});
#else
	if (!translation.network) translation.network = new QNetworkAccessManager(this);
	auto http = QNetworkRequest(QUrl(u"https://openrouter.ai/api/v1/chat/completions"_q));
	http.setTransferTimeout(80000);
	http.setAttribute(QNetworkRequest::CookieLoadControlAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::CookieSaveControlAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::ManualRedirectPolicy);
	http.setAttribute(QNetworkRequest::CacheLoadControlAttribute, QNetworkRequest::AlwaysNetwork);
	http.setAttribute(QNetworkRequest::CacheSaveControlAttribute, false);
	http.setHeader(QNetworkRequest::ContentTypeHeader, u"application/json"_q);
	http.setRawHeader("Authorization", QByteArray("Bearer ") + key.toUtf8());
	const auto reply = translation.network->post(http, body);
	connect(reply, &QNetworkReply::readyRead, this, [reply] {
		if (reply->bytesAvailable() > kReply) reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=] {
		reply->deleteLater();
		const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		if (!status) return give(u"error"_q, u"offline"_q);
		if (status == 401) return give(u"error"_q, u"key"_q);
		if (status == 402) return give(u"error"_q, u"credit"_q);
		if (status == 429) return give(u"error"_q, u"busy"_q, reply->rawHeader("Retry-After").toInt());
		if (status != 200 || reply->error() != QNetworkReply::NoError) return give(u"error"_q, u"failed"_q);
		read(reply->readAll());
	});
#endif
}

void ChatWindow::State::translateAgain(const QJsonObject &item) {
	const auto again = [=, this, chat = id, key = itemKey(item)] {
		send(u"translate_retry"_q, { { u"conversation_id"_q, chat }, { u"item_id"_q, key } },
			[this](bool ok, QJsonObject answer) { if (ok) translateNext(answer); });
	};
	const auto state = obj(item, "translation");
	if (str(state, "reason") == u"key") return translationSettings();
	if (str(state, "reason") != u"language") return again();
	const auto from = str(state, "from");
	askQuietly(u"translate_state"_q, {}, [=, this](bool ok, QJsonObject now) {
		if (!ok || from.isEmpty()) return again();
		// It helps every message in that language, not only this one.
		getTranslationLanguage(from, str(now, "to"), [this](bool) { saveTranslation({}); });
	});
}

void ChatWindow::State::translationSettings() {
	if (!online || dialog || !translation.supported || (!currentCall.isEmpty() && !compact)) return;
	send(u"translate_state"_q, {}, [this](bool ok, QJsonObject now) {
		if (ok && !dialog) editTranslation(now);
	});
}

void ChatWindow::State::editTranslation(const QJsonObject &now) {
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"translationDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Translation"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto on = settingCheck(box, u"translateMessages"_q, tr("Translate messages"), flag(now, "on"));
	box->addWidget(label(tr("Messages in other languages appear in yours. You can always see the original."), u"meta"_q, true));

	const auto more = new QWidget();
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
	// A small notebook’s screen is lower than all of this.
	const auto scroll = new QScrollArea();
	scroll->setWidgetResizable(true);
	scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	scroll->setWidget(more);
	box->addWidget(scroll, 1);
#else
	box->addWidget(more, 1);
#endif
	const auto rest = new QVBoxLayout(more);
	rest->setContentsMargins(0, st::gap, 0, 0);
	rest->setSpacing(st::gap);
	auto known = QStringList();
	for (const auto value : now[u"languages"].toArray()) known.append(value.toString());
	const auto to = new LongCombo();
	to->setObjectName(u"translateTo"_q);
	for (const auto &code : known) to->addItem(languageName(code), code);
	const auto own = str(now, "to").isEmpty() ? ownLanguage(known) : str(now, "to");
	to->setCurrentIndex(std::max(0, to->findData(own)));
	const auto form = new QFormLayout();
	form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
	form->addRow(tr("My language"), to);
	const auto engines = new QComboBox();
	engines->setObjectName(u"translateEngine"_q);
	for (const auto value : now[u"engines"].toArray()) {
		const auto engine = value.toString();
		const auto name = engine == u"device" ? tr("This Mac") : engine == u"openrouter" ? tr("OpenRouter")
			: engine == u"relay" ? tr("SZ Chat") : QString();
		if (!name.isEmpty()) engines->addItem(name, engine);
	}
	engines->setCurrentIndex(std::max(0, engines->findData(str(now, "engine"))));
	form->addRow(tr("Translated by"), engines);
	rest->addLayout(form);
	const auto about = label({}, u"meta"_q, true);
	about->setObjectName(u"engineNote"_q);
	rest->addWidget(about);

	const auto service = new QWidget();
	const auto parts = new QVBoxLayout(service);
	parts->setContentsMargins(0, 0, 0, 0);
	parts->setSpacing(st::gap);
	const auto access = new QFormLayout();
	parts->addLayout(access);
	access->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
	const auto model = new QLineEdit(str(now, "model"));
	model->setObjectName(u"translateModel"_q);
	model->setMaxLength(128);
	const auto models = new QHBoxLayout();
	models->addWidget(model, 1);
	models->addWidget(control(u"chooseTranslateModel"_q, tr("Choose a model"), [=, this] {
		chooseModel(popup, model->text().trimmed(), [guard = QPointer<QLineEdit>(model)](QString name) {
			if (guard) guard->setText(name);
		});
	}));
	access->addRow(tr("Model"), models);
	const auto key = new QLineEdit();
	key->setObjectName(u"translateKey"_q);
	key->setEchoMode(QLineEdit::Password);
	key->setMaxLength(512);
	const auto keys = new QHBoxLayout();
	keys->addWidget(key, 1);
	const auto forget = button(tr("Forget key"), u"forgetTranslateKey"_q);
	keys->addWidget(forget);
	access->addRow(tr("OpenRouter key"), keys);
	const auto place = label({}, u"meta"_q, true);
	place->setObjectName(u"translateKeyNote"_q);
	parts->addWidget(place); // In the form it would get the height of a much narrower text.
	const auto showKey = [=, this] {
		const auto there = !translationKey().isEmpty();
		forget->setVisible(there);
		key->setPlaceholderText(there ? tr("Your key is saved") : tr("Paste your key"));
		if (there && translation.passing) key->setPlaceholderText(tr("Your key is set"));
		place->setText(translation.passing
			? tr("SZ Chat can’t open this Mac’s keychain. You’ll need to enter the key again after you quit SZ Chat.")
			: tr("Your key stays in this Mac’s keychain."));
	};
	showKey();
	connect(forget, &QPushButton::clicked, popup, [=, this] {
		forgetTranslationKey(account);
		key->clear();
		showKey();
		if (!translationKey().isEmpty()) notify(tr("Couldn’t delete your key. Try again."));
	});
	rest->addWidget(service);
	const auto all = settingCheck(rest, u"translateAll"_q, tr("Translate all chats"), flag(now, "all"));
	all->setVisible(translation.single);
	const auto chats = label(translation.single ? tr("Or click “Translate” above a chat in another language, or right-click a message.")
		: tr("Now turn on “Translate this chat” in the chats you want."), u"meta"_q, true);
	rest->addWidget(chats);

	// Whoever reads Chinese gets the others translated.
	const auto writes = canWriteTranslated();
	const auto only = new QWidget();
	const auto onlyBox = new QVBoxLayout(only);
	onlyBox->setContentsMargins(0, 0, 0, 0);
	onlyBox->setSpacing(st::gap);
	const auto chinese = settingCheck(onlyBox, u"translateChinese"_q, tr("Only translate messages with Chinese characters"), flag(now, "chinese"));
	onlyBox->addWidget(label(tr("Messages in other languages stay as they are. You can still translate one from its menu."), u"meta"_q, true));
	rest->addWidget(only);
	const auto whenWriting = settingCheck(rest, u"translateWritingOn"_q, tr("Translate button when writing"), writingButton());
	const auto buttonNote = label(tr("Left of the paperclip. It puts your message into the other person’s language. You see it before you send it."), u"meta"_q, true);
	rest->addWidget(buttonNote);
	whenWriting->setVisible(writes);
	buttonNote->setVisible(writes);

	rest->addWidget(label(tr("Never translate"), u"section"_q));
	rest->addWidget(label(tr("Languages you read yourself."), u"meta"_q, true));
	const auto never = new QListWidget();
	never->setObjectName(u"neverTranslate"_q);
	never->setMinimumHeight(3 * st::row);
	const auto left = now[u"never"].toArray();
	for (const auto &code : known) {
		if (code == u"zh-Hant") continue; // Who reads one reads the other.
		const auto item = new QListWidgetItem(spokenLanguage(code), never);
		item->setData(Qt::UserRole, code);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(left.contains(code) ? Qt::Checked : Qt::Unchecked);
	}
	// One’s own language is never translated anyway.
	const auto mine = [=](const QListWidgetItem *item) {
		return item->data(Qt::UserRole).toString().section(u'-', 0, 0) == to->currentData().toString().section(u'-', 0, 0);
	};
	const auto findNever = new ListSearch(never, [=](const QString &query) {
		auto count = ListSearch::Count();
		for (auto i = 0; i < never->count(); ++i) {
			const auto item = never->item(i);
			const auto shown = !mine(item) && ListSearch::matches(item->text(), query);
			item->setHidden(!shown);
			if (mine(item)) continue;
			++count.all;
			count.shown += shown ? 1 : 0;
		}
		return count;
	});
	findNever->setPlaceholderText(tr("Search languages"));
	findNever->setAccessibleName(findNever->placeholderText());
	rest->addWidget(findNever);
	rest->addWidget(never, 1);

	const auto update = [=, this] {
		const auto engine = engines->currentData().toString();
		more->setVisible(on->isChecked());
		only->setVisible(writes && !to->currentData().toString().startsWith(u"zh"));
		about->setText(engineNote(engine));
		service->setVisible(engine == u"openrouter");
		chats->setVisible(translation.single ? !all->isChecked()
			: engine != u"device" && (engine != str(now, "engine") || !now[u"chats"].toInt()));
		findNever->refresh();
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
		const auto whole = rest->totalHeightForWidth(popup->width() - 2 * st::margin - st::gap);
		scroll->setFixedHeight(std::min(whole, w->screen()->availableGeometry().height() - 4 * st::header));
		scroll->setVisible(on->isChecked());
#endif
		popup->layout()->activate();
		popup->adjustSize();
	};
	connect(on, &QCheckBox::toggled, popup, update);
	connect(all, &QCheckBox::toggled, popup, update);
	connect(engines, &QComboBox::currentIndexChanged, popup, update);
	connect(to, &QComboBox::currentIndexChanged, popup, update);

	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelTranslation"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	foot->addWidget(cancel);
	const auto save = button(tr("Save"), u"saveTranslation"_q, u"primary"_q);
	save->setDefault(true);
	foot->addWidget(save);
	box->addLayout(foot);
	connect(save, &QPushButton::clicked, popup, [=, this] {
		if (!online || dialog != popup) return;
		if (!on->isChecked()) {
			if (!flag(now, "on")) return popup->accept();
			return saveTranslation({ { u"on"_q, false } });
		}
		const auto engine = engines->currentData().toString();
		auto fields = QJsonObject{ { u"on"_q, true }, { u"engine"_q, engine }, { u"to"_q, to->currentData().toString() } };
		auto languages = QJsonArray();
		for (auto i = 0; i < never->count(); ++i) {
			const auto item = never->item(i);
			if (!mine(item) && item->checkState() == Qt::Checked) languages.append(item->data(Qt::UserRole).toString());
		}
		fields.insert(u"never"_q, languages);
		if (writes && !fields[u"to"].toString().startsWith(u"zh")) fields.insert(u"chinese"_q, chinese->isChecked());
		auto title = QString();
		auto body = QString();
		auto yes = QString();
		if (engine == u"openrouter") {
			const auto chosen = model->text().trimmed();
			if (!modelName(chosen)) return notify(tr("Choose a model first."));
			const auto entered = key->text().trimmed();
			if (entered.isEmpty() ? translationKey().isEmpty() : !plainKey(entered)) return notify(tr("Check your OpenRouter key."));
			fields.insert(u"model"_q, chosen);
			if (engine != str(now, "engine") || chosen != str(now, "model")) {
				title = tr("Send messages to OpenRouter?");
				body = tr("In the chats you turn on, OpenRouter and the company behind %1 receive the messages it translates, including what others wrote to you. We ask them not to keep any.").arg(chosen);
				yes = tr("Use OpenRouter");
			}
		} else if (engine == u"relay" && engine != str(now, "engine")) {
			title = tr("Send messages to our server?");
			body = serverNote();
			yes = tr("Translate");
		}
		if (translation.single) {
			fields.insert(u"all"_q, all->isChecked());
			const auto same = flag(now, "all") && engine == str(now, "engine") && fields[u"model"] == now[u"model"];
			if (all->isChecked() && !same && engine != u"device") {
				title = tr("Translate all chats?");
				body = engine == u"openrouter"
					? tr("OpenRouter and the company behind %1 receive what others write to you in all your chats. We ask them not to keep it. You can turn a chat off in its details.").arg(str(fields, "model"))
					: tr("What others write to you in all your chats will be sent to our server, which translates it and doesn’t keep it. You can turn a chat off in its details.");
				yes = tr("Translate all chats");
			}
		}
		if (!title.isEmpty()) {
			if (!confirm(title, body, yes) || !online || dialog != popup) return;
			fields.insert(u"agreed"_q, true);
		}
		if (const auto entered = key->text().trimmed(); engine == u"openrouter" && !entered.isEmpty()) keepKey(entered);
		if (writes) QSettings().setValue(keptKey("translateWriting"), whenWriting->isChecked());
		saveTranslation(fields);
	});
	update();
	popup->show();
}

void ChatWindow::State::saveTranslation(const QJsonObject &fields) {
	const auto guard = QPointer<QDialog>(dialog);
	if (guard) guard->setEnabled(false);
	send(u"translate_set"_q, fields, [=, this](bool ok, QJsonObject now) {
		if (guard) guard->setEnabled(true);
		if (!ok) return;
		translation.state = now;
		translation.original.clear();
		translation.seen.clear();
		if (guard) guard->accept();
		showTranslation();
		watchVisible();
	});
}
