#include "TelegramUi.h"

#include <QDateTime>
#include <QTimeZone>
#include <limits>
#include <numbers>

namespace TelegramUi {
namespace {

struct City {
	const char *name;
	const char *zone;
	double latitude;
	double longitude;
};

constexpr auto kCities = std::to_array<City>({
#include "SunsetCities.inc"
});

const City &resolve() {
	const auto zone = QTimeZone::systemTimeZone();
	const auto id = zone.id();
	static auto last = QByteArray();
	static auto result = &kCities.front();
	if (last == id) {
		return *result;
	}
	last = id;
	const auto region = id.split('/').first();
	const auto now = QDateTime::currentDateTimeUtc();
	const auto offset = zone.standardTimeOffset(now);
	auto best = std::numeric_limits<int>::max();
	for (const auto &city : kCities) {
		if (city.zone == id) {
			result = &city;
			break;
		}
		const auto candidate = QTimeZone(QByteArray(city.zone));
		if (candidate.isValid()) {
			const auto delta = std::abs(candidate.standardTimeOffset(now) - offset)
				+ ((candidate.id().split('/').first() == region) ? 0 : 300);
			if (delta < best) {
				best = delta;
				result = &city;
			}
		}
	}
	return *result;
}

}

bool sunsetAt(qint64 ms, double latitude, double longitude) {
	constexpr auto rad = std::numbers::pi / 180.;
	const auto d = ms / 86400000. - 0.5 + 2440588 - 2451545;
	const auto m = rad * (357.5291 + 0.98560028 * d);
	const auto c = rad * (1.9148 * std::sin(m)
		+ 0.02 * std::sin(2. * m)
		+ 0.0003 * std::sin(3. * m));
	const auto l = m + c + 102.9372 * rad + std::numbers::pi;
	const auto dec = std::asin(std::sin(rad * 23.4397) * std::sin(l));
	const auto ra = std::atan2(std::sin(l) * std::cos(rad * 23.4397), std::cos(l));
	const auto h = rad * (280.16 + 360.9856235 * d + longitude) - ra;
	const auto phi = rad * latitude;
	const auto height = std::asin(std::sin(phi) * std::sin(dec)
		+ std::cos(phi) * std::cos(dec) * std::cos(h)) / rad;
	return (6. - height) / 14. > 0.56;
}

bool sunsetDark() {
	const auto &city = resolve();
	return sunsetAt(QDateTime::currentMSecsSinceEpoch(), city.latitude, city.longitude);
}

QString sunsetCity() {
	return QString::fromUtf8(resolve().name);
}

}
