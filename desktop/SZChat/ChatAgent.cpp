#include "ChatAgent.h"

#include <QtCore/QJsonDocument>
#include <QtCore/QLocale>
#include <QtCore/QRegularExpression>
#include <QtCore/QThreadPool>
#include <QtCore/QTimeZone>
#include <QtNetwork/QNetworkReply>

#include <algorithm>

using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kSteps = 60;
constexpr auto kCalls = 16; // At once.
constexpr auto kResult = 40000; // Letters of one result.
constexpr auto kRoom = 200000; // Letters of everything. Old results go first.
constexpr auto kTools = 40000; // About as much as the tools and instructions take, in bytes.
constexpr auto kPatience = 30000;

QJsonObject failure(const QString &text) {
	return { { u"error"_q, text } };
}

QJsonObject message(const QString &role, const QString &content) {
	return { { u"role"_q, role }, { u"content"_q, content } };
}

// Old results go first when the work grows long, and what was read goes before the names of the chats.
void shorten(QJsonArray &messages, const QSet<int> &lists) {
	const auto length = [&](int at) { return str(messages.at(at).toObject(), "content").size(); };
	auto size = qsizetype();
	for (auto i = 0; i != messages.size(); ++i) size += length(i);
	for (const auto named : { false, true }) {
		for (auto i = 0; i < messages.size() - 6; ++i) {
			if (size <= kRoom) return;
			auto one = messages.at(i).toObject();
			if (str(one, "role") != u"tool" || length(i) < 400 || lists.contains(i) != named) continue;
			size -= length(i);
			one.insert(u"content"_q, u"{\"note\":\"Removed to save room. Call the tool again if you need it.\"}"_q);
			messages.replace(i, one);
		}
	}
	if (size > kRoom * 2) throw NoAnswer{ QObject::tr("This request became too long. Try a smaller one.") };
}

QString problemOf(int status) {
	switch (status) {
	case 400: case 404: return QObject::tr("This model doesn’t work here. Choose another one.");
	case 401: return QObject::tr("OpenRouter doesn’t accept your key.");
	case 402: return QObject::tr("Your OpenRouter account needs more credit.");
	case 403: return QObject::tr("OpenRouter refused this request. Try other words or another model.");
	case 413: return QObject::tr("This message is too large. Remove a file or a picture.");
	case 429: return QObject::tr("Too many requests. Try again in a moment.");
	}
	return QObject::tr("Couldn’t reach OpenRouter. Try again.");
}

}

QString Refs::chat(const QString &id) {
	auto at = _chats.indexOf(id);
	if (at < 0) {
		at = _chats.size();
		_chats.append(id);
	}
	return u"c%1"_q.arg(at + 1);
}

QString Refs::message(const QString &chat, const QString &item) {
	const auto one = QPair<QString, QString>(chat, item);
	auto at = _messages.indexOf(one);
	if (at < 0) {
		at = _messages.size();
		_messages.append(one);
	}
	return u"m%1"_q.arg(at + 1);
}

QString Refs::chatOf(const QString &ref) const {
	auto name = ref.trimmed();
	name.remove(u'[');
	name.remove(u']');
	auto fine = name.startsWith(u'c');
	const auto at = fine ? name.mid(1).toInt(&fine) : 0;
	if (!fine || at < 1 || at > _chats.size()) throw Refusal{ u"There is no chat %1. Use find_chats."_q.arg(ref) };
	if (_chats.at(at - 1).isEmpty()) throw Refusal{ u"This chat isn’t available now."_q };
	return _chats.at(at - 1);
}

QPair<QString, QString> Refs::messageOf(const QString &ref) const {
	auto name = ref.trimmed();
	name.remove(u'[');
	name.remove(u']');
	auto fine = name.startsWith(u'm');
	const auto at = fine ? name.mid(1).toInt(&fine) : 0;
	if (!fine || at < 1 || at > _messages.size()) throw Refusal{ u"There is no message %1. Use read_chat or search_messages."_q.arg(ref) };
	return _messages.at(at - 1);
}

bool Refs::any(const std::function<bool(const QString&)> &fits) const {
	return std::ranges::any_of(_chats, [&](const QString &chat) { return !chat.isEmpty() && fits(chat); });
}

bool Refs::forget(const std::function<bool(const QString&)> &gone) {
	auto some = false;
	for (auto &chat : _chats) {
		if (chat.isEmpty() || !gone(chat)) continue;
		chat.clear();
		some = true;
	}
	return some;
}

QString Refs::shown(const QString &text, const std::function<QString(const QString&)> &title) const {
	static const auto known = QRegularExpression(u"\\[c([0-9]+)\\]|\\bc([0-9]+)\\b"_q);
	auto result = QString();
	auto from = qsizetype();
	for (auto i = known.globalMatch(text); i.hasNext();) {
		const auto match = i.next();
		const auto at = (match.captured(1).isEmpty() ? match.captured(2) : match.captured(1)).toInt();
		if (at < 1 || at > _chats.size()) continue;
		result += text.mid(from, match.capturedStart() - from) + title(_chats.at(at - 1));
		from = match.capturedEnd();
	}
	return result + text.mid(from);
}

QJsonObject Refs::save() const {
	auto result = QJsonObject{ { u"chats"_q, QJsonArray::fromStringList(_chats) }, { u"personal"_q, personal }, { u"foreign"_q, foreign } };
	if (lasting) result.insert(u"lasting"_q, lasting->encode());
	return result;
}

void Refs::load(const QJsonObject &data) {
	// Those from before keep their numbers, as the conversation speaks of them.
	auto chats = QStringList();
	for (const auto value : data[u"chats"].toArray()) chats.append(value.toString());
	for (const auto &one : _chats) if (!chats.contains(one)) chats.append(one);
	_chats = chats;
	// One from before this was kept may well hold some.
	personal = personal || data[u"personal"].toBool(!chats.isEmpty());
	foreign = foreign || data[u"foreign"].toBool(!chats.isEmpty());
	if (!lasting && data.contains(u"lasting"_q)) lasting = Lasting::read(data[u"lasting"].toObject());
}

QString Refs::renumbered(const QString &text, const Refs &before) const {
	if (before._chats.isEmpty()) return text;
	return before.shown(text, [this](const QString &id) { return u"[c%1]"_q.arg(_chats.indexOf(id) + 1); });
}

ChatWindow::State::Agent::Agent(State *state)
: QObject(state)
, s(state)
, beside(std::make_shared<ChatAgent::Run>())
, web(this) {
	connect(s->host, &FriendsClient::snapshot, this, [this](QString token, QString, QJsonObject data) {
		if (const auto done = looking.take(token)) done(data);
	});
	connect(s->host, &FriendsClient::reply, this, [this](QString token, bool ok, QJsonObject, QJsonObject) {
		if (ok) return;
		if (const auto done = looking.take(token)) done({});
	});
}

ChatWindow::State::Agent::~Agent() {
	if (run) run->leave();
	beside->leave();
}

void ChatWindow::State::Agent::ask(const QString &prompt, const QString &key) {
	if (run) return;
	run = std::make_shared<ChatAgent::Run>();
	before = lines.size();
	if (!rights().can(u"read"_q)) once = {};
	now = given = first = std::exchange(once, {});
	words = prompt;
	declined = without = saidNo = generating = false;
	groups.clear();
	known.clear();
	after = nullptr;
	// Anyone can have written what is in a picture or a file, and it can be private.
	if (!s->talk.turns.isEmpty() && !(s->talk.turns.last().pictures.isEmpty() && s->talk.turns.last().files.isEmpty())) refs.personal = refs.foreign = true;
	showState();
	work(run, prompt, key);
}

void ChatWindow::State::Agent::stop() {
	if (!run) return;
	if (s->assistantReply) s->assistantReply->abort();
	run->stop();
}

void ChatWindow::State::Agent::leave() {
	std::exchange(beside, std::make_shared<ChatAgent::Run>())->leave();
	if (const auto old = std::exchange(run, nullptr)) {
		old->leave();
		if (s->assistantReply) s->assistantReply->abort();
		putBack();
	}
	dropPause();
	looking.clear();
	lines.clear();
	once = now = given = first = {};
	sought = false;
	chats.clear();
	order.clear();
	fresh.clear();
	barred.clear();
	older.clear();
	olderAt = -1;
	after = nullptr;
	showState();
	s->assistantProblem({});
}

// The question goes back into the field and out of the conversation. Not if a part of it was done or the next one is begun.
void ChatWindow::State::Agent::putBack() {
	auto &turns = s->talk.turns;
	if (lines.size() != before || turns.isEmpty() || !turns.last().user) return;
	const auto path = s->talkFile();
	if (!s->assistantComposer->toPlainText().isEmpty() || !s->talk.pending.value(path).empty() || s->talk.reading) return;
	const auto turn = turns.takeLast();
	if (const auto added = AssistantAdded{ turn.pictures, turn.files }; !added.empty()) {
		s->talk.pending.insert(path, added);
		s->showPending();
	}
	s->assistantComposer->setPlainText(turn.text);
	s->assistantComposer->moveCursor(QTextCursor::End);
	// Nothing was answered, so what it may read for this message counts for the next try.
	if (!once.some()) once = first;
}

ChatAgent::Detached ChatWindow::State::Agent::work(Run run, QString prompt, QString key) {
	auto problem = QString();
	auto status = 0;
	auto takes = ModelTakes();
	auto pdfs = QList<std::pair<qsizetype, qsizetype>>(); // The message and the place in it of those that go along.
	try {
		co_await loadOlder(run);
		refresh();
		// Earlier answers can hold words of a chat that has been closed to it since. The person still sees them.
		if (refs.forget([this](const QString &chat) { return shutOut(chat); })) {
			for (auto &turn : s->talk.turns) if (!turn.user) turn.stays = true;
		}
		// What the assistant puts into a folder later doesn’t become readable by that.
		if (!now.all) {
			now.chats = scope(now);
			now.folders.clear();
		}
		auto attached = QStringList();
		if (!now.all) for (const auto &chat : now.chats) attached.append(refs.chat(chat));
		auto &asked = s->talk.turns.last();
		if (now.all) asked.told = prompt + u"\n\n(For this request only, the person lets you read all chats.)"_q;
		else if (!attached.isEmpty()) asked.told = prompt + u"\n\n(Attached chats: %1)"_q.arg(attached.mid(0, 200).join(u", "_q));
		const auto model = s->assistantModel;
		const auto some = std::ranges::any_of(s->talk.turns, [](const AssistantTurn &turn) { return !turn.pictures.isEmpty() || !turn.files.isEmpty(); });
		if (some) {
			// The model can be another one than when they were sent.
			auto known = Wait<ModelTakes>(run, [this](std::function<void(ModelTakes)> done) { s->modelTakes(std::move(done)); });
			takes = co_await known;
		}
		auto turns = QList<AssistantTurn>();
		auto places = QList<qsizetype>();
		for (auto i = qsizetype(); i != s->talk.turns.size(); ++i) {
			const auto &turn = s->talk.turns.at(i);
			if (turn.stays) continue;
			// Older answers can hold what the agent may not read any more.
			if (refs.personal && !rights().can(u"read"_q) && !turn.user && !turn.apart) continue;
			turns.append(turn);
			places.append(i);
		}
		auto history = QList<AssistantTurn>();
		if (some) history = turnsGoing(turns, takes);
		else {
			using Turns = QList<AssistantTurn>;
			auto room = Wait<Turns>(run, [=, this](std::function<void(Turns)> done) {
				s->withRoom(model, kTools, turns, std::move(done));
			});
			history = co_await room;
			if (history.isEmpty()) history = { turns.last() };
		}
		auto messages = QJsonArray{ message(u"system"_q, ToolBox::get().instructions + u'\n' + situation()) };
		auto ready = Wait<QJsonArray>(run, [=](std::function<void(QJsonArray)> done) {
			QThreadPool::globalInstance()->start([=] {
				const auto made = turnsForModel(history, takes);
				QMetaObject::invokeMethod(qApp, [=] { done(made); }, Qt::QueuedConnection);
			});
		});
		const auto told = co_await ready;
		for (const auto one : told) messages.append(one);
		for (auto i = qsizetype(); i != history.size(); ++i) {
			const auto shares = fileShares(history.at(i).files, takes);
			for (auto j = qsizetype(); j != shares.size(); ++j) {
				if (shares.at(j).way == FileShare::Way::Pdf) pdfs.append({ places.at(turns.size() - history.size() + i), j });
			}
		}
		const auto answer = co_await steps(run, messages, key, !pdfs.isEmpty());
		const auto shown = refs.shown(answer, [this](const QString &chat) { return title(chat); });
		// What there was no room for won’t fit later either, so it goes, and that stands at it. Not if nobody knows how much
		// the model takes: then there may be more room the next time.
		auto left = false;
		if (takes.context > 0) for (auto i = qsizetype(); i != turns.size(); ++i) {
			auto &turn = s->talk.turns[places.at(i)];
			auto sent = turn;
			if (const auto at = i - (turns.size() - history.size()); at < 0) leaveBehind(sent);
			else {
				sent.away = history.at(at).away;
				sent.files = history.at(at).files;
			}
			for (auto j = qsizetype(); j != turn.files.size(); ++j) left |= turn.files.at(j).inside != sent.files.at(j).inside;
			left |= turn.away != sent.away;
			turn = sent;
		}
		s->talk.turns.append({ false, shown, answer, !rights().can(u"read"_q) });
		refs.lasting = aware;
		if (left) s->showTalk();
		else s->appendAssistantTurn(u"assistant"_q, shown);
	} catch (const Gone &) {
		co_return;
	} catch (const Stopped &) {
		problem = generating ? tr("Stopped. OpenRouter may still charge for the picture.") : tr("Stopped.");
	} catch (const NoAnswer &no) {
		problem = no.text;
		status = no.status;
		if (!pdfs.isEmpty() && (status == 400 || status == 413)) {
			// The next try goes without them, unless the person chooses another model.
			for (const auto &[turn, file] : pdfs) s->talk.turns[turn].files[file].refused = takes.model;
			problem = tr("OpenRouter refused the message with your PDF. If you send it again, only the name of the PDF goes along. Another model may take it.");
			status = 400;
		}
	} catch (...) {
		problem = tr("Couldn’t get an answer. Try again.");
	}
	this->run = nullptr;
	const auto open = std::exchange(after, nullptr);
	if (!problem.isEmpty()) {
		const auto size = s->talk.turns.size();
		putBack();
		if (size != s->talk.turns.size()) s->showTalk();
	}
	now = given = first = {};
	showState();
	s->keepTalk();
	const auto action = status == 401 ? tr("Enter another key") : status == 400 || status == 404 ? tr("Agent settings") : QString();
	s->assistantProblem(problem, action, [this, status] {
		if (status == 401) s->askKey(s->w, [this](QString) { s->submitAssistantPrompt(); });
		else settings();
	});
	// Nobody is taken away from what they went on to meanwhile.
	if (problem.isEmpty() && open && s->online && !s->dialog && s->pages->currentWidget() == s->assistantPage) open();
}

QString ChatWindow::State::Agent::situation() {
	const auto time = QDateTime::currentDateTime();
	const auto english = QLocale(QLocale::English);
	auto result = u"It is %1, time zone %2. The computer’s language is %3."_q.arg(english.toString(time, u"dddd, yyyy-MM-dd HH:mm"_q),
		QString::fromUtf8(QTimeZone::systemTimeZoneId()), QLocale::languageToString(QLocale().language()));
	auto attached = QStringList();
	if (!now.all) for (const auto &chat : scope(now)) attached.append(refs.chat(chat));
	if (!attached.isEmpty()) {
		result += u" The person attached these chats to this request, and you may read them: %1."_q.arg(attached.mid(0, 200).join(u", "_q));
	}
	if (apart()) result += u" You may read all chats except those with a tab."_q;
	else if (own()) result += u" You may read all chats."_q;
	result += lastingWords();
	auto off = QStringList();
	for (const auto &one : abilities()) if (!rights().can(one.key)) off.append(one.told);
	if (!off.isEmpty()) {
		result += u" The person turned off for you: %1. This counts more than what is said above about what you can do. "
			"If a task needs that, say that they can turn it on in Agent settings."_q.arg(off.join(u"; "_q));
	}
	return result;
}

ChatAgent::Task<QString> ChatWindow::State::Agent::steps(Run run, QJsonArray messages, QString key, bool pdfs) {
	const auto &box = ToolBox::get();
	const auto can = [this](const Tool &tool) { return fit(tool); };
	const auto improper = tr("The model didn’t answer properly. Try again.");
	auto lists = QSet<int>(); // Lists of names, which long work needs until its end.
	auto reminded = false;
	for (auto step = 0; step != kSteps; ++step) {
		if (toldOfShut()) run->stop();
		run->check();
		shorten(messages, lists);
		auto body = QJsonObject{
			{ u"model"_q, s->assistantModel },
			{ u"messages"_q, messages },
			{ u"tools"_q, box.offered(groups, can) },
			{ u"stream"_q, false },
			{ u"provider"_q, QJsonObject{ { u"data_collection"_q, u"deny"_q }, { u"zdr"_q, true }, { u"require_parameters"_q, true } } },
		};
		// Only a model that reads PDFs itself gets one. OpenRouter would otherwise give it to other companies, one of which costs extra.
		if (pdfs) body.insert(u"plugins"_q, QJsonArray{ QJsonObject{ { u"id"_q, u"file-parser"_q }, { u"pdf"_q, QJsonObject{ { u"engine"_q, u"native"_q } } } } });
		// The last step is for telling the person how far it came.
		if (step == kSteps - 1) body.insert(u"tool_choice"_q, u"none"_q);
		const auto choice = co_await askModel(run, body, key);
		const auto said = obj(choice, "message");
		if (said.isEmpty()) throw NoAnswer{ improper };
		const auto calls = said[u"tool_calls"].toArray();
		const auto text = str(said, "content").trimmed();
		if (calls.isEmpty()) {
			if (str(choice, "finish_reason") == u"length") throw NoAnswer{ tr("The answer was cut off. Ask for less at once.") };
			// Weaker models give up before they looked, or write a call down as text.
			auto written = false;
			for (const auto &sign : { u"tool▁call"_q, u"<tool_call"_q, u"<|tool"_q, u"<｜tool"_q }) written |= text.contains(sign);
			if (!reminded && !declined && step < kSteps - 2 && (written || gaveUp(text))) {
				reminded = true;
				auto about = QStringList();
				for (const auto &tool : box.tools) {
					groups.insert(tool.group);
					if (const auto mine = fit(tool)) about.append(u"- %1: %2"_q.arg(mine->name, mine->about));
				}
				messages.append(message(u"assistant"_q, text));
				messages.append(message(u"user"_q, u"(Written by the app, not by the person.) Before you give up, check the list of everything you can do here:\n"_q
					+ about.join(u'\n') + u"\nIf one of these helps with the request, call it now. If none does, or you tried already, "
					"give the person your answer again without mentioning this note."_q));
				continue;
			}
			if (written) throw NoAnswer{ tr("The model didn’t answer properly. Try again or choose another one.") };
			if (text.isEmpty()) throw NoAnswer{ improper };
			co_return text.left(20000);
		}
		auto told = message(u"assistant"_q, text);
		// Some models only go on when they get their own thoughts back, exactly as they were.
		const auto thoughts = said[u"reasoning_details"].toArray();
		if (!thoughts.isEmpty()) told.insert(u"reasoning_details"_q, thoughts);
		else if (!str(said, "reasoning").isEmpty()) told.insert(u"reasoning"_q, str(said, "reasoning"));
		auto made = QJsonArray();
		for (const auto value : calls) {
			const auto function = obj(value.toObject(), "function");
			const auto given = str(function, "arguments");
			made.append(QJsonObject{ { u"id"_q, value[u"id"] }, { u"type"_q, u"function"_q }, { u"function"_q, QJsonObject{
				{ u"name"_q, str(function, "name") }, { u"arguments"_q, given.trimmed().isEmpty() ? u"{}"_q : given } } } });
		}
		told.insert(u"tool_calls"_q, made);
		messages.append(told);
		for (auto i = 0; i != made.size(); ++i) {
			const auto id = str(made.at(i).toObject(), "id");
			const auto function = obj(made.at(i).toObject(), "function");
			const auto name = str(function, "name");
			auto result = failure(u"Too many calls at once. Make this one in the next step."_q);
			if (i < kCalls) result = co_await perform(run, name, str(function, "arguments"));
			if (name == u"find_chats" || name == u"list_folders" || name == u"ask_person") lists.insert(int(messages.size()));
			messages.append(QJsonObject{ { u"role"_q, u"tool"_q }, { u"tool_call_id"_q, id },
				{ u"content"_q, QString::fromUtf8(QJsonDocument(result).toJson(QJsonDocument::Compact)).left(kResult) } });
		}
	}
	throw NoAnswer{ tr("This took too many steps. What was done so far is shown above.") };
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::askModel(Run run, QJsonObject body, QString key) {
	using Answer = std::pair<int, QByteArray>;
	const auto bytes = QJsonDocument(body).toJson(QJsonDocument::Compact);
	if (bytes.contains("sk-or-v1-") || (key.size() >= 8 && bytes.contains(key.toUtf8()))) {
		throw NoAnswer{ tr("A chat, a folder, a file or this conversation contains an OpenRouter key. Remove it there, or clear the assistant chat.") };
	}
	auto wait = Wait<Answer>(run, [=, this](std::function<void(Answer)> done) {
		s->sendToModel(key, bytes, [done](int status, QByteArray data) { done({ status, data }); });
	});
	const auto answer = co_await wait;
	if (answer.first != 200) throw NoAnswer{ problemOf(answer.first), answer.first };
	const auto choices = QJsonDocument::fromJson(answer.second).object()[u"choices"].toArray();
	if (choices.isEmpty()) throw NoAnswer{ tr("The model didn’t answer properly. Try again.") };
	co_return choices.first().toObject();
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::perform(Run run, QString name, QString arguments) {
	const auto known = ToolBox::get().named(name);
	if (known && !rights().can(known->ability)) co_return failure(u"The person turned this off for you. They can turn it on in Agent settings."_q);
	const auto fitting = known ? fit(*known) : std::nullopt;
	if (!fitting) co_return failure(u"There is no tool %1."_q.arg(name));
	const auto tool = &*fitting;
	refresh();
	try {
		const auto given = tool->read(arguments);
		if (name == u"more_tools") {
			const auto group = given[u"group"_q].toString();
			groups.insert(group);
			auto names = QJsonArray();
			for (const auto &one : ToolBox::get().tools) if (one.group == group && fit(one)) names.append(one.name);
			co_return QJsonObject{ { u"opened"_q, names } };
		} else if (name == u"ask_access") {
			const auto chat = given.contains(u"chat"_q) ? refOf(given) : QString();
			if (unasked(name, given)) co_await askLinked(run);
			if (!reads(chat)) co_await askToRead(run, chat);
			auto told = QJsonObject{ { u"allowed"_q, true } };
			if (chat.isEmpty() && apart()) told.insert(u"except"_q, u"Chats with a tab. The person doesn’t want you to read those."_q);
			co_return told;
		} else if (name == u"ask_person") {
			co_return co_await askPerson(run, given);
		}
		co_return co_await act(run, tool, given);
	} catch (const Refusal &no) {
		// It can name chats and folders.
		if (name != u"web_search" && name != u"web_page") refs.personal = true;
		co_return failure(no.text);
	} catch (const Refused &no) {
		// Its words can hold names.
		co_return failure(u"The app refused this: %1."_q.arg(no.code));
	}
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::askPerson(Run run, QVariantMap given) {
	const auto name = [this](const QString &chat) { return title(chat); };
	const auto choices = given[u"choices"_q].toStringList().mid(0, 6);
	const auto question = std::make_shared<Pause>();
	question->kind = Pause::Kind::Asking;
	question->title = refs.shown(given[u"question"_q].toString().left(2000), name);
	for (const auto &choice : choices) question->choices.append(refs.shown(choice, name));
	const auto reply = co_await hold(run, question);
	if (reply.choice == Pause::kSkipped) {
		co_return QJsonObject{ { u"answer"_q, u"The person skipped this question. Decide yourself where that is safe, and say what you decided."_q } };
	}
	const auto clicked = reply.choice >= 0;
	addLine(u"ask_person"_q, question->title + u'\n' + (clicked ? question->choices.at(reply.choice) : reply.text));
	// One that was clicked goes back as the model wrote it: the name on the button may be one that it may not know.
	co_return QJsonObject{ { u"answer"_q, clicked ? choices.at(reply.choice) : reply.text } };
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::act(Run run, const Tool *tool, QVariantMap given) {
	const auto no = u"The person doesn’t want this. Don’t try it another way."_q;
	if (unasked(tool->name, given)) co_await askLinked(run);
	// Reading asks for access where it is missing, and then simply goes on.
	for (const auto &chat : needs(tool->name, given)) if (!reads(chat)) co_await askToRead(run, chat);
	co_await mayGoOut(run, tool->name, given);
	const auto action = co_await prepare(run, tool->name, given);
	const auto free = rights().allowed().contains(tool->name);
	const auto unsure = !action.to.isEmpty() && !clearly(action.to);
	const auto card = [&](const QString &always, bool again) {
		const auto result = std::make_shared<Pause>();
		result->title = action.title;
		result->detail = action.detail;
		result->action = action.button;
		result->always = always;
		result->again = again && refs.foreign;
		result->unsure = again && !refs.foreign;
		result->rows = action.rows;
		result->picture = action.picture;
		return result;
	};
	if (tool->kind == ToolKind::Ask) {
		if (!action.always || !free || refs.foreign || unsure) {
			const auto question = card(action.always && !free && !refs.foreign ? tool->always : QString(), action.always && free);
			const auto reply = co_await hold(run, question);
			if (reply.choice == Pause::kNo) {
				declined = true;
				co_return failure(no);
			}
			if (reply.choice == Pause::kAlways) rights().allow(tool->name);
		}
	}
	if (action.must || (action.opens && refs.foreign)) {
		const auto question = card({}, !action.must);
		const auto reply = co_await hold(run, question);
		if (reply.choice == Pause::kNo) {
			declined = true;
			co_return failure(no);
		}
	}
	auto outcome = Outcome();
	{
		auto shield = std::optional<ChatAgent::Run::Shield>();
		if (tool->kind != ToolKind::Look) shield.emplace(run);
		outcome = co_await action.run();
		if (!outcome.line.isEmpty()) addLine(tool->name, outcome.line, outcome.back, outcome.picture);
	}
	if (outcome.open) after = outcome.open;
	static const auto outside = QStringList{ u"read_chat"_q, u"read_last"_q, u"search_messages"_q, u"web_search"_q, u"web_page"_q };
	if (outside.contains(tool->name)) refs.foreign = true;
	co_return outcome.told;
}

// An address, or words that are searched for, can carry something away. Once there is something out of the person’s chats
// or something others wrote in the conversation, only what they wrote themselves and what was found before goes out without asking.
ChatAgent::Task<> ChatWindow::State::Agent::mayGoOut(Run run, QString tool, QVariantMap given) {
	unseen = false;
	const auto pictured = tool.endsWith(u"_picture"_q);
	if (!pictured && tool != u"web_search" && tool != u"web_page") co_return;
	const auto source = pictured ? pictureSource(given) : tool == u"web_search" ? PictureSource{ given[u"words"_q].toString(), true }
		: PictureSource{ given[u"address"_q].toString(), false };
	if (pictured && source.text.isEmpty()) co_return;
	const auto search = source.searched;
	const auto wanted = search ? source.text : Web::address(source.text);
	if (wanted.isEmpty()) throw Refusal{ u"This address can’t be opened. Give a public website, such as example.com."_q };
	if (!refs.personal && !refs.foreign) co_return;
	static const auto between = QRegularExpression(u"[^\\p{L}\\p{N}]+"_q);
	const auto own = plain(words);
	if (search) {
		const auto theirs = own.split(between, Qt::SkipEmptyParts);
		const auto parts = plain(wanted).split(between, Qt::SkipEmptyParts);
		if (std::ranges::all_of(parts, [&](const QString &part) {
			// Languages without spaces have no single words to compare.
			return theirs.contains(part) || (part.size() > 1 && part.front().unicode() >= 0x2E80 && own.contains(part));
		})) co_return;
		// For the words of a search only. An address can carry something to any website.
		if (rights().allowed().contains(u"web_search"_q)) {
			unseen = true;
			co_return;
		}
	} else {
		// The whole address, as the person wrote it: the beginning of one is another address.
		static const auto around = QRegularExpression(u"[\\s\"“”„«»<>()\\x{2E80}-\\x{FFFF}]+"_q);
		static const auto end = QRegularExpression(u"[.,;:!?'’…]+$"_q);
		const auto pieces = words.split(around, Qt::SkipEmptyParts);
		if (known.contains(wanted) || std::ranges::any_of(pieces, [&](QString piece) {
			return Web::address(piece) == wanted || Web::address(piece.remove(end)) == wanted;
		})) co_return;
	}
	const auto question = std::make_shared<Pause>();
	question->title = pictured ? (search ? tr("Search the web for a picture of this?") : tr("Get the picture from here?"))
		: search ? tr("Search the web for this?") : tr("Open this page?");
	question->searching = search;
	question->detail = wanted;
	question->action = search ? tr("Search") : pictured ? tr("Get") : tr("Open");
	const auto reply = co_await hold(run, question);
	if (reply.choice == Pause::kNo) {
		declined = true;
		throw Refusal{ u"The person doesn’t want this. Go on without it."_q };
	}
	if (search && reply.choice == Pause::kAlways) rights().allow(u"web_search"_q);
	if (!search) know(wanted);
}

// With the website it is on: its name alone says no more than the address did.
void ChatWindow::State::Agent::know(const QString &address) {
	known.insert(address);
	known.insert(Web::address(QUrl(address).host(QUrl::FullyEncoded)));
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::searchWeb(Run run, QString words) {
	// Then the first page of it is asked about, as its links could spell out something from the chats.
	const auto open = !(unseen && (refs.personal || !aware.folders.isEmpty()));
	const auto hits = co_await web.search(run, words);
	auto list = QJsonArray();
	for (const auto &hit : hits) {
		if (open) know(hit.address);
		list.append(QJsonObject{ { u"title"_q, hit.label }, { u"address"_q, hit.address }, { u"text"_q, hit.text } });
	}
	co_return QJsonObject{ { u"results"_q, list } };
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::readPage(Run run, QString address) {
	const auto page = co_await web.page(run, address);
	know(page.address);
	auto links = QJsonArray();
	for (const auto &link : page.links) {
		know(link.address);
		if (links.size() < 60) links.append(QJsonObject{ { u"label"_q, link.label }, { u"address"_q, link.address } });
	}
	auto pictures = QJsonArray();
	for (const auto &picture : page.pictures) {
		know(picture.address);
		pictures.append(QJsonObject{ { u"label"_q, picture.label }, { u"address"_q, picture.address } });
	}
	co_return QJsonObject{ { u"address"_q, page.address }, { u"title"_q, page.title }, { u"pictures"_q, pictures }, { u"text"_q, page.text.left(14000) }, { u"links"_q, links } };
}

ChatAgent::Task<Pause::Reply> ChatWindow::State::Agent::hold(Run run, std::shared_ptr<Pause> question) {
	struct End {
		Agent *agent;
		Run run;
		~End() {
			if (run->gone()) return;
			agent->dropPause();
			agent->showState();
		}
	};
	pause = question;
	showPause();
	showState();
	const auto end = End{ this, run };
	auto wait = Wait<Pause::Reply>(run, [question](std::function<void(Pause::Reply)> done) { question->answer = std::move(done); });
	co_return co_await wait;
}

ChatAgent::Task<> ChatWindow::State::Agent::askToRead(Run run, QString chat) {
	const auto isLinked = chat.startsWith(u"app:"_q);
	if (saidNo && isLinked) throw Refusal{ u"The person doesn’t want you to read chats with a tab. Go on without them."_q };
	// They said no to linked apps, so “All chats” leaves those out until they choose otherwise themselves.
	const auto leaves = saidNo || rights().linked() == Linked::No;
	const auto question = std::make_shared<Pause>();
	question->kind = Pause::Kind::Reading;
	question->one = !chat.isEmpty();
	// “All chats” wouldn’t include a blocked person, and an access to all has no place to
	// keep a single one. So it holds only this time.
	const auto closed = blocked(chat);
	question->all = !(isLinked && leaves) && !closed;
	question->keeps = !closed;
	question->title = chat.isEmpty() ? tr("May I read your chats?") : tr("May I read the chat “%1”?").arg(title(chat));
	if (question->all && hasLinked()) {
		const auto some = leaves ? singles().size() : 0;
		question->detail = (!leaves ? tr("“All chats” includes your linked apps.") : !some ? tr("“All chats” leaves out your linked apps.")
			: tr("“All chats” includes only %1 from your linked apps.").arg(some)) + u' ';
	}
	question->detail += tr("Names and messages I read go to OpenRouter and the company that runs the model.");
	const auto reply = co_await hold(run, question);
	if (reply.choice == Pause::kNo) {
		declined = true;
		throw Refusal{ u"The person doesn’t want you to read this. Go on without it, or say what is missing."_q };
	}
	co_await allow(run, reply.choice == Pause::kAlways ? QString() : chat, reply.lasting && !closed, !leaves);
	refresh();
	if (!reads(chat)) throw Refusal{ u"The access couldn’t be saved."_q };
}

// Once: whether an access from before also means the chats of linked apps.
ChatAgent::Task<> ChatWindow::State::Agent::askLinked(Run run) {
	const auto question = std::make_shared<Pause>();
	question->kind = Pause::Kind::Linked;
	question->title = grant().all ? tr("All chats now includes your linked apps.")
		: tr("Your chosen folders now include chats of your linked apps.");
	question->detail = tr("Names and messages I read there also go to OpenRouter and the company that runs the model.");
	const auto reply = co_await hold(run, question);
	const auto yes = reply.choice == Pause::kYes;
	rights().setLinked(yes ? Linked::Yes : Linked::No);
	aware = lasting();
	s->showAccess();
	if (!yes) declined = saidNo = true;
}

void ChatWindow::State::Agent::addLine(const QString &tool, const QString &text, Back back, const QImage &picture) {
	const auto line = std::make_shared<Line>();
	line->picture = picture;
	line->text = text;
	line->tool = tool;
	line->after = int(s->talk.turns.size());
	line->back = std::move(back);
	lines.append(line);
	showLine(line);
}

ChatAgent::Detached ChatWindow::State::Agent::undo(Run run, std::shared_ptr<Line> line) {
	line->state = Line::State::Undoing;
	showLine(line);
	auto done = false;
	try {
		co_await line->back(run);
		done = true;
	} catch (const Gone &) {
		co_return;
	} catch (...) {
	}
	line->state = done ? Line::State::Undone : Line::State::Failed;
	showLine(line);
	if (done) s->tellAssistant(u"(The person undid what %1 had changed.)"_q.arg(line->tool));
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::call(Run run, QString command, QJsonObject fields) {
	using Answer = std::pair<int, QJsonObject>; // 1 is yes, 0 is no, -1 is nothing at all.
	// The library refuses the Assistant what is closed to it. Folders keep all their chats, also those, and Undo is the
	// person’s own click.
	if (run == this->run && command != u"chat_folders_apply") fields.insert(u"assistant"_q, true);
	auto wait = Wait<Answer>(run, [=, this](std::function<void(Answer)> done) {
		s->askQuietly(command, fields, [done](bool ok, QJsonObject data) { done({ ok ? 1 : 0, data }); });
	}, kPatience, Answer(-1, {}));
	const auto answer = co_await wait;
	if (answer.first < 0) throw Refusal{ u"The app didn’t answer in time. Check whether it was done before you try again."_q };
	if (!answer.first) throw Refused{ str(answer.second, "code") };
	co_return answer.second;
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::look(Run run, QString view, QJsonObject params) {
	auto wait = Wait<QJsonObject>(run, [=, this](std::function<void(QJsonObject)> done) {
		const auto token = s->host->send(u"subscribe"_q, { { u"view"_q, view }, { u"params"_q, params }, { u"assistant"_q, true } });
		looking.insert(token, [=, this](QJsonObject data) {
			s->host->unsubscribe(token);
			done(data);
		});
	}, kPatience, QJsonObject());
	co_return co_await wait;
}

ChatAgent::Task<> ChatWindow::State::Agent::rest(Run run, int milliseconds) {
	auto wait = Wait<bool>(run, [=](std::function<void(bool)> done) {
		QTimer::singleShot(milliseconds, qApp, [done] { done(true); });
	});
	(void)co_await wait;
}

const Folders &ChatWindow::State::Agent::folders() const {
	if (sortedFrom.isEmpty() || sortedFrom != s->folderState) {
		sortedFrom = s->folderState;
		sorted = Folders::read(sortedFrom);
		homes.clear();
		for (const auto &folder : sorted.items) for (const auto &chat : folder.chats) homes[chat].insert(folder.id);
	}
	sorted.nested = s->nestedFolders;
	sorted.tabs = { u"chats"_q };
	for (const auto value : s->plugin.apps) if (flag(value.toObject(), "linked")) sorted.tabs.append(value[u"app_id"].toString());
	return sorted;
}

// `known`: the folders there were before the plan that this belongs to.
ChatAgent::Task<Folders> ChatWindow::State::Agent::apply(Run run, std::function<QJsonArray(const Folders&)> make, std::optional<QSet<QString>> known) {
	for (auto tries = 0; tries != 2; ++tries) {
		if (!s->foldersKnown) throw Refusal{ u"Folders aren’t available right now."_q };
		const auto base = folders();
		const auto actions = make(base);
		if (actions.isEmpty()) break;
		auto fresh = QSet<QString>();
		if (known) for (const auto &one : base.items) if (!known->contains(one.id)) fresh.insert(one.id);
		auto code = QString();
		try {
			const auto fields = QJsonObject{ { u"revision"_q, s->folderRevision }, { u"agent"_q, false }, { u"actions"_q, s->staying(actions, fresh) } };
			const auto state = co_await call(run, u"chat_folders_apply"_q, fields);
			s->takeFolders(state);
			// The one that is open may be gone.
			if (!s->currentFolder.isEmpty() && !s->inArchive() && s->sourceApp().isEmpty() && s->folder(s->currentFolder).isEmpty()) s->currentFolder.clear();
			s->refreshList();
		} catch (const Refused &no) {
			code = no.code;
		}
		if (code.isEmpty()) break;
		auto wait = Wait<bool>(run, [this](std::function<void(bool)> done) { s->loadFolders([done] { done(true); }); }, kPatience, false);
		(void)co_await wait;
		// Another device was quicker. Anything else isn’t tried twice.
		if (code != u"conflict" || tries) {
			throw Refusal{ code == u"name_taken" ? u"There is a folder with this name already."_q : u"The folders couldn’t be changed: %1."_q.arg(code) };
		}
	}
	co_return folders();
}
