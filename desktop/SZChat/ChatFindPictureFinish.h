#pragma once

#include <QtCore/QCoreApplication>
#include <QtCore/QRectF>
#include <QtGui/QImage>

#include <optional>

namespace ChatUi {

struct PictureColor {
	const char *name;
	QRgb color;
};
// Behind the icons, and behind symbols that were found. The words are what screen readers say.
inline constexpr PictureColor kPictureColors[] = {
	{ QT_TRANSLATE_NOOP("QObject", "Blue"), 0xFF2F74B5 }, { QT_TRANSLATE_NOOP("QObject", "Teal"), 0xFF1E786A },
	{ QT_TRANSLATE_NOOP("QObject", "Green"), 0xFF3F8440 }, { QT_TRANSLATE_NOOP("QObject", "Orange"), 0xFFB8601A },
	{ QT_TRANSLATE_NOOP("QObject", "Red"), 0xFFC04343 }, { QT_TRANSLATE_NOOP("QObject", "Pink"), 0xFFA8447F },
	{ QT_TRANSLATE_NOOP("QObject", "Purple"), 0xFF764F9D }, { QT_TRANSLATE_NOOP("QObject", "Gray"), 0xFF5D6773 },
};
inline constexpr QRgb kNight = 0xFF26313C;

// Makes a round picture of the one subject in `image`: cropped to it, and where the background is plain, on the color
// `ground` (without one: on the color it has). `subject` is in parts of the picture’s width and height, and only about right.
// A plain symbol in one color is drawn like the app’s own icons, in white.
[[nodiscard]] QImage finishPicture(const QImage &image, QRectF subject, std::optional<QRgb> ground, bool symbol);

// A logo is shown whole in the circle, on a ground that it stands out from. A photo stays as it is. Always square.
[[nodiscard]] QImage wholePicture(const QImage &image);

// One color all over, such as the small picture of a white logo on white.
[[nodiscard]] bool emptyPicture(const QImage &image);
// The same for two copies of a picture. The colors count too: the same logo in white is another picture.
[[nodiscard]] size_t pictureMark(const QImage &image);
// Small, for a model to look at. What shows through gets a ground that the rest stands out from.
[[nodiscard]] QByteArray pictureForModel(const QImage &image);

}
