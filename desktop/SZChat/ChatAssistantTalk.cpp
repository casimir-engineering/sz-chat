#include "ChatAgent.h"
#include "ChatModels.h"
#include "ChatSecret.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDateTime>
#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QJsonDocument>
#include <QtCore/QSaveFile>
#include <QtCore/QSettings>
#include <QtCore/QUuid>
#include <QtCore/QStandardPaths>
#include <QtCore/QSignalBlocker>
#include <QtNetwork/QNetworkReply>

using namespace ChatUi;

namespace {

constexpr auto kKept = 1000000; // Bytes of one conversation on this computer.
constexpr auto kSmall = 72000; // What nearly every model can take in.
constexpr auto kLarge = 400000;
constexpr auto kPicture = 6000; // About as much as the model reads for one.
constexpr auto kPictures = 12; // So many of a conversation go along, those of the newest messages.
constexpr auto kAnswer = 4 * 1024 * 1024;

QString digest(const QString &text) {
	return QString::fromLatin1(QCryptographicHash::hash(text.toUtf8(), QCryptographicHash::Sha256).toHex().left(32));
}

QString talkFolder(const QString &owner) {
#ifdef SZCHAT_LOCAL_ONLY
	const auto app = u"/SZChat-Local/Assistant/"_q;
#else
	const auto app = u"/SZChat/Assistant/"_q;
#endif
	return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + app + digest(owner);
}

qint64 sizeOf(const AssistantTurn &turn) {
	return turn.told.toUtf8().size() + (turn.away ? 0 : turn.pictures.size() * kPicture);
}

// The newest that fit, starting with a question.
QList<AssistantTurn> newest(const QList<AssistantTurn> &turns, qint64 bytes) {
	auto from = turns.size();
	while (from > 0) {
		bytes -= sizeOf(turns.at(from - 1));
		if (bytes < 0) break;
		--from;
	}
	while (from < turns.size() && !turns.at(from).user) ++from;
	return turns.mid(from);
}

}

QList<AssistantTurn> ChatUi::turnsGoing(const QList<AssistantTurn> &turns, const ModelTakes &takes) {
	auto room = FileRoom(takes);
	auto result = newest(turns, room.talk);
	if (result.isEmpty()) result = turns.mid(turns.size() - 1);
	auto pictures = qsizetype(kPictures);
	auto full = false;
	auto size = qint64();
	auto sizes = QList<qint64>(result.size());
	for (auto i = result.size(); i-- > 0;) {
		auto &turn = result[i];
		if (!turn.away) pictures -= turn.pictures.size();
		if (!turn.pictures.isEmpty() && (full || pictures < 0)) turn.away = true;
		full = full || !room.fit(fileShares(turn.files, takes));
		if (full) {
			const auto away = turn.away;
			leaveBehind(turn);
			turn.away = away;
		}
		sizes[i] = sizeOf(turn);
		for (const auto &share : fileShares(turn.files, takes)) sizes[i] += share.size();
		size += sizes.at(i);
	}
	// What is oldest goes first, always with its answer. The question itself stays.
	while (size > room.all) {
		auto next = qsizetype(1);
		while (next < result.size() && !result.at(next).user) ++next;
		if (next >= result.size()) break;
		for (auto i = qsizetype(); i != next; ++i) size -= sizes.takeFirst();
		result.remove(0, next);
	}
	return result;
}

QString ChatWindow::State::talkFile() const {
	return account.isEmpty() || assistantAgentId.isEmpty() ? QString() : talkFolder(account) + u'/' + digest(assistantAgentId);
}

// The one the person chose or wrote to last, also after a restart.
void ChatWindow::State::rememberAgent() const {
	if (account.isEmpty() || assistantAgentId.isEmpty()) return;
	ChatAgent::Rights::setLast(account, assistantAgentId);
}

QString ChatWindow::State::lastAgent() const {
	auto result = QString();
	auto newest = QDateTime();
	for (const auto value : assistantAgents) {
		const auto agent = str(value.toObject(), "id");
		if (ChatAgent::Rights::isLast(account, agent)) return agent;
		// Before this was kept: the one with the newest conversation.
		const auto when = QFileInfo(talkFolder(account) + u'/' + digest(agent)).lastModified();
		if (!result.isEmpty() && (!when.isValid() || (newest.isValid() && when <= newest))) continue;
		result = agent;
		newest = when;
	}
	return result;
}

// Brings back what was said before. What was said meanwhile stays below it.
void ChatWindow::State::openTalk() {
	const auto path = talkFile();
	// While the assistant works, its numbers for the chats stay as they are. It is read right after that.
	if (talk.ready || path.isEmpty() || agent->working()) return;
	auto plain = talk.kept.value(path);
	if (plain.isEmpty()) {
		auto file = QFile(path);
		if (file.open(QIODevice::ReadOnly) && ChatSecret::unseal(account, file.readAll(), &plain) == ChatSecret::Result::Closed) return;
	}
	talk.ready = true;
	const auto saved = QJsonDocument::fromJson(plain).object();
	auto before = QList<AssistantTurn>();
	for (const auto value : saved[u"turns"].toArray()) {
		const auto turn = value.toObject();
		auto one = AssistantTurn{ flag(turn, "user"), str(turn, "text"), turn.contains(u"told"_q) ? str(turn, "told") : str(turn, "text"), flag(turn, "apart") };
		one.stays = flag(turn, "stays");
		one.album = str(turn, "album");
		const auto still = talk.albums.value(path).value(one.album);
		if (const auto count = turn[u"pictures"_q].toInt()) {
			one.pictures = still.pictures;
			one.gone = std::max(count - int(one.pictures.size()), 0);
		}
		one.files = still.files;
		if (one.files.isEmpty()) for (const auto value : turn[u"files"_q].toArray()) {
			const auto file = value.toObject();
			if (file.isEmpty()) one.files.append({ value.toString() });
			else one.files.append({ str(file, "name"), std::make_shared<const FileInside>(FileInside{ .text = str(file, "why") }) });
		}
		before.append(one);
	}
	const auto old = agent->refs;
	agent->refs.load(obj(saved, "refs"));
	for (auto &turn : talk.turns) turn.told = agent->refs.renumbered(turn.told, old);
	for (const auto &line : agent->lines) line->after += int(before.size());
	const auto below = !talk.turns.isEmpty() && !before.isEmpty();
	talk.turns = before + talk.turns;
	if (assistantComposer->toPlainText().isEmpty()) assistantComposer->setPlainText(str(saved, "draft"));
	if (below) showTalk();
}

void ChatWindow::State::keepTalk() {
	talk.timer.stop();
	const auto path = talkFile();
	if (path.isEmpty()) return;
	if (!talk.ready) {
		openTalk();
		if (!talk.ready) return;
	}
	auto albums = QHash<QString, AssistantAdded>();
	for (const auto &turn : talk.turns) if (!turn.album.isEmpty()) albums.insert(turn.album, { turn.pictures, turn.files });
	if (albums.isEmpty()) talk.albums.remove(path);
	else talk.albums.insert(path, albums);
	const auto draft = assistantComposer->toPlainText();
	if (talk.turns.isEmpty() && draft.isEmpty()) {
		talk.kept.remove(path);
		QFile::remove(path);
		return;
	}
	auto rows = QJsonArray();
	for (const auto &turn : newest(talk.turns, kKept)) {
		auto row = QJsonObject{ { u"user"_q, turn.user }, { u"text"_q, turn.text } };
		if (turn.told != turn.text) row.insert(u"told"_q, turn.told);
		if (const auto count = int(turn.pictures.size()) + turn.gone) row.insert(u"pictures"_q, count);
		auto files = QJsonArray();
		for (const auto &file : turn.files) {
			// Attaching this one again wouldn’t help, so why it can’t be read stays with it.
			if (file.inside && file.inside->kind == FileInside::Kind::Closed) files.append(QJsonObject{ { u"name"_q, file.name }, { u"why"_q, file.inside->text } });
			else files.append(file.name);
		}
		if (!files.isEmpty()) row.insert(u"files"_q, files);
		if (!turn.album.isEmpty()) row.insert(u"album"_q, turn.album);
		if (turn.apart) row.insert(u"apart"_q, true);
		if (turn.stays) row.insert(u"stays"_q, true);
		rows.append(row);
	}
	const auto plain = QJsonDocument(QJsonObject{ { u"turns"_q, rows }, { u"draft"_q, draft }, { u"refs"_q, agent->refs.save() } }).toJson(QJsonDocument::Compact);
	if (talk.kept.value(path) == plain) return;
	talk.kept.insert(path, plain);
	auto sealed = QByteArray();
	const auto folder = QFileInfo(path).absolutePath();
	const auto own = QFileDevice::ReadOwner | QFileDevice::WriteOwner;
	auto done = ChatSecret::seal(account, plain, &sealed) == ChatSecret::Result::Done && QDir().mkpath(folder);
	if (done) {
		QFile::setPermissions(folder, own | QFileDevice::ExeOwner);
		auto file = QSaveFile(path);
		done = file.open(QIODevice::WriteOnly);
		if (done) {
			file.setPermissions(own);
			done = file.write(sealed) == sealed.size() && file.commit();
		}
	}
	if (!done && !std::exchange(talk.warned, true)) notify(tr("Couldn’t save this conversation. It will be gone when you quit SZ Chat."));
}

void ChatWindow::State::forgetTalks(const QString &owner) {
	if (owner.isEmpty()) return;
	const auto folder = talkFolder(owner);
	ChatAgent::Rights::forget(owner);
	if (owner == account && assistantPage) {
		agent->leave();
		agent->refs = {};
		// Nothing is left that leaving it could save again.
		talk.turns.clear();
		assistantComposer->clear();
		talk.timer.stop();
	}
	for (const auto &path : talk.kept.keys()) if (path.startsWith(folder)) talk.kept.remove(path);
	talk.albums.removeIf([&](const auto &one) { return one.key().startsWith(folder); });
	talk.pending.removeIf([&](const auto &one) { return one.key().startsWith(folder); });
	if (owner == account && assistantPage) showPending();
	QDir(folder).removeRecursively();
}

// Leaves the conversation as it is, for the next time.
void ChatWindow::State::leaveTalk() {
	if (!assistantPage) return;
	agent->leave();
	keepTalk();
	agent->refs = {};
	talk.turns.clear();
	talk.ready = false;
	talk.after = talk.sightless = false;
	const auto quiet = QSignalBlocker(assistantComposer);
	assistantComposer->clear();
	clear(assistantMessages);
}

void ChatWindow::State::showTalk() {
	showPending();
	const auto part = pickedText();
	clear(assistantMessages);
	const auto &lines = agent->lines;
	const auto done = [&](int after, bool rest) {
		for (const auto &line : lines) {
			if (line->after != after && (!rest || line->after < after)) continue;
			line->view.clear(); // The one from before goes away with all the others.
			agent->showLine(line);
		}
	};
	// What was done stands between the request and the answer.
	for (auto i = 0; i != talk.turns.size(); ++i) {
		const auto &turn = talk.turns.at(i);
		appendAdded(turn);
		appendAssistantTurn(turn.user ? u"user"_q : u"assistant"_q, turn.text, i);
		done(i + 1, i + 1 == talk.turns.size());
	}
	for (auto i = 0; i < assistantMessages->count() && !part.item.isEmpty(); ++i) {
		const auto row = assistantMessages->itemAt(i)->widget();
		if (row && row->property("item").toString() == part.item) pickAgain(row, part);
	}
	agent->showPause();
	showAccess();
	if (!talk.turns.isEmpty() || assistantAgentId.isEmpty()) return;
	const auto card = panel(u"card"_q);
	card->setMaximumWidth(st::columnWidth);
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto can = [rights = agent->rights()](const QString &ability) { return rights.can(ability); };
	auto tasks = QStringList();
	if (can(u"sort"_q)) tasks.append(tr("sort chats into folders"));
	tasks.append(can(u"read"_q) ? tr("find a chat or a message") : tr("find a chat"));
	if (can(u"write"_q)) tasks.append(tr("write to somebody"));
	if (can(u"web"_q)) tasks.append(tr("look something up on the web"));
	if (can(u"sort"_q)) tasks.append(tr("give a folder a picture"));
	auto about = QStringList{ tr("Tell me what to do in SZ Chat: %1.").arg(tasks.join(u", "_q)), tr("You see here what I did.") };
	if (can(u"write"_q)) about.append(tr("I ask you before I send a message, unless you allowed it for good, and always before I delete a chat or a message."));
	if (can(u"sort"_q) || can(u"settings"_q)) about.append(can(u"write"_q) ? tr("You can undo most other things.") : tr("You can undo most of it."));
	box->addWidget(label(about.join(u' '), {}, true));
	if (!QSettings().value(u"assistant/toldAll"_q).toBool()) {
		box->addWidget(label(tr("What you write and the pictures and files you add here go to OpenRouter and the company that runs the model, together with this conversation, "
			"the names of your folders and the chats you let me read. We ask them not to keep it.")
			+ (can(u"web"_q) ? u' ' + tr("What I look up on the web goes to DuckDuckGo or Bing and to the pages I open.") : QString()), u"meta"_q, true));
	}
	if (translationKey().isEmpty() && !translation.passing) {
		box->addWidget(control(u"assistantSetKey"_q, tr("Enter your OpenRouter key"), [this] { askKey(w, [this](QString) { showTalk(); }); }), 0, Qt::AlignLeft);
	}
	if (can(u"read"_q) && agent->reading().isEmpty()) {
		box->addWidget(control(u"assistantChooseAccess"_q, tr("Choose chats I can read"), [this] { agent->access(true); }), 0, Qt::AlignLeft);
	}
	const auto line = new QWidget();
	const auto across = new QHBoxLayout(line);
	across->setContentsMargins(0, 0, 0, 0);
	across->addStretch(1);
	across->addWidget(card, 100);
	across->addStretch(1);
	assistantMessages->addWidget(line);
}

// The lines above the field: what goes along every time, and what only with the next message.
void ChatWindow::State::showAccess() {
	if (!agent) return;
	const auto can = agent->rights().can(u"read"_q) ? agent->reading() : QString();
	talk.reads->setText(can.isEmpty() ? tr("Can’t read your chats") : can);
	const auto once = agent->readingOnce();
	talk.readsLine->setVisible(!assistantAgentId.isEmpty() && (!can.isEmpty() || once.isEmpty()));
	assistantContextSummary->setText(once);
	talk.onceLine->setVisible(!once.isEmpty());
}

void ChatWindow::State::assistantProblem(const QString &text, const QString &action, std::function<void()> fix) {
	assistantStatus->setText(text);
	assistantStatus->setVisible(!text.isEmpty());
	talk.fix = std::move(fix);
	talk.fixButton->setText(action);
	talk.fixButton->setVisible(!action.isEmpty());
}

// What became of the last answer. The model reads it, the person knows it.
void ChatWindow::State::tellAssistant(const QString &words) {
	if (talk.turns.isEmpty() || talk.turns.last().user) return;
	talk.turns.last().told += u"\n\n"_q + words;
	keepTalk();
}

// The saved key, or the one the person now enters. A store that doesn’t open is no reason to ask for the key again.
void ChatWindow::State::withKey(QWidget *over, std::function<void(QString)> done) {
	for (;;) {
		const auto key = translationKey();
		if (!key.isEmpty()) return done(key);
		if (!translation.passing || !ChatSecret::kept()) return askKey(over, std::move(done));
		auto enter = false;
		const auto guard = QPointer<QWidget>(over);
		const auto again = confirm(tr("Your OpenRouter key can’t be opened right now"),
			tr("If you saved one before, it is still on this computer. Usually this works again after a moment."), tr("Try again"), tr("Enter a key"), &enter);
		if (!guard || (!again && !enter)) return;
		if (enter) return askKey(over, std::move(done));
	}
}

void ChatWindow::State::submitAssistantPrompt() {
	if (!online || agent->working() || assistantAgentId.isEmpty()) return;
	const auto prompt = assistantComposer->toPlainText().trimmed();
	const auto path = talkFile();
	const auto seen = std::exchange(talk.seen, false);
	if (talk.reading) {
		talk.after = true;
		return;
	}
	if (prompt.isEmpty() && talk.pending.value(path).empty()) return;
	if (prompt.toUcs4().size() > 8000) return assistantProblem(tr("That’s too long. Use up to 8,000 characters."));
	const auto key = translationKey();
	if (key.isEmpty()) return withKey(w, [this](QString) { submitAssistantPrompt(); });
	if (prompt.contains(u"sk-or-v1-"_q) || (key.size() >= 8 && prompt.contains(key))) {
		return assistantProblem(tr("Your message contains an OpenRouter key. Remove it before you send."));
	}
	if (!talk.pending.value(path).empty() && !seen) {
		return modelTakes([=, this](ModelTakes takes) {
			if (talkFile() != path) return;
			if (!takes.pictures.value_or(true) && !talk.pending.value(path).pictures.isEmpty()) return saySightless();
			talk.seen = true;
			submitAssistantPrompt();
		});
	}
	openTalk();
	const auto first = talk.turns.isEmpty();
	const auto added = talk.pending.take(path);
	const auto album = added.empty() ? QString() : QUuid::createUuid().toString(QUuid::Id128);
	talk.turns.append({ .user = true, .text = prompt, .told = prompt, .pictures = added.pictures, .album = album, .files = added.files });
	talk.sightless = false;
	showPending();
	{
		const auto quiet = QSignalBlocker(assistantComposer);
		assistantComposer->clear();
	}
	QSettings().setValue(u"assistant/toldAll"_q, true);
	rememberAgent();
	if (first) showTalk();
	else {
		appendAdded(talk.turns.last());
		appendAssistantTurn(u"user"_q, prompt);
	}
	agent->ask(prompt, key);
	keepTalk();
}

// As much of the conversation as the model takes. The oldest goes first.
void ChatWindow::State::withRoom(const QString &model, qint64 used, const QList<AssistantTurn> &turns,
		std::function<void(QList<AssistantTurn>)> done) {
	auto wanted = qint64(0);
	for (const auto &turn : turns) wanted += sizeOf(turn);
	if (used + wanted <= kSmall) return done(turns);
	loadModels([=, this](bool) {
		auto most = qint64(kSmall);
		for (const auto value : assistantModels) {
			const auto entry = value.toObject();
			if (str(entry, "id") != model) continue;
			// A token is three bytes or more. The answer needs its place as well.
			const auto context = entry[u"context_length"].toInteger();
			if (context > 0) most = std::min<qint64>((context - 12000) * 3, kLarge);
			break;
		}
		done(newest(turns, std::max<qint64>(most - used, 0)));
	});
}

// Gives the status and what came with it. The status is 0 if nothing came at all.
void ChatWindow::State::sendToModel(const QString &key, const QByteArray &body, std::function<void(int, QByteArray)> done) {
#ifdef SZCHAT_LOCAL_ONLY
	w->setProperty("assistantTestBody", body);
	const auto answer = w->property("assistantTestResponse").toByteArray();
	const auto status = w->property("assistantTestStatus").toInt();
	QTimer::singleShot(0, this, [=] { done(status ? status : 200, answer); });
#else
	auto http = plainRequest(u"https://openrouter.ai/api/v1/chat/completions"_q);
	http.setTransferTimeout(180000);
	http.setHeader(QNetworkRequest::ContentTypeHeader, u"application/json"_q);
	http.setRawHeader("Authorization", QByteArray("Bearer ") + key.toUtf8());
	const auto reply = assistantNetwork->post(http, body);
	assistantReply = reply;
	connect(reply, &QNetworkReply::readyRead, this, [reply] {
		if (reply->bytesAvailable() > kAnswer) reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=, this] {
		reply->deleteLater();
		if (assistantReply == reply) assistantReply.clear();
		const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		const auto fine = reply->error() == QNetworkReply::NoError && status == 200;
		done(fine ? 200 : status == 200 ? 0 : status, fine ? reply->readAll() : QByteArray());
	});
#endif
}
