#include "TelegramUi.h"

#include "ui/color_contrast.h"
#include "ui/color_int_conversion.h"
#include "ui/unread_counter_format.h"

#include <QtCore/QFile>
#include <QtCore/QHash>
#include <QtGui/QPainter>
#include <QtGui/QPixmapCache>
#include <QtSvg/QSvgRenderer>

namespace TelegramUi {
namespace {

using Values = QHash<QString, QString>;

Values load(const QString &resource) {
	auto result = Values();
	auto file = QFile(resource);
	if (file.open(QFile::ReadOnly)) {
		while (!file.atEnd()) {
			const auto line = QString::fromUtf8(file.readLine())
				.section(u"//"_q, 0, 0).section(u';', 0, 0);
			const auto index = line.indexOf(u':');
			if (index > 0) {
				result.insert(
					line.left(index).trimmed(),
					line.mid(index + 1).trimmed());
			}
		}
	}
	return result;
}

}

QColor color(bool dark, const QString &name, QColor fallback) {
	static const auto day = load(u":/szchat/day-blue.palette"_q);
	static const auto night = load(u":/szchat/night.palette"_q);
	const auto &palette = dark ? night : day;
	auto value = name;
	for (auto i = 0; !value.isEmpty() && i < 32; ++i) {
		value = palette.value(value);
		if (value.startsWith(u'#')) {
			auto ok = false;
			const auto rgb = value.mid(1, 6).toUInt(&ok, 16);
			if (!ok || (value.size() != 7 && value.size() != 9)) {
				break;
			}
			auto result = Ui::ColorFromSerialized(rgb);
			if (value.size() == 9) {
				result.setAlpha(value.right(2).toInt(&ok, 16));
			}
			return ok ? result : fallback;
		}
	}
	return fallback;
}

QString unread(int count) {
	return FormatUnreadCounter(count, false, true);
}

QColor contrastText(QColor background) {
	return (Ui::CountContrast(background, Qt::white)
			>= Ui::CountContrast(background, Qt::black))
		? Qt::white
		: Qt::black;
}

QIcon icon(const QString &name, QColor tint) {
	const auto key = u"szchat/icon/%1/%2"_q.arg(name, tint.name(QColor::HexArgb));
	auto result = QPixmap();
	if (!QPixmapCache::find(key, &result)) {
		const auto source = QImage(u":/szchat/%1.png"_q.arg(name));
		if (source.isNull()) {
			return {};
		}
		auto glyph = QImage(source.size(), QImage::Format_ARGB32_Premultiplied);
		glyph.fill(tint);
		glyph.setAlphaChannel(source.convertToFormat(QImage::Format_Grayscale8));
		result = QPixmap::fromImage(std::move(glyph));
		result.setDevicePixelRatio(3.);
		QPixmapCache::insert(key, result);
	}
	return QIcon(result);
}

QPixmap wallpaperLines(QColor ink, qreal ratio) {
	ratio = std::clamp(ratio, 1., 2.);
	auto result = QPixmap(QSize(720, 1480) * ratio);
	result.fill(Qt::transparent);
	auto svg = QSvgRenderer(u":/szchat/wallpaper.svgz"_q);
	auto p = QPainter(&result);
	svg.render(&p);
	p.setCompositionMode(QPainter::CompositionMode_SourceIn);
	p.fillRect(result.rect(), ink);
	p.end();
	result.setDevicePixelRatio(ratio);
	return result;
}

QPixmap wallpaper(bool dark, qreal dpr) {
	constexpr auto kWallpaperCacheKb = 48 * 1024;
	if (QPixmapCache::cacheLimit() < kWallpaperCacheKb) {
		QPixmapCache::setCacheLimit(kWallpaperCacheKb);
	}
	const auto ratio = std::clamp(dpr, 1., 2.);
	const auto key = u"szchat/wall/%1/%2"_q.arg(dark).arg(ratio);
	auto result = QPixmap();
	if (!QPixmapCache::find(key, &result)) {
		result = wallpaperLines(dark ? QColor(137, 188, 228, 25) : QColor(40, 108, 97, 33), ratio);
		result.setDevicePixelRatio(1.);
		const auto size = result.size();
		auto p = QPainter(&result);
		p.setCompositionMode(QPainter::CompositionMode_DestinationOver);
		auto gradient = QLinearGradient(0, 0, size.width(), 0);
		const auto base = dark ? QColor(14, 23, 32) : QColor(211, 233, 217);
		gradient.setColorAt(0., base);
		gradient.setColorAt(0.55, dark
			? QColor(18, 33, 47)
			: QColor(214, 232, 244));
		gradient.setColorAt(1., base);
		p.fillRect(result.rect(), gradient);
		p.end();
		result.setDevicePixelRatio(ratio);
		QPixmapCache::insert(key, result);
	}
	return result;
}

}
