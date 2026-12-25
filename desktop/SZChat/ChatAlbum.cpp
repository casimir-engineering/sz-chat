#include "ChatItems.h"
#include "ChatStyle.h"

#include <QtWidgets/QWidget>

#include <cmath>
#include <numeric>

// Photos that one person sent together are shown as one piece. Each stays a message of its own.
namespace ChatUi {

namespace {

constexpr auto kMost = 10;
constexpr auto kSoon = 60000; // Milliseconds. For apps that don’t say what belongs together.
constexpr auto kBetween = 3;

bool together(const QJsonObject &older, const QJsonObject &newer) {
	const auto one = str(obj(older, "album"), "id");
	const auto other = str(obj(newer, "album"), "id");
	if (!one.isEmpty() || !other.isEmpty()) return one == other;
	const auto from = older[u"sent_ms"].toInteger();
	const auto to = newer[u"sent_ms"].toInteger();
	return from > 0 && to >= from && to - from <= kSoon;
}

int place(const QJsonObject &item) {
	return obj(item, "album")[u"index"].toInt();
}

}

QList<QList<int>> albums(const QList<QJsonObject> &items, const QList<QSize> &shapes, const QStringList &writers) {
	auto result = QList<QList<int>>();
	for (auto i = 0; i < items.size();) {
		auto one = QList<int>{ i++ };
		const auto first = quoted(items[one.front()]);
		const auto answers = !first.text.isEmpty() || !first.sender.isEmpty();
		auto words = !first.body.isEmpty();
		while (!shapes[one.front()].isEmpty() && i < items.size() && one.size() < kMost && !shapes[i].isEmpty()
			&& writers[i] == writers[one.front()] && together(items[one.back()], items[i])) {
			const auto answer = quoted(items[i]);
			const auto more = !answer.body.isEmpty();
			if (more && words) break;
			// Without a name for the album, words or an answer belong to their own photo only.
			if (str(obj(items[i], "album"), "id").isEmpty()
				&& (more || words || answers || !answer.text.isEmpty() || !answer.sender.isEmpty())) break;
			words |= more;
			one.append(i++);
		}
		std::stable_sort(one.begin(), one.end(), [&](int a, int b) { return place(items[a]) < place(items[b]); });
		result.append(one);
	}
	return result;
}

// Rows of up to three, cut so that the whole is about as high as it is wide.
QList<QRect> mosaic(const QList<QSize> &sizes, int width) {
	auto shapes = QList<double>();
	for (const auto &size : sizes) shapes.append(std::clamp(double(size.width()) / std::max(1, size.height()), .6, 1.9));
	const auto count = int(shapes.size());
	const auto gap = double(kBetween) / width;
	auto places = QList<QRectF>();
	if ((count == 3 || count == 4) && shapes[0] < .85) {
		// A tall one, with the others beside it.
		const auto wide = .62;
		const auto high = std::min(wide / shapes[0], 1.05);
		const auto each = (high - gap * (count - 2)) / (count - 1);
		places.append(QRectF(0, 0, wide, high));
		for (auto i = 0; i < count - 1; ++i) places.append(QRectF(wide + gap, i * (each + gap), 1 - wide - gap, each));
	} else {
		const auto sum = [&](int from, int many) { return std::accumulate(shapes.begin() + from, shapes.begin() + from + many, 0.); };
		const auto height = [&](int from, int many) { return std::clamp((1 - gap * (many - 1)) / sum(from, many), .24, .95); };
		auto best = QList<int>();
		auto least = 1e9;
		const std::function<void(int, QList<int>, double)> search = [&](int from, QList<int> cuts, double high) {
			if (from == count) {
				const auto far = std::abs(high - 1) + (cuts.contains(1) ? .1 : 0.);
				if (far < least) least = far, best = cuts;
				return;
			}
			for (auto many = 1; many <= std::min(3, count - from); ++many) {
				search(from + many, cuts + QList<int>{ many }, high + height(from, many) + (from ? gap : 0.));
			}
		};
		search(0, {}, 0);
		auto top = 0.;
		auto from = 0;
		for (const auto many : std::as_const(best)) {
			const auto high = height(from, many);
			const auto room = 1 - gap * (many - 1);
			const auto all = sum(from, many);
			auto left = 0.;
			for (auto i = from; i < from + many; ++i) {
				const auto wide = room * shapes[i] / all;
				places.append(QRectF(left, top, wide, high));
				left += wide + gap;
			}
			top += high + gap;
			from += many;
		}
	}
	auto result = QList<QRect>();
	for (const auto &spot : std::as_const(places)) {
		const auto from = QPoint(qRound(spot.left() * width), qRound(spot.top() * width));
		const auto to = QPoint(std::min(width, qRound(spot.right() * width)), qRound(spot.bottom() * width));
		result.append(QRect(from, QSize(to.x() - from.x(), to.y() - from.y())));
	}
	return result;
}

int albumWords(const QList<QJsonObject> &photos) {
	for (auto i = 0; i < photos.size(); ++i) if (!quoted(photos[i]).body.isEmpty()) return i;
	return 0;
}

// Stands for all of them: their words, the time of the last, and how far the slowest is.
QJsonObject albumLead(const QList<QJsonObject> &photos) {
	auto result = photos[albumWords(photos)];
	const auto rank = [](const QJsonObject &item) {
		const auto sign = signOf(item);
		return sign == u"read" ? 2 : sign == u"sent" ? 1 : 0;
	};
	const auto slowest = *std::min_element(photos.begin(), photos.end(), [&](const auto &a, const auto &b) { return rank(a) < rank(b); });
	const auto take = [&](const QJsonObject &from, std::initializer_list<const char*> keys) {
		for (const auto key : keys) result.insert(QString::fromLatin1(key), from[QLatin1String(key)]);
	};
	take(slowest, { "status", "status_label", "state", "read", "sent" });
	take(photos.back(), { "time_label", "sent_ms" });
	take(photos.front(), { "sender", "sender_id" });
	for (const auto &photo : photos) {
		const auto answer = quoted(photo);
		if (answer.text.isEmpty() && answer.sender.isEmpty()) continue;
		take(photo, { "quote" });
		break;
	}
	auto videos = false;
	for (const auto &photo : photos) videos |= str(photo, "media") == u"video";
	auto spoken = (videos ? QObject::tr("%1 photos and videos") : QObject::tr("%1 photos")).arg(photos.size());
	if (const auto words = quoted(result).body; !words.isEmpty()) spoken += u": "_q + words;
	result.insert(u"accessibility_label"_q, spoken);
	for (const auto key : { u"progress"_q, u"reactions"_q }) result.remove(key);
	return result;
}

QStringList keysOf(const QWidget *line) {
	if (!line) return {};
	const auto all = line->property("items").toStringList();
	if (!all.isEmpty()) return all;
	const auto key = line->property("item").toString();
	return key.isEmpty() ? QStringList() : QStringList{ key };
}

}
