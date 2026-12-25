#include "ChatWindowState.h"
#include "ChatModels.h"
#include "ChatSecret.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QJsonDocument>
#include <QtCore/QSaveFile>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtCore/QSignalBlocker>
#include <QtNetwork/QNetworkReply>

using namespace ChatUi;

namespace {

constexpr auto kKept = 1000000; // Bytes of one conversation on this computer.
constexpr auto kSmall = 72000; // What nearly every model can take in.
constexpr auto kLarge = 400000;
constexpr auto kAnswer = 1024 * 1024;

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

QJsonObject spoken(const AssistantTurn &turn) {
	return { { u"role"_q, turn.user ? u"user"_q : u"assistant"_q }, { u"content"_q, turn.told } };
}

// The newest that fit, starting with a question.
QList<AssistantTurn> newest(const QList<AssistantTurn> &turns, qint64 bytes) {
	auto from = turns.size();
	while (from > 0) {
		bytes -= turns.at(from - 1).told.toUtf8().size();
		if (bytes < 0) break;
		--from;
	}
	while (from < turns.size() && !turns.at(from).user) ++from;
	return turns.mid(from);
}

QString count(int number, const QString &one, const QString &many) {
	return number == 1 ? one : many.arg(number);
}

}

// “3 chats · titles”. Empty if it opens nothing.
QString ChatUi::accessSummary(const QJsonObject &grant) {
	const auto all = flag(grant, "all");
	const auto chats = int(grant[u"chat_ids"].toArray().size()), folders = int(grant[u"folder_ids"].toArray().size());
	auto parts = QStringList();
	if (all) parts.append(QObject::tr("all chats"));
	if (!all && chats) parts.append(count(chats, QObject::tr("1 chat"), QObject::tr("%1 chats")));
	if (!all && folders) parts.append(count(folders, QObject::tr("the chats in 1 folder"), QObject::tr("the chats in %1 folders")));
	if (!parts.isEmpty()) {
		const auto titles = flag(grant, "titles"), latest = flag(grant, "excerpts");
		parts.append(titles && latest ? QObject::tr("names and latest messages") : titles ? QObject::tr("names only")
			: latest ? QObject::tr("latest messages, no names") : QObject::tr("no names, no messages"));
	}
	if (flag(grant, "share_folders")) parts.append(QObject::tr("folder names"));
	return parts.join(u" · "_q);
}

QString ChatWindow::State::talkFile() const {
	return account.isEmpty() || assistantAgentId.isEmpty() ? QString() : talkFolder(account) + u'/' + digest(assistantAgentId);
}

// Brings back what was said before. What was said meanwhile stays below it.
void ChatWindow::State::openTalk() {
	const auto path = talkFile();
	if (talk.ready || path.isEmpty()) return;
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
		before.append({ flag(turn, "user"), str(turn, "text"), turn.contains(u"told"_q) ? str(turn, "told") : str(turn, "text") });
	}
	talk.turns = before + talk.turns;
	if (assistantComposer->toPlainText().isEmpty()) assistantComposer->setPlainText(str(saved, "draft"));
}

void ChatWindow::State::keepTalk() {
	talk.timer.stop();
	const auto path = talkFile();
	if (path.isEmpty()) return;
	if (!talk.ready) {
		openTalk();
		if (!talk.ready) return;
	}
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
		rows.append(row);
	}
	const auto plain = QJsonDocument(QJsonObject{ { u"turns"_q, rows }, { u"draft"_q, draft } }).toJson(QJsonDocument::Compact);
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
	if (owner == account && assistantPage) {
		stopAsking({});
		// Nothing is left that leaving it could save again.
		talk.turns.clear();
		assistantComposer->clear();
		talk.timer.stop();
	}
	for (const auto &path : talk.kept.keys()) if (path.startsWith(folder)) talk.kept.remove(path);
	QDir(folder).removeRecursively();
}

// Leaves the conversation as it is, for the next time.
void ChatWindow::State::leaveTalk() {
	if (!assistantPage) return;
	stopAsking({});
	keepTalk();
	talk.turns.clear();
	talk.ready = false;
	assistantOnce = {};
	dropPlan();
	const auto quiet = QSignalBlocker(assistantComposer);
	assistantComposer->clear();
	clear(assistantMessages);
}

void ChatWindow::State::dropPlan() {
	assistantTicket.clear();
	assistantWaitingReview = false;
	assistantApplyPending = false;
	pendingAssistantActions = {};
	pendingAssistantControls = {};
	if (!assistantReviewCard) return;
	assistantMessages->removeWidget(assistantReviewCard);
	assistantReviewCard->deleteLater();
	assistantReviewCard.clear();
}

void ChatWindow::State::showTalk() {
	clear(assistantMessages);
	assistantReviewCard.clear();
	for (const auto &turn : talk.turns) appendAssistantTurn(turn.user ? u"user"_q : u"assistant"_q, turn.text);
	showAccess();
	if (!talk.turns.isEmpty() || assistantAgentId.isEmpty()) return;
	const auto card = panel(u"card"_q);
	card->setMaximumWidth(st::columnWidth);
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(label(tr("Ask me to organize your chats or change settings. You review every change."), {}, true));
	if (!QSettings().value(u"assistant/told"_q).toBool()) {
		box->addWidget(label(tr("What you write here goes to OpenRouter and the company that runs the model, together with this conversation "
			"and the chats you attach or let me read. We ask them not to keep it."), u"meta"_q, true));
	}
	if (translationKey().isEmpty() && !translation.passing) {
		box->addWidget(control(u"assistantSetKey"_q, tr("Enter your OpenRouter key"), [this] { askKey(w, [this](QString) { showTalk(); }); }), 0, Qt::AlignLeft);
	}
	if (accessSummary(obj(assistantAgentData, "grant")).isEmpty()) {
		box->addWidget(control(u"assistantChooseAccess"_q, tr("Choose chats I can read"), [this] { assistantSettings(); }), 0, Qt::AlignLeft);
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
	const auto can = accessSummary(obj(assistantAgentData, "grant"));
	talk.reads->setText(can.isEmpty() ? tr("Can’t read your chats") : tr("Can read: %1").arg(can));
	talk.readsLine->setVisible(!assistantAgentId.isEmpty());
	const auto once = accessSummary(assistantOnce);
	assistantContextSummary->setText(tr("With your next message: %1").arg(once));
	talk.onceLine->setVisible(!once.isEmpty());
}

void ChatWindow::State::assistantProblem(const QString &text, const QString &action, std::function<void()> fix) {
	assistantStatus->setText(text);
	assistantStatus->setVisible(!text.isEmpty());
	talk.fix = std::move(fix);
	talk.fixButton->setText(action);
	talk.fixButton->setVisible(!action.isEmpty());
}

// The question goes back into the field, and out of the conversation.
void ChatWindow::State::stopAsking(const QString &why, const QString &action, std::function<void()> fix) {
	++assistantEpoch;
	if (assistantReply) assistantReply->abort();
	assistantReply.clear();
	assistantTicket.clear();
	assistantSend->setEnabled(true);
	assistantCancel->hide();
	if (std::exchange(talk.asking, false) && !talk.turns.isEmpty() && talk.turns.last().user) {
		const auto asked = talk.turns.takeLast().text;
		if (assistantComposer->toPlainText().isEmpty()) {
			assistantComposer->setPlainText(asked);
			assistantComposer->moveCursor(QTextCursor::End);
		}
		showTalk();
		keepTalk();
	}
	assistantProblem(why, action, std::move(fix));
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
	if (!online || !assistantSend->isEnabled() || assistantApplyPending || assistantWaitingReview || assistantAgentId.isEmpty()) return;
	const auto prompt = assistantComposer->toPlainText().trimmed();
	if (prompt.isEmpty()) return;
	if (prompt.toUcs4().size() > 8000) return assistantProblem(tr("That’s too long. Use up to 8,000 characters."));
	const auto key = translationKey();
	if (key.isEmpty()) return withKey(w, [this](QString) { submitAssistantPrompt(); });
	const auto secret = [&](const QString &text) { return text.contains(u"sk-or-v1-"_q) || (key.size() >= 8 && text.contains(key)); };
	if (secret(prompt)) return assistantProblem(tr("Your message contains an OpenRouter key. Remove it before you send."));

	auto told = prompt;
	const auto request = assistantRequest(prompt, &told);
	if (request.isEmpty()) return assistantProblem(tr("That’s more than 2,000 chats. Choose fewer chats or folders."));
	openTalk();
	const auto earlier = talk.turns;
	talk.turns.append({ true, prompt, told });
	talk.asking = true;
	assistantOnce = {};
	{
		const auto quiet = QSignalBlocker(assistantComposer);
		assistantComposer->clear();
	}
	QSettings().setValue(u"assistant/told"_q, true);
	if (earlier.isEmpty()) showTalk();
	else appendAssistantTurn(u"user"_q, prompt);
	showAccess();
	keepTalk();
	assistantProblem(tr("Thinking…"));
	assistantCancel->show();
	assistantSend->setEnabled(false);

	const auto epoch = ++assistantEpoch;
	const auto stale = [=, this] { return !online || epoch != assistantEpoch; };
	const auto unclear = tr("Couldn’t get an answer. Try again.");
	askQuietly(u"assistant_prepare"_q, request, [=, this](bool ok, QJsonObject result) {
		if (stale()) return;
		const auto ticket = str(result, "ticket");
		auto body = obj(result, "body");
		if (!ok || ticket.isEmpty() || body.isEmpty()) return stopAsking(tr("This couldn’t be sent. Choose fewer chats, or another model in Agent settings."));
		const auto used = QJsonDocument(body).toJson(QJsonDocument::Compact).size();
		withRoom(assistantModel, used, earlier, [=, this](QList<AssistantTurn> before) mutable {
			if (stale()) return;
			// After the instructions, before the new question.
			auto lines = body[u"messages"].toArray();
			auto place = std::min<qsizetype>(1, lines.size());
			for (const auto &turn : before) lines.insert(place++, spoken(turn));
			body.insert(u"messages"_q, lines);
			const auto bytes = QJsonDocument(body).toJson(QJsonDocument::Compact);
			if (secret(QString::fromUtf8(bytes))) {
				return stopAsking(tr("A chat, a folder or this conversation contains an OpenRouter key. Choose other chats, or clear the assistant chat."));
			}
			sendToModel(key, bytes, [=, this](QString content) {
				if (stale()) return;
				auto plan = request;
				plan.insert(u"ticket"_q, ticket);
				plan.insert(u"content"_q, content);
				askQuietly(u"assistant_plan"_q, plan, [=, this](bool ok, QJsonObject plan) {
					if (stale()) return;
					if (!ok || str(plan, "ticket") != ticket) return stopAsking(unclear);
					talk.asking = false;
					assistantCancel->hide();
					assistantSend->setEnabled(true);
					auto reply = str(plan, "reply");
					if (reply.trimmed().isEmpty()) reply = tr("These are the changes I would make.");
					talk.turns.append({ false, reply, reply });
					keepTalk();
					appendAssistantTurn(u"assistant"_q, reply);
					assistantTicket = ticket;
					applyAssistantPlan(plan);
				});
			});
		});
	});
}

// As much of the conversation as the model takes. The oldest goes first.
void ChatWindow::State::withRoom(const QString &model, qint64 used, const QList<AssistantTurn> &turns,
		std::function<void(QList<AssistantTurn>)> done) {
	auto wanted = qint64(0);
	for (const auto &turn : turns) wanted += turn.told.toUtf8().size();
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

void ChatWindow::State::sendToModel(const QString &key, const QByteArray &body, std::function<void(QString)> done) {
	const auto epoch = assistantEpoch;
	const auto read = [=, this](const QByteArray &bytes) {
		const auto choices = QJsonDocument::fromJson(bytes).object()[u"choices"].toArray();
		const auto choice = choices.isEmpty() ? QJsonObject() : choices.first().toObject();
		const auto content = str(obj(choice, "message"), "content");
		if (str(choice, "finish_reason") != u"stop" || content.isEmpty()) return stopAsking(tr("The answer was cut off. Ask for less at once."));
		done(content);
	};
	const auto refused = [=, this](int status) {
		switch (status) {
		case 401: return stopAsking(tr("OpenRouter doesn’t accept your key."), tr("Enter another key"),
			[this] { askKey(w, [this](QString) { submitAssistantPrompt(); }); });
		case 402: return stopAsking(tr("Your OpenRouter account needs more credit."));
		case 403: return stopAsking(tr("OpenRouter refused this request. Try other words or another model."));
		case 400: case 404: return stopAsking(tr("This model doesn’t work here. Choose another one."), tr("Agent settings"), [this] { assistantSettings(); });
		case 429: return stopAsking(tr("Too many requests. Try again in a moment."));
		}
		stopAsking(tr("Couldn’t reach OpenRouter. Try again."));
	};
#ifdef SZCHAT_LOCAL_ONLY
	w->setProperty("assistantTestBody", body);
	const auto answer = w->property("assistantTestResponse").toByteArray();
	const auto status = w->property("assistantTestStatus").toInt();
	QTimer::singleShot(0, this, [=, this] {
		if (epoch != assistantEpoch) return;
		if (status) refused(status);
		else read(answer);
	});
#else
	auto http = plainRequest(u"https://openrouter.ai/api/v1/chat/completions"_q);
	http.setTransferTimeout(90000);
	http.setHeader(QNetworkRequest::ContentTypeHeader, u"application/json"_q);
	http.setRawHeader("Authorization", QByteArray("Bearer ") + key.toUtf8());
	const auto reply = assistantNetwork->post(http, body);
	assistantReply = reply;
	connect(reply, &QNetworkReply::readyRead, this, [reply] {
		if (reply->bytesAvailable() > kAnswer) reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=, this] {
		reply->deleteLater();
		if (epoch != assistantEpoch) return;
		assistantReply.clear();
		const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		if (reply->error() == QNetworkReply::NoError && status == 200) read(reply->readAll());
		else refused(status == 200 ? 0 : status);
	});
#endif
}
