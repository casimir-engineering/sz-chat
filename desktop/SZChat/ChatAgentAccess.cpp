#include "ChatAgent.h"
#include "ChatRows.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QRegularExpression>
#include <QtCore/QSettings>

#include <algorithm>

// What the Assistant may read. The windows for it are in ChatAgentWindow.cpp.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kNamed = 200; // Chats at most that are named to the model.

QSet<QString> among(const QJsonValue &value) {
	auto result = QSet<QString>();
	for (const auto one : value.toArray()) result.insert(one.toString());
	return result;
}

QJsonArray array(const QSet<QString> &values) {
	auto sorted = QStringList(values.cbegin(), values.cend());
	sorted.sort();
	return QJsonArray::fromStringList(sorted);
}

QString digest(const QString &text) {
	return QString::fromLatin1(QCryptographicHash::hash(text.toUtf8(), QCryptographicHash::Sha256).toHex().left(16));
}

bool ofLinkedApp(const QString &ref) {
	return ref.startsWith(u"app:"_q);
}

QSet<QString> onlyLinked(QSet<QString> refs) {
	refs.removeIf([](const QString &ref) { return !ofLinkedApp(ref); });
	return refs;
}

}

Access Access::read(const QJsonObject &grant) {
	return { flag(grant, "all"), flag(grant, "titles"), flag(grant, "excerpts"), flag(grant, "share_folders"),
		among(grant[u"chat_ids"]), among(grant[u"folder_ids"]) };
}

QJsonObject Access::encode() const {
	return { { u"all"_q, all }, { u"chat_ids"_q, all ? QJsonArray() : array(chats) }, { u"folder_ids"_q, all ? QJsonArray() : array(folders) },
		{ u"titles"_q, titles }, { u"excerpts"_q, excerpts }, { u"share_folders"_q, shares } };
}

QString Access::summary() const {
	if (all) return QObject::tr("all chats");
	auto parts = QStringList();
	if (!chats.isEmpty()) parts.append(chats.size() == 1 ? QObject::tr("1 chat") : QObject::tr("%1 chats").arg(chats.size()));
	if (!folders.isEmpty()) parts.append(folders.size() == 1 ? QObject::tr("the chats in 1 folder") : QObject::tr("the chats in %1 folders").arg(folders.size()));
	return parts.size() == 2 ? QObject::tr("%1 and %2").arg(parts.first(), parts.last()) : parts.value(0);
}

Access Access::beyond(const Access &lasting) const {
	if (lasting.all) return {};
	auto result = *this;
	result.chats -= lasting.chats;
	result.folders -= lasting.folders;
	return result.some() ? result : Access();
}

Lasting Lasting::read(const QJsonObject &data) {
	return { flag(data, "all"), flag(data, "tabs"), among(data[u"folders"]), among(data[u"chats"]) };
}

QJsonObject Lasting::encode() const {
	return { { u"all"_q, all }, { u"tabs"_q, tabs }, { u"folders"_q, array(folders) }, { u"chats"_q, array(chats) } };
}

bool Lasting::covers(const QString &chat) const {
	return chats.contains(chat) || (all && (tabs || !ofLinkedApp(chat)));
}

Rights::Rights(const QString &account, const QString &agent)
: _key(account.isEmpty() || agent.isEmpty() ? QString() : u"assistant/%1/%2/"_q.arg(digest(account), digest(agent))) {
}

void Rights::forget(const QString &account, const QString &agent) {
	if (account.isEmpty()) return;
	QSettings().remove(u"assistant/"_q + digest(account) + (agent.isEmpty() ? QString() : u'/' + digest(agent)));
}

void Rights::setLast(const QString &account, const QString &agent) {
	if (!account.isEmpty() && !agent.isEmpty()) QSettings().setValue(u"assistant/%1/last"_q.arg(digest(account)), digest(agent));
}

bool Rights::isLast(const QString &account, const QString &agent) {
	return QSettings().value(u"assistant/%1/last"_q.arg(digest(account))).toString() == digest(agent);
}

bool Rights::reads() const {
	return !_key.isEmpty() && QSettings().value(_key + u"reads"_q).toBool();
}

void Rights::setReads(bool on) {
	if (!_key.isEmpty()) QSettings().setValue(_key + u"reads"_q, on);
}

Linked Rights::linked() const {
	const auto value = _key.isEmpty() ? QString() : QSettings().value(_key + u"linked"_q).toString();
	return value == u"yes" ? Linked::Yes : value == u"no" ? Linked::No : Linked::Unasked;
}

void Rights::setLinked(Linked value) {
	if (!_key.isEmpty()) QSettings().setValue(_key + u"linked"_q, value == Linked::Yes ? u"yes"_q : value == Linked::No ? u"no"_q : QString());
}

QSet<QString> Rights::linkedChats() const {
	const auto list = _key.isEmpty() ? QStringList() : QSettings().value(_key + u"chats"_q).toStringList();
	return { list.cbegin(), list.cend() };
}

void Rights::setLinkedChats(const QSet<QString> &refs) {
	if (!_key.isEmpty()) QSettings().setValue(_key + u"chats"_q, QStringList(refs.cbegin(), refs.cend()));
}

QStringList Rights::allowed() const {
	return _key.isEmpty() ? QStringList() : QSettings().value(_key + u"allowed"_q).toStringList();
}

void Rights::allow(const QString &tool) {
	if (!_key.isEmpty() && !allowed().contains(tool)) QSettings().setValue(_key + u"allowed"_q, allowed() + QStringList{ tool });
}

void Rights::askAgain() {
	if (!_key.isEmpty()) QSettings().remove(_key + u"allowed"_q);
}

QStringList Rights::off() const {
	return _key.isEmpty() ? QStringList() : QSettings().value(_key + u"off"_q).toStringList();
}

void Rights::setOff(const QStringList &abilities) {
	if (_key.isEmpty()) return;
	if (abilities.isEmpty()) QSettings().remove(_key + u"off"_q);
	else QSettings().setValue(_key + u"off"_q, abilities);
}

bool Rights::can(const QString &ability) const {
	return !off().contains(ability);
}

Rights ChatWindow::State::Agent::rights() const {
	return { s->account, s->assistantAgentId };
}

Access ChatWindow::State::Agent::grant() const {
	return Access::read(obj(s->assistantAgentData, "grant"));
}

Access ChatWindow::State::Agent::whole() const {
	auto result = grant();
	const auto more = rights().linkedChats();
	if (more.isEmpty()) return result;
	result.chats += more;
	result.titles = result.excerpts = true;
	return result;
}

// Every chat it can act on, also those of linked apps. Feedback channels stay outside it.
void ChatWindow::State::Agent::refresh() {
	chats.clear();
	shut.clear();
	const auto moment = [](const QJsonObject &row) { return row[u"timestamp_ms"].toInteger(); };
	for (const auto value : s->inbox[u"rows"].toArray()) {
		const auto row = value.toObject();
		const auto ref = str(row, "conversation_id");
		if (ref.isEmpty() || ref == u"you" || ref.startsWith(u"request:"_q) || s->carrier(ref, false)
			|| !str(row, "request_direction").isEmpty() || (!flag(row, "blocked") && !settled(row))) continue;
		chats.insert(ref, { .ref = ref, .title = str(row, "title"), .blocked = flag(row, "blocked"), .muted = s->muted(ref),
			.unread = flag(row, "unread"), .count = row[u"unread_count"].toInt(), .at = moment(row) });
	}
	for (const auto value : s->groupList[u"groups"].toArray()) {
		const auto row = value.toObject();
		const auto ref = u"group:"_q + str(row, "group_id");
		const auto state = str(row, "state");
		if (state == u"declined" || state == u"left") continue;
		chats.insert(ref, { .ref = ref, .title = str(row, "title"), .together = true, .invited = state == u"invited", .muted = s->muted(ref),
			.unread = flag(row, "unread"), .count = row[u"unread_count"].toInt(), .at = qint64(row[u"updated_at"].toDouble() * 1000) });
	}
	for (const auto value : s->plugin.rows) {
		const auto row = value.toObject();
		const auto ref = str(row, "conversation_id");
		if (!ofLinkedApp(ref)) continue;
		const auto app = obj(row, "app");
		if (withoutAi(app) || shutOut(ref)) {
			shut.insert(ref);
			continue;
		}
		chats.insert(ref, { .ref = ref, .title = str(row, "title"), .tab = str(app, "name"), .source = str(app, "source"),
			.together = flag(row, "group"), .muted = flag(row, "muted"), .unread = flag(row, "unread"),
			.count = row[u"unread_count"].toInt(), .at = moment(row) });
	}
	for (const auto &one : older) {
		if (shutOut(one.ref)) shut.insert(one.ref);
		else if (!chats.contains(one.ref)) chats.insert(one.ref, one);
	}
	order = chats.keys();
	std::ranges::sort(order, [this](const QString &a, const QString &b) {
		const auto pinA = s->kept.pins.contains(a), pinB = s->kept.pins.contains(b);
		const auto &one = *chats.constFind(a), &two = *chats.constFind(b);
		return pinA != pinB ? pinA : one.at != two.at ? one.at > two.at : a < b;
	});
}

bool ChatWindow::State::Agent::hasLinked() const {
	const auto counts = [this](const QString &ref) { return ofLinkedApp(ref) && !shutOut(ref); };
	return std::ranges::any_of(older, counts, &ChatAgent::Chat::ref)
		|| std::ranges::any_of(s->plugin.rows, [&](const QJsonValue &row) { return counts(row[u"conversation_id"].toString()); });
}

bool ChatWindow::State::Agent::shutOut(const QString &chat) const {
	return shut.contains(chat) || withoutAi(s->appOf(chat));
}

// The app can say it while an answer is being made, or after the person chose one of its chats for the next message.
void ChatWindow::State::Agent::dropShut() {
	const auto out = [this](const QString &chat) { return shutOut(chat); };
	for (const auto what : { &once, &now, &given, &first }) what->chats.removeIf(out);
	olderAt = -1;
	if (run && toldOfShut()) stop();
	s->showAccess();
}

bool ChatWindow::State::Agent::toldOfShut() {
	refresh();
	return refs.any([this](const QString &chat) { return shutOut(chat); });
}

// The older chats of linked apps are on this computer already: nothing is fetched for them.
ChatAgent::Task<> ChatWindow::State::Agent::loadOlder(Run run) {
	if (!s->plugin.more) {
		older.clear();
		olderAt = -1;
		co_return;
	}
	const auto revision = s->plugin.revision;
	if (olderAt == revision) co_return;
	auto result = QHash<QString, Chat>();
	const auto apps = s->plugin.apps;
	try {
		for (const auto value : apps) {
			const auto app = value.toObject();
			if (!flag(app, "linked") || withoutAi(app)) continue;
			for (auto offset = 0; offset < 5000;) {
				const auto fields = QJsonObject{ { u"app_id"_q, str(app, "app_id") }, { u"offset"_q, offset } };
				const auto part = co_await call(run, u"plugin_threads"_q, fields);
				const auto threads = part[u"threads"].toArray();
				offset += int(threads.size());
				for (const auto thread : threads) {
					const auto row = thread.toObject();
					const auto ref = str(row, "ref");
					if (!ofLinkedApp(ref)) continue;
					const auto count = row[u"unread"].toInt();
					result.insert(ref, { .ref = ref, .title = str(row, "title"), .tab = str(app, "name"), .source = str(app, "source"),
						.together = flag(row, "group"), .muted = flag(row, "muted"), .unread = count > 0, .count = count,
						.at = row[u"timestamp_ms"].toInteger() });
				}
				if (!flag(part, "more") || threads.isEmpty()) break;
			}
		}
		older = result;
		olderAt = revision;
	} catch (const Refusal &) { // Those in the list are there.
	} catch (const Refused &) {
	}
}

ChatAgent::Detached ChatWindow::State::Agent::loadList(Run run, std::function<void()> done) {
	try {
		co_await loadOlder(run);
	} catch (...) {
		co_return;
	}
	refresh();
	done();
}

QSet<QString> ChatWindow::State::Agent::scope(const Access &access) const {
	auto result = QSet<QString>();
	for (const auto &ref : order) if (!blocked(ref) && inside(access, ref)) result.insert(ref);
	return result;
}

// The person doesn’t see blocked people where they choose the chats. So neither “All chats” nor a lasting access includes
// them: only a yes to the question about this one chat does, for that message.
bool ChatWindow::State::Agent::blocked(const QString &chat) const {
	const auto one = chats.constFind(chat);
	return one != chats.cend() && one->blocked;
}

// The library shows a blocked person in a group like somebody unknown: by the name they gave themselves, and a number that
// is theirs in this group.
namespace {

QString numberOf(const QString &name) {
	static const auto number = QRegularExpression(u" \\x{b7} ([0-9a-f]{8})$"_q);
	return number.match(name).captured(1);
}

}

// They may have another name by now, so the library is asked about the number.
ChatAgent::Task<> ChatWindow::State::Agent::learnBlocked(Run run, QString chat, QStringList names) {
	if (!chat.startsWith(u"group:"_q) || std::ranges::none_of(chats, &ChatAgent::Chat::blocked)) co_return;
	for (const auto &name : names) {
		const auto number = numberOf(name);
		const auto key = chat + u'/' + number;
		if (number.isEmpty() || barred.contains(key)) continue;
		// Without an answer the name stays out.
		auto closed = true;
		try {
			const auto person = co_await call(run, u"person"_q, { { u"conversation_id"_q, chat }, { u"member_id"_q, u"member-"_q + number } });
			closed = flag(person, "blocked");
		} catch (const Refusal &) {
		} catch (const Refused &) {
		}
		barred.insert(key, closed);
	}
}

// Of somebody who hasn’t written yet the library knows only the name.
bool ChatWindow::State::Agent::ofBlocked(const QString &chat, const QString &name) const {
	const auto number = numberOf(name);
	if (!number.isEmpty() && barred.value(chat + u'/' + number)) return true;
	const auto bare = plain(number.isEmpty() ? name : name.chopped(number.size() + 3)).simplified();
	return !bare.isEmpty() && std::ranges::any_of(chats, [&](const auto &one) { return one.blocked && plain(one.title).simplified() == bare; });
}

bool ChatWindow::State::Agent::inside(const Access &access, const QString &chat) const {
	if (!chats.contains(chat) || shutOut(chat)) return false;
	if (access.chats.contains(chat)) return true;
	if (blocked(chat)) return false;
	if (access.all) return true;
	if (access.folders.isEmpty()) return false;
	(void)folders();
	return access.folders.intersects(homes.value(chat));
}

bool ChatWindow::State::Agent::covers(const Access &access, const QString &chat) const {
	return access.titles && access.excerpts && inside(access, chat);
}

// Once the person said no to linked apps, or if they weren’t asked about folders from before, only they themselves
// can include those.
bool ChatWindow::State::Agent::wouldInclude() const {
	return rights().linked() == Linked::Yes || (rights().linked() == Linked::Unasked && (!rights().reads() || !whole().some()));
}

bool ChatWindow::State::Agent::linkedIn(const QSet<QString> &some) const {
	for (const auto &folder : folders().items) {
		if (some.contains(folder.id) && std::ranges::any_of(folder.chats, [this](const QString &chat) { return ofLinkedApp(chat) && !shutOut(chat); })) return true;
	}
	return false;
}

// Whether the lasting access was given with this chat in mind.
bool ChatWindow::State::Agent::meant(const QString &chat) const {
	return !ofLinkedApp(chat) || rights().linked() == Linked::Yes || rights().linkedChats().contains(chat);
}

// All chats, for this message only.
bool ChatWindow::State::Agent::everything() const {
	return now.all && now.titles && now.excerpts;
}

// All chats but those of linked apps.
bool ChatWindow::State::Agent::own() const {
	if (!rights().can(u"read"_q)) return false;
	if (everything()) return true;
	const auto lasting = grant();
	return rights().reads() && lasting.all && lasting.titles && lasting.excerpts;
}

bool ChatWindow::State::Agent::reads(const QString &chat) const {
	if (!rights().can(u"read"_q)) return false;
	if (chat.isEmpty()) return everything() || (own() && (rights().linked() != Linked::Unasked || !hasLinked()));
	return (covers(now, chat) && !(without && ofLinkedApp(chat) && !now.chats.contains(chat))) || always(chat);
}

// Also after this message, and again once reading is turned on.
bool ChatWindow::State::Agent::always(const QString &chat) const {
	return rights().reads() && !blocked(chat) && meant(chat) && covers(whole(), chat);
}

Lasting ChatWindow::State::Agent::lasting() const {
	const auto mine = rights();
	const auto access = whole();
	auto result = Lasting();
	if (!mine.can(u"read"_q) || !mine.reads() || !access.titles || !access.excerpts) return result;
	result.all = access.all;
	result.tabs = mine.linked() == Linked::Yes;
	const auto single = mine.linkedChats();
	for (const auto &chat : order) {
		const auto apart = ofLinkedApp(chat);
		if (blocked(chat) || !inside(access, chat) || (apart && !result.tabs && !single.contains(chat))) continue;
		if (!result.all || (apart && !result.tabs)) result.chats.insert(chat);
	}
	if (result.all) return result;
	for (const auto &folder : folders().items) {
		if (!access.folders.contains(folder.id)) continue;
		if (std::ranges::any_of(folder.chats, [&](const QString &chat) { return result.chats.contains(chat); })) result.folders.insert(folder.id);
	}
	return result;
}

QString ChatWindow::State::Agent::lastingWords() {
	aware = lasting();
	if (!rights().can(u"read"_q)) return {};
	const auto &all = folders().items;
	auto left = kNamed;
	const auto named = [&](const QStringList &some) {
		auto result = QStringList();
		for (const auto &chat : some) if (left > 0 && left--) result.append(refs.chat(chat));
		return result.join(u", "_q);
	};
	const auto among = [this](const auto &fits) {
		auto result = QStringList();
		for (const auto &chat : order) if (fits(chat)) result.append(chat);
		return result;
	};
	auto parts = QStringList();
	auto inside = QSet<QString>();
	for (const auto &folder : all) {
		if (!aware.folders.contains(folder.id)) continue;
		auto open = QStringList();
		for (const auto &chat : folder.chats) if (aware.chats.contains(chat) && !inside.contains(chat)) open.append(chat);
		inside.unite({ open.cbegin(), open.cend() });
		if (const auto list = named(open); !list.isEmpty()) parts.append(u"the folder “"_q + folder.name + u"” ("_q + list + u')');
	}
	if (const auto list = named(among([&](const QString &chat) { return aware.chats.contains(chat) && !inside.contains(chat); })); !list.isEmpty()) {
		parts.append(list);
	}
	auto result = QString();
	// While all chats are open for this request anyway, only those with a tab are worth naming.
	if (!parts.isEmpty() && (!own() || apart())) {
		result = u" Until the person takes it back, you may "_q + (aware.all ? u"also read: "_q : u"read: "_q) + parts.join(u"; "_q)
			+ (aware.chats.size() > kNamed ? u"; and more, which find_chats lists."_q : u"."_q);
	}
	if (std::ranges::all_of(s->talk.turns, &AssistantTurn::user)) return result;
	const auto before = refs.lasting;
	if (!before) return aware.nothing() ? result : result + u" This is what counts now, whatever earlier answers said about it."_q;

	const auto tabbed = hasLinked();
	left = kNamed;
	auto more = QStringList(), less = QStringList();
	if (aware.all && !before->all) more.append(tabbed && !aware.tabs ? u"all chats except those with a tab"_q : u"all chats"_q);
	if (tabbed && aware.all && before->all && aware.tabs && !before->tabs) more.append(u"the chats with a tab"_q);
	auto fresh = QSet<QString>();
	for (const auto &folder : all) {
		if (!aware.folders.contains(folder.id) || before->folders.contains(folder.id)) continue;
		if (!before->all) more.append(u"the folder “"_q + folder.name + u"”"_q);
		fresh.unite({ folder.chats.cbegin(), folder.chats.cend() });
	}
	if (const auto list = named(among([&](const QString &chat) {
		return aware.chats.contains(chat) && !before->covers(chat) && !fresh.contains(chat);
	})); !list.isEmpty()) more.append(list);
	// What is open for this request alone may still be read.
	if (before->all && !aware.all && !everything()) less.append(u"all chats"_q);
	if (tabbed && aware.all && before->all && before->tabs && !aware.tabs && (!everything() || apart())) less.append(u"all chats with a tab"_q);
	if (const auto list = named(among([&](const QString &chat) {
		return before->chats.contains(chat) && !blocked(chat) && !aware.covers(chat) && !reads(chat);
	})); !list.isEmpty()) less.append(list);
	const auto end = u". Earlier answers that said otherwise no longer hold."_q;
	if (!more.isEmpty()) result += u" The person has since allowed you to read "_q + more.join(u"; "_q) + end;
	if (!less.isEmpty()) result += u" You may no longer read "_q + less.join(u"; "_q) + end;
	return result;
}

// An access from before covered names, perhaps with the newest message.
bool ChatWindow::State::Agent::named(const QString &chat) const {
	if (!rights().can(u"read"_q)) return false;
	if (reads(chat)) return true;
	const auto lasting = grant();
	return lasting.titles && !blocked(chat) && meant(chat) && inside(lasting, chat);
}

bool ChatWindow::State::Agent::apart() const {
	if (!hasLinked() || rights().linked() == Linked::Yes) return false;
	return everything() ? without : own();
}

// This call needs chats of linked apps that an access from before would cover now, and the person wasn’t asked about
// them yet.
bool ChatWindow::State::Agent::unasked(const QString &tool, const QVariantMap &given) const {
	if (rights().linked() != Linked::Unasked || !rights().can(u"read"_q)) return false;
	const auto lasting = grant();
	if (!rights().reads()) {
		// Such an access is for names. Whole conversations are asked for in full anyway.
		if (tool != u"find_chats" || !lasting.titles || said(given[u"words"_q].toString())) return false;
		const auto inside = scope(lasting);
		return std::ranges::any_of(matching(given), [&](const QString &chat) { return ofLinkedApp(chat) && inside.contains(chat) && !named(chat); });
	}
	const auto open = [&](const QString &chat) { return ofLinkedApp(chat) && !reads(chat) && covers(lasting, chat); };
	// Words of the person are looked for everywhere anyway.
	if (tool == u"find_chats") return !said(given[u"words"_q].toString()) && std::ranges::any_of(matching(given), open);
	if (tool == u"read_last") return std::ranges::any_of(refsOf(given, u"chats"_q), open);
	if (tool == u"read_chat") return open(refOf(given));
	if (tool == u"search_messages" || tool == u"ask_access") {
		return given.contains(u"chat"_q) ? open(refOf(given)) : std::ranges::any_of(order, open);
	}
	return false;
}

// The chats that a call can only be done with access to. An empty one: all.
QStringList ChatWindow::State::Agent::needs(const QString &tool, const QVariantMap &given) const {
	if (tool == u"read_chat") return { refOf(given) };
	if (tool == u"read_last") {
		// Those the person left out are left out here too. Only a single one is asked for.
		const auto asked = refsOf(given, u"chats"_q);
		auto closed = QStringList();
		for (const auto &chat : asked) {
			if (!reads(chat) && (asked.size() == 1 || (!blocked(chat) && (!ofLinkedApp(chat) || rights().linked() != Linked::No)))) closed.append(chat);
		}
		return closed.size() > 1 ? QStringList{ QString() } : closed;
	}
	if (tool == u"search_messages") {
		if (given.contains(u"chat"_q)) return { refOf(given) };
		return std::ranges::none_of(order, [this](const QString &chat) { return reads(chat); }) ? QStringList{ QString() } : QStringList();
	}
	// It shows names. Those of linked apps aren’t among them.
	if (tool == u"friend_requests") return own() ? QStringList() : QStringList{ QString() };
	return {};
}

// Lets the agent read a chat, or all: for this message, or until the person changes it.
ChatAgent::Task<> ChatWindow::State::Agent::allow(Run run, QString chat, bool lasting, bool linked) {
	if (!lasting) {
		if (chat.isEmpty()) {
			without = !linked;
			now.all = true;
		} else {
			now.chats.insert(chat);
		}
		now.titles = now.excerpts = true;
		if (chat.isEmpty()) given.all = true;
		else given.chats.insert(chat);
		given.titles = given.excerpts = true;
		s->showAccess();
		co_return;
	}
	// An earlier choice covered names only, or the start of the newest message. It doesn’t grow by itself.
	auto next = rights().reads() ? whole() : Access();
	if (chat.isEmpty()) {
		next.all = true;
		next.folders.clear();
		next.chats = onlyLinked(next.chats);
	} else {
		next.chats.insert(chat);
	}
	next.titles = next.excerpts = true;
	const auto name = str(s->assistantAgentData, "name");
	const auto model = s->assistantModel;
	const auto wider = chat.isEmpty() && linked;
	auto wait = Wait<bool>(run, [=, this](std::function<void(bool)> done) { save(name, model, next, wider, std::move(done)); }, 30000, false);
	const auto saved = co_await wait;
	if (saved && chat.isEmpty() && !linked) rights().setLinked(Linked::No);
	aware = this->lasting(); // The model learns of this right away.
	s->showAccess();
}

void ChatWindow::State::Agent::save(const QString &name, const QString &model, const Access &next, bool wider, std::function<void(bool)> done) {
	const auto id = s->assistantAgentId;
	const auto linked = onlyLinked(next.chats);
	// What is taken away is gone even if the rest can’t be saved.
	auto held = rights();
	if (!id.isEmpty()) held.setLinkedChats(held.linkedChats() & linked);
	auto mine = next;
	mine.chats -= linked;
	if (!mine.some()) mine = {};
	mine.shares = next.shares;
	auto fields = QJsonObject{ { u"name"_q, name }, { u"model"_q, model }, { u"grant"_q, mine.encode() } };
	if (!id.isEmpty()) {
		fields.insert(u"agent_id"_q, id);
		fields.insert(u"agent_version"_q, s->assistantAgentVersion);
	}
	const auto had = hasLinked();
	const auto owner = s->account;
	s->askQuietly(u"assistant_agent_save"_q, fields, [=, this](bool ok, QJsonObject result) {
		const auto saved = obj(result, "agent");
		const auto savedId = str(saved, "id");
		if (!ok || savedId.isEmpty() || (!id.isEmpty() && id != savedId)) return done(false);
		auto rights = Rights(owner, savedId);
		rights.setLinkedChats(linked);
		// Without a linked app nothing was said about any, so that is still asked when there is one.
		if (wider && had) rights.setLinked(Linked::Yes);
		rights.setReads(true);
		for (auto i = qsizetype(); i != s->assistantAgents.size(); ++i) {
			if (str(s->assistantAgents.at(i).toObject(), "id") != savedId) continue;
			s->assistantAgents.removeAt(i);
			break;
		}
		s->assistantAgents.append(saved);
		s->selectAssistantAgent(savedId);
		done(true);
	});
}

// Chats that the agent could read for good once they are in this folder, or see the names of, and can’t now.
QStringList ChatWindow::State::Agent::opened(const Folder &folder, const QStringList &add) const {
	const auto lasting = grant();
	auto result = QStringList();
	const auto whole = rights().reads();
	if (lasting.all || !(whole ? lasting.excerpts : lasting.titles) || !lasting.folders.contains(folder.id)) return result;
	for (const auto &chat : add) {
		if (blocked(chat) || shutOut(chat)) continue; // A folder doesn’t open those.
		if (!(whole ? always(chat) : inside(lasting, chat) && meant(chat)) && (!ofLinkedApp(chat) || rights().linked() == Linked::Yes)) result.append(chat);
	}
	return result;
}

QSet<QString> ChatWindow::State::Agent::singles() {
	auto result = rights().linkedChats();
	result.removeIf([this](const QString &ref) { return shutOut(ref); });
	auto gone = result;
	for (const auto value : s->plugin.rows) gone.remove(value[u"conversation_id"].toString());
	gone.removeIf([this](const QString &ref) { return older.contains(ref); });
	if (gone.isEmpty()) return result;
	if (!s->plugin.more || olderAt >= 0) return result - gone;
	// Those are older, or they aren’t there any more.
	if (!std::exchange(sought, true)) loadList(beside, [this] { s->showAccess(); });
	return result;
}

QString ChatWindow::State::Agent::allBut(qsizetype chosen) {
	return chosen ? tr("all chats, but only %1 from your linked apps").arg(chosen) : tr("all chats except your linked apps");
}

QString ChatWindow::State::Agent::reading() {
	auto all = whole();
	const auto there = singles();
	all.chats.removeIf([&](const QString &ref) { return ofLinkedApp(ref) && !there.contains(ref); });
	if (!all.some()) return {};
	const auto apart = rights().linked() != Linked::Yes && hasLinked();
	const auto what = all.all && apart ? allBut(there.size())
		: apart && linkedIn(all.folders) ? tr("%1 except those of your linked apps").arg(all.summary()) : all.summary();
	return rights().reads() ? tr("Can read: %1, until you turn it off").arg(what)
		: all.titles ? tr("Can see the names of: %1").arg(what) : QString();
}

QString ChatWindow::State::Agent::readingOnce() const {
	const auto &what = working() ? given : once;
	if (!what.some() || (!working() && !rights().can(u"read"_q))) return {};
	if (!what.all && what.folders.isEmpty() && what.chats.size() == 1) {
		if (const auto title = chats.value(*what.chats.cbegin()).title; !title.isEmpty()) {
			return (working() ? tr("This message only: %1") : tr("Next message only: %1")).arg(legible(title));
		}
	}
	const auto part = working() && what.all && without && hasLinked() && rights().linked() != Linked::Yes;
	return (working() ? tr("This message only: %1") : tr("Next message only: %1"))
		.arg(part ? allBut(onlyLinked(what.chats).size()) : what.summary());
}

// The person came here from this chat.
void ChatWindow::State::Agent::readOnce(const QString &chat) {
	refresh();
	if (!rights().can(u"read"_q) || blocked(chat) || shutOut(chat) || always(chat)) return;
	once = { .titles = true, .excerpts = true, .chats = { chat } };
	s->showAccess();
}
