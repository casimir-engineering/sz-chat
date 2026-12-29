#pragma once

#include <QtCore/QJsonArray>
#include <QtCore/QString>
#include <QtCore/QUrl>

// Addresses in messages. The library finds them, nothing is looked up before a person clicks.
namespace ChatPlaces {

struct Place {
	int start = 0, length = 0; // In the words that are shown.
	QString copy; // As it stands there.
	QString query; // What the map is asked for. In a translation that is the original’s address.
	bool point = false; // It is coordinates.
	QUrl map;
};

// Where they stand in these words, each after the one before it.
[[nodiscard]] QList<Place> in(const QString &text, const QJsonArray &places);
// Any other words, which the map searches for.
[[nodiscard]] QUrl map(const QString &query);

// More than that is no address.
constexpr auto kLongest = 150;

}
