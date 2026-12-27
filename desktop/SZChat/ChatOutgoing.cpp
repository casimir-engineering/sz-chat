#include "ChatOutgoing.h"

#include "ChatMovingPicture.h"
#include "ChatPreview.h"
#include "ChatStyle.h"

#include <QtCore/QBuffer>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QRegularExpression>
#include <QtCore/QStandardPaths>
#include <QtCore/QtEndian>
#include <QtGui/QImageWriter>

#include <algorithm>

using namespace ChatUi;

namespace ChatOutgoing {
namespace {

constexpr auto kLongestSide = 2560;
constexpr auto kQuality = 82;
constexpr auto kWholeSide = 1 << 15;
constexpr auto kBestQuality = 95;
constexpr auto kSmallPng = 1024 * 1024;
constexpr auto kMostBytes = 200 * 1024 * 1024;

enum class Form { Other, Gif, Jpeg, Png, Webp, Heic };

Form formOf(const QByteArray &bytes) {
	if (bytes.startsWith("\xff\xd8\xff")) return Form::Jpeg;
	if (bytes.startsWith("GIF8")) return Form::Gif;
	if (bytes.startsWith("\x89PNG\r\n\x1a\n")) return Form::Png;
	if (bytes.startsWith("RIFF") && bytes.mid(8, 4) == "WEBP") return Form::Webp;
	const auto brand = bytes.mid(8, 4);
	return bytes.mid(4, 4) == "ftyp" && (brand == "heic" || brand == "heix" || brand == "heim" || brand == "heis" || brand == "mif1")
		? Form::Heic : Form::Other;
}

int number(const QByteArray &bytes, qsizetype at, bool big) {
	const auto from = bytes.constData() + at;
	return big ? qFromBigEndian<quint16>(from) : qFromLittleEndian<quint16>(from);
}

// How a photo has to be turned, from the notes of the camera. 1: not at all.
int turnOf(const QByteArray &exif) {
	const auto notes = exif.startsWith(QByteArray("Exif\0\0", 6)) ? exif.mid(6) : exif;
	if (notes.size() < 10) return 1;
	const auto big = notes.startsWith("MM");
	const auto start = qint64(big ? qFromBigEndian<quint32>(notes.constData() + 4) : qFromLittleEndian<quint32>(notes.constData() + 4));
	if (start + 2 > notes.size()) return 1;
	const auto count = number(notes, start, big);
	for (auto i = 0; i < count && start + 2 + 12 * (i + 1) <= notes.size(); ++i) {
		const auto at = start + 2 + 12 * i;
		if (number(notes, at, big) != 0x0112) continue;
		const auto turn = number(notes, at + 8, big);
		return turn >= 1 && turn <= 8 ? turn : 1;
	}
	return 1;
}

// Notes that say only this.
QByteArray turnNote(int turn) {
	auto result = QByteArray("\xff\xe1\x00\x22" "Exif\0\0" "MM\0\x2a\0\0\0\x08" "\0\x01" "\x01\x12\0\x03\0\0\0\x01\0", 29);
	result.append(char(turn));
	return result + QByteArray(6, '\0');
}

// Without the notes of the camera and of programs, such as where it was taken, and without what stands behind the picture.
// Empty if the file is not as it should be.
QByteArray plainJpeg(const QByteArray &from) {
	const auto byte = [&](qsizetype at) { return uchar(from[at]); };
	auto start = from.left(2), rest = QByteArray();
	auto turn = 1;
	auto at = qsizetype(2);
	while (at + 2 <= from.size()) {
		if (byte(at) != 0xFF) return {};
		const auto mark = byte(at + 1);
		if (mark == 0xFF) {
			++at;
			continue;
		}
		if (mark == 0xD9) return start + (turn == 1 ? QByteArray() : turnNote(turn)) + rest + from.mid(at, 2);
		if (at + 4 > from.size()) return {};
		const auto size = 2 + qsizetype(number(from, at + 2, true));
		if (size < 4 || at + size > from.size()) return {};
		const auto part = from.mid(at, size);
		at += size;
		if (mark == 0xE1 && part.mid(4).startsWith("Exif")) turn = turnOf(part.mid(4));
		const auto colors = mark == 0xE2 && part.mid(4).startsWith("ICC_PROFILE");
		if (mark == 0xE0 && rest.isEmpty()) start += part;
		// 0xEE says how the colors are stored.
		else if (((mark < 0xE1 || mark > 0xEF) && mark != 0xFE) || colors || mark == 0xEE) rest += part;
		if (mark != 0xDA) continue;
		const auto picture = at;
		while (at + 2 <= from.size() && (byte(at) != 0xFF || byte(at + 1) == 0 || (byte(at + 1) >= 0xD0 && byte(at + 1) <= 0xD7))) ++at;
		rest += from.mid(picture, at - picture);
	}
	return {};
}

// The same for a PNG or WebP.
int turnIn(const QByteArray &from, Form form) {
	const auto png = form == Form::Png;
	for (auto at = qsizetype(png ? 8 : 12); at + 8 <= from.size();) {
		const auto start = from.constData() + at;
		const auto size = qsizetype(png ? qFromBigEndian<quint32>(start) : qFromLittleEndian<quint32>(start + 4));
		const auto name = from.mid(at + (png ? 4 : 0), 4);
		if (name == "eXIf" || name == "EXIF") return turnOf(from.mid(at + 8, size));
		at += 8 + size + (png ? 4 : size % 2);
	}
	return 1;
}

QByteArray plainPng(const QByteArray &from) {
	auto result = from.left(8);
	for (auto at = qsizetype(8); at + 12 <= from.size();) {
		const auto size = 12 + qsizetype(qFromBigEndian<quint32>(from.constData() + at));
		if (at + size > from.size()) return {};
		const auto name = from.mid(at + 4, 4);
		if (name != "eXIf" && name != "tEXt" && name != "zTXt" && name != "iTXt" && name != "tIME") result += from.mid(at, size);
		at += size;
		if (name == "IEND") return result;
	}
	return {};
}

// Without the place where it was taken: that is overwritten where it stands, so that nothing else in the file moves.
bool forgetPlace(QByteArray &file, qsizetype start) {
	const auto big = file.mid(start, 2) == "MM";
	const auto two = [&](qint64 at) { return number(file, start + at, big); };
	const auto four = [&](qint64 at) {
		const auto from = file.constData() + start + at;
		return qint64(big ? qFromBigEndian<quint32>(from) : qFromLittleEndian<quint32>(from));
	};
	const auto fits = [&](qint64 at, qint64 size) { return size <= file.size() && start + at + size <= file.size(); };
	const auto entries = [&](qint64 at) { return fits(at, 2) && fits(at + 2, 12 * two(at)) ? two(at) : -1; };
	const auto wipe = [&](qint64 at, qint64 size) { std::fill_n(file.data() + start + at, size, char(0)); };
	if (!fits(0, 8)) return false;
	const auto first = four(4);
	const auto count = entries(first);
	if (count < 0) return false;
	for (auto i = 0; i < count; ++i) {
		const auto at = first + 2 + 12 * i;
		if (two(at) != 0x8825) continue;
		const auto place = four(at + 8);
		const auto parts = entries(place);
		if (parts < 0) return false;
		for (auto j = 0; j < parts; ++j) {
			static constexpr qint64 sizes[] = { 1, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8 };
			const auto part = place + 2 + 12 * j;
			const auto size = sizes[std::min(two(part + 2), 12)] * four(part + 4);
			if (size > 4 && !fits(four(part + 8), size)) return false;
			if (size > 4) wipe(four(part + 8), size);
		}
		wipe(place, 2 + 12 * parts);
	}
	return true;
}

QByteArray plainHeic(QByteArray file) {
	auto known = false, found = false;
	for (auto at = file.indexOf("Exif"); at >= 0; at = file.indexOf("Exif", at + 4)) {
		found = true;
		const auto start = file.mid(at + 4, 6);
		if (start != QByteArray("\0\0MM\0\x2a", 6) && start != QByteArray("\0\0II\x2a\0", 6)) continue;
		if (!forgetPlace(file, at + 6)) return {};
		known = true;
	}
	if (found && !known) return {};
	for (auto at = file.indexOf("<x:xmpmeta"); at >= 0; at = file.indexOf("<x:xmpmeta", at + 1)) {
		const auto end = file.indexOf("</x:xmpmeta>", at);
		if (end < 0) return {};
		std::fill(file.data() + at, file.data() + end + 12, ' ');
	}
	return file;
}

bool seeThrough(const QImage &image) {
	if (!image.hasAlphaChannel()) return false;
	const auto plain = image.convertToFormat(QImage::Format_ARGB32_Premultiplied);
	for (auto y = 0; y < plain.height(); ++y) {
		const auto line = reinterpret_cast<const QRgb*>(plain.constScanLine(y));
		for (auto x = 0; x < plain.width(); ++x) if (qAlpha(line[x]) < 255) return true;
	}
	return false;
}

QString home() {
#ifdef SZCHAT_LOCAL_ONLY
	const auto app = u"/SZChat-Local/Friends/Outgoing"_q;
#else
	const auto app = u"/SZChat/Friends/Outgoing"_q;
#endif
	return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + app;
}

QByteArray asPng(const QImage &image) {
	auto result = QByteArray();
	auto buffer = QBuffer(&result);
	return buffer.open(QIODevice::WriteOnly) && image.save(&buffer, "PNG") ? result : QByteArray();
}

QByteArray asJpeg(const QImage &image, int quality = kQuality) {
	auto result = QByteArray();
	auto buffer = QBuffer(&result);
	if (!buffer.open(QIODevice::WriteOnly)) return {};
	auto writer = QImageWriter(&buffer, "jpeg");
	writer.setQuality(quality);
	writer.setOptimizedWrite(true);
	return writer.write(image.convertToFormat(QImage::Format_RGB32)) ? result : QByteArray();
}

}

bool isPhoto(const QString &path) {
	auto file = QFile(path);
	if (!file.open(QIODevice::ReadOnly)) return false;
	const auto start = file.read(32);
	const auto form = formOf(start);
	const auto moves = form == Form::Webp && start.size() > 20 && start.mid(12, 4) == "VP8X" && (start[20] & 2);
	return form != Form::Other && form != Form::Gif && !moves && (form != Form::Png || file.size() > kSmallPng);
}

void forget(const File &copy) {
	if (copy.path.startsWith(home() + u'/')) QDir(QFileInfo(copy.path).absolutePath()).removeRecursively();
}

File ready(const File &file, bool original) {
	auto source = QFile(file.path);
	if (!source.open(QIODevice::ReadOnly) || source.size() > kMostBytes) return file;
	const auto bytes = source.readAll();
	const auto form = formOf(bytes);
	if (form == Form::Other) return file;
	const auto keep = [&](const QByteArray &content, const QString &ending, const QString &name) {
		const auto only = QFileDevice::ReadOwner | QFileDevice::WriteOwner;
		const auto folder = home() + u'/' + token();
		if (!QDir().mkpath(folder)) return file;
		QFile::setPermissions(home(), only | QFileDevice::ExeOwner);
		const auto copy = File{ folder + u"/Photo."_q + ending, name };
		auto to = QFile(copy.path);
		if (to.open(QIODevice::WriteOnly) && to.setPermissions(only) && to.write(content) == content.size() && to.flush()) return copy;
		to.close();
		forget(copy);
		return file;
	};
	const auto same = [&](const QByteArray &content) {
		return keep(content, QFileInfo(file.path).suffix().toLower(), file.name);
	};
	// By its name the other side knows a sticker.
	static const auto sticker = QRegularExpression(u"^sticker-\\d+x\\d+\\.\\w+$"_q);
	const auto moves = form == Form::Gif || (form != Form::Jpeg && form != Form::Heic && ChatMoving::facts(bytes).count > 1);
	if (moves || sticker.match(file.name).hasMatch()) return same(bytes);
	const auto plain = form == Form::Jpeg ? plainJpeg(bytes) : form == Form::Png ? plainPng(bytes) : form == Form::Heic ? plainHeic(bytes)
		: [&] { const auto less = ChatMoving::withoutNotes(bytes); return less.isEmpty() ? bytes : less; }();
	auto small = QByteArray();
	// Without its notes nobody would know anymore which side of it is up, so it is turned before.
	const auto turned = (form == Form::Png || form == Form::Webp) && turnIn(bytes, form) != 1;
	if (original && !turned && !plain.isEmpty()) return same(plain);
	if (original || form != Form::Png || bytes.size() > kSmallPng || turned) {
		const auto image = ChatPreview::chosen(file.path, original ? kWholeSide : kLongestSide);
		if (!image.isNull() && !seeThrough(image)) small = asJpeg(image, original ? kBestQuality : kQuality);
		else if (const auto clear = turned ? asPng(image) : QByteArray(); !clear.isEmpty()) {
			return keep(clear, u"png"_q, QFileInfo(file.name).completeBaseName() + u".png"_q);
		}
	}
	// Not everybody can open a HEIC, so its copy goes out also where that saves little.
	if (!small.isEmpty() && (form == Form::Heic || turned || plain.isEmpty() || small.size() * 3 <= bytes.size() * 2)) {
		return keep(small, u"jpg"_q, QFileInfo(file.name).completeBaseName() + u".jpg"_q);
	}
	return same(plain.isEmpty() ? bytes : plain);
}

}
