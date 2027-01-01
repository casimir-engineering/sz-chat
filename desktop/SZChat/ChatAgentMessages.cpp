#include "ChatAgent.h"
#include "ChatWords.h"

#include <QtCore/QRegularExpression>

#include <optional>

// What the Assistant does with messages and with a whole chat: write, answer, change, forward, react, take back, delete,
// block. Whatever others can see is on a card first, word for word. Into a linked app nothing goes without a click of
// its own.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kGroupBytes = 4096;
constexpr auto kBytes = 32768;
constexpr auto kQuote = size_t(240);

Outcome made(const QString &line, Back back = nullptr) {
	return { { { u"done"_q, true } }, line, std::move(back), nullptr };
}

bool isGroup(const QString &chat) {
	return chat.startsWith(u"group:"_q);
}

bool isLinked(const QString &chat) {
	return chat.startsWith(u"app:"_q);
}

// How the library names a message when it is about its words. In a group that is another name than its own.
QString keyOf(const QJsonObject &item) {
	const auto place = str(item, "history_id");
	return place.isEmpty() ? str(item, "item_id") : place;
}

bool canIn(const QJsonObject &view, const QString &feature) {
	return view[u"features"].toArray().contains(feature);
}

// As the page of the chat decides whether there is a field to write in.
bool writable(const QString &chat, const QJsonObject &view) {
	if (isGroup(chat)) return flag(view, "can_send") && str(view, "state") == u"active";
	const auto composer = obj(view, "composer");
	return flag(composer, "visible") && flag(composer, "enabled") && obj(view, "request").isEmpty();
}

// What can be done with a message besides its words, and by which of its names. Empty: nothing for here.
QString fieldOf(const QJsonObject &item, const QJsonObject &offer) {
	static const auto files = QStringList{ u"accept_offer"_q, u"decline_offer"_q, u"cancel_transfer"_q, u"fetch_from_device"_q, u"fetch_from_friend"_q };
	const auto command = str(offer, "action");
	if (str(offer, "label").isEmpty() || !obj(offer, "arm").isEmpty()) return {};
	const auto field = files.contains(command) ? u"transfer_id"_q : command == u"cancel_message" ? u"message_id"_q
		: command == u"retry_item" || command == u"recall_message" ? u"item_id"_q : QString();
	const auto target = field == u"transfer_id" ? str(item, "transfer_id") : command == u"recall_message" ? keyOf(item) : str(item, "item_id");
	return target.isEmpty() ? QString() : field;
}

QJsonObject offerNamed(const QJsonObject &item, const QString &name) {
	for (const auto value : item[u"actions"].toArray()) {
		const auto offer = value.toObject();
		if (fieldOf(item, offer).isEmpty()) continue;
		if (str(offer, "action") == name || !str(offer, "label").compare(name, Qt::CaseInsensitive)) return offer;
	}
	return {};
}

bool offers(const QJsonObject &item, const QString &command) {
	for (const auto value : item[u"actions"].toArray()) if (value[u"action"].toString() == command) return true;
	return false;
}

void sendable(const QString &text, int limit) {
	if (text.trimmed().isEmpty()) throw Refusal{ u"The message is empty."_q };
	if (text.toUtf8().size() > limit) throw Refusal{ u"The message is too long for this chat. Make it shorter, or several messages."_q };
	if (text.contains(u"sk-or-v1-"_q)) throw Refusal{ u"The message contains a key."_q };
}

QString draftKeyOf(const QString &chat) {
	return isGroup(chat) ? u"g/"_q + chat.mid(6) : u"p/"_q + chat;
}

}

QJsonArray ChatAgent::messageActions(const QJsonObject &item) {
	auto result = QJsonArray();
	for (const auto value : item[u"actions"].toArray()) {
		if (!fieldOf(item, value.toObject()).isEmpty()) result.append(value[u"action"]);
	}
	return result;
}

// Two people can have the same name, so the one of a linked app has its tab beside it.
QString ChatWindow::State::Agent::whom(const QString &chat) const {
	const auto tab = chats.value(chat).tab;
	return tab.isEmpty() ? title(chat) : title(chat) + u" · "_q + tab;
}

ChatAgent::Task<ChatWindow::State::Agent::Live> ChatWindow::State::Agent::live(Run run, QString ref) {
	const auto place = refs.messageOf(ref);
	if (!chats.contains(place.first)) {
		throw Refusal{ notThere(place.first, u"The chat of this message isn’t there any more."_q, u"The chat of this message isn’t available now."_q) };
	}
	const auto view = co_await thread(run, place.first);
	const auto all = itemsOf(place.first, view);
	for (const auto value : all) {
		const auto item = value.toObject();
		if (str(item, "item_id") == place.second || str(item, "message_id") == place.second) co_return Live{ place.first, view, item };
	}
	throw Refusal{ u"This message isn’t among the latest of its chat, so nothing can be done with it from here. Offer to open the chat."_q };
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::writeMessage(Run run, QVariantMap given) {
	const auto chat = refOf(given);
	const auto text = given[u"text"_q].toString();
	const auto view = co_await thread(run, chat);
	if (!writable(chat, view)) throw Refusal{ u"Nothing can be sent to this chat now."_q };
	auto body = text;
	auto quote = QString();
	auto detail = text;
	if (given.contains(u"answers"_q)) {
		const auto to = co_await live(run, given[u"answers"_q].toString());
		if (to.chat != chat) throw Refusal{ u"The message it answers is in another chat."_q };
		const auto said = plainText(to.item).toStdU32String();
		const auto excerpt = QString::fromUcs4(said.data(), std::min(kQuote, said.size()));
		if (isLinked(chat)) {
			if (!canIn(view, u"quote"_q)) throw Refusal{ u"In this chat a message can’t answer a certain other one. Send it without answers."_q };
			quote = keyOf(to.item);
		} else {
			// Ordinary chats carry what is answered in front of the text.
			body = u"> "_q + QString(excerpt).replace(u'\n', u"\n> "_q) + u"\n\n"_q + text;
		}
		detail = tr("Answers “%1”").arg(shortened(ChatWords::dotted(excerpt), 80)) + u"\n\n"_q + text;
	}
	const auto most = obj(view, "composer")[u"max_text_bytes"].toInt(kBytes);
	sendable(body, isGroup(chat) ? kGroupBytes : most);
	auto result = Prepared();
	result.title = tr("Send to %1?").arg(whom(chat));
	result.detail = detail;
	result.button = tr("Send");
	result.always = !isLinked(chat);
	result.to = { chat };
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		const auto sign = co_await deliver(run, chat, body, quote);
		co_return delivered(sign, tr("Sent to %1: %2"), chat, text);
	};
	co_return result;
}

Outcome ChatWindow::State::Agent::delivered(const QString &sign, const QString &sent, const QString &chat, const QString &text) const {
	const auto failed = sign == u"failed";
	const auto line = (failed ? tr("Not sent to %1: %2") : sign == u"waiting" ? tr("Written to %1, goes out as soon as possible: %2") : sent)
		.arg(whom(chat), shortened(ChatWords::dotted(text), 60));
	if (failed) return { { { u"error"_q, u"The message is in the chat but couldn’t be sent. Tell the person, and don’t send it again by yourself."_q } }, line, nullptr, nullptr };
	return { { { u"done"_q, true }, { u"already_out"_q, sign != u"waiting" } }, line, nullptr, nullptr };
}

// How far it is: sent, waiting or failed. Without a connection it waits in the chat.
ChatAgent::Task<QString> ChatWindow::State::Agent::deliver(Run run, QString chat, QString text, QString quote) {
	const auto newest = [](const QJsonArray &all) {
		auto result = QJsonObject();
		for (const auto value : all) if (str(value.toObject(), "direction") == u"out") result = value.toObject();
		return result;
	};
	const auto idOf = [](const QJsonObject &item) {
		const auto id = str(item, "item_id");
		return id.isEmpty() ? str(item, "message_id") : id;
	};
	// What became of an earlier message says nothing about this one.
	auto before = std::optional<QString>();
	try {
		const auto all = co_await items(run, chat);
		before = idOf(newest(all));
	} catch (const Refusal &) {
	} catch (const Refused &) {
	}
	const auto group = isGroup(chat);
	auto fields = QJsonObject{ { group ? u"group_id"_q : u"conversation_id"_q, group ? chat.mid(6) : chat },
		{ u"text"_q, text }, { u"client_token"_q, token() } };
	if (!quote.isEmpty()) fields.insert(u"quote_item_id"_q, quote);
	(void)co_await call(run, group ? u"send_group_message"_q : u"send_message"_q, fields);
	for (auto tries = 0; before && tries != 4; ++tries) {
		co_await rest(run, 500);
		auto last = QJsonObject();
		try {
			const auto all = co_await items(run, chat);
			last = newest(all);
		} catch (const Refusal &) {
			// It is written all the same.
		} catch (const Refused &) {
		}
		if (last.isEmpty() || idOf(last) == *before) continue;
		const auto sign = signOf(last);
		if (sign == u"failed") co_return sign;
		if (sign == u"sent" || sign == u"read") co_return u"sent"_q;
	}
	co_return u"waiting"_q;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::forwardMessage(Run run, QVariantMap given) {
	const auto from = co_await live(run, given[u"message"_q].toString());
	const auto chat = refOf(given, u"to"_q);
	const auto text = quoted(from.item).body;
	if (text.trimmed().isEmpty() || !filePath(from.item).isEmpty()) {
		throw Refusal{ u"Only messages that are just text can be forwarded from here. Offer to open the chat."_q };
	}
	if (!obj(from.item, "partial").isEmpty()) throw Refusal{ u"Only the beginning of this message is here. Offer to open the chat."_q };
	const auto view = co_await thread(run, chat);
	if (!writable(chat, view)) throw Refusal{ u"Nothing can be sent to that chat now."_q };
	sendable(text, isGroup(chat) ? kGroupBytes : obj(view, "composer")[u"max_text_bytes"].toInt(kBytes));
	auto result = Prepared();
	result.title = tr("Forward to %1?").arg(whom(chat));
	result.detail = ChatWords::dotted(text);
	result.button = tr("Forward");
	result.always = !isLinked(chat);
	result.to = { chat };
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		const auto sign = co_await deliver(run, chat, text, {});
		co_return delivered(sign, tr("Forwarded to %1: %2"), chat, text);
	};
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::reactTo(Run run, QVariantMap given) {
	const auto to = co_await live(run, given[u"message"_q].toString());
	const auto emoji = given[u"emoji"_q].toString();
	if (!canIn(to.view, u"react"_q)) throw Refusal{ u"There are no reactions in this chat now."_q };
	const auto letters = std::ranges::any_of(emoji, [](QChar one) { return one.isLetter(); });
	if (letters || emoji.toUcs4().size() > 16) throw Refusal{ u"emoji must be one emoji."_q };
	auto choices = QStringList();
	for (const auto one : to.view[u"reaction_choices"].toArray()) choices.append(one.toString());
	if (!emoji.isEmpty() && to.view[u"reaction_choices"].isArray() && !choices.contains(emoji)) {
		throw Refusal{ u"In this chat only these are there: %1."_q.arg(choices.join(u' ')) };
	}
	const auto about = shortened(ChatWords::dotted(plainText(to.item)), 60);
	auto result = Prepared();
	result.title = emoji.isEmpty() ? tr("Take back your reaction?") : tr("React with %1?").arg(emoji);
	// This computer may have no picture for it.
	const auto drawn = legible(result.title) == result.title;
	if (!drawn) result.title = tr("React with this emoji?");
	result.detail = whom(to.chat) + u": "_q + about;
	const auto local = flag(to.view, "reactions_local");
	if (local) result.detail = tr("Only on this device") + u"\n"_q + result.detail;
	result.button = emoji.isEmpty() ? tr("Take back") : tr("React");
	result.always = !local && !isLinked(to.chat);
	result.to = { to.chat };
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		auto fields = QJsonObject{{ u"conversation_id"_q, to.chat }, { u"item_id"_q, keyOf(to.item) }, { u"emoji"_q, emoji }};
		if (local) fields.insert(u"local"_q, true);
		(void)co_await call(run, u"react"_q, fields);
		if (local) co_return made(emoji.isEmpty() ? tr("Removed the reaction on this device.") : tr("Reacted only on this device."));
		co_return made(emoji.isEmpty() ? tr("Took back your reaction to “%1” from %2").arg(about, whom(to.chat))
			: drawn ? tr("Reacted with %1 to “%2” in %3").arg(emoji, about, whom(to.chat))
			: tr("Reacted to “%1” in %2").arg(about, whom(to.chat)));
	};
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::editMessage(Run run, QVariantMap given) {
	const auto old = co_await live(run, given[u"message"_q].toString());
	const auto text = given[u"text"_q].toString();
	if (!offers(old.item, u"edit_message"_q)) throw Refusal{ u"This message can’t be changed, or not any more."_q };
	if (ChatWords::withheld(plainText(old.item)) != plainText(old.item)) {
		throw Refusal{ u"This message has hidden words that you don’t see, so you can’t change it. Offer to open the chat."_q };
	}
	sendable(text, isGroup(old.chat) ? kGroupBytes : obj(old.view, "composer")[u"max_text_bytes"].toInt(kBytes));
	auto result = Prepared();
	result.title = tr("Change your message in %1?").arg(whom(old.chat));
	result.detail = tr("Now: %1").arg(shortened(ChatWords::dotted(plainText(old.item)), 300)) + u"\n\n"_q + tr("New: %1").arg(text);
	const auto ask = editQuestion(old.item);
	if (!ask.isEmpty()) result.detail += u"\n\n"_q + str(ask, "body");
	result.button = ask.isEmpty() ? tr("Change") : str(ask, "confirm_label");
	result.always = !isLinked(old.chat);
	result.to = { old.chat };
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		(void)co_await call(run, u"edit_message"_q, { { u"conversation_id"_q, old.chat }, { u"item_id"_q, keyOf(old.item) }, { u"text"_q, text } });
		co_return made(tr("Changed your message in %1: %2").arg(whom(old.chat), shortened(ChatWords::dotted(text), 60)));
	};
	co_return result;
}

// Only where the page of the chat offers it too.
ChatAgent::Task<Prepared> ChatWindow::State::Agent::deleteMessage(Run run, QVariantMap given) {
	const auto old = co_await live(run, given[u"message"_q].toString());
	if (!isLinked(old.chat)) {
		throw Refusal{ u"In this chat a message can only be taken back for everyone, with message_action where read_chat lists recall_message."_q };
	}
	auto result = Prepared();
	result.title = tr("Delete this message?");
	result.detail = whom(old.chat) + u": "_q + shortened(ChatWords::dotted(plainText(old.item)), 300) + u"\n\n"_q + tr("Only from SZ Chat. The others in this chat still have it.");
	result.button = tr("Delete");
	result.always = false;
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		(void)co_await call(run, u"delete_message_here"_q, { { u"conversation_id"_q, old.chat }, { u"item_id"_q, keyOf(old.item) } });
		co_return made(tr("Deleted a message from %1 in SZ Chat").arg(whom(old.chat)));
	};
	co_return result;
}

// What the library itself offers for a message, such as trying again or taking a file.
ChatAgent::Task<Prepared> ChatWindow::State::Agent::messageAction(Run run, QVariantMap given) {
	const auto ref = given[u"message"_q].toString();
	const auto old = co_await live(run, ref);
	const auto name = given[u"action"_q].toString();
	const auto offer = offerNamed(old.item, name);
	if (offer.isEmpty()) {
		auto there = QStringList();
		for (const auto one : messageActions(old.item)) there.append(one.toString());
		throw Refusal{ u"There is no action %1 for this message. There are: %2."_q.arg(name, there.isEmpty() ? u"none"_q : there.join(u", "_q)) };
	}
	const auto command = str(offer, "action");
	const auto everybody = command == u"recall_message";
	const auto ask = obj(offer, "confirm");
	// Its own word is Cancel, which beside Don’t could mean either.
	const auto stops = command == u"cancel_message" || command == u"cancel_transfer";
	const auto label = everybody ? tr("Delete for everyone") : stops ? tr("Stop") : str(offer, "label");
	// A file is known by its name, also where its bubble says Photo.
	const auto file = fieldOf(old.item, offer) == u"transfer_id" ? str(obj(old.item, "file"), "name") : QString();
	const auto about = shortened(file.isEmpty() ? ChatWords::dotted(plainText(old.item)) : file, 300);
	auto result = Prepared();
	result.title = !ask.isEmpty() ? str(ask, "title") : command == u"cancel_message" ? tr("Stop sending this message?")
		: stops ? tr("Stop this transfer?") : label + u'?';
	const auto more = !ask.isEmpty() ? str(ask, "body") : everybody ? tr("It disappears from the chat for everyone.") : QString();
	result.detail = whom(old.chat) + u": "_q + about + (more.isEmpty() ? QString() : u"\n\n"_q + more);
	result.button = ask.isEmpty() ? (everybody ? tr("Delete") : label) : str(ask, "confirm_label");
	result.always = !everybody && ask.isEmpty() && !isLinked(old.chat);
	result.to = { old.chat };
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		// The card may have stood there for a while.
		const auto now = co_await live(run, ref);
		if (offerNamed(now.item, command).isEmpty()) throw Refusal{ u"This isn’t possible any more."_q };
		const auto field = fieldOf(now.item, offerNamed(now.item, command));
		auto fields = QJsonObject{ { field, field == u"transfer_id" ? str(now.item, "transfer_id") : everybody ? keyOf(now.item) : str(now.item, "item_id") } };
		if (everybody) fields.insert(u"conversation_id"_q, old.chat);
		(void)co_await call(run, command, fields);
		co_return made(everybody ? tr("Deleted a message for everyone in %1").arg(whom(old.chat))
			: (command == u"cancel_message" ? tr("Not sent") : stops ? tr("Stopped")
				: command == u"accept_offer" ? tr("Accepted") : command == u"decline_offer" ? tr("Declined") : label) + u": "_q + shortened(about, 60));
	};
	co_return result;
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::writeDraft(Run run, QString chat, QString text) {
	const auto view = co_await thread(run, chat);
	if (!writable(chat, view)) throw Refusal{ u"Nothing can be written in this chat now."_q };
	sendable(text, isGroup(chat) ? kGroupBytes : obj(view, "composer")[u"max_text_bytes"].toInt(kBytes));
	const auto key = draftKeyOf(chat);
	const auto old = s->drafts.value(key);
	if (!old.text.trimmed().isEmpty() || !old.paths.isEmpty() || !old.quote.isEmpty() || !old.editing.isEmpty() || old.sending || s->voice.chat == key) {
		throw Refusal{ u"The person has something unsent in this chat. It stays as it is."_q };
	}
	const auto put = [=, this](const QString &words) {
		if (words.isEmpty()) s->drafts.remove(key);
		else {
			s->drafts[key].text = words;
			s->drafts[key].forgetOwn();
		}
		s->showDraft(key);
		s->saveDrafts();
		s->refreshList();
	};
	put(text);
	co_return made(tr("Wrote a draft to %1: %2").arg(whom(chat), shortened(ChatWords::dotted(text), 60)), [=, this](Run) -> ChatAgent::Task<> {
		const auto now = s->drafts.value(key);
		// The person has gone on with it, or sent it.
		if (now.text != text || !now.paths.isEmpty() || !now.quote.isEmpty() || now.sending) throw Refusal{ u"The draft has changed since."_q };
		put({});
		co_return;
	});
}

// What can be done with the whole chat, from the page of its details.
ChatAgent::Task<QJsonArray> ChatWindow::State::Agent::chatActions(Run run, QString chat) {
	static const auto known = QStringList{ u"delete_history"_q, u"remove_friend"_q, u"block"_q, u"unblock"_q };
	const auto erase = QJsonObject{ { u"action"_q, u"delete_history"_q } };
	if (isLinked(chat)) co_return QJsonArray{ erase };
	if (isGroup(chat)) co_return s->deletable(chat) ? QJsonArray{ erase } : QJsonArray();
	const auto data = co_await look(run, u"details"_q, { { u"conversation_id"_q, chat } });
	auto result = QJsonArray();
	for (const auto value : data[u"actions"].toArray()) if (known.contains(value[u"action"].toString())) result.append(value);
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::chatAction(Run run, QString chat, QString name) {
	const auto there = co_await chatActions(run, chat);
	auto offer = QJsonObject();
	auto names = QStringList();
	for (const auto value : there) {
		names.append(value[u"action"].toString());
		if (names.last() == name || (!name.isEmpty() && !value[u"label"].toString().compare(name, Qt::CaseInsensitive))) offer = value.toObject();
	}
	if (offer.isEmpty()) {
		throw Refusal{ u"There is no action %1 for this chat. There are: %2."_q.arg(name, names.isEmpty() ? u"none"_q : names.join(u", "_q)) };
	}
	const auto command = str(offer, "action");
	const auto ask = obj(offer, "confirm");
	const auto label = str(offer, "label");
	const auto who = whom(chat);
	const auto together = chats.value(chat).together;
	auto result = Prepared();
	auto line = QString();
	if (command == u"delete_history") {
		const auto question = s->deleteQuestion(who, chat, together);
		result.title = question.first;
		result.detail = question.second;
		result.button = tr("Delete");
		line = tr("Deleted the chat %1").arg(who);
	} else if (command == u"block") {
		const auto note = str(offer, "note");
		result.title = ask.isEmpty() ? tr("Block %1?").arg(who) : str(ask, "title");
		result.detail = !ask.isEmpty() ? str(ask, "body") : note.isEmpty() ? tr("They can’t reach you or send requests until you unblock them.") : note;
		result.button = tr("Block");
		line = tr("Blocked %1").arg(who);
	} else if (command == u"unblock") {
		result.title = ask.isEmpty() ? tr("Unblock %1?").arg(who) : str(ask, "title");
		result.detail = ask.isEmpty() ? tr("They can send you a friend request again.") : str(ask, "body");
		result.button = tr("Unblock");
		line = tr("Unblocked %1").arg(who);
	} else {
		result.title = ask.isEmpty() ? tr("Remove %1 from your friends?").arg(who) : str(ask, "title");
		result.detail = str(ask, "body");
		result.button = tr("Remove");
		line = tr("Removed %1 from your friends").arg(who);
	}
	result.always = false;
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		const auto now = co_await chatActions(run, chat);
		if (std::ranges::none_of(now, [&](const QJsonValue &value) { return value[u"action"].toString() == command; })) {
			throw Refusal{ u"This isn’t possible any more."_q };
		}
		(void)co_await call(run, command, { { u"conversation_id"_q, chat } });
		// The person stays here, also where the chat that is open behind this page goes away.
		const auto page = s->pages->currentWidget();
		if (command == u"delete_history") {
			s->dropChat(chat);
		} else {
			if (command != u"unblock") s->clearAlerts(chat);
			if (command == u"remove_friend" && s->openRef() == chat) s->closeConversation();
		}
		if (page == s->assistantPage) s->pages->setCurrentWidget(page);
		co_return made(line);
	};
	co_return result;
}
