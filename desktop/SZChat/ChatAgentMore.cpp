#include "ChatAgent.h"
#include "ChatRows.h"

#include <QtCore/QRegularExpression>
#include <QtWidgets/QPushButton>

// Groups, friends, names, updates and feedback for the Assistant, in the same way as the app’s own buttons.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kGroupName = 80;
constexpr auto kOwnName = 40;
constexpr auto kFeedback = 8000;

Outcome made(const QString &line, Back back = nullptr) {
	return { { { u"done"_q, true } }, line, std::move(back), nullptr };
}

QString fitting(const QString &name, int most) {
	const auto size = name.toUcs4().size();
	if (!size || size > most) throw Refusal{ u"A name has 1 to %1 letters."_q.arg(most) };
	return name;
}

// A Friends ID that the person wrote. One from a page or a chat could be anybody’s.
// It is two or three words, which can be joined in many ways: “Launch.Oink” is “launch-oink”, and “launch-oink-tree” is
// another person.
struct Wanted {
	Wanted(const QString &given, const QString &said) {
		static const auto join = u"\\-._,\\x{2010}-\\x{2015}\\x{2212}\\x{3002}"_q;
		static const auto between = QRegularExpression(u"["_q + join + u"\\s]+"_q);
		static const auto letters = QRegularExpression(u"^[a-z]+$"_q);
		auto name = plain(given).trimmed();
		if (name.startsWith(u'@')) name.remove(0, 1);
		auto parts = name.split(between, Qt::SkipEmptyParts);
		if (parts.size() < 2 || parts.size() > 3 || !std::ranges::all_of(parts, [](const QString &part) { return letters.match(part).hasMatch(); })) {
			throw Refusal{ u"This isn’t a Friends ID. It is two or three words with hyphens, as the person wrote it."_q };
		}
		const auto text = plain(said);
		const auto whole = QRegularExpression(u"(?<![a-z0-9])"_q + parts.join(u"["_q + join + u"\\s]+"_q) + u"(?![a-z0-9])"_q);
		auto longer = QStringList();
		auto there = false, clean = true;
		for (auto all = whole.globalMatch(text); all.hasNext();) {
			const auto one = all.next();
			const auto before = text.left(one.capturedStart()), after = text.mid(one.capturedEnd());
			there = true;
			// With its hyphens, and not in an address or beside another word: then it can’t mean anybody else.
			static const auto beside = QRegularExpression(u"([a-z0-9._%+-]@|[/=&#%+?"_q + join + u"])$"_q);
			static const auto goes = QRegularExpression(u"^([@/=&#%+]|["_q + join + u"?]+[a-z0-9])"_q);
			static const auto other = QRegularExpression(u"[\\s._,\\x{3002}]"_q);
			// Beside two words the next one could be the third, also with a slip in it: “launch-oink treee”.
			static const auto more = QRegularExpression(u"^[\\s\\-\\x{2010}-\\x{2015}\\x{2212}]+[a-z]"_q);
			static const auto ahead = QRegularExpression(u"([a-z]+)\\s+$"_q);
			static const auto usual = QStringList{ u"add"_q, u"to"_q, u"id"_q, u"is"_q, u"friend"_q, u"invite"_q, u"request"_q, u"with"_q };
			const auto word = ahead.match(before).captured(1);
			const auto alone = parts.size() > 2 || (!more.match(after).hasMatch() && (word.isEmpty() || usual.contains(word)));
			if (!alone || one.captured().contains(other) || beside.match(before).hasMatch() || goes.match(after).hasMatch()) clean = false;
			// Only a part of it was given.
			static const auto first = QRegularExpression(u"(?<![a-z0-9])([a-z]+)[-_\\x{2010}\\x{2011}]$"_q);
			static const auto last = QRegularExpression(u"^[-_\\x{2010}\\x{2011}]([a-z]+)(?![a-z0-9])"_q);
			if (parts.size() == 2 && longer.isEmpty()) {
				if (const auto more = last.match(after); more.hasMatch()) longer = parts + QStringList{ more.captured(1) };
				else if (const auto more = first.match(before); more.hasMatch()) longer = QStringList{ more.captured(1) } + parts;
			}
		}
		if (!there) throw Refusal{ u"The person has to write this ID themselves."_q };
		// Also once: it is somebody else then.
		if (!longer.isEmpty()) parts = longer;
		sure = clean && longer.isEmpty();
		id = parts.join(u'-');
	}

	QString id;
	bool sure = false; // Else it is asked about each time.
};

QJsonObject thisDevice(const QJsonObject &profile) {
	for (const auto value : obj(profile, "devices")[u"rows"].toArray()) {
		const auto row = value.toObject();
		if (flag(row, "this_computer") && !obj(row, "rename").isEmpty()) return row;
	}
	return {};
}

QString ownName(const QJsonObject &profile) {
	return str(obj(profile, "name"), "value");
}

}

// The group as it is now.
ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::groupView(Run run, QString chat) {
	if (linkedRef(chat)) throw Refusal{ u"Use chat_facts for this chat. Its name and people can’t be changed here."_q };
	if (!chat.startsWith(u"group:"_q)) throw Refusal{ u"This is a chat with one friend, not a group."_q };
	co_return co_await thread(run, chat);
}

ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::groupFacts(Run run, QString chat) {
	const auto view = co_await groupView(run, chat);
	auto can = QJsonArray();
	if (s->changesGroups) for (const auto value : view[u"features"].toArray()) {
		if (value == u"rename"_q || value == u"picture"_q) can.append(value);
	}
	auto known = QStringList();
	for (const auto value : view[u"members"].toArray()) known.append(str(value.toObject(), "name"));
	co_await learnBlocked(run, chat, known);
	const auto closed = [&](const QJsonObject &one) {
		return blocked(str(one, "conversation_id")) || ofBlocked(chat, str(one, "name"));
	};
	auto count = 0;
	auto names = QJsonArray();
	for (const auto value : view[u"members"].toArray()) {
		const auto one = value.toObject();
		if (flag(one, "left")) continue;
		++count;
		const auto name = str(one, "name");
		names.append(flag(one, "self") ? u"the person"_q : name.isEmpty() || closed(one) ? u"Member"_q : name);
	}
	auto result = QJsonObject{ { u"state"_q, str(view, "state") }, { u"made_by_the_person"_q, flag(view, "is_creator") },
		{ u"can_be_changed"_q, can }, { u"member_count"_q, view[u"member_count"].toInt(count) } };
	if (named(chat)) {
		// Other people chose these names.
		refs.personal = refs.foreign = true;
		result.insert(u"name"_q, title(chat));
		result.insert(u"members"_q, names);
	} else {
		result.insert(u"note"_q, u"Names are missing because you may not read this chat."_q);
	}
	co_return result;
}

Prepared ChatWindow::State::Agent::createGroup(Run run, const QString &name, const QStringList &asked) {
	(void)fitting(name, kGroupName);
	const auto friends = [=, this] { return std::ranges::all_of(asked, [this](const QString &chat) { return eligible(s->contact(chat)); }); };
	if (asked.size() < 2 || !friends()) throw Refusal{ u"A group needs at least two friends. Only friends can be invited, no groups and no chats with a tab."_q };
	auto names = QStringList();
	for (const auto &chat : asked) names.append(title(chat));
	const auto everybody = names.join(u", "_q);
	auto result = Prepared();
	result.title = tr("Create the group “%1”?").arg(name);
	result.detail = tr("Invites %1").arg(everybody);
	result.button = tr("Create");
	result.to = asked;
	result.run = [=, this, once = token()]() -> ChatAgent::Task<Outcome> {
		if (!friends()) throw Refusal{ u"The friend list changed. Look at it again."_q };
		const auto fields = QJsonObject{ { u"title"_q, name }, { u"conversation_ids"_q, QJsonArray::fromStringList(asked) },
			{ u"client_token"_q, once }, { u"distribution"_q, u"owner"_q } };
		const auto answer = co_await call(run, u"create_group"_q, fields);
		auto done = made(tr("Created the group “%1” and invited %2").arg(name, everybody));
		if (const auto key = str(answer, "group_id"); !key.isEmpty()) {
			const auto chat = u"group:"_q + key;
			fresh.insert(chat, name);
			done.told.insert(u"chat"_q, refs.chat(chat));
		}
		co_return done;
	};
	return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::renameGroup(Run run, QString chat, QString name) {
	(void)fitting(name, kGroupName);
	const auto view = co_await groupView(run, chat);
	if (!view[u"features"].toArray().contains(u"rename"_q)) throw Refusal{ u"The person can’t change the name of this group."_q };
	const auto before = title(chat);
	const auto old = chats.value(chat).title.trimmed(); // Empty where it has none.
	if (old == name) throw Refusal{ u"The group has this name already."_q };
	const auto rename = [=, this](Run work, QString to) -> ChatAgent::Task<> {
		(void)co_await call(work, u"change_group"_q, { { u"group_id"_q, chat.mid(6) }, { u"title"_q, to } });
	};
	auto result = Prepared();
	result.to = { chat };
	result.title = tr("Rename “%1” to “%2”?").arg(before, name);
	result.detail = tr("Everybody in the group sees the new name.");
	result.button = tr("Rename");
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		co_await rename(run, name);
		auto back = Back();
		if (!old.isEmpty()) back = [=, this](Run again) -> ChatAgent::Task<> {
			refresh();
			if (chats.value(chat).title.trimmed() != name) throw Refusal{ u"The name has changed since."_q };
			co_await rename(again, old);
		};
		co_return made(tr("Renamed the group “%1” to “%2”").arg(before, name), back);
	};
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::answerGroup(Run run, QString chat, bool join) {
	const auto invited = [=, this]() -> ChatAgent::Task<> {
		const auto view = co_await groupView(run, chat);
		if (str(view, "state") != u"invited") throw Refusal{ u"There is no open invitation to this group."_q };
	};
	co_await invited();
	const auto name = title(chat);
	auto result = Prepared();
	result.to = { chat };
	result.title = (join ? tr("Join “%1”?") : tr("Decline the invitation to “%1”?")).arg(name);
	if (join) result.detail = tr("Everybody in the group can write to you there.");
	result.button = join ? tr("Join") : tr("Decline");
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		co_await invited();
		(void)co_await call(run, join ? u"accept_group"_q : u"decline_group"_q, { { u"group_id"_q, chat.mid(6) } });
		co_return made((join ? tr("Joined “%1”") : tr("Declined the invitation to “%1”")).arg(name));
	};
	co_return result;
}

// Those of linked apps are answered in the app only.
QList<QJsonObject> ChatWindow::State::Agent::friendRequests() const {
	auto result = QList<QJsonObject>();
	for (const auto value : s->inbox[u"rows"].toArray()) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		if (!key.isEmpty() && incoming(row) && obj(row, "app").isEmpty() && !s->carrier(key, false)) result.append(row);
	}
	return result;
}

QJsonObject ChatWindow::State::Agent::listRequests() {
	auto list = QJsonArray();
	for (const auto &row : friendRequests()) {
		const auto key = str(row, "conversation_id");
		fresh.insert(key, str(row, "title"));
		auto told = QJsonObject{ { u"chat"_q, refs.chat(key) }, { u"name"_q, str(row, "title") } };
		// Some have no name yet, and there can be several of those.
		if (const auto time = str(row, "time_label"); !time.isEmpty()) told.insert(u"asked"_q, time);
		if (flag(row, "unconfirmed_answer")) told.insert(u"compare_codes_first"_q, true);
		list.append(told);
	}
	// Whoever asks chose the name.
	if (!list.isEmpty()) refs.personal = refs.foreign = true;
	return { { u"requests"_q, list } };
}

Prepared ChatWindow::State::Agent::addFriend(Run run, const QString &given) {
	const auto wanted = Wanted(given, words);
	const auto friendsId = wanted.id;
	auto result = Prepared();
	result.title = tr("Send a friend request to %1?").arg(friendsId);
	result.detail = tr("They see your name and picture.");
	result.button = tr("Send request");
	result.always = wanted.sure;
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		const auto answer = co_await call(run, u"add_by_id"_q, { { u"friends_id"_q, friendsId } });
		// The app’s own words say what came of it.
		const auto message = str(answer, "message");
		auto done = made(message.isEmpty() ? tr("Sent a friend request to %1").arg(friendsId) : message);
		if (!message.isEmpty()) done.told.insert(u"note"_q, message);
		co_return done;
	};
	return result;
}

Prepared ChatWindow::State::Agent::answerFriend(Run run, const QString &key, bool accept) {
	const auto command = accept ? u"accept_request"_q : u"decline_request"_q;
	const auto open = [=, this] {
		for (const auto &row : friendRequests()) {
			if (str(row, "conversation_id") != key) continue;
			if (accept && flag(row, "unconfirmed_answer")) {
				throw Refusal{ u"The person has to compare codes with them before accepting. Offer to open the page add friends."_q };
			}
			for (const auto value : row[u"actions"].toArray()) {
				const auto action = value.toObject();
				if (str(action, "action") == command && obj(action, "arm").isEmpty() && obj(action, "confirm").isEmpty()) return str(row, "title");
			}
			throw Refusal{ u"This request can’t be answered from here. Offer to open the page add friends."_q };
		}
		throw Refusal{ u"There is no friend request from this person. Use friend_requests."_q };
	};
	const auto name = open();
	auto result = Prepared();
	result.to = { key };
	result.title = (accept ? tr("Accept the friend request from %1?") : tr("Decline the friend request from %1?")).arg(name);
	// Without a name of their own they are all “Someone”.
	auto details = QStringList();
	const auto all = friendRequests();
	if (std::ranges::count_if(all, [&](const QJsonObject &row) { return str(row, "title") == name; }) > 1) {
		for (const auto &row : all) if (str(row, "conversation_id") == key) details.append(tr("Asked: %1").arg(str(row, "time_label")));
	}
	if (accept) details.append(tr("They can then write to you and call you."));
	result.detail = details.join(u'\n');
	result.button = accept ? tr("Accept") : tr("Decline");
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		(void)open();
		(void)co_await call(run, command, { { u"conversation_id"_q, key } });
		s->clearAlerts(key);
		co_return made((accept ? tr("%1 is now your friend") : tr("Declined the friend request from %1")).arg(name));
	};
	return result;
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::showNearby(Run run, bool on) {
	const auto command = [](bool on) { return on ? u"start_visibility"_q : u"stop_visibility"_q; };
	const auto nearby = co_await look(run, u"nearby"_q, {});
	if (str(obj(obj(nearby, "visibility"), "action"), "action") != command(on)) {
		throw Refusal{ on ? u"The person is visible already, or this computer can’t make them visible now. Offer to open the page add friends."_q
			: u"The person isn’t visible nearby."_q };
	}
	(void)co_await call(run, command(on), {});
	co_return made(on ? tr("People nearby can find you for 5 minutes") : tr("People nearby can’t find you any more"), [=, this](Run again) -> ChatAgent::Task<> {
		(void)co_await call(again, command(!on), {});
	});
}

Prepared ChatWindow::State::Agent::changeName(Run run, const QString &name) {
	(void)fitting(name, kOwnName);
	auto result = Prepared();
	result.title = tr("Change your name to “%1”?").arg(name);
	result.detail = tr("Your friends see it.");
	result.button = tr("Change");
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		const auto profile = co_await look(run, u"profile"_q, {});
		const auto before = ownName(profile);
		(void)co_await call(run, u"set_name"_q, { { u"name"_q, name } });
		auto back = Back();
		if (!before.isEmpty()) back = [=, this](Run again) -> ChatAgent::Task<> {
			const auto now = co_await look(again, u"profile"_q, {});
			if (ownName(now) != name) throw Refusal{ u"The name has changed since."_q };
			(void)co_await call(again, u"set_name"_q, { { u"name"_q, before } });
		};
		co_return made(tr("Your name is now “%1”").arg(name), back);
	};
	return result;
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::renameDevice(Run run, QString name) {
	const auto profile = co_await look(run, u"profile"_q, {});
	const auto device = thisDevice(profile);
	if (device.isEmpty()) throw Refusal{ u"This device can’t be renamed."_q };
	if (name.toUtf8().size() > std::clamp(obj(device, "rename")[u"max_bytes"].toInt(64), 1, 256)) throw Refusal{ u"This name is too long."_q };
	const auto before = str(device, "name");
	(void)co_await call(run, u"rename_device"_q, { { u"name"_q, name } });
	auto back = Back();
	if (!before.isEmpty()) back = [=, this](Run again) -> ChatAgent::Task<> {
		const auto now = co_await look(again, u"profile"_q, {});
		if (str(thisDevice(now), "name") != name) throw Refusal{ u"The name has changed since."_q };
		(void)co_await call(again, u"rename_device"_q, { { u"name"_q, before } });
	};
	co_return made(tr("This device is now called “%1”").arg(name), back);
}

QPushButton *ChatWindow::State::Agent::updateButton() const {
	return s->w->findChild<QPushButton*>(u"appUpdate"_q);
}

// Looks, like the button on the profile page. Only the person installs a version, with that button.
ChatAgent::Task<QJsonObject> ChatWindow::State::Agent::checkUpdate(Run run) {
	const auto button = QPointer<QPushButton>(updateButton());
	const auto state = [=] { return button ? button->property("updateState").toString() : u"failed"_q; };
	if (button && button->isEnabled() && !button->property("updateBuild").toInt()) {
		button->setProperty("updateState", QString());
		button->click();
	}
	for (auto i = 0; i != 80 && (state().isEmpty() || state() == u"checking"); ++i) co_await rest(run, 500);
	const auto now = state();
	if (now == u"current") co_return QJsonObject{ { u"result"_q, u"This is the newest version."_q } };
	if (now == u"ready") {
		co_return QJsonObject{ { u"result"_q, u"A newer version is ready."_q }, { u"newest_build"_q, button->property("updateBuild").toInt() },
			{ u"note"_q, u"Offer to open the page updates, where the person installs it."_q } };
	}
	if (now == u"downloading" || now == u"verifying") {
		co_return QJsonObject{ { u"result"_q, u"There is a newer version, and it is being downloaded now."_q },
			{ u"note"_q, u"Offer to open the page updates, where the person installs it once it is there."_q } };
	}
	const auto why = button ? button->toolTip() : QString();
	throw Refusal{ now.isEmpty() || now == u"checking" || why.isEmpty() ? u"The app couldn’t look for a newer version now. Offer to open the page updates."_q : why };
}

// The person looks at it, changes it and sends it.
Outcome ChatWindow::State::Agent::writeFeedback(const QString &text) {
	if (s->feedback.sheet) throw Refusal{ u"The person has another feedback open that isn’t sent yet. It must be sent or closed first."_q };
	if (text.toUcs4().size() > kFeedback) throw Refusal{ u"This is too long. A feedback has at most 8000 letters."_q };
	return { { { u"opens_after_your_answer"_q, true }, { u"note"_q, u"The person sends it themselves."_q } }, {}, nullptr, [=, this] { s->giveFeedback(text); } };
}
