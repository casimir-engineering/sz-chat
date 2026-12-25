#include "ChatWords.h"

#include <QtCore/QCache>
#include <QtCore/QObject>
#include <QtCore/QRegularExpression>
#include <QtCore/QStringList>
#include <algorithm>
#include <array>
#include <set>
#include <utility>

using namespace Qt::StringLiterals;

namespace ChatWords {
namespace {

// Signs that nobody writes. They stand around what was found while the others are read.
constexpr auto kFrom = QChar(0xe000), kTo = QChar(0xe001);
// Quotes and rows are cut from 140 letters on, not always with a sign for it.
constexpr auto kCut = 130;

struct Sign {
	Mark mark;
	QStringView text;
};
constexpr auto kSigns = std::array{
	Sign{ Mark::Block, u"```" }, Sign{ Mark::Code, u"`" }, Sign{ Mark::Bold, u"**" },
	Sign{ Mark::Italic, u"__" }, Sign{ Mark::Strike, u"~~" }, Sign{ Mark::Hidden, u"||" },
};

// They change the order in which the letters around them are drawn, so that an address could look like another one.
bool turns(QChar sign) {
	const auto code = sign.unicode();
	return (code >= 0x202a && code <= 0x202e) || (code >= 0x2066 && code <= 0x2069);
}

QString clean(QString raw) {
	raw.removeIf(turns);
	return raw;
}

bool signless(const QString &raw) {
	return std::none_of(raw.begin(), raw.end(), turns)
		&& std::none_of(kSigns.begin(), kSigns.end(), [&](const Sign &one) { return raw.contains(one.text); });
}

bool digit(QChar one) {
	return one >= u'0' && one <= u'9';
}

bool letter(QChar one) {
	return digit(one) || (one >= u'A' && one <= u'Z') || (one >= u'a' && one <= u'z');
}

QString mask(QString text, int from, int to) {
	for (auto i = from; i < to; ++i) {
		if (!text.at(i).isSpace() && text.at(i) != kFrom && text.at(i) != kTo) text[i] = kCovered;
	}
	return text;
}

QList<Link> links(const QString &text) {
	static const auto known = QRegularExpression(
		u"(?<![\\w@])(?:https?://|www\\.)[^\\s<>\"\\x{3000}-\\x{303F}\\x{FF00}-\\x{FFEF}\\x{2018}-\\x{201F}]+"_s,
		QRegularExpression::CaseInsensitiveOption);
	auto result = QList<Link>();
	auto found = known.globalMatch(text);
	while (found.hasNext()) {
		const auto match = found.next();
		auto words = match.captured();
		// The end of the sentence is not part of the address.
		auto round = words.count(u')') - words.count(u'(');
		auto square = words.count(u']') - words.count(u'[');
		auto size = words.size();
		for (; size > 0; --size) {
			const auto last = words.at(size - 1);
			if (last == u')' && round > 0) --round;
			else if (last == u']' && square > 0) --square;
			else if (!u".,;:!?'*"_s.contains(last)) break;
		}
		words.truncate(size);
		const auto address = QUrl(words.startsWith(u"www."_s, Qt::CaseInsensitive) ? u"https://"_s + words : words);
		if (!address.isValid() || address.host().isEmpty()) continue;
		result.append({ int(match.capturedStart()), int(words.size()), address });
	}
	return result;
}

class Reader {
public:
	Reader(QString raw, bool cut, bool code = true) : _raw(std::move(raw)), _size(int(_raw.size())), _cut(cut), _code(code) {
		// An address keeps every sign in it.
		for (const auto &link : links(_raw)) {
			auto end = link.start + link.length;
			for (const auto sign : { u"**"_s, u"~~"_s, u"||"_s, u"`"_s }) {
				if (const auto at = int(_raw.indexOf(sign, link.start)); at >= 0) end = std::min(end, at);
			}
			if (has(u"__", link.start - 2) && has(u"__", end - 2)) end -= 2;
			_addresses.append({ link.start, std::max(end, link.start + 1) });
		}
	}

	Words read() {
		walk(0, _size, {});
		finish(false);
		return std::move(_done);
	}

private:
	struct Range {
		int from = 0, to = 0;
	};

	bool has(QStringView sign, int at) const {
		return at >= 0 && QStringView(_raw).mid(at).startsWith(sign);
	}

	void walk(int from, int to, std::set<Mark> open) {
		// Once a sign has no end, none after it has one. So long texts are read quickly too.
		auto endless = std::set<Mark>();
		for (auto at = from; at < to;) {
			while (_next < _addresses.size() && _addresses.at(_next).to <= at) ++_next;
			if (_next < _addresses.size() && _addresses.at(_next).from <= at) {
				const auto end = std::min(_addresses.at(_next).to, to);
				_words += QStringView(_raw).mid(at, end - at);
				at = end;
				continue;
			}
			const auto sign = std::find_if(kSigns.begin(), kSigns.end(), [&](const Sign &one) {
				return !open.contains(one.mark) && !endless.contains(one.mark) && has(one.text, at) && opens(one, at, to, !open.empty());
			});
			if (sign == kSigns.end()) {
				_words += _raw.at(at++);
				continue;
			}
			const auto mark = sign->mark;
			const auto start = at + int(sign->text.size());
			auto end = close(*sign, start, to);
			// But never as code: what is hidden in the rest would stand there openly.
			if (end < 0 && _cut && mark != Mark::Code && mark != Mark::Block) end = to;
			if (end < 0) {
				endless.insert(mark);
				_words += _raw.at(at++);
				continue;
			}
			if (mark == Mark::Block) {
				finish(false);
				auto body = _raw.mid(start, end - start);
				static const auto languages = QStringList{ u"bash"_s, u"c"_s, u"cpp"_s, u"css"_s, u"go"_s, u"html"_s, u"java"_s,
					u"javascript"_s, u"js"_s, u"json"_s, u"kotlin"_s, u"python"_s, u"rust"_s, u"sh"_s, u"sql"_s, u"swift"_s,
					u"text"_s, u"ts"_s, u"typescript"_s, u"xml"_s, u"yaml"_s };
				if (const auto first = body.indexOf(u'\n'); first >= 0 && languages.contains(body.left(first).trimmed().toLower())) {
					body = body.mid(first + 1);
				}
				while (body.startsWith(u'\n')) body.remove(0, 1);
				while (body.endsWith(u'\n')) body.chop(1);
				_words = body;
				finish(true);
			} else {
				const auto begin = int(_words.size());
				if (mark == Mark::Code) {
					_words += QStringView(_raw).mid(start, end - start);
				} else {
					auto within = open;
					within.insert(mark);
					walk(start, end, within);
				}
				if (_words.size() > begin) _marks.append({ mark, begin, int(_words.size()) });
			}
			at = std::min(end + int(sign->text.size()), to);
		}
	}

	bool opens(const Sign &sign, int at, int to, bool within) const {
		const auto start = at + int(sign.text.size());
		if (start >= to || (sign.mark == Mark::Block && within)) return false;
		if (sign.mark == Mark::Block || sign.mark == Mark::Code) return _code;
		if (_raw.at(start).isSpace()) return false;
		if (!at) return true;
		const auto before = _raw.at(at - 1);
		if (sign.mark == Mark::Italic) return !letter(before) && before != u'_';
		return sign.mark != Mark::Bold || !digit(before) || !digit(_raw.at(start));
	}

	int close(const Sign &sign, int start, int to) const {
		const auto size = int(sign.text.size());
		for (auto from = start;;) {
			auto at = int(_raw.indexOf(sign.text, from));
			if (at < 0 || at + size > to) return -1;
			const auto body = QStringView(_raw).mid(start, at - start);
			if (sign.mark == Mark::Code) return !body.isEmpty() && !body.contains(u'\n') ? at : -1;
			if (sign.mark == Mark::Block) return body.trimmed().isEmpty() ? -1 : at;
			// "***" ends with its last two.
			const auto same = sign.text.front();
			while (at + size < to && _raw.at(at + size) == same) ++at;
			const auto inside = std::any_of(_addresses.begin(), _addresses.end(), [&](const Range &one) { return at > one.from && at < one.to; });
			const auto word = at + size < _size && letter(_raw.at(at + size));
			const auto shown = QStringView(_raw).mid(start, at - start);
			if (!inside && at > start && !_raw.at(at - 1).isSpace() && (sign.mark != Mark::Italic || !word)
				&& std::any_of(shown.begin(), shown.end(), [&](QChar one) { return one != same; })) return at;
			from = at + size;
		}
	}

	void finish(bool block) {
		auto words = std::exchange(_words, {});
		auto marks = std::exchange(_marks, {});
		if (!block) {
			// The line that a block of code stands on is its own.
			const auto first = _any && words.startsWith(u'\n') ? 1 : 0;
			const auto last = int(words.size()) - (words.size() < _size && words.endsWith(u'\n') ? 1 : 0);
			const auto size = std::max(first, last) - first;
			words = words.mid(first, size);
			for (auto &one : marks) {
				one.start = std::clamp(one.start - first, 0, size);
				one.end = std::clamp(one.end - first, 0, size);
			}
			marks.removeIf([](const Marked &one) { return one.start >= one.end; });
		}
		if (words.isEmpty()) return;
		if (_any) _done.text += u'\n';
		_any = true;
		const auto from = int(_done.text.size());
		_done.text += words;
		if (block) {
			_done.marks.append({ Mark::Block, from, int(_done.text.size()) });
			return;
		}
		auto found = links(words);
		found.removeIf([&](const Link &link) {
			return std::any_of(marks.begin(), marks.end(), [&](const Marked &one) {
				return one.mark == Mark::Code && one.start < link.start + link.length && link.start < one.end;
			});
		});
		for (auto one : marks) {
			one = whole(one, found);
			if (one.start < one.end) _done.marks.append({ one.mark, one.start + from, one.end + from });
		}
		for (auto &link : found) {
			link.start += from;
			_done.links.append(link);
		}
	}

	// A link looks the same from its first letter to its last, and is hidden as a whole or not at all.
	static Marked whole(Marked one, const QList<Link> &links) {
		auto touched = QList<Range>();
		for (const auto &link : links) {
			const auto to = link.start + link.length;
			if (link.start < one.end && one.start < to && !(one.start <= link.start && to <= one.end)) touched.append({ link.start, to });
		}
		if (touched.isEmpty()) return one;
		if (one.mark == Mark::Hidden) {
			for (const auto &link : touched) {
				one.start = std::min(one.start, link.from);
				one.end = std::max(one.end, link.to);
			}
			return one;
		}
		const auto before = one;
		for (const auto &link : touched) if (link.from <= before.start) one.start = std::max(one.start, link.to);
		for (const auto &link : touched) if (link.to >= before.end && link.from >= one.start) one.end = std::min(one.end, link.from);
		return one;
	}

	const QString _raw;
	const int _size;
	const bool _cut;
	const bool _code; // Whether code is read as such.
	QList<Range> _addresses;
	qsizetype _next = 0;
	QString _words;
	QList<Marked> _marks;
	bool _any = false;
	Words _done;

};

bool isCut(const QString &raw) {
	return raw.size() >= kCut || raw.trimmed().endsWith(u'…');
}

}

int Words::hidden() const {
	return int(std::count_if(marks.begin(), marks.end(), [](const Marked &one) { return one.mark == Mark::Hidden; }));
}

QString Words::masked() const {
	auto result = text;
	for (const auto &one : marks) if (one.mark == Mark::Hidden) result = mask(result, one.start, one.end);
	return result;
}

Words read(const QString &raw, bool cut) {
	if (signless(raw)) return { raw, {}, links(raw) };
	return Reader(clean(raw), cut).read();
}

QString plain(const QString &raw) {
	return read(raw).text;
}

QString preview(const QString &raw) {
	if (signless(raw)) return raw;
	// Rows are drawn anew all the time.
	static auto known = QCache<QString, QString>(600);
	if (const auto before = known.object(raw)) return *before;
	const auto result = read(raw, isCut(raw)).masked();
	known.insert(raw, new QString(result));
	return result;
}

QString dotted(const QString &raw) {
	return preview(raw).replace(kCovered, u'•');
}

QString spoken(const QString &shown) {
	if (!shown.contains(kCovered)) return shown;
	static const auto hidden = QRegularExpression(u"\\x{2592}(?:[\\x{2592}\\s]*\\x{2592})?"_s);
	return QString(shown).replace(hidden, QObject::tr("hidden text"));
}

QString withheld(const QString &raw) {
	// A sign that turns the text can stand between the two strokes, and the chat reads them all the same.
	if (!clean(raw).contains(u"||")) return raw;
	const auto words = read(raw, isCut(raw));
	if (!words.hidden()) return raw;
	auto result = QString();
	auto at = 0;
	for (const auto &one : words.marks) {
		if (one.mark != Mark::Hidden) continue;
		result += QStringView(words.text).mid(at, one.start - at);
		result += u"[hidden words]"_s;
		at = one.end;
	}
	result += QStringView(words.text).mid(at);
	return result;
}

QString covering(const QString &original, const QString &translation) {
	if (translation.isEmpty() || !original.contains(u"||")) return translation;
	if (read(translation, isCut(translation)).hidden() >= read(original, isCut(original)).hidden()) return translation;
	return u"||"_s + QString(translation).remove(u"||"_s).trimmed() + u"||"_s;
}

QList<Piece> excerpt(const QList<Piece> &pieces) {
	auto raw = QString();
	for (const auto &one : pieces) raw += one.text;
	if (signless(raw)) return pieces;
	raw = clean(raw);
	auto text = QString();
	for (const auto &one : pieces) text += one.match ? kFrom + clean(one.text) + kTo : clean(one.text);
	// A piece can begin in the middle of code, and then a sign of code would mean the opposite.
	const auto first = raw.indexOf(u"||");
	const auto code = first < 0;
	const auto space = [&](qsizetype at) { return at < 0 || at >= raw.size() || raw.at(at).isSpace(); };
	if (raw.startsWith(u'…') && first > 0 && ((!space(first - 1) && !space(first + 2)) || raw.contains(u"|||"))) {
		// Nobody can tell whether something hidden begins or ends there.
		auto all = pieces;
		for (auto &one : all) one.text = mask(one.text, 0, int(one.text.size()));
		return all;
	}
	// It can begin in the middle of what is hidden.
	if (const auto end = text.indexOf(u"||"); end > 0 && !text.at(end - 1).isSpace()
		&& (end + 2 == text.size() || !(text.at(end + 2).isLetterOrNumber() || text.at(end + 2) == kFrom))) {
		while (text.front().isSpace()) text.remove(0, 1);
		text.prepend(u"||");
	}
	auto result = QList<Piece>();
	auto now = Piece();
	const auto keep = [&](bool match) {
		if (!now.text.isEmpty()) result.append(now);
		now = { {}, match };
	};
	for (const auto one : Reader(text, true, code).read().masked()) {
		if (one == kFrom || one == kTo) keep(one == kFrom);
		else now.text += one;
	}
	keep(false);
	return result;
}

}
