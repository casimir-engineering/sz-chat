#ifndef QT_STATICPLUGIN
#define QT_STATICPLUGIN
#endif

#include <QtCore/QIODevice>
#include <QtCore/QtPlugin>
#include <QtGui/QImageIOHandler>

#ifdef Q_OS_MACOS

#include <CoreGraphics/CoreGraphics.h>
#include <ImageIO/ImageIO.h>

#include <algorithm>

namespace {

double number(CFDictionaryRef facts, CFStringRef key) {
	auto result = 0.;
	const auto value = facts ? CFNumberRef(CFDictionaryGetValue(facts, key)) : nullptr;
	if (value) CFNumberGetValue(value, kCFNumberDoubleType, &result);
	return result;
}

// Qt’s own reader for these isn’t part of the app. The system’s is.
class WebpReader final : public QImageIOHandler {
public:
	~WebpReader() override {
		if (_source) CFRelease(_source);
	}

	static bool fits(QIODevice *device) {
		const auto start = device ? device->peek(12) : QByteArray();
		return start.size() == 12 && start.startsWith("RIFF") && start.endsWith("WEBP");
	}

	bool canRead() const override {
		return _source ? _next < _count : fits(device());
	}

	bool read(QImage *image) override {
		if (!load() || _next >= _count) return false;
		const auto frame = CGImageSourceCreateImageAtIndex(_source, _next, nullptr);
		if (!frame) return false;
		auto result = QImage(_scaled.isEmpty() ? _size : _scaled, QImage::Format_ARGB32_Premultiplied);
		result.fill(Qt::transparent);
		const auto space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
		const auto context = result.isNull() ? nullptr : CGBitmapContextCreate(result.bits(), result.width(), result.height(), 8,
			result.bytesPerLine(), space, uint32_t(kCGImageAlphaPremultipliedFirst) | uint32_t(kCGBitmapByteOrder32Host));
		if (context) {
			CGContextSetInterpolationQuality(context, kCGInterpolationHigh);
			CGContextDrawImage(context, CGRectMake(0, 0, result.width(), result.height()), frame);
			CGContextRelease(context);
		}
		CGColorSpaceRelease(space);
		CGImageRelease(frame);
		if (!context) return false;
		_delay = delay(_next++);
		*image = result;
		return true;
	}

	QVariant option(ImageOption option) const override {
		if (option == Animation) return true;
		if (option == ScaledSize) return _scaled;
		if (option == Size && const_cast<WebpReader*>(this)->load()) return _size;
		return {};
	}

	void setOption(ImageOption option, const QVariant &value) override {
		if (option == ScaledSize) _scaled = value.toSize();
	}

	bool supportsOption(ImageOption option) const override {
		return option == Animation || option == ScaledSize || option == Size;
	}

	int imageCount() const override {
		return const_cast<WebpReader*>(this)->load() ? _count : 0;
	}

	int currentImageNumber() const override {
		return _next - 1;
	}

	int nextImageDelay() const override {
		return _delay;
	}

	int loopCount() const override {
		return -1; // For as long as it can be seen.
	}

private:
	bool load() {
		if (_source) return true;
		if (!fits(device())) return false;
		const auto data = device()->readAll().toCFData();
		const auto source = CGImageSourceCreateWithData(data, nullptr);
		CFRelease(data);
		if (!source) return false;
		const auto facts = CGImageSourceCopyPropertiesAtIndex(source, 0, nullptr);
		_size = { int(number(facts, kCGImagePropertyPixelWidth)), int(number(facts, kCGImagePropertyPixelHeight)) };
		if (facts) CFRelease(facts);
		_count = int(CGImageSourceGetCount(source));
		// A small file can claim a huge size.
		if (_size.isEmpty() || _size.width() > 8192 || _size.height() > 8192 || _count < 1) {
			CFRelease(source);
			return false;
		}
		_source = source;
		return true;
	}

	int delay(int index) const {
		const auto facts = CGImageSourceCopyPropertiesAtIndex(_source, index, nullptr);
		if (!facts) return 100;
		const auto own = CFDictionaryRef(CFDictionaryGetValue(facts, kCGImagePropertyWebPDictionary));
		const auto seconds = number(own, kCGImagePropertyWebPUnclampedDelayTime);
		CFRelease(facts);
		return seconds > .01 ? int(std::min(seconds, 60.) * 1000) : 100;
	}

	CGImageSourceRef _source = nullptr;
	QSize _size, _scaled;
	int _count = 0, _next = 0, _delay = 0;

};

}

class WebpPlugin final : public QImageIOPlugin {
	Q_OBJECT
	Q_PLUGIN_METADATA(IID QImageIOHandlerFactoryInterface_iid FILE "webp.json")

public:
	Capabilities capabilities(QIODevice *device, const QByteArray &format) const override {
		return format == "webp" || (format.isEmpty() && WebpReader::fits(device)) ? CanRead : Capabilities();
	}

	QImageIOHandler *create(QIODevice *device, const QByteArray &format) const override {
		const auto result = new WebpReader();
		result->setDevice(device);
		result->setFormat(format);
		return result;
	}

};

#include "ChatWebp.moc"

// At the start, before pictures are read on other threads.
Q_IMPORT_PLUGIN(WebpPlugin)

#endif
