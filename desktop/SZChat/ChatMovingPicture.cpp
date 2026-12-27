#include "ChatMovingPicture.h"

#include <QtCore/QBuffer>
#include <QtCore/QtEndian>
#include <QtGui/QColorSpace>
#include <QtGui/QImageReader>
#include <QtGui/QImageWriter>
#include <QtGui/QPainter>

#include <algorithm>
#include <array>
#include <cstring>
#include <limits>
#include <utility>

#ifdef Q_OS_MACOS
#include <CoreGraphics/CoreGraphics.h>
#include <ImageIO/ImageIO.h>
#endif

// Qt gives each picture of a GIF or a WebP as it is seen, but doesn’t know that a PNG can move, and it writes none that does. So a PNG
// is taken apart here, and a WebP or GIF is put together from pictures that were written one by one.
namespace ChatMoving {
namespace {

constexpr auto kUsual = 100; // Milliseconds. As every browser does: hardly any time given means the usual pace.
constexpr auto kMostPixels = qint64(16'000'000);
constexpr auto kMostPictures = 5000; // It ends there. A small file can claim millions.
constexpr auto kMostShared = 1024 * 1024;

int byteAt(const QByteArray &from, qsizetype at) {
	return at >= 0 && at < from.size() ? uchar(from[at]) : 0;
}

quint32 bigAt(const QByteArray &from, qsizetype at) {
	return at >= 0 && at + 4 <= from.size() ? qFromBigEndian<quint32>(from.constData() + at) : 0;
}

int bigTwoAt(const QByteArray &from, qsizetype at) {
	return byteAt(from, at) << 8 | byteAt(from, at + 1);
}

quint32 lowAt(const QByteArray &from, qsizetype at) {
	return at >= 0 && at + 4 <= from.size() ? qFromLittleEndian<quint32>(from.constData() + at) : 0;
}

void low(QByteArray &to, quint32 value, int bytes) {
	for (auto i = 0; i < bytes; ++i) to.append(char(value >> (8 * i) & 0xFF));
}

void big(QByteArray &to, quint32 value) {
	for (auto i = 3; i >= 0; --i) to.append(char(value >> (8 * i) & 0xFF));
}

// Of a WebP.
void piece(QByteArray &to, const char *name, const QByteArray &content) {
	to.append(name, 4);
	low(to, quint32(content.size()), 4);
	to.append(content);
	if (content.size() % 2) to.append('\0');
}

QByteArray kindOf(const QByteArray &bytes) {
	return bytes.startsWith("GIF8") ? "gif"
		: bytes.startsWith("RIFF") && bytes.mid(8, 4) == "WEBP" ? "webp"
		: bytes.startsWith("\x89PNG\r\n\x1a\n") ? "png"
		: "";
}

// The pieces of a PNG: name, where the content begins, how long it is.
template <typename Callback>
void eachPiece(const QByteArray &from, Callback &&callback) {
	for (auto at = qsizetype(8); at + 12 <= from.size();) {
		const auto size = qsizetype(bigAt(from, at));
		if (at + 12 + size > from.size() || !callback(from.mid(at + 4, 4), at + 8, size)) break;
		at += 12 + size;
	}
}

quint32 checksum(const QByteArray &of) {
	static const auto table = [] {
		auto result = std::array<quint32, 256>();
		for (auto i = quint32(0); i < 256; ++i) {
			auto value = i;
			for (auto bit = 0; bit < 8; ++bit) value = value & 1 ? 0xEDB88320u ^ value >> 1 : value >> 1;
			result[i] = value;
		}
		return result;
	}();
	auto result = 0xFFFFFFFFu;
	for (const auto c : of) result = table[(result ^ uchar(c)) & 0xFF] ^ result >> 8;
	return ~result;
}

// Each picture as it is seen, with how long. The callback says whether to go on.
using Each = std::function<bool(const QImage &, int ms)>;

struct PngPart {
	QRect place;
	int ms = 0, after = 0;
	bool over = false; // Else it takes the place of what was there, also where it is clear.
	QByteArray data;
};

QList<PngPart> pngParts(const QByteArray &from, QByteArray *head = nullptr, QByteArray *shared = nullptr) {
	auto result = QList<PngPart>();
	static const auto kept = QByteArrayList{ "PLTE", "tRNS", "gAMA", "cHRM", "sRGB", "iCCP", "sBIT" };
	eachPiece(from, [&](const QByteArray &name, qsizetype at, qsizetype size) {
		if (name == "IHDR" && head) {
			*head = from.mid(at, size);
		} else if (kept.contains(name) && shared) {
			// It goes into every picture anew.
			if (size < kMostShared - shared->size()) shared->append(from.mid(at - 8, size + 12));
		} else if (name == "fcTL" && size >= 26) {
			if (result.size() == kMostPictures) return false;
			auto part = PngPart();
			part.place = QRect(int(bigAt(from, at + 12)), int(bigAt(from, at + 16)), int(bigAt(from, at + 4)), int(bigAt(from, at + 8)));
			const auto unit = bigTwoAt(from, at + 22);
			part.ms = bigTwoAt(from, at + 20) * 1000 / (unit ? unit : 100);
			part.after = byteAt(from, at + 24);
			part.over = byteAt(from, at + 25) == 1;
			result.append(part);
		} else if (name == "IDAT" && !result.isEmpty()) {
			// Before the first control it is the picture for those who show none of the moving ones.
			result.last().data.append(from.constData() + at, size);
		} else if (name == "fdAT" && !result.isEmpty() && size > 4) {
			result.last().data.append(from.constData() + at + 4, size - 4);
		}
		return true;
	});
	return result;
}

void eachOfPng(const QByteArray &from, const Each &next) {
	auto head = QByteArray(), shared = QByteArray();
	const auto parts = pngParts(from, &head, &shared);
	if (head.size() < 13) return;
	auto whole = QImage(QSize(int(bigAt(head, 0)), int(bigAt(head, 4))), QImage::Format_ARGB32_Premultiplied);
	if (whole.isNull()) return;
	whole.fill(Qt::transparent);
	auto before = QImage();
	for (const auto &part : parts) {
		auto file = from.left(8);
		const auto piece = [&](const QByteArray &named) {
			big(file, quint32(named.size() - 4));
			file.append(named);
			big(file, checksum(named));
		};
		auto own = QByteArray();
		big(own, quint32(part.place.width()));
		big(own, quint32(part.place.height()));
		piece("IHDR" + own + head.mid(8));
		file.append(shared);
		piece("IDAT" + part.data);
		piece("IEND");
		if (part.after == 2) before = whole.copy();
		if (whole.rect().contains(part.place)) {
			// One that is broken leaves what was there.
			if (const auto picture = QImage::fromData(file, "PNG"); !picture.isNull()) {
				auto p = QPainter(&whole);
				if (!part.over) p.setCompositionMode(QPainter::CompositionMode_Source);
				p.drawImage(part.place.topLeft(), picture);
			}
		}
		if (!next(whole, part.ms <= 10 ? kUsual : part.ms)) return;
		if (part.after == 1) {
			auto p = QPainter(&whole);
			p.setCompositionMode(QPainter::CompositionMode_Clear);
			p.fillRect(part.place, Qt::transparent);
		} else if (part.after == 2) {
			whole = before;
		}
	}
}

void each(const QByteArray &from, const QByteArray &form, const Each &next) {
	if (form == "png") return eachOfPng(from, next);
	auto buffer = QBuffer();
	buffer.setData(from);
	if (!buffer.open(QIODevice::ReadOnly)) return;
	auto reader = QImageReader(&buffer, form);
	auto picture = QImage();
	// Of a file that breaks off, what is there.
	while (reader.read(&picture)) {
		const auto ms = reader.nextImageDelay();
		if (!next(picture, ms <= 10 ? kUsual : ms)) return;
	}
}

// How small it is made: its longest side, the quality of each picture, and how long each is seen at least, in milliseconds.
struct Step {
	int side = 0, quality = 0, least = 0;
};
constexpr auto kSteps = std::array{ Step{ 512, 80, 33 }, Step{ 512, 65, 50 }, Step{ 448, 60, 50 }, Step{ 400, 55, 66 }, Step{ 352, 50, 66 },
	Step{ 320, 45, 80 }, Step{ 272, 45, 100 }, Step{ 224, 40, 100 }, Step{ 176, 40, 125 }, Step{ 144, 35, 160 } };

// About how large a step makes it, against the others.
double weight(const Step &step, QSize size, int usual, bool gif) {
	const auto side = double(std::min(step.side, std::max(size.width(), size.height())));
	return side * side * (gif ? 1 : step.quality + 20) / std::max(step.least, usual);
}

bool clearAnywhere(const QImage &picture) {
	if (!picture.hasAlphaChannel()) return false;
	for (auto y = 0; y < picture.height(); ++y) {
		const auto line = reinterpret_cast<const QRgb*>(picture.constScanLine(y));
		if (std::any_of(line, line + picture.width(), [](QRgb one) { return qAlpha(one) != 255; })) return true;
	}
	return false;
}

// Where these two of one size differ. Empty if nowhere.
QRect changed(const QImage &a, const QImage &b) {
	const auto line = [](const QImage &of, int y) { return reinterpret_cast<const QRgb*>(of.constScanLine(y)); };
	const auto width = b.width();
	auto top = -1, bottom = -1, left = width, right = -1;
	for (auto y = 0; y < b.height(); ++y) {
		const auto was = line(a, y), now = line(b, y);
		if (!std::memcmp(was, now, size_t(width) * sizeof(QRgb))) continue;
		if (top < 0) top = y;
		bottom = y;
		for (auto x = 0; x < left; ++x) if (was[x] != now[x]) left = x;
		for (auto x = width - 1; x > right; --x) if (was[x] != now[x]) right = x;
	}
	// A part of a WebP can only begin at an even place.
	return top < 0 ? QRect() : QRect(QPoint(left & ~1, top & ~1), QPoint(right, bottom));
}

// Puts a moving picture together from single ones. Of each only the part that changed.
class Made {
public:
	Made(QSize from, const Step &step, const Writer &by, int most) : _step(step), _by(by), _gif(by.form == "gif"), _most(most)
	, _size(std::max(from.width(), from.height()) <= step.side ? from : from.scaled(step.side, step.side, Qt::KeepAspectRatio).expandedTo({ 1, 1 })) {
	}

	void add(const QImage &picture, int ms) {
		if (_full || _failed) return;
		// One that comes before the last was seen long enough is left out.
		if (!_waiting.isNull() && _time < _step.least) {
			_time += ms;
			return;
		}
		auto plain = picture;
		if (plain.colorSpace().isValid() && plain.colorSpace() != QColorSpace(QColorSpace::SRgb)) plain.convertToColorSpace(QColorSpace::SRgb);
		plain.setColorSpace({});
		const auto clear = plain.hasAlphaChannel();
		plain = plain.convertToFormat(clear ? QImage::Format_ARGB32_Premultiplied : QImage::Format_RGB32);
		if (plain.size() != _size) plain = plain.scaled(_size, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
		const auto small = plain.convertToFormat(QImage::Format_ARGB32);
		auto part = _shown.isNull() ? small.rect() : changed(_shown, small);
		if (part.isEmpty()) {
			_time += ms;
			return;
		}
		write();
		_shown = _waiting = small;
		_part = part;
		_time = ms;
	}

	[[nodiscard]] int size() const {
		return int(_body.size()) + 800; // The head, with a palette.
	}
	[[nodiscard]] bool full() const {
		return _full;
	}
	[[nodiscard]] bool failed() const {
		return _failed;
	}

	QByteArray done() {
		write();
		if (_failed || _body.isEmpty()) return {};
		auto result = QByteArray();
		if (_gif) {
			result.append("GIF89a");
			low(result, quint32(_size.width()), 2);
			low(result, quint32(_size.height()), 2);
			low(result, 0, 3);
			result.append("\x21\xFF\x0BNETSCAPE2.0\x03\x01", 16);
			low(result, 0, 3); // For ever.
			return result + _body + '\x3B';
		}
		auto inside = QByteArray("WEBP");
		auto head = QByteArray();
		low(head, 0x12, 4); // Moves, and may be clear.
		low(head, quint32(_size.width() - 1), 3);
		low(head, quint32(_size.height() - 1), 3);
		piece(inside, "VP8X", head);
		piece(inside, "ANIM", QByteArray(6, '\0'));
		inside.append(_body);
		result.append("RIFF");
		low(result, quint32(inside.size()), 4);
		return result + inside;
	}

private:
	void write() {
		// Only what changed is written. After one that is left out, that would be wrong.
		if (_waiting.isNull() || _failed || _full) return;
		const auto picture = std::exchange(_waiting, QImage());
		// Where a GIF is clear, what was there before shows. So one that is clear anywhere begins anew each time.
		const auto anew = _gif && (_clear || clearAnywhere(picture));
		if (anew && !_clear && !_body.isEmpty()) _restart = true;
		_clear = anew;
		const auto part = anew ? picture.rect() : _part;
		const auto still = _by.still(picture.copy(part), _step.quality);
		const auto one = _gif ? ofGif(still, part, anew) : ofWebp(still, part);
		if (one.isEmpty()) _failed = true;
		else if (qint64(size()) + one.size() > _most) _full = true;
		else _body.append(one);
	}

	QByteArray ofWebp(const QByteArray &still, const QRect &part) const {
		auto content = QByteArray();
		low(content, quint32(part.x() / 2), 3);
		low(content, quint32(part.y() / 2), 3);
		low(content, quint32(part.width() - 1), 3);
		low(content, quint32(part.height() - 1), 3);
		low(content, quint32(std::clamp(_time, 20, 0xFFFFFF)), 3);
		content.append('\x02'); // In the place of what was there.
		const auto head = content.size();
		for (auto at = qsizetype(12); at + 8 <= still.size();) {
			const auto name = still.mid(at, 4);
			const auto size = qsizetype(lowAt(still, at + 4));
			if (at + 8 + size > still.size()) break;
			if (name == "ALPH" || name == "VP8 " || name == "VP8L") piece(content, name.constData(), still.mid(at + 8, size));
			at += 8 + size + size % 2;
		}
		if (content.size() == head) return {};
		auto result = QByteArray();
		piece(result, "ANMF", content);
		return result;
	}

	// The palette, the clear color and the content of a GIF with one picture.
	QByteArray ofGif(const QByteArray &still, const QRect &part, bool anew) {
		if (!still.startsWith("GIF8")) return {};
		const auto flags = byteAt(still, 10);
		const auto shared = flags & 0x80 ? 3 << ((flags & 7) + 1) : 0;
		auto palette = still.mid(13, shared);
		auto depth = flags & 7;
		auto clear = -1;
		for (auto at = qsizetype(13) + shared; at < still.size();) {
			if (byteAt(still, at) == 0x21) {
				if (byteAt(still, at + 1) == 0xF9 && byteAt(still, at + 3) & 1) clear = byteAt(still, at + 6);
				at += 2;
				while (byteAt(still, at)) at += byteAt(still, at) + 1;
				++at;
				continue;
			}
			if (byteAt(still, at) != 0x2C) return {};
			const auto own = byteAt(still, at + 9);
			at += 10;
			if (own & 0x80) {
				depth = own & 7;
				palette = still.mid(at, 3 << (depth + 1));
				at += palette.size();
			}
			const auto start = at++;
			while (byteAt(still, at)) at += byteAt(still, at) + 1;
			++at;
			if (at > still.size() || palette.isEmpty()) return {};
			// In hundredths of a second. What is lost by one is given to the next, so that it keeps its speed.
			const auto time = _time + _left;
			const auto hundredths = std::clamp(qRound(time / 10.), 2, 0xFFFF);
			_left = std::clamp(time - 10 * hundredths, -1000, 1000);
			auto result = QByteArray("\x21\xF9\x04", 3);
			result.append(char((anew ? 2 : 1) << 2 | (clear >= 0 ? 1 : 0)));
			low(result, quint32(hundredths), 2);
			low(result, quint32(std::max(clear, 0)), 1);
			result.append('\0');
			result.append('\x2C');
			low(result, quint32(part.x()), 2);
			low(result, quint32(part.y()), 2);
			low(result, quint32(part.width()), 2);
			low(result, quint32(part.height()), 2);
			result.append(char(0x80 | (own & 0x40) | depth));
			return result + palette + still.mid(start, at - start);
		}
		return {};
	}

public:
	// A GIF that turned out to be clear somewhere only later: its first pictures have to be written differently.
	[[nodiscard]] bool restart() const {
		return _restart;
	}
	void beginClear() {
		_clear = true;
	}

private:
	const Step _step;
	const Writer &_by;
	const bool _gif = false;
	const int _most = 0;
	const QSize _size;
	QByteArray _body;
	QImage _shown, _waiting;
	QRect _part;
	int _time = 0, _left = 0;
	bool _full = false, _failed = false, _clear = false, _restart = false;

};

#ifdef Q_OS_MACOS
QByteArray systemGif(const QImage &picture, int) {
	const auto source = picture.convertToFormat(QImage::Format_ARGB32_Premultiplied);
	const auto space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
	const auto context = CGBitmapContextCreate(const_cast<uchar*>(source.constBits()), size_t(source.width()), size_t(source.height()), 8,
		size_t(source.bytesPerLine()), space, uint32_t(clearAnywhere(source) ? kCGImageAlphaPremultipliedFirst : kCGImageAlphaNoneSkipFirst)
			| uint32_t(kCGBitmapByteOrder32Host));
	CGColorSpaceRelease(space);
	const auto image = context ? CGBitmapContextCreateImage(context) : nullptr;
	if (context) CGContextRelease(context);
	if (!image) return {};
	const auto data = CFDataCreateMutable(nullptr, 0);
	auto result = QByteArray();
	if (const auto to = CGImageDestinationCreateWithData(data, CFSTR("com.compuserve.gif"), 1, nullptr)) {
		CGImageDestinationAddImage(to, image, nullptr);
		if (CGImageDestinationFinalize(to)) result = QByteArray::fromCFData(data);
		CFRelease(to);
	}
	CFRelease(data);
	CGImageRelease(image);
	return result;
}
#endif

}

QByteArray withoutNotes(const QByteArray &bytes) {
	if (kindOf(bytes) != "webp") return {};
	auto inside = QByteArray("WEBP");
	auto found = false;
	for (auto at = qsizetype(12); at + 8 <= bytes.size();) {
		const auto name = bytes.mid(at, 4);
		const auto size = qsizetype(lowAt(bytes, at + 4));
		// Of a file that breaks off, what is there.
		auto content = bytes.mid(at + 8, size);
		at += 8 + size + size % 2;
		if (name == "EXIF" || name == "XMP ") {
			found = true;
			continue;
		}
		// Its first byte says what there is.
		if (name == "VP8X" && !content.isEmpty()) content[0] = char(content[0] & ~0x0C);
		piece(inside, name.constData(), content);
	}
	if (!found) return {};
	auto result = QByteArray("RIFF");
	low(result, quint32(inside.size()), 4);
	return result + inside;
}

Facts facts(const QByteArray &bytes) {
	auto result = Facts();
	result.form = kindOf(bytes);
	auto buffer = QBuffer();
	buffer.setData(bytes);
	if (!buffer.open(QIODevice::ReadOnly)) return result;
	auto reader = QImageReader(&buffer, result.form);
	result.size = reader.size();
	result.count = result.form == "png" ? std::max(1, int(pngParts(bytes).size())) : result.form.isEmpty() ? 1 : std::max(1, reader.imageCount());
	return result;
}

Writer writer() {
	static const auto webp = QImageWriter::supportedImageFormats().contains("webp");
	if (webp) return { "webp", [](const QImage &picture, int quality) {
		auto result = QByteArray();
		auto buffer = QBuffer(&result);
		buffer.open(QIODevice::WriteOnly);
		auto to = QImageWriter(&buffer, "webp");
		to.setQuality(quality);
		return to.write(picture) ? result : QByteArray();
	} };
#ifdef Q_OS_MACOS
	return { "gif", systemGif };
#else
	return {};
#endif
}

QByteArray smaller(const QByteArray &bytes, int most, const std::function<bool()> &going, const Writer &by) {
	const auto about = facts(bytes);
	const auto &size = about.size;
	if (!by.still || about.count < 2 || size.isEmpty() || size.width() > 8192 || size.height() > 8192
		|| qint64(size.width()) * size.height() > kMostPixels) return {};
	const auto gif = by.form == "gif";
	auto clear = false;
	for (auto at = size_t(0);;) {
		const auto &step = kSteps[at];
		const auto last = at + 1 == kSteps.size();
		auto made = Made(size, step, by, last ? most : std::numeric_limits<int>::max() / 2);
		if (clear) made.beginClear();
		auto seen = 0;
		auto time = qint64(0);
		auto stopped = false;
		each(bytes, about.form, [&](const QImage &picture, int ms) {
			if (!going()) {
				stopped = true;
				return false;
			}
			made.add(picture, ms);
			++seen;
			time += ms;
			// As soon as it is clear that it doesn’t fit.
			return seen < kMostPictures && !made.failed() && !made.restart() && !made.full() && made.size() <= most;
		});
		if (stopped || !seen) return {};
		const auto file = made.done();
		if (made.restart() && !clear) {
			clear = true;
			continue;
		}
		if (made.failed() || file.isEmpty()) return {};
		if (file.size() <= most) return file;
		if (last) return {};
		// How large it would be as a whole, and the first step at which that fits. One further at least.
		const auto usual = int(time / seen);
		const auto whole = double(file.size()) * std::clamp(about.count, seen, kMostPictures) / seen;
		for (++at; at + 1 < kSteps.size(); ++at) {
			if (whole * weight(kSteps[at], size, usual, gif) / weight(step, size, usual, gif) <= most * .95) break;
		}
	}
}

}
