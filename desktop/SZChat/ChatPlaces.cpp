#include "ChatPlaces.h"
#include "ChatWords.h"
#include "DesktopPch.h"

namespace ChatPlaces {
namespace {

#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
constexpr auto kMap = "https://www.bing.com/maps?";
#else
constexpr auto kMap = "https://maps.apple.com/?";
#endif

QUrl address(const QByteArray &fields) {
	return QUrl::fromEncoded(kMap + fields, QUrl::StrictMode);
}

// These are written without spaces between words.
bool alone(QChar c) {
	const auto script = c.script();
	return script == QChar::Script_Han || script == QChar::Script_Hiragana || script == QChar::Script_Katakana || script == QChar::Script_Hangul;
}

// Whether a word or a number goes on from one to the other.
bool goesOn(QChar a, QChar b) {
	return a.isLetterOrNumber() && b.isLetterOrNumber() && !alone(a) && !alone(b);
}

bool inside(const QString &text, qsizetype from, qsizetype to) {
	const auto at = [&](qsizetype i) { return i >= 0 && i < text.size() ? text[i] : QChar(); };
	// 12.5 and 1,200 are one number.
	const auto number = [&](qsizetype i) { return (at(i) == u'.' || at(i) == u',') && at(i - 1).isDigit() && at(i + 1).isDigit(); };
	return goesOn(at(from - 1), at(from)) || goesOn(at(to - 1), at(to)) || number(from - 1) || number(to);
}

}

QUrl map(const QString &query) {
	return address("q=" + QUrl::toPercentEncoding(query.simplified()));
}

QList<Place> in(const QString &text, const QJsonArray &places) {
	auto result = QList<Place>();
	auto next = qsizetype();
	for (const auto value : places) {
		auto words = value[u"text"].toString();
		const auto find = [&] {
			auto at = words.isEmpty() ? -1 : text.indexOf(words, next);
			while (at >= 0 && inside(text, at, at + words.size())) at = text.indexOf(words, at + 1);
			return at;
		};
		auto at = find();
		if (at < 0) {
			// Part of it may be written in bold.
			const auto plain = ChatWords::read(words).text;
			if (plain == words) continue;
			words = plain;
			at = find();
		}
		if (at < 0) continue;
		next = at + words.size();
		auto place = Place{ int(at), int(words.size()), {}, value[u"query"].toString(words) };
		const auto lat = value[u"lat"], lon = value[u"lon"];
		place.point = lat.isDouble() && lon.isDouble();
		if (place.point) {
			const auto both = QByteArray::number(lat.toDouble(), 'f', 6) + ',' + QByteArray::number(lon.toDouble(), 'f', 6);
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
			place.map = address("q=" + both);
#else
			place.map = address("ll=" + both + "&q=" + both);
#endif
		} else {
			// Two with nothing between them are one address, such as a park and the street in it.
			if (!result.isEmpty() && !result.last().point && result.last().start + result.last().length == place.start) {
				const auto before = result.takeLast();
				place.start = before.start;
				place.length += before.length;
				place.query.prepend(before.query);
			}
			place.map = map(place.query);
		}
		place.copy = text.mid(place.start, place.length);
		result.append(place);
	}
	return result;
}

}
