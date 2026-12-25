#pragma once

#include <QtGui/QBrush>
#include <QtGui/QImage>
#include <QtWidgets/QWidget>
#include <functional>

class QPainter;

// What lies behind the messages of every chat: the usual colors, others, or a photo of the person’s own.
namespace ChatBackground {

struct Tone {
	QString key; // Empty for the usual one.
	QString name;
	// From one corner to the other.
	QRgb day[2], night[2];
};
[[nodiscard]] QList<Tone> tones();
[[nodiscard]] QBrush brush(const Tone &tone, bool dark, QSize size);

// The key of a tone, or “photo”.
[[nodiscard]] QString chosen();
[[nodiscard]] const QImage &photo();
// The same as it lies behind the chats: blurred, if the person wants that.
[[nodiscard]] QImage shown();
[[nodiscard]] QImage soft(const QImage &photo);
void setTone(const QString &key);
// Keeps a copy of its own, without the place and camera in it. False when that isn’t possible.
[[nodiscard]] bool setPhoto(const QImage &photo);
void paintPhoto(QPainter &p, const QImage &photo, QSize size, bool dark);

// The name of what is chosen now.
[[nodiscard]] QString title();
// A window of its own to choose in. `changed` runs once something else is kept.
void choose(QWidget *over, bool dark, std::function<void()> changed);

}
