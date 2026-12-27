#include "ChatSpokenNames.h"

#include <QtCore/QHash>
#include <QtCore/QStringList>

#include <algorithm>
#include <vector>

namespace ChatUi::SpokenNames {

namespace {

using Signs = std::vector<char32_t>;

// Every character with the place of its readings.
QHash<char32_t, int> Places;
std::vector<std::vector<Signs>> Readings;

struct Letter {
	char32_t sign = 0;
	const std::vector<Signs> *said = nullptr;
	bool letter = false;
};

Signs signs(const QString &text) {
	auto result = Signs();
	for (const auto sign : text.toUcs4()) {
		if (sign != U'\'' && sign != U'\u2019') result.push_back(char32_t(sign));
	}
	return result;
}

// How far the typed word goes with the part from this place on: to the end of either. Nowhere: 0.
quint64 step(const Signs &typed, size_t at, const char32_t *part, size_t length, bool spoken) {
	auto to = at;
	for (auto i = size_t(0); i != length && to != typed.size(); ++i, ++to) {
		if (typed[to] != part[i] && !(spoken && part[i] == U'v' && typed[to] == U'u')) return 0;
	}
	return (to > at) ? (quint64(1) << to) : 0;
}

bool from(const std::vector<Letter> &name, size_t first, const Signs &typed) {
	// The places in the word up to which the characters so far may have come, as bits.
	auto reached = quint64(1);
	auto chinese = false;
	for (auto n = first; n != name.size(); ++n) {
		const auto &one = name[n];
		auto next = quint64(0);
		for (auto at = size_t(0); at != typed.size(); ++at) {
			if (!((reached >> at) & 1)) continue;
			next |= step(typed, at, &one.sign, 1, false);
			if (!one.said) continue;
			for (const auto &said : *one.said) {
				next |= step(typed, at, said.data(), said.size(), true) | step(typed, at, said.data(), 1, true);
				if (said.size() > 1 && said[1] == U'h') next |= step(typed, at, said.data(), 2, true);
			}
		}
		if ((next >> typed.size()) & 1) return true;
		// What stands between two characters or beside one: 张 三, 李·John.
		const auto after = std::find_if(name.begin() + n + 1, name.end(), [](const Letter &l) { return l.said || l.letter; });
		if (n > first && !one.letter && !one.said && (chinese || (after != name.end() && after->said))) next |= reached;
		else chinese = (one.said != nullptr);
		if (!next) return false;
		reached = next;
	}
	return false;
}

}

bool taken() {
	return !Places.isEmpty();
}

void take(const QString &lines) {
	if (taken()) return;
	Places.reserve(42000);
	const auto all = lines.split(u'\n', Qt::SkipEmptyParts);
	Readings.reserve(all.size());
	for (const auto &line : all) {
		const auto end = line.indexOf(u':');
		if (end < 1) continue;
		auto said = std::vector<Signs>();
		for (const auto &one : line.left(end).split(u',', Qt::SkipEmptyParts)) said.push_back(signs(one));
		for (const auto sign : line.mid(end + 1).toUcs4()) Places.insert(char32_t(sign), int(Readings.size()));
		Readings.push_back(std::move(said));
	}
}

bool find(const QString &word, const QString &text) {
	if (!taken() || std::none_of(text.begin(), text.end(), [](QChar c) { return c.unicode() >= 0x3007; })) return false;
	const auto typed = signs(word);
	if (typed.empty() || typed.size() > 60
		|| std::none_of(typed.begin(), typed.end(), [](char32_t c) { return c >= U'a' && c <= U'z'; })) return false;
	auto name = std::vector<Letter>();
	auto any = false;
	for (const auto sign : signs(text)) {
		const auto place = Places.constFind(sign);
		const auto said = (place == Places.cend()) ? nullptr : &Readings[*place];
		any = any || said;
		name.push_back({ sign, said, QChar::isLetterOrNumber(sign) });
	}
	if (!any) return false;
	for (auto n = size_t(0); n != name.size(); ++n) if (from(name, n, typed)) return true;
	return false;
}

}
