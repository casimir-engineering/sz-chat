#include "ChatWindowState.h"
#include "ChatWords.h"

#include <algorithm>
#include <memory>

using namespace ChatUi;

namespace {

constexpr auto kBefore = 25; // So many messages before an answer, and not longer ago than a day …
constexpr auto kDay = 86400000LL; // … a photo is looked for that the answer only calls “Photo”.
constexpr auto kMostHits = 200; // Words found more often than this say too little.
constexpr auto kLong = 12; // Words of this length are hardly the same by accident.
constexpr auto kPage = 50;

enum class Wordless { None, Photo, Video, Voice, Sticker };

// What an answer calls a message without words. Linked apps write it in their own language, some with a sign or a bracket.
Wordless named(const QString &words) {
	static const auto all = QHash<QString, Wordless>{
		{ u"photo"_q, Wordless::Photo }, { u"picture"_q, Wordless::Photo }, { u"image"_q, Wordless::Photo },
		{ u"图片"_q, Wordless::Photo }, { u"圖片"_q, Wordless::Photo }, { u"照片"_q, Wordless::Photo }, { u"相片"_q, Wordless::Photo },
		{ u"video"_q, Wordless::Video }, { u"视频"_q, Wordless::Video }, { u"視頻"_q, Wordless::Video }, { u"影片"_q, Wordless::Video },
		{ u"voice"_q, Wordless::Voice }, { u"voice message"_q, Wordless::Voice },
		{ u"语音"_q, Wordless::Voice }, { u"語音"_q, Wordless::Voice }, { u"语音消息"_q, Wordless::Voice },
		{ u"sticker"_q, Wordless::Sticker }, { u"动画表情"_q, Wordless::Sticker }, { u"動畫表情"_q, Wordless::Sticker },
		{ u"表情"_q, Wordless::Sticker }, { u"貼圖"_q, Wordless::Sticker },
	};
	auto from = qsizetype(0), to = words.size();
	while (from < to && !words.at(from).isLetterOrNumber()) ++from;
	while (to > from && (words.at(to - 1).isSpace() || words.at(to - 1) == u']' || words.at(to - 1) == u'】')) --to;
	return all.value(words.mid(from, to - from).toLower(), Wordless::None);
}

Wordless kindOf(const QJsonObject &item) {
	const auto coming = str(obj(item, "coming"), "kind");
	const auto file = str(item, "kind") == u"transfer";
	const auto media = file ? str(item, "media") : QString();
	if (coming == u"sticker" || flag(item, "sticker")) return Wordless::Sticker;
	if (media == u"voice") return Wordless::Voice;
	if (coming == u"video" || media == u"video") return Wordless::Video;
	if (coming == u"photo" || (file && isPicture(item))) return Wordless::Photo;
	return Wordless::None;
}

QString oneLine(const QString &words) {
	return ChatWords::plain(words).simplified();
}

QString uncut(const QString &words) {
	return (words.endsWith(u'…') ? words.chopped(1) : words).trimmed();
}

// Either can be cut off at its end.
bool same(const QString &found, const QString &wanted) {
	const auto a = uncut(found), b = uncut(wanted);
	if (a.isEmpty() || b.isEmpty()) return false;
	return a == b || (found.endsWith(u'…') && b.startsWith(a)) || (wanted.endsWith(u'…') && a.startsWith(b));
}

// Who wrote the message, as far as this chat can tell. Another app has its own name for the person.
struct Author {
	QString name;
	QString own; // What the search calls the person.
	bool mine = false;
	bool known = false; // False for a name that nobody has in what is loaded.
	bool linkedGroup = false;

	[[nodiscard]] bool wrote(const QString &writer, bool self) const {
		if (name.isEmpty()) return true;
		if (linkedGroup) return mine ? self : !self && writer == name;
		if (known) return mine ? self : !self && writer == name;
		return self || writer == name;
	}
};

}

// Goes to the message that was answered. Other apps may give only its words and who wrote it: then to the one that clearly fits.
void ChatWindow::State::openQuoted(const QJsonObject &item) {
	const auto turn = ++quoteTurn;
	const auto quote = quoted(item, true);
	const auto go = [=, this](const QString &key) {
		jumpToMessage({ { u"message_id"_q, key }, { grouped ? u"group_id"_q : u"conversation_id"_q, id } });
	};
	if (!quote.item.isEmpty()) return go(quote.item);
	const auto lost = [this] { notify(tr("Couldn’t find that message.")); };

	auto rows = QList<QJsonObject>();
	for (const auto value : shownItems()) rows.append(grouped ? groupItem(value.toObject()) : value.toObject());
	const auto key = itemKey(item);
	const auto at = std::find_if(rows.cbegin(), rows.cend(), [&](const QJsonObject &row) { return itemKey(row) == key; }) - rows.cbegin();
	const auto wanted = oneLine(quote.text);
	if (key.isEmpty() || wanted.isEmpty() || at == rows.size()) return lost();

	const auto own = [](const QJsonObject &row) { return str(row, "direction") == u"out"; };
	const auto linked = linkedChat();
	const auto linkedGroup = linked && flag(conversation, "group");
	const auto writer = [linkedGroup, other = title->text()](const QJsonObject &row) {
		const auto sender = str(row, "sender");
		return sender.isEmpty() && !linkedGroup ? other : sender;
	};
	auto author = Author{ .name = quote.sender.trimmed(), .own = u"You"_q, .linkedGroup = linkedGroup };
	if (!author.name.isEmpty()) {
		const auto somebody = author.name != author.own && ((!linkedGroup && author.name == title->text())
			|| std::any_of(rows.cbegin(), rows.cend(), [&](const QJsonObject &row) { return !own(row) && str(row, "sender") == author.name; }));
		// Another answer to one of the person’s own messages tells their name over there.
		author.mine = author.name == author.own || std::any_of(rows.cbegin(), rows.cend(), [&](const QJsonObject &row) {
			const auto other = obj(row, "quote");
			const auto target = str(other, "item_id");
			return !target.isEmpty() && str(other, "sender") == author.name
				&& std::any_of(rows.cbegin(), rows.cend(), [&](const QJsonObject &one) { return itemKey(one) == target && own(one); });
		});
		author.known = author.mine != somebody;
		if (linkedGroup) {
			// Reject an ambiguous self label. A named self alias can still match loaded outgoing rows.
			if (author.name == author.own || (author.mine && somebody)) return lost();
			auto members = QSet<QString>();
			for (const auto &row : rows) {
				if (str(row, "direction") != u"in" || str(row, "sender") != author.name) continue;
				const auto member = str(row, "sender_id");
				if (!member.isEmpty()) members.insert(member);
				if (members.size() > 1) return lost();
			}
		}
	}

	const auto sent = rows[at][u"sent_ms"].toInteger();
	const auto earlier = flag(conversation, "has_earlier");
	if (const auto kind = named(quote.text); kind != Wordless::None) {
		auto seen = 0;
		auto fits = QStringList();
		auto ended = false;
		for (auto i = at - 1; i >= 0 && !ended && seen < kBefore; --i) {
			const auto &row = rows[i];
			if (str(row, "kind") != u"message" && str(row, "kind") != u"transfer") continue;
			const auto then = row[u"sent_ms"].toInteger();
			ended = sent > 0 && then > 0 && sent - then > kDay;
			if (ended) break;
			++seen;
			// Somebody can also have written the word itself.
			if (author.wrote(writer(row), own(row)) && (kindOf(row) == kind || oneLine(quoted(row, true).body) == wanted)) fits.append(itemKey(row));
		}
		// There may be another one that isn’t loaded.
		const auto all = ended || seen == kBefore || !earlier;
		return all && fits.size() == 1 ? go(fits.front()) : lost();
	}

	// A complete loaded prefix can prove a single original match without search or translation.
	if (linked && !earlier) {
		auto fit = QString();
		for (auto i = qsizetype(0); i < at; ++i) {
			const auto &row = rows[i];
			const auto kind = str(row, "kind");
			if (kind != u"message" && kind != u"transfer") continue;
			if (!author.wrote(writer(row), own(row))) continue;
			auto original = str(obj(row, "card"), "title");
			if (original.isEmpty()) original = quoted(row, true).body;
			if (original.isEmpty() && kind == u"transfer") original = str(obj(row, "file"), "name");
			if (!same(oneLine(original), wanted)) continue;
			const auto found = itemKey(row);
			if (found.isEmpty() || (!fit.isEmpty() && fit != found)) return lost();
			fit = found;
		}
		return fit.isEmpty() ? lost() : go(fit);
	}
	// Historical search must compare original words. A display label alone cannot identify an
	// outgoing linked-group message, so only the complete local prefix can resolve a self alias.
	if (linked && (!quoteOriginal || (linkedGroup && author.mine))) return lost();

	auto query = uncut(wanted).left(200);
	if (!query.isEmpty() && query.back().isHighSurrogate()) query.chop(1);
	if (query.trimmed().isEmpty() || (grouped && !groupSearch) || !online) return lost();
	struct Search {
		QHash<QString, QJsonObject> before;
		QSet<QString> after;
		QSet<QString> fits;
		std::function<void(int)> page;
	};
	const auto search = std::make_shared<Search>();
	for (auto i = qsizetype(0); i < rows.size(); ++i) {
		const auto item = itemKey(rows[i]);
		if (i < at) search->before.insert(item, rows[i]);
		else search->after.insert(item);
	}
	const auto later = flag(conversation, "has_later");
	const auto active = chatToken;
	search->page = [=, this, held = std::weak_ptr(search)](int offset) {
		auto params = QJsonObject{ { u"query"_q, query }, { u"limit"_q, kPage }, { grouped ? u"group_id"_q : u"conversation_id"_q, id } };
		if (linked) params.insert(u"quote_original"_q, true);
		if (offset) params.insert(u"offset"_q, offset);
		askQuietly(u"search_messages"_q, params, [=, this, search = held.lock()](bool ok, QJsonObject data) {
			if (!search || turn != quoteTurn || active != chatToken) return;
			if (!ok) return lost();
			const auto results = data[u"results"].toArray();
			for (const auto value : results) {
				const auto hit = value.toObject();
				const auto one = str(hit, "message_id");
				const auto who = str(hit, "sender_label");
				if (one.isEmpty() || search->after.contains(one)) continue;
				const auto then = hit[u"timestamp_ms"].toInteger();
				if (sent > 0 && then > sent) continue;
				const auto loaded = search->before.constFind(one);
				const auto authorMatches = linkedGroup && loaded != search->before.cend()
					? author.wrote(writer(*loaded), own(*loaded)) : author.wrote(who, who == author.own);
				if (!authorMatches && (author.known || linkedGroup || wanted.size() < kLong)) continue;
				auto text = QString();
				for (const auto piece : hit[u"excerpt"].toArray()) text += str(piece.toObject(), "text");
				if (!same(oneLine(text), wanted)) continue;
				// It may be newer than the answer, where later messages aren’t loaded and it doesn’t say when it was sent.
				if (later && !then && !search->before.contains(one)) return lost();
				search->fits.insert(one);
			}
			if (search->fits.size() > 1) return lost();
			if (flag(data, "more")) {
				// Original lookup can drop every visible hit in this raw page. Only an explicit
				// helper cursor proves what was consumed, independently of the returned count.
				const auto next = data[u"next_offset"].toInt(linked ? -1 : offset + int(results.size()));
				if (next <= offset || next >= kMostHits || !groupSearch || (linked && next != offset + kPage)) return lost();
				return search->page(next);
			}
			if (search->fits.isEmpty()) return lost();
			go(*search->fits.cbegin());
		});
	};
	search->page(0);
}
