#pragma once

#include <QtCore/QByteArray>
#include <QtGui/QImage>

#include <functional>

// Pictures that move: GIF, WebP and PNG.
namespace ChatMoving {

inline constexpr auto kLongestSide = 512;

// What a picture is, read in the file and never from its name.
struct Facts {
	QByteArray form; // “gif”, “webp”, “png”, or empty for another one.
	QSize size; // Empty where Qt can’t tell.
	int count = 1; // How many pictures it has.
};
[[nodiscard]] Facts facts(const QByteArray &bytes);

// A WebP without what a camera or a program wrote into it besides the picture, such as where it was taken. Empty if there is
// nothing of that.
[[nodiscard]] QByteArray withoutNotes(const QByteArray &bytes);

// One picture as a file: a WebP, or a GIF where nothing here writes that. Empty if it can’t.
struct Writer {
	QByteArray form;
	std::function<QByteArray(const QImage &, int quality)> still;
};
[[nodiscard]] Writer writer();

// The same moving picture in at most `most` bytes: smaller, and with fewer pictures a second, as far as it has to be. A very long
// one ends earlier. Empty if it can’t be, or once `going` says no.
[[nodiscard]] QByteArray smaller(const QByteArray &bytes, int most, const std::function<bool()> &going, const Writer &by = writer());

}
