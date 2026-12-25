#include "ChatFindPictureFinish.h"

#include <QtCore/QBuffer>
#include <QtCore/QHash>
#include <QtCore/QList>
#include <QtGui/QPainter>

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

namespace ChatUi {
namespace {

constexpr auto kSide = 512;
constexpr auto kForModel = 320;
constexpr auto kIconShare = .5; // Of the circle, as in the app’s own icons.
constexpr auto kWhite = QRgb(0xFFFFFFFF);
constexpr auto kTurn = 6.283185307179586;

using Points = std::vector<QRgb>;

// How far apart two colors are, 0 to 255.
int apart(QRgb a, QRgb b) {
	return std::max({ std::abs(qRed(a) - qRed(b)), std::abs(qGreen(a) - qGreen(b)), std::abs(qBlue(a) - qBlue(b)) });
}

double luminance(QRgb color) {
	static const auto parts = [] {
		auto result = std::array<double, 256>();
		for (auto i = 0; i != 256; ++i) {
			const auto part = i / 255.;
			result[i] = part <= .04045 ? part / 12.92 : std::pow((part + .055) / 1.055, 2.4);
		}
		return result;
	}();
	return .2126 * parts[qRed(color)] + .7152 * parts[qGreen(color)] + .0722 * parts[qBlue(color)];
}

double contrast(QRgb a, QRgb b) {
	const auto x = luminance(a), y = luminance(b);
	return (std::max(x, y) + .05) / (std::min(x, y) + .05);
}

Points pointsOf(const QImage &image) {
	const auto plain = image.convertToFormat(QImage::Format_ARGB32);
	auto result = Points(size_t(plain.width()) * plain.height());
	for (auto y = 0; y != plain.height(); ++y) {
		const auto line = reinterpret_cast<const QRgb*>(plain.constScanLine(y));
		std::copy(line, line + plain.width(), result.begin() + size_t(y) * plain.width());
	}
	return result;
}

QImage scaled(const QImage &image, int width, int height) {
	return image.convertToFormat(QImage::Format_ARGB32_Premultiplied)
		.scaled(std::max(width, 1), std::max(height, 1), Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
}

Points few(const QImage &image, int side) {
	return pointsOf(scaled(image, side, side));
}

// Whether what isn’t clear is so light that it needs a dark ground.
bool light(const Points &points) {
	auto sum = 0.;
	auto count = 0;
	for (const auto point : points) {
		if (qAlpha(point) <= 128) continue;
		sum += luminance(point);
		++count;
	}
	return count && sum / count > .8;
}

int solid(const Points &points) {
	return int(std::count_if(points.begin(), points.end(), [](QRgb point) { return qAlpha(point) > 128; }));
}

std::optional<QRgb> average(const Points &colors) {
	if (colors.empty()) return {};
	auto red = qint64(0), green = qint64(0), blue = qint64(0);
	for (const auto color : colors) {
		red += qRed(color);
		green += qGreen(color);
		blue += qBlue(color);
	}
	const auto count = qint64(colors.size());
	return qRgb(int(red / count), int(green / count), int(blue / count));
}

// A picture that fills its frame: a square around the subject, with a little room.
QImage photo(const QImage &image, const QRect &box) {
	const auto side = std::clamp(int(std::lround(std::max(box.width(), box.height()) * 1.2)), 1, std::min(image.width(), image.height()));
	const auto left = std::clamp(box.x() + box.width() / 2 - side / 2, 0, image.width() - side);
	const auto top = std::clamp(box.y() + box.height() / 2 - side / 2, 0, image.height() - side);
	return scaled(image.copy(left, top, side, side), kSide, kSide);
}

// The color of the background, if at least this part of the edge has the same. The subject may touch the edge.
std::optional<QRgb> edgeColor(const Points &points, int width, int height, double part) {
	auto edge = Points();
	edge.reserve(size_t(2) * (width + height));
	for (auto x = 0; x != width; ++x) {
		edge.push_back(points[x]);
		edge.push_back(points[size_t(height - 1) * width + x]);
	}
	for (auto y = 0; y != height; ++y) {
		edge.push_back(points[size_t(y) * width]);
		edge.push_back(points[size_t(y) * width + width - 1]);
	}
	const auto middle = [&](int shift) {
		auto values = std::vector<int>();
		values.reserve(edge.size());
		for (const auto point : edge) values.push_back(int(point >> shift & 255));
		std::nth_element(values.begin(), values.begin() + values.size() / 2, values.end());
		return values[values.size() / 2];
	};
	const auto color = qRgb(middle(16), middle(8), middle(0));
	const auto same = std::count_if(edge.begin(), edge.end(), [&](QRgb point) { return apart(point, color) < 20; });
	return same > edge.size() * part ? std::optional(color) : std::nullopt;
}

// 0 for the background that reaches the edge, 1 for the subject, and in between where they meet.
std::vector<float> outside(const Points &points, int width, int height, QRgb ground, bool holes) {
	const auto count = int(points.size());
	auto cover = std::vector<float>(count, 1.f);
	auto differs = std::vector<int>(count);
	for (auto at = 0; at != count; ++at) differs[at] = apart(points[at], ground);
	auto queue = std::vector<int>();
	queue.reserve(count);
	const auto visit = [&](int at) {
		if (cover[at] != 1.f || differs[at] >= 24) return;
		cover[at] = 0.f;
		queue.push_back(at);
	};
	for (auto x = 0; x != width; ++x) {
		visit(x);
		visit((height - 1) * width + x);
	}
	for (auto y = 0; y != height; ++y) {
		visit(y * width);
		visit(y * width + width - 1);
	}
	for (auto next = size_t(0); next < queue.size(); ++next) {
		const auto at = queue[next];
		const auto x = at % width;
		if (x > 0) visit(at - 1);
		if (x < width - 1) visit(at + 1);
		if (at >= width) visit(at - width);
		if (at < count - width) visit(at + width);
	}
	// In a symbol, the inside of a ring is background too.
	if (holes) {
		for (auto at = 0; at != count; ++at) if (differs[at] < 24) cover[at] = 0.f;
	}
	// The soft edge is one or two points wide.
	auto soft = cover;
	for (auto y = 0; y != height; ++y) {
		for (auto x = 0; x != width; ++x) {
			const auto at = y * width + x;
			if (cover[at] == 0.f || differs[at] >= 200) continue;
			auto beside = false;
			auto most = differs[at];
			for (auto dy = -2; dy <= 2; ++dy) {
				for (auto dx = -2; dx <= 2; ++dx) {
					const auto nx = x + dx, ny = y + dy;
					if (nx < 0 || nx >= width || ny < 0 || ny >= height) continue;
					if (cover[ny * width + nx] == 0.f && std::abs(dx) < 2 && std::abs(dy) < 2) beside = true;
					most = std::max(most, differs[ny * width + nx]);
				}
			}
			if (beside && most > 0) soft[at] = std::clamp(float(differs[at]) / most, .02f, 1.f);
		}
	}
	return soft;
}

}

QImage finishPicture(const QImage &image, QRectF subject, std::optional<QRgb> ground, bool symbol) {
	if (image.isNull()) return {};
	const auto width = image.width(), height = image.height();
	const auto points = pointsOf(image);
	// The sides of the box. Right and bottom are the first that no longer belong to it.
	auto left = std::clamp(int(subject.left() * width), 0, width - 1), top = std::clamp(int(subject.top() * height), 0, height - 1);
	auto right = std::clamp(int(std::lround(subject.right() * width)), 1, width);
	auto bottom = std::clamp(int(std::lround(subject.bottom() * height)), 1, height);
	if (right - left < std::max(width / 10, 1) || bottom - top < std::max(height / 10, 1)) {
		left = top = 0;
		right = width;
		bottom = height;
	}
	const auto whole = [&] { return QRect(left, top, right - left, bottom - top); };

	const auto clear = std::count_if(points.begin(), points.end(), [](QRgb point) { return qAlpha(point) < 128; }) > qint64(points.size() / 50);
	const auto plain = clear ? std::nullopt : edgeColor(points, width, height, (ground || symbol) ? .5 : .9);
	if (!clear && !plain) return photo(image, whole());

	// How much of each point belongs to the subject.
	auto cover = std::vector<float>();
	if (plain) {
		cover = outside(points, width, height, *plain, symbol);
	} else {
		cover.reserve(points.size());
		for (const auto point : points) cover.push_back(qAlpha(point) / 255.f);
	}
	const auto empty = [&](int x, int y) { return cover[size_t(y) * width + x] < .1f; };
	const auto column = [&](int x) {
		for (auto y = top; y < bottom; ++y) if (!empty(x, y)) return false;
		return true;
	};
	const auto row = [&](int y) {
		for (auto x = left; x < right; ++x) if (!empty(x, y)) return false;
		return true;
	};
	// The box of a model grows until it cuts nothing, and then shrinks to what is there.
	for (auto before = QRect(); before != whole();) {
		before = whole();
		while (left > 0 && !column(left)) --left;
		while (right < width && !column(right - 1)) ++right;
		while (top > 0 && !row(top)) --top;
		while (bottom < height && !row(bottom - 1)) ++bottom;
	}
	while (right - left > 1 && column(left)) ++left;
	while (right - left > 1 && column(right - 1)) --right;
	while (bottom - top > 1 && row(top)) ++top;
	while (bottom - top > 1 && row(bottom - 1)) --bottom;
	const auto wide = right - left, high = bottom - top;
	if (wide < 8 && high < 8) return photo(image, image.rect());

	const auto middleX = (left + right) / 2., middleY = (top + bottom) / 2.;
	auto strong = Points();
	auto reach = 0.;
	for (auto y = top; y < bottom; ++y) {
		for (auto x = left; x < right; ++x) {
			if (empty(x, y)) continue;
			reach = std::max(reach, std::hypot(x + .5 - middleX, y + .5 - middleY));
			if (cover[size_t(y) * width + x] > .95f) strong.push_back(points[size_t(y) * width + x]);
		}
	}
	const auto middle = average(strong);
	const auto one = middle && std::count_if(strong.begin(), strong.end(), [&](QRgb point) { return apart(point, *middle) < 30; }) > strong.size() * .92;
	const auto white = symbol && one && (!ground || contrast(*ground, kWhite) > 2.5);
	auto under = ground ? *ground : plain ? *plain : (middle && contrast(*middle, kWhite) < 1.6) ? kNight : kWhite;
	if (white && !ground) under = kNight;
	if (!white && one && contrast(under, *middle) < 1.6) under = contrast(*middle, kWhite) > contrast(*middle, kNight) ? kWhite : kNight;

	auto drawing = QImage(wide, high, QImage::Format_ARGB32);
	for (auto y = 0; y != high; ++y) {
		const auto line = reinterpret_cast<QRgb*>(drawing.scanLine(y));
		for (auto x = 0; x != wide; ++x) {
			const auto at = size_t(y + top) * width + x + left;
			const auto part = cover[at];
			const auto alpha = int(std::lround(part * 255));
			const auto point = points[at];
			if (!alpha) {
				line[x] = 0;
			} else if (white) {
				line[x] = qRgba(255, 255, 255, alpha);
			} else if (!plain || part > .99f) {
				line[x] = qRgba(qRed(point), qGreen(point), qBlue(point), alpha);
			} else {
				// Takes the old background out of the soft edge.
				const auto pure = [&](int now, int old) { return std::clamp(int(std::lround((now - (1 - part) * old) / part)), 0, 255); };
				line[x] = qRgba(pure(qRed(point), qRed(*plain)), pure(qGreen(point), qGreen(*plain)), pure(qBlue(point), qBlue(*plain)), alpha);
			}
		}
	}
	// A symbol as large as the app’s own icons, what is round itself fills the circle, anything else is as large as the circle allows.
	const auto shorter = std::min(wide, high), longer = std::max(wide, high);
	auto round = shorter > .94 * longer;
	for (auto step = 0; round && step != 72; ++step) {
		const auto turn = step * kTurn / 72;
		round = !empty(std::clamp(int(middleX + .46 * shorter * std::cos(turn)), 0, width - 1),
			std::clamp(int(middleY + .46 * shorter * std::sin(turn)), 0, height - 1));
	}
	const auto scale = white ? kSide * kIconShare * 1.1 / longer : round ? kSide / (shorter * .97) : kSide / (2 * reach * 1.14);
	const auto ready = scaled(drawing, int(std::lround(wide * scale)), int(std::lround(high * scale)));
	auto result = QImage(kSide, kSide, QImage::Format_RGB32);
	result.fill(under);
	QPainter(&result).drawImage((kSide - ready.width()) / 2, (kSide - ready.height()) / 2, ready);
	return result;
}

QImage wholePicture(const QImage &image) {
	if (image.isNull()) return {};
	const auto points = few(image, 32);
	const auto clear = solid(points) < 1000;
	const QRgb corners[] = { points[0], points[31], points[992], points[1023] };
	const auto even = std::all_of(std::begin(corners), std::end(corners), [&](QRgb corner) { return apart(corner, corners[0]) < 12; });
	const auto longer = std::max(image.width(), image.height()), shorter = std::min(image.width(), image.height());
	const auto wide = longer > 1.2 * shorter;
	if (!clear && !(wide && even)) {
		return image.copy((image.width() - shorter) / 2, (image.height() - shorter) / 2, shorter, shorter);
	}
	const auto room = wide ? std::hypot(image.width(), image.height()) * 1.04 : longer * 1.2;
	const auto side = std::clamp(int(room), 256, 1024);
	const auto ready = scaled(image, int(image.width() * side / room), int(image.height() * side / room));
	auto result = QImage(side, side, QImage::Format_RGB32);
	result.fill(!clear ? corners[0] : light(points) ? kNight : kWhite);
	QPainter(&result).drawImage((side - ready.width()) / 2, (side - ready.height()) / 2, ready);
	return result;
}

bool emptyPicture(const QImage &image) {
	if (image.isNull()) return true;
	const auto points = few(image, 64);
	for (const auto shift : { 24, 16, 8, 0 }) {
		auto least = 255, most = 0;
		for (const auto point : points) {
			least = std::min(least, int(point >> shift & 255));
			most = std::max(most, int(point >> shift & 255));
		}
		if (most - least >= 12) return false;
	}
	return true;
}

size_t pictureMark(const QImage &image) {
	auto coarse = few(image, 8);
	for (auto &point : coarse) point &= 0xF0F0F0F0;
	return qHashRange(coarse.begin(), coarse.end());
}

QByteArray pictureForModel(const QImage &image) {
	const auto scale = std::min(1., double(kForModel) / std::max(image.width(), image.height()));
	const auto small = scaled(image, int(image.width() * scale), int(image.height() * scale));
	const auto points = few(image, 32);
	auto flat = QImage(small.size(), QImage::Format_RGB32);
	flat.fill(solid(points) < 1000 && light(points) ? kNight : kWhite);
	QPainter(&flat).drawImage(0, 0, small);
	auto bytes = QByteArray();
	auto buffer = QBuffer(&bytes);
	buffer.open(QBuffer::WriteOnly);
	flat.save(&buffer, "JPG", 80);
	return bytes;
}

}
