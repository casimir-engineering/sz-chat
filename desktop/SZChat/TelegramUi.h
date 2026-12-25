#pragma once

#include <QColor>
#include <QIcon>
#include <QPixmap>
#include <QString>

namespace TelegramUi {

// Only its drawings, with nothing behind them.
[[nodiscard]] QPixmap wallpaperLines(QColor ink, qreal ratio);
[[nodiscard]] QPixmap wallpaper(bool dark, qreal dpr = 1.);
[[nodiscard]] QColor color(bool dark, const QString &name, QColor fallback);
[[nodiscard]] QString unread(int count);
[[nodiscard]] QColor contrastText(QColor background);
[[nodiscard]] QIcon icon(const QString &name, QColor tint);

[[nodiscard]] bool sunsetAt(qint64 ms, double latitude, double longitude);
[[nodiscard]] bool sunsetDark();
[[nodiscard]] QString sunsetCity();
[[nodiscard]] bool motionEnabled();
void slide(QWidget *surface, const QPixmap &before, bool back = false);
}
