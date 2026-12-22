#pragma once

#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>

namespace ChatGallery {

// Source IDs are hex. This local action never goes on the wire.
inline const auto Grid = QStringLiteral("!grid");

inline bool supported(const QJsonObject &call) {
	return call.value("conference_media").toBool() && call.value("video_gallery").toBool()
		&& !call.value("reconnecting").toBool();
}

inline bool tiled(const QJsonObject &call) {
	if (!supported(call) || !call.value("video_focus").toString().isEmpty()) return false;
	const auto sources = call.value("video_sources").toArray();
	if (sources.size() < 2) return false;
	auto screens = 0;
	for (const auto source : sources) {
		if (source.toObject().value("kind").toString() == "screen") ++screens;
	}
	return screens != 1 || call.value("video_grid").toBool();
}

} // namespace ChatGallery
