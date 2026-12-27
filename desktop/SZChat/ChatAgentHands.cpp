#include "ChatAgent.h"
#include "ChatCallEngine.h"
#include "ChatWords.h"

#include <algorithm>

// Does each tool of assistant-tools.json, in the same way as the app’s own buttons.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kPage = 100;
constexpr auto kLastChats = 25;

QJsonObject done(const QString &note = {}) {
	auto result = QJsonObject{ { u"done"_q, true } };
	if (!note.isEmpty()) result.insert(u"note"_q, note);
	return result;
}

Outcome made(const QString &line, Back back = nullptr) {
	return { done(), line, std::move(back), nullptr };
}

bool isMessage(const QJsonObject &item) {
	const auto kind = str(item, "kind");
	return kind == u"message" || kind == u"transfer";
}

QString itemId(const QJsonObject &item) {
	const auto id = str(item, "item_id");
	return id.isEmpty() ? str(item, "message_id") : id;
}

}

std::optional<Tool> ChatWindow::State::Agent::fit(const Tool &tool) const {
	const auto missing = tool.name == u"call" ? !flag(s->engine->state(), "available")
		: tool.name == u"group_create" ? !s->groups || !s->ownerGroups
		: tool.name == u"group_facts" || tool.name == u"group_answer" ? !s->groups
		: tool.name == u"group_rename" ? !s->changesGroups
		: tool.name == u"check_update" ? !updateButton()
		: tool.name == u"write_feedback" && !s->feedback.supported;
	if (!rights().can(tool.ability) || missing) return std::nullopt;
	return rights().can(u"web"_q) ? tool : tool.offline();
}

QString ChatWindow::State::Agent::title(const QString &chat) const {
	const auto name = (chats.contains(chat) ? chats.value(chat).title : fresh.value(chat)).trimmed();
	return name.isEmpty() ? tr("Unnamed chat") : name;
}

QString ChatWindow::State::Agent::several(const QStringList &refs) const {
	return refs.size() == 1 ? tr("“%1”").arg(title(refs.first())) : tr("%1 chats").arg(refs.size());
}

// Why nothing can be done with a chat. One that is only closed to the Assistant is still there for the person.
QString ChatWindow::State::Agent::notThere(const QString &chat, const QString &whole, const QString &shutAway) const {
	return shutOut(chat) ? shutAway : whole;
}

QString ChatWindow::State::Agent::refOf(const QVariantMap &given, const QString &field) const {
	const auto chat = refs.chatOf(given[field].toString());
	if (!chats.contains(chat)) throw Refusal{ notThere(chat, u"This chat isn’t there any more."_q, u"This chat isn’t available now."_q) };
	return chat;
}

QStringList ChatWindow::State::Agent::refsOf(const QVariantMap &given, const QString &field) const {
	auto result = QStringList();
	for (const auto &ref : given[field].toStringList()) {
		const auto chat = refs.chatOf(ref);
		if (!chats.contains(chat)) throw Refusal{ notThere(chat, u"The chat %1 isn’t there any more."_q, u"The chat %1 isn’t available now."_q).arg(ref) };
		if (!result.contains(chat)) result.append(chat);
	}
	return result;
}

// What the person wrote may be looked for everywhere: it is no secret from the model.
bool ChatWindow::State::Agent::said(const QString &query) const {
	const auto part = plain(query).trimmed();
	return part.size() > 1 && plain(words).contains(part);
}

// Whether the person named exactly these chats and no other: of “Write to Ben that Anna is ill” either could be meant.
bool ChatWindow::State::Agent::clearly(const QStringList &some) const {
	const auto flat = [](const QString &text) { return plain(text).simplified(); };
	const auto own = flat(words);
	auto names = QStringList();
	for (const auto &chat : some) names.append(flat(title(chat)));
	// “Ben” is in “Ben Miller” too.
	std::ranges::sort(names, std::ranges::greater(), &QString::size);
	auto rest = own;
	for (const auto &name : std::as_const(names)) {
		if (name.size() < 2 || placeOf(rest, name) < 0) return false;
		for (auto at = placeOf(rest, name); at >= 0; at = placeOf(rest, name, at + 1)) {
			// “Tell Ben’s sister” is for somebody else.
			const auto end = at + name.size();
			if (end + 1 < rest.size() && u"'\u2019"_q.contains(rest.at(end)) && rest.at(end + 1).isLetter()) return false;
			rest.replace(at, name.size(), u'\n');
		}
	}
	for (auto i = chats.cbegin(); i != chats.cend(); ++i) {
		if (some.contains(i.key())) continue;
		const auto other = flat(i->title);
		if (names.contains(other) || placeOf(rest, other) >= 0) return false;
		if (placeOf(own, other) >= 0 && std::ranges::any_of(names, [&](const QString &name) { return placeOf(other, name) >= 0; })) return false;
	}
	return true;
}

// Who wrote a message. The model gets no name of somebody blocked.
QString ChatWindow::State::Agent::sender(const QString &chat, const QString &name) const {
	return name.isEmpty() ? title(chat) : chat.startsWith(u"group:"_q) && ofBlocked(chat, name) ? u"Member"_q : name;
}

// The chats that a call of find_chats is about, whatever their names.
QStringList ChatWindow::State::Agent::matching(const QVariantMap &given) const {
	const auto only = given[u"only"_q].toString();
	const auto all = folders();
	const auto wanted = given.contains(u"folder"_q) ? folderFor(all, given[u"folder"_q].toString()) : Folder();
	const auto query = given[u"words"_q].toString();
	const auto own = said(query);
	auto result = order;
	result.removeIf([&](const QString &ref) {
		const auto &chat = *chats.constFind(ref);
		// Blocked people are in no list of the app. The person can still speak of one by name, to unblock them.
		if (chat.blocked && !(own && found(query, chat.title))) return true;
		if (!wanted.id.isEmpty() && !wanted.chats.contains(ref)) return true;
		if (only == u"unread") return !chat.unread && !chat.count;
		if (only == u"pinned") return !s->kept.pins.contains(ref);
		if (only == u"archived") return !s->kept.archived.contains(ref);
		if (only == u"muted") return !chat.muted;
		if (only == u"groups") return !chat.together;
		if (only == u"friends") return chat.together || !chat.tab.isEmpty() || linkedRef(ref);
		if (only == u"no folder") return std::ranges::any_of(all.items, [&](const Folder &one) { return one.chats.contains(ref); });
		return false;
	});
	return result;
}

bool ChatWindow::State::Agent::bare(const QString &chat) const {
	return linkedRef(chat) && chats.contains(chat) && chats.constFind(chat)->at <= 0;
}

// Linked apps don’t always hand over what was written before.
void ChatWindow::State::Agent::addGaps(QJsonObject &told, const QStringList &asked) {
	auto empty = QJsonArray();
	auto count = 0;
	auto tabs = QStringList();
	for (const auto &chat : asked) {
		if (!linkedRef(chat)) continue;
		if (bare(chat) && ++count <= 60) empty.append(refs.chat(chat));
		const auto tab = chats.value(chat).tab;
		if (!tab.isEmpty() && !tabs.contains(tab)) tabs.append(tab);
	}
	if (count) {
		told.insert(u"no_messages_here"_q, empty);
		told.insert(u"no_messages_here_count"_q, count);
	}
	if (!tabs.isEmpty()) {
		told.insert(u"older_messages"_q, u"Older messages of chats from %1 may not be in SZ Chat yet. The person can look for them in that app."_q.arg(tabs.join(u", "_q)));
	}
}

QJsonObject ChatWindow::State::Agent::findChats(const QVariantMap &given) {
	const auto query = given[u"words"_q].toString();
	const auto own = said(query);
	auto hidden = 0;
	auto hits = matching(given);
	if (!query.isEmpty()) hits.removeIf([&](const QString &ref) {
		if (own || named(ref)) return !found(query, chats.value(ref).title);
		++hidden;
		return true;
	});
	const auto from = given[u"from"_q].toInt();
	const auto shown = hits.mid(from, kPage);
	const auto all = folders();
	auto unnamed = 0;
	auto list = QJsonArray();
	for (const auto &ref : shown) {
		const auto chat = chats.value(ref);
		auto row = QJsonObject{ { u"chat"_q, refs.chat(ref) } };
		if (named(ref)) row.insert(u"name"_q, chat.title);
		else ++unnamed;
		if (!chat.tab.isEmpty()) row.insert(u"tab"_q, chat.tab);
		row.insert(u"type"_q, chat.invited ? u"group invitation"_q : chat.together ? u"group"_q : linkedRef(ref) ? u"chat"_q : u"friend"_q);
		if (chat.count) row.insert(u"unread"_q, chat.count);
		else if (chat.unread) row.insert(u"unread"_q, true);
		if (s->kept.pins.contains(ref)) row.insert(u"pinned"_q, true);
		if (s->kept.archived.contains(ref)) row.insert(u"archived"_q, true);
		if (chat.muted) row.insert(u"muted"_q, true);
		if (chat.blocked) row.insert(u"blocked"_q, true);
		if (chat.at > 0) row.insert(u"last_message"_q, QDateTime::fromMSecsSinceEpoch(chat.at).date().toString(Qt::ISODate));
		if (bare(ref)) row.insert(u"no_messages_here"_q, true);
		auto within = QJsonArray();
		for (const auto &folder : all.items) if (folder.chats.contains(ref)) within.append(folder.name);
		if (!within.isEmpty()) row.insert(u"folders"_q, within);
		list.append(row);
	}
	auto result = QJsonObject{ { u"chats"_q, list }, { u"total"_q, hits.size() } };
	if (!shown.isEmpty()) refs.personal = true;
	if (hits.size() > from + shown.size()) result.insert(u"more_from"_q, from + shown.size());
	const auto may = rights().can(u"read"_q);
	if (unnamed) result.insert(u"note"_q, (may ? u"You may not read the names of %1 of these. Act on them without names, or use ask_access if the task needs names."_q
		: u"You may not read the names of %1 of these. Act on them without names."_q).arg(unnamed));
	if (hidden) result.insert(u"not_searched"_q, (may ? u"%1 chats whose names you may not read. Search with the person’s own words, or use ask_access."_q
		: u"%1 chats whose names you may not read. Search with the person’s own words."_q).arg(hidden));
	return result;
}

QJsonObject ChatWindow::State::Agent::listFolders() {
	const auto all = folders();
	auto list = QJsonArray();
	for (const auto &folder : all.items) {
		auto here = QJsonArray();
		for (const auto &ref : folder.chats) if (here.size() < 60 && chats.contains(ref) && !blocked(ref)) here.append(refs.chat(ref));
		const auto count = std::ranges::count_if(folder.chats, [this](const QString &ref) { return !blocked(ref) && !shutOut(ref); });
		auto row = QJsonObject{ { u"name"_q, folder.name }, { u"place"_q, all.inside(folder.parent).indexOf(folder.id) + 1 },
			{ u"chats"_q, here }, { u"chat_count"_q, qint64(count) } };
		if (const auto outer = all.with(folder.parent)) row.insert(u"in"_q, outer->name);
		if (!obj(s->folder(folder.id), "avatar").isEmpty()) row.insert(u"has_picture"_q, true);
		list.append(row);
		refs.personal = true;
	}
	return { { u"folders"_q, list } };
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::facts(Run run, QString ref) {
	refs.personal = true;
	const auto chat = chats.value(ref);
	auto within = QJsonArray();
	for (const auto &folder : folders().items) if (folder.chats.contains(ref)) within.append(folder.name);
	auto result = QJsonObject{ { u"type"_q, chat.together ? u"group"_q : linkedRef(ref) ? u"chat"_q : u"friend"_q }, { u"muted"_q, chat.muted },
		{ u"pinned"_q, s->kept.pins.contains(ref) }, { u"archived"_q, s->kept.archived.contains(ref) }, { u"folders"_q, within } };
	if (!chat.tab.isEmpty()) result.insert(u"tab"_q, chat.tab);
	if (!chat.together && !linkedRef(ref)) {
		result.insert(u"blocked"_q, chat.blocked);
		result.insert(u"can_be_called"_q, !chat.blocked && !str(s->contact(ref), "drop_label").isEmpty());
	}
	const auto there = co_await chatActions(run, ref);
	auto names = QJsonArray();
	for (const auto one : there) names.append(one[u"action"]);
	result.insert(u"actions"_q, names);
	co_return result;
}

// The latest messages, the oldest first. This changes nothing, not even what is unread.
ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::thread(Run run, QString chat) {
	const auto group = chat.startsWith(u"group:"_q);
	const auto view = group ? u"group_conversation"_q : u"conversation_preview"_q;
	const auto params = group ? QJsonObject{ { u"group_id"_q, chat.mid(6) } } : QJsonObject{ { u"conversation_id"_q, chat } };
	const auto data = co_await look(run, view, params);
	if (data.isEmpty() || shutOut(chat)) throw Refusal{ u"This chat isn’t available now."_q };
	co_return data;
}

QJsonArray ChatWindow::State::Agent::itemsOf(const QString &chat, const QJsonObject &view) {
	if (!chat.startsWith(u"group:"_q)) return view[u"items"].toArray();
	auto result = QJsonArray();
	for (const auto value : view[u"messages"].toArray()) result.append(groupItem(value.toObject()));
	return result;
}

ChatAgent::Task<QJsonArray> ChatWindow::State::Agent::items(Run run, QString chat) {
	const auto view = co_await thread(run, chat);
	co_return itemsOf(chat, view);
}

namespace {

QStringList sendersOf(const QJsonArray &items) {
	auto result = QStringList();
	for (const auto value : items) if (const auto name = str(value.toObject(), "sender"); !name.isEmpty() && !result.contains(name)) result.append(name);
	return result;
}

}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::readChat(Run run, QString chat, int count) {
	const auto all = co_await items(run, chat);
	co_await learnBlocked(run, chat, sendersOf(all));
	auto rows = QJsonArray();
	auto day = QString();
	for (const auto value : all) {
		const auto item = value.toObject();
		if (str(item, "kind") == u"day") day = str(item, "label");
		if (!isMessage(item)) continue;
		const auto quote = quoted(item);
		const auto sender = str(item, "sender");
		auto row = QJsonObject{ { u"message"_q, refs.message(chat, itemId(item)) },
			{ u"from"_q, str(item, "direction") == u"out" ? u"the person"_q : this->sender(chat, sender) } };
		const auto text = quote.body.isEmpty() ? str(item, "caption") : quote.body;
		if (!text.isEmpty()) row.insert(u"text"_q, ChatWords::withheld(text).left(4000));
		if (!quote.text.isEmpty()) row.insert(u"answers"_q, shortened(ChatWords::withheld(quote.text), 200));
		if (const auto file = str(obj(item, "file"), "name"); !file.isEmpty()) row.insert(u"file"_q, file);
		if (const auto media = str(item, "media"); !media.isEmpty()) row.insert(u"kind"_q, media);
		if (const auto spoken = voiceWords(item); !spoken.isEmpty()) row.insert(u"spoken"_q, spoken.left(4000));
		const auto sent = qint64(item[u"sent_at"].toDouble());
		const auto time = sent > 0 ? QDateTime::fromSecsSinceEpoch(sent).toString(u"yyyy-MM-dd HH:mm"_q)
			: QStringList{ day, str(item, "time_label") }.join(u' ').trimmed();
		if (!time.isEmpty()) row.insert(u"time"_q, time);
		if (const auto offered = messageActions(item); !offered.isEmpty()) row.insert(u"actions"_q, offered);
		rows.append(row);
	}
	const auto fewer = rows.size() < count;
	while (rows.size() > count) rows.removeFirst();
	refs.personal = true;
	auto result = QJsonObject{ { u"name"_q, title(chat) }, { u"messages_oldest_first"_q, rows } };
	if (fewer) addGaps(result, { chat });
	co_return result;
}

// A few messages of many chats at once, short.
ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::readLast(Run run, QStringList asked, int count) {
	auto open = asked;
	open.removeIf([this](const QString &chat) { return !reads(chat); });
	auto list = QJsonArray(), left = QJsonArray(), closed = QJsonArray();
	for (const auto &chat : asked) if (!open.contains(chat)) closed.append(refs.chat(chat));
	for (const auto &chat : open.mid(kLastChats)) left.append(refs.chat(chat));
	const auto first = open.mid(0, kLastChats);
	for (const auto &chat : first) {
		auto row = QJsonObject{ { u"chat"_q, refs.chat(chat) }, { u"name"_q, title(chat) } };
		// One that can’t be opened doesn’t spoil the others.
		try {
			const auto all = co_await items(run, chat);
			co_await learnBlocked(run, chat, sendersOf(all));
			auto lines = QJsonArray();
			for (const auto value : all) {
				const auto item = value.toObject();
				if (!isMessage(item)) continue;
				const auto sender = str(item, "sender");
				const auto from = str(item, "direction") == u"out" ? u"the person"_q : this->sender(chat, sender);
				const auto spoken = voiceWords(item);
				lines.append(from + u": "_q + shortened(spoken.isEmpty() ? ChatWords::withheld(plainText(item)) : spoken, 240));
			}
			while (lines.size() > count) lines.removeFirst();
			row.insert(u"messages_oldest_first"_q, lines);
		} catch (const Refusal &no) {
			row.insert(u"error"_q, no.text);
		}
		list.append(row);
	}
	refs.personal = true;
	auto result = QJsonObject{ { u"chats"_q, list } };
	if (!left.isEmpty()) {
		result.insert(u"not_read"_q, left);
		result.insert(u"note"_q, u"Read those of not_read with another call."_q);
	}
	if (!closed.isEmpty()) result.insert(u"not_allowed"_q, closed);
	if (std::ranges::any_of(first, [this](const QString &one) { return bare(one); })) addGaps(result, first);
	co_return result;
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::search(Run run, QString query, QString chat) {
	auto fields = QJsonObject{ { u"query"_q, query.left(200) }, { u"limit"_q, 50 } };
	if (chat.startsWith(u"group:"_q)) fields.insert(u"group_id"_q, chat.mid(6));
	else if (!chat.isEmpty()) fields.insert(u"conversation_id"_q, chat);
	else if (s->groupSearch) fields.insert(u"include_groups"_q, true);
	const auto answer = co_await call(run, u"search_messages"_q, fields);
	auto hits = QJsonArray();
	for (const auto value : answer[u"results"].toArray()) {
		const auto hit = value.toObject();
		const auto ref = str(hit, "conversation_id");
		if (!chats.contains(ref) || !reads(ref) || (!chat.isEmpty() && ref != chat)) continue;
		auto text = QString();
		auto pieces = QList<ChatWords::Piece>();
		for (const auto part : hit[u"excerpt"].toArray()) pieces.append({ part[u"text"].toString() });
		for (const auto &part : ChatWords::excerpt(pieces)) text += part.text;
		co_await learnBlocked(run, ref, { str(hit, "sender_label") });
		hits.append(QJsonObject{ { u"chat"_q, refs.chat(ref) }, { u"name"_q, title(ref) }, { u"message"_q, refs.message(ref, str(hit, "message_id")) },
			{ u"from"_q, sender(ref, str(hit, "sender_label")) }, { u"time"_q, str(hit, "time_label") }, { u"text"_q, text } });
	}
	refs.personal = true;
	auto result = QJsonObject{ { u"found"_q, hits } };
	// Where it looked, so that the answer can say so.
	auto looked = chat.isEmpty() ? order : QStringList{ chat };
	looked.removeIf([this](const QString &ref) { return !reads(ref); });
	auto searched = QJsonArray();
	auto count = 0;
	for (const auto &ref : looked) if (!bare(ref) && ++count <= 30) searched.append(refs.chat(ref));
	result.insert(u"searched"_q, searched);
	result.insert(u"searched_count"_q, count);
	addGaps(result, looked);
	const auto closed = std::ranges::count_if(order, [this](const QString &ref) { return !blocked(ref) && !reads(ref); });
	if (chat.isEmpty() && closed) result.insert(u"not_searched"_q, u"%1 chats you may not read. Use ask_access if the task needs them."_q.arg(closed));
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::prepare(Run run, QString tool, QVariantMap given) {
	auto result = Prepared();
	const auto look = [&](std::function<QJsonObject()> read) {
		result.run = [read]() -> ChatAgent::Task<Outcome> { co_return Outcome{ read(), {}, nullptr, nullptr }; };
	};
	if (tool == u"find_chats") {
		look([=, this] { return findChats(given); });
	} else if (tool == u"list_folders") {
		look([=, this] { return listFolders(); });
	} else if (tool == u"chat_facts") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			const auto told = co_await facts(run, refOf(given));
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"group_facts") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			const auto told = co_await groupFacts(run, refOf(given));
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"check_update") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			const auto told = co_await checkUpdate(run);
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"friend_requests") {
		look([=, this] { return listRequests(); });
	} else if (tool == u"friend_add") {
		result = addFriend(run, given[u"id"_q].toString());
	} else if (tool == u"friend_answer") {
		result = answerFriend(run, refs.chatOf(given[u"chat"_q].toString()), given[u"accept"_q].toBool());
	} else if (tool == u"group_create") {
		result = createGroup(run, given[u"name"_q].toString(), refsOf(given, u"chats"_q));
	} else if (tool == u"group_rename") {
		result = co_await renameGroup(run, refOf(given), given[u"name"_q].toString());
	} else if (tool == u"group_answer") {
		result = co_await answerGroup(run, refOf(given), given[u"join"_q].toBool());
	} else if (tool == u"visible_nearby") {
		const auto on = given[u"on"_q].toBool();
		result.title = tr("Let people nearby find you for 5 minutes?");
		result.button = tr("Allow");
		result.opens = on;
		result.run = [=, this] { return showNearby(run, on); };
	} else if (tool == u"my_name") {
		result = changeName(run, given[u"name"_q].toString());
	} else if (tool == u"device_name") {
		result.run = [=, this] { return renameDevice(run, given[u"name"_q].toString()); };
	} else if (tool == u"write_feedback") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> { co_return writeFeedback(given[u"text"_q].toString()); };
	} else if (tool == u"web_search" || tool == u"web_page") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			auto told = QJsonObject();
			if (tool == u"web_search") told = co_await searchWeb(run, given[u"words"_q].toString());
			else told = co_await readPage(run, given[u"address"_q].toString());
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"write_message") {
		result = co_await writeMessage(run, given);
	} else if (tool == u"write_draft") {
		result.run = [=, this] { return writeDraft(run, refOf(given), given[u"text"_q].toString()); };
	} else if (tool == u"message_forward") {
		result = co_await forwardMessage(run, given);
	} else if (tool == u"message_react") {
		result = co_await reactTo(run, given);
	} else if (tool == u"message_edit") {
		result = co_await editMessage(run, given);
	} else if (tool == u"message_delete") {
		result = co_await deleteMessage(run, given);
	} else if (tool == u"message_action") {
		result = co_await messageAction(run, given);
	} else if (tool == u"chat_action") {
		result = co_await chatAction(run, refOf(given), given[u"action"_q].toString());
	} else if (tool == u"list_settings") {
		look([=, this] {
			const auto now = settingsNow();
			auto list = QJsonArray();
			for (const auto &one : ToolBox::get().settings) {
				if (now.contains(one.name)) list.append(QJsonObject{ { u"name"_q, one.name }, { u"label"_q, one.label },
					{ u"value"_q, now.value(one.name) }, { u"can_be"_q, one.values() } });
			}
			return QJsonObject{ { u"settings"_q, list } };
		});
	} else if (tool == u"read_chat") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			const auto told = co_await readChat(run, refOf(given), given.value(u"count"_q, 20).toInt());
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"read_last") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			const auto told = co_await readLast(run, refsOf(given, u"chats"_q), given.value(u"count"_q, 3).toInt());
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"search_messages") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> {
			const auto told = co_await search(run, given[u"words"_q].toString(), given.contains(u"chat"_q) ? refOf(given) : QString());
			co_return Outcome{ told, {}, nullptr, nullptr };
		};
	} else if (tool == u"open") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> { co_return page(given); };
	} else if (tool == u"call") {
		result.run = [=, this]() -> ChatAgent::Task<Outcome> { co_return dial(refOf(given)); };
	} else if (tool == u"change_setting") {
		result.run = [=, this] { return changeSetting(run, given[u"name"_q].toString(), given[u"value"_q].toString()); };
	} else if (tool == u"folder_plan") {
		result = plan(given);
	} else if (tool == u"folder_create") {
		const auto into = given.contains(u"in"_q) ? folderFor(folders(), given[u"in"_q].toString()) : Folder();
		result.run = [=, this] { return createFolder(run, given[u"name"_q].toString(), refsOf(given, u"chats"_q), into); };
	} else if (tool == u"folder_rename") {
		const auto folder = folderFor(folders(), given[u"folder"_q].toString());
		result.run = [=, this] { return renameFolder(run, folder, given[u"name"_q].toString()); };
	} else if (tool == u"folder_chats") {
		const auto folder = folderFor(folders(), given[u"folder"_q].toString());
		const auto add = refsOf(given, u"add"_q), less = refsOf(given, u"remove"_q);
		auto fresh = add;
		fresh.removeIf([&](const QString &chat) { return folder.chats.contains(chat); });
		const auto more = opened(folder, fresh);
		if (!more.isEmpty()) {
			result.must = true;
			result.title = tr("Put %1 into “%2”?").arg(several(more), folder.name);
			const auto one = more.size() == 1;
			result.detail = !rights().can(u"read"_q) ? (one ? tr("If you let me read chats again, I could read it too.")
					: tr("If you let me read chats again, I could read these too."))
				: !rights().reads() ? (one ? tr("I can see the names of the chats in this folder, so I could see this one too.")
					: tr("I can see the names of the chats in this folder, so I could see these too."))
				: one ? tr("I may read the chats in this folder, so I could read it too.")
				: tr("I may read the chats in this folder, so I could read them too.");
			result.button = tr("Put in");
		}
		result.run = [=, this] { return changeFolder(run, folder, add, less); };
	} else if (tool == u"folder_move") {
		result.run = [=, this] { return moveFolder(run, given); };
	} else if (tool == u"folder_delete") {
		const auto folder = folderFor(folders(), given[u"folder"_q].toString());
		result.run = [=, this] { return deleteFolder(run, folder); };
	} else if (tool == u"folder_picture") {
		result = co_await changeFolderPicture(run, given);
	} else if (tool == u"group_picture") {
		result = co_await changeGroupPicture(run, given);
	} else if (tool == u"my_picture") {
		result = co_await changeMyPicture(run, given);
	} else if (tool == u"chat_change") {
		const auto asked = refsOf(given, u"chats"_q);
		if (asked.isEmpty() || asked.size() > 500) throw Refusal{ u"Give 1 to 500 chats."_q };
		if (given.contains(u"read"_q)) {
			if (!given[u"read"_q].toBool()) throw Refusal{ u"Chats can’t be marked as unread here."_q };
			if (given.size() > 2) throw Refusal{ u"Give read in a call of its own."_q };
			auto seen = asked;
			seen.removeIf([this](const QString &ref) { return !chats.value(ref).unread && !chats.value(ref).count; });
			if (!seen.isEmpty()) {
				result.must = true;
				result.title = tr("Mark %1 as read?").arg(several(seen));
				result.detail = tr("You can’t undo this, and people may see that you’ve read their messages.");
				result.button = tr("Mark as read");
				if (seen.size() > 1) {
					auto row = PlanRow();
					for (const auto &ref : seen) row.chats.append(title(ref));
					result.rows = { row };
				}
			}
		}
		result.run = [=, this] { return changeChats(run, asked, given); };
	} else {
		throw Refusal{ u"There is no tool %1 here."_q.arg(tool) };
	}
	co_return result;
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::changeChats(Run run, QStringList asked, QVariantMap given) {
	auto lines = QStringList();
	auto skipped = QJsonArray();
	if (given.contains(u"read"_q)) {
		auto changed = QStringList();
		for (const auto &ref : asked) {
			const auto chat = chats.value(ref);
			if (!chat.unread && !chat.count) continue;
			// The app’s own way, which also takes back the notifications.
			s->readAlert(Alert{ 0, ref });
			changed.append(ref);
			co_await rest(run, 30);
		}
		if (changed.isEmpty()) co_return Outcome{ done(u"Nothing had to change."_q), {}, nullptr, nullptr };
		co_return made(tr("Marked %1 as read").arg(several(changed)));
	}
	struct Before {
		QStringList pinned, archived, muted, withFolder, always;
		QStringList pins;
		QHash<QString, std::pair<qint64, bool>> ends; // Of those muted for a time, and whether a folder also muted them.
		bool pin = false, archive = false, mute = false;
	};
	const auto was = std::make_shared<Before>();
	was->pins = s->kept.pins;
	was->pin = given[u"pinned"_q].toBool();
	was->archive = given[u"archived"_q].toBool();
	was->mute = given[u"muted"_q].toBool();
	if (given.contains(u"pinned"_q)) {
		for (const auto &ref : asked) {
			if (was->pin && !s->canPin(ref)) skipped.append(refs.chat(ref) + u" can’t be pinned"_q);
			else if (s->kept.pins.contains(ref) != was->pin) was->pinned.append(ref);
		}
		if (was->pin) s->kept.pins = was->pinned + s->kept.pins;
		else s->kept.pins.removeIf([&](const QString &ref) { return was->pinned.contains(ref); });
		if (!was->pinned.isEmpty()) lines.append((was->pin ? tr("Pinned %1") : tr("Unpinned %1")).arg(several(was->pinned)));
	}
	const auto archive = [this](const QStringList &some, bool on) {
		for (const auto &ref : some) {
			if (on) s->kept.archived.insert(ref);
			else s->kept.archived.remove(ref);
		}
	};
	if (given.contains(u"archived"_q)) {
		for (const auto &ref : asked) if (s->kept.archived.contains(ref) != was->archive) was->archived.append(ref);
		archive(was->archived, was->archive);
		if (!was->archived.isEmpty()) lines.append((was->archive ? tr("Archived %1") : tr("Took %1 out of the archive")).arg(several(was->archived)));
	}
	s->saveKept();
	s->refreshList();
	auto late = QString();
	if (given.contains(u"muted"_q)) {
		for (const auto &ref : asked) {
			if (chats.value(ref).muted == was->mute) continue;
			const auto before = s->row(ref);
			const auto quietFolder = !was->mute && !str(before, "folder_muted").isEmpty();
			const auto withFolder = quietFolder && !flag(before, "muted_itself");
			const auto end = was->mute ? 0 : before[s->folderMute ? u"muted_itself_until_ms"_q : u"muted_until_ms"_q].toInteger();
			if (s->sharesMute(ref)) {
				try {
					(void)co_await call(run, u"set_muted"_q, { { u"conversation_id"_q, ref }, { u"muted"_q, was->mute } });
					// It would be muted again with the next start.
					if (s->kept.muted.remove(ref)) {
						s->saveKept();
						s->updateBadge();
						s->refreshList();
					}
				} catch (const Refused &) {
					skipped.append(refs.chat(ref) + u" can’t be muted or unmuted"_q);
					continue;
				} catch (const Refusal &no) {
					// Nobody knows whether this one was done. What was done so far is shown, and can be undone with it.
					late = no.text;
				}
			} else {
				s->setMuted(ref, was->mute);
			}
			if (was->mute && flag(before, "always_notify")) was->always.append(ref);
			if (withFolder) was->withFolder.append(ref);
			else if (end) was->ends.insert(ref, { end, quietFolder });
			was->muted.append(ref);
			if (!late.isEmpty()) break;
		}
		if (!was->muted.isEmpty()) lines.append((was->mute ? tr("Muted %1") : tr("Notifications on for %1")).arg(several(was->muted)));
	}
	auto told = QJsonObject{ { u"done"_q, !lines.isEmpty() } };
	if (!skipped.isEmpty()) told.insert(u"not_possible"_q, skipped);
	if (!late.isEmpty()) told.insert(u"stopped"_q, u"The app didn’t answer while muting at %1. The chats after it weren’t muted or unmuted."_q.arg(refs.chat(was->muted.last())));
	if (lines.isEmpty()) {
		if (skipped.isEmpty()) told.insert(u"note"_q, u"Nothing had to change."_q);
		co_return Outcome{ told, {}, nullptr, nullptr };
	}
	const auto back = [=, this](Run again) -> ChatAgent::Task<> {
		co_await loadOlder(again);
		refresh();
		for (const auto &ref : was->muted) {
			if (!chats.contains(ref) && !shutOut(ref)) continue; // Gone meanwhile. The others still go back.
			const auto [end, quietFolder] = was->ends.value(ref);
			const auto over = end && end <= QDateTime::currentMSecsSinceEpoch(); // Its own mute would have ended by now.
			if (over && !quietFolder) continue;
			if (over || was->withFolder.contains(ref)) {
				(void)co_await call(again, u"set_muted"_q, { { u"conversation_id"_q, ref }, { u"muted"_q, false }, { u"with_folder"_q, true } });
			} else if (s->sharesMute(ref)) {
				auto fields = QJsonObject{ { u"conversation_id"_q, ref }, { u"muted"_q, !was->mute } };
				if (end) fields.insert(u"until_ms"_q, end);
				if (s->alwaysAhead && was->always.contains(ref)) fields.insert(u"always_notify"_q, true);
				(void)co_await call(again, u"set_muted"_q, fields);
				if (s->kept.muted.remove(ref)) {
					s->saveKept();
					s->updateBadge();
					s->refreshList();
				}
			} else {
				s->setMuted(ref, !was->mute);
			}
		}
		archive(was->archived, !was->archive);
		if (was->pin) {
			s->kept.pins.removeIf([&](const QString &ref) { return was->pinned.contains(ref); });
		} else if (!was->pinned.isEmpty()) {
			// As they stood before, with those the person has pinned since.
			auto pins = was->pins;
			pins.removeIf([&](const QString &ref) { return !was->pinned.contains(ref) && !s->kept.pins.contains(ref); });
			for (const auto &ref : s->kept.pins) if (!pins.contains(ref)) pins.append(ref);
			s->kept.pins = pins;
		}
		s->saveKept();
		s->refreshList();
	};
	co_return Outcome{ told, lines.join(u". "_q), back, nullptr };
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::createFolder(Run run, QString name, QStringList asked, Folder into) {
	if (name.toUcs4().size() > 80) throw Refusal{ u"A name has 1 to 80 letters."_q };
	if (!into.id.isEmpty() && !s->nestedFolders) throw Refusal{ u"Folders can’t be inside folders here yet."_q };
	const auto old = folders();
	if (old.called(name)) throw Refusal{ u"There is a folder %1 already. Every name can be there only once, also in different folders."_q.arg(name) };
	auto action = QJsonObject{ { u"op"_q, u"create"_q }, { u"name"_q, name }, { u"chat_ids"_q, QJsonArray::fromStringList(asked) } };
	if (!into.id.isEmpty()) action.insert(u"parent_id"_q, into.id);
	const auto now = co_await apply(run, [action](const Folders &) { return QJsonArray{ action }; });
	const auto fresh = now.called(name);
	if (!fresh) throw Refusal{ u"The folder couldn’t be created."_q };
	const auto id = fresh->id;
	auto line = into.id.isEmpty() ? tr("Created the folder “%1”").arg(name) : tr("Created the folder “%1” in “%2”").arg(name, into.name);
	if (!asked.isEmpty()) line = tr("%1 with %2").arg(line, several(asked));
	co_return made(line, [=, this](Run again) -> ChatAgent::Task<> {
		(void)co_await apply(again, [=](const Folders &now) {
			const auto live = now.with(id);
			// The person has used or renamed it since. It is theirs now.
			if (!live || live->name != name || !now.inside(id).isEmpty()
				|| std::ranges::any_of(live->chats, [&](const QString &chat) { return !asked.contains(chat); })) {
				throw Refusal{ u"The folder has changed since."_q };
			}
			return QJsonArray{ QJsonObject{ { u"op"_q, u"delete"_q }, { u"folder_id"_q, id } } };
		});
	});
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::renameFolder(Run run, Folder folder, QString name) {
	if (name.toUcs4().size() > 80) throw Refusal{ u"A name has 1 to 80 letters."_q };
	const auto rename = [id = folder.id](const QString &to) {
		return [=](const Folders &) { return QJsonArray{ QJsonObject{ { u"op"_q, u"rename"_q }, { u"folder_id"_q, id }, { u"name"_q, to } } }; };
	};
	(void)co_await apply(run, rename(name));
	co_return made(tr("Renamed “%1” to “%2”").arg(folder.name, name), [=, this](Run again) -> ChatAgent::Task<> {
		(void)co_await apply(again, rename(folder.name));
	});
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::changeFolder(Run run, Folder folder, QStringList add, QStringList remove) {
	add.removeIf([&](const QString &chat) { return folder.chats.contains(chat); });
	remove.removeIf([&](const QString &chat) { return !folder.chats.contains(chat); });
	if (add.isEmpty() && remove.isEmpty()) co_return Outcome{ done(u"Nothing had to change."_q), {}, nullptr, nullptr };
	const auto edit = [id = folder.id](const QStringList &more, const QStringList &less) {
		return [=](const Folders &) {
			auto actions = QJsonArray();
			if (!more.isEmpty()) actions.append(folderChats(u"add", id, more));
			if (!less.isEmpty()) actions.append(folderChats(u"remove", id, less));
			return actions;
		};
	};
	(void)co_await apply(run, edit(add, remove));
	auto lines = QStringList();
	if (!add.isEmpty()) lines.append(tr("Added %1 to “%2”").arg(several(add), folder.name));
	if (!remove.isEmpty()) lines.append(tr("Took %1 out of “%2”").arg(several(remove), folder.name));
	co_return made(lines.join(u". "_q), [=, this](Run again) -> ChatAgent::Task<> {
		// One that is gone meanwhile can’t be put back.
		co_await loadOlder(again);
		refresh();
		auto there = remove;
		there.removeIf([this](const QString &chat) { return !chats.contains(chat) && !shutOut(chat); });
		(void)co_await apply(again, edit(there, add));
	});
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::moveFolder(Run run, QVariantMap given) {
	const auto all = folders();
	const auto folder = folderFor(all, given[u"folder"_q].toString());
	const auto place = given.contains(u"place"_q) ? given[u"place"_q].toInt() - 1 : -1;
	const auto into = given.contains(u"in"_q) ? folderFor(all, given[u"in"_q].toString()) : Folder();
	const auto top = given[u"top"_q].toBool();
	if (into.id.isEmpty() && !top && place < 0) throw Refusal{ u"Give in, top or place."_q };
	if (!s->nestedFolders && !into.id.isEmpty()) throw Refusal{ u"Folders can’t be inside folders here yet."_q };
	const auto parent = !into.id.isEmpty() ? into.id : top ? QString() : folder.parent;
	if (!parent.isEmpty() && all.within(parent, folder.id)) throw Refusal{ u"A folder can’t go into itself or a folder inside it."_q };
	const auto old = int(all.inside(folder.parent).indexOf(folder.id));
	if (parent == folder.parent && (place < 0 || place == old)) co_return Outcome{ done(u"It is there already."_q), {}, nullptr, nullptr };
	const auto nested = s->nestedFolders;
	const auto move = [=, id = folder.id](const QString &outer, int to, const QString &tab = {}) {
		return [=](const Folders &now) {
			return QJsonArray{ nested ? placeFolder(id, outer, to, now.linked(tab)) : QJsonObject{ { u"op"_q, u"move"_q }, { u"folder_id"_q, id }, { u"index"_q, to } } };
		};
	};
	const auto now = co_await apply(run, move(parent, place));
	const auto outer = all.with(folder.parent);
	const auto line = parent == folder.parent ? tr("Moved “%1” to place %2").arg(folder.name).arg(now.inside(parent).indexOf(folder.id) + 1)
		: !into.id.isEmpty() ? tr("Moved “%1” into “%2”").arg(folder.name, into.name)
		: tr("Moved “%1” out of “%2”").arg(folder.name, outer ? outer->name : QString());
	co_return made(line, [=, this](Run again) -> ChatAgent::Task<> { (void)co_await apply(again, move(folder.parent, old, parent.isEmpty() ? QString() : folder.tab)); });
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::deleteFolder(Run run, Folder folder) {
	const auto act = [id = folder.id](const QString &op) {
		return [=](const Folders &) { return QJsonArray{ QJsonObject{ { u"op"_q, op }, { u"folder_id"_q, id } } }; };
	};
	const auto old = folders();
	const auto picture = folderPicture(folder.id);
	const auto anew = std::make_shared<QString>();
	(void)co_await apply(run, act(u"delete"_q));
	co_return made(tr("Deleted the folder “%1”. What was in it is still here.").arg(folder.name), [=, this](Run again) -> ChatAgent::Task<> {
		if (anew->isEmpty()) {
			auto kept = true;
			try {
				(void)co_await apply(again, act(u"restore"_q));
			} catch (const Refusal &) {
				kept = false;
			}
			// It may have been done although no answer came.
			if (kept || folders().with(folder.id)) co_return;
		}
		// The library remembers only the last eight. An older one is made anew, with what was in it.
		co_await loadOlder(again);
		refresh();
		auto there = folder.chats;
		there.removeIf([this](const QString &chat) { return !chats.contains(chat) && !shutOut(chat); });
		const auto fresh = co_await apply(again, [=](const Folders &now) {
			// Made by an earlier click, which couldn’t put it in its place.
			if (now.with(*anew)) return QJsonArray();
			auto action = QJsonObject{ { u"op"_q, u"create"_q }, { u"name"_q, folder.name }, { u"chat_ids"_q, QJsonArray::fromStringList(there) } };
			if (now.nested && now.with(folder.parent)) action.insert(u"parent_id"_q, folder.parent);
			else if (const auto tab = now.linked(folder.tab); !tab.isEmpty()) action.insert(u"tab"_q, tab);
			return QJsonArray{ action };
		});
		const auto live = fresh.with(*anew) ? fresh.with(*anew) : fresh.called(folder.name);
		if (!live) throw Refusal{ u"The folder couldn’t be made again."_q };
		*anew = live->id;
		const auto id = live->id, outer = live->parent;
		if (picture && picture->contains(u"data_base64"_q)) co_await putFolderPicture(again, id, *picture);
		(void)co_await apply(again, [=](const Folders &now) {
			const auto place = int(old.inside(folder.parent).indexOf(folder.id));
			if (!now.nested) return QJsonArray{ QJsonObject{ { u"op"_q, u"move"_q }, { u"folder_id"_q, id }, { u"index"_q, std::min(place, int(now.items.size()) - 1) } } };
			auto actions = QJsonArray();
			// Those that were in it and that nobody has moved since go back into it.
			for (const auto &inner : old.inside(folder.id)) {
				const auto one = now.with(inner);
				if (one && one->parent == outer) actions.append(placeFolder(inner, id));
			}
			actions.append(placeFolder(id, outer, place));
			return actions;
		});
	});
}

// Many folders and chats at once: one card with all of it, one Undo.
Prepared ChatWindow::State::Agent::plan(const QVariantMap &given) {
	const auto base = folders();
	auto asked = given[u"folders"_q].value<QList<PlannedFolder>>();
	for (auto &one : asked) {
		for (auto &ref : one.chats) {
			const auto chat = refs.chatOf(ref);
			if (!chats.contains(chat)) throw Refusal{ notThere(chat, u"The chat %1 isn’t there any more."_q, u"The chat %1 isn’t available now."_q).arg(ref) };
			ref = chat;
		}
	}
	const auto plan = std::make_shared<FolderPlan>(base, asked, given[u"move"_q].toBool());
	if (plan->empty()) throw Refusal{ u"Nothing would change: all of this is so already."_q };
	const auto sorted = plan->chats();
	const auto count = sorted.size() == 1 ? tr("1 chat") : tr("%1 chats").arg(sorted.size());
	const auto fresh = plan->made() == 1 ? tr("1 new folder") : tr("%1 new folders").arg(plan->made());
	auto details = QStringList();
	auto leaving = QSet<QString>();
	auto from = QStringList();
	for (const auto &folder : base.items) {
		const auto out = plan->leave().value(folder.id);
		if (out.isEmpty()) continue;
		from.append(folder.name);
		leaving += QSet<QString>(out.cbegin(), out.cend());
	}
	if (!leaving.isEmpty()) {
		details.append((leaving.size() == 1 ? tr("1 chat leaves the folders it is in now: %1.")
			: tr("%1 chats leave the folders they are in now: %2.").arg(leaving.size())).arg(from.join(u", "_q)));
	}
	auto widened = QStringList();
	for (const auto &step : plan->steps()) {
		if (const auto folder = base.with(step.folder)) for (const auto &chat : opened(*folder, step.add)) widened.append(title(chat));
	}
	widened.removeDuplicates();
	if (!widened.isEmpty()) details.append((!rights().can(u"read"_q) ? tr("If you let me read chats again, I could then also read: %1.")
		: rights().reads() ? tr("I may read some of these folders, so I could then also read: %1.")
		: tr("I can see the names of the chats in some of these folders, so I could then also see: %1.")).arg(widened.join(u", "_q)));
	auto result = Prepared();
	result.title = sorted.isEmpty() ? tr("Arrange your folders like this?")
		: !plan->made() ? tr("Sort %1 like this?").arg(count) : tr("Sort %1, with %2?").arg(count, fresh);
	result.detail = details.join(u'\n');
	result.button = tr("Do it");
	result.always = false;
	result.rows = plan->rows();
	for (auto &row : result.rows) for (auto &chat : row.chats) chat = title(chat);
	result.run = [=, this, run = this->run, revision = base.revision] { return planFolders(run, plan, revision); };
	return result;
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::planFolders(Run run, std::shared_ptr<FolderPlan> plan, int revision) {
	if (s->folderRevision != revision) throw Refusal{ u"The folders changed meanwhile. Look at them again and make a new plan."_q };
	const auto back = [=, this](Run again) -> ChatAgent::Task<> {
		co_await loadOlder(again);
		refresh();
		const auto way = [=, this](const Folders &now) { return plan->back(now, [this](const QString &chat) { return chats.contains(chat) || shutOut(chat); }); };
		(void)co_await apply(again, way);
	};
	auto known = QSet<QString>();
	for (const auto &one : folders().items) known.insert(one.id);
	auto failed = QString();
	try {
		co_await plan->run([=, this](std::function<QJsonArray(const Folders&)> make) { return apply(run, std::move(make), known); });
	} catch (const Refusal &no) {
		failed = no.text;
	} catch (const Refused &no) {
		failed = u"The app refused this: %1."_q.arg(no.code);
	}
	if (!failed.isEmpty()) {
		auto whole = false;
		try {
			co_await back(run);
			whole = true;
		} catch (const Refusal &) {
		} catch (const Refused &) {
		}
		throw Refusal{ failed + (whole ? u" Nothing was changed."_q
			: u" A part of the plan was done and stays. Tell the person, and look at the folders again."_q) };
	}
	const auto sorted = plan->chats();
	const auto fresh = plan->made() == 1 ? tr("1 new folder") : tr("%1 new folders").arg(plan->made());
	const auto line = sorted.isEmpty() ? (plan->made() ? tr("Arranged your folders, with %1").arg(fresh) : tr("Arranged your folders"))
		: plan->made() ? tr("Sorted %1 and made %2").arg(several(sorted), fresh) : tr("Sorted %1").arg(several(sorted));
	co_return made(line, back);
}

Outcome ChatWindow::State::Agent::page(const QVariantMap &given) {
	const auto name = given[u"page"_q].toString();
	const auto wants = [&](const QString &field) {
		if (!given.contains(field)) throw Refusal{ u"Give %1 for this page."_q.arg(field) };
	};
	auto open = std::function<void()>();
	const auto list = [this](const QString &folder) {
		s->search->clear();
		s->chooseFolder(folder);
		s->pages->setCurrentWidget(s->welcomePage);
	};
	if (name == u"chats") open = [=] { list({}); };
	else if (name == u"archived") open = [=] { list(QString(kArchive)); };
	else if (name == u"chat" || name == u"chat info") {
		wants(u"chat"_q);
		const auto ref = refOf(given);
		if (name == u"chat info") open = [=, this] { s->openInfo(ref); };
		else open = [=, this, title = title(ref)] {
			if (!s->row(ref).isEmpty()) s->openChat(ref);
			else s->open(ref, false, { { u"conversation_id"_q, ref }, { u"title"_q, title } });
		};
	} else if (name == u"folder") {
		wants(u"folder"_q);
		open = [=, id = folderFor(folders(), given[u"folder"_q].toString()).id] { list(id); };
	} else if (name == u"folders") open = [this] { s->manageFolders(); };
	else if (name == u"search") open = [=, this, words = given[u"words"_q].toString()] {
		list({});
		s->search->setText(words);
		s->search->setFocus();
	};
	else if (name == u"settings") open = [this] { s->meshSettings(); };
	else if (name == u"appearance") open = [this] { s->chooseTheme(); };
	else if (name == u"profile" || name == u"updates") open = [this] { s->profile(); };
	else if (name == u"devices") open = [this] { s->devicesPage(); };
	else if (name == u"notifications") open = [this] { s->notificationSettings(); };
	else if (name == u"privacy") {
		if (s->presence.settings.isEmpty()) throw Refusal{ u"This page isn’t there on this computer."_q };
		open = [this] { s->privacySettings(); };
	} else if (name == u"translation") {
		if (!s->translation.supported) throw Refusal{ u"This page isn’t there on this computer."_q };
		open = [this] { s->translationSettings(); };
	} else if (name == u"add friends") open = [this] { s->addFriends(); };
	else if (name == u"contacts") open = [this] { s->contacts(); };
	else if (name == u"new group") open = [this] { s->newGroup(); };
	return { { { u"opens_after_your_answer"_q, true } }, {}, nullptr, open };
}

Outcome ChatWindow::State::Agent::dial(const QString &chat) {
	const auto one = chats.value(chat);
	if (one.together || linkedRef(chat) || one.blocked || str(s->contact(chat), "drop_label").isEmpty()) {
		throw Refusal{ u"Only friends can be called from here."_q };
	}
	return { { { u"opens_after_your_answer"_q, true }, { u"note"_q, u"The person starts the call themselves."_q } }, {}, nullptr, [=, this] {
		s->openChat(chat);
		s->beginCall();
	} };
}
