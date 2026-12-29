// Reads the text and the QR codes in a picture or before the camera, and makes a code.
#include "ChatImageScan.h"
#include "WinFiles.h"

#include <QtCore/QBuffer>
#include <QtCore/QCoreApplication>
#include <QtCore/QDir>
#include <QtCore/QElapsedTimer>
#include <QtCore/QLocale>
#include <QtCore/QMimeData>
#include <QtCore/QPointer>
#include <QtCore/QTimer>
#include <QtCore/QUrl>
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusObjectPath>
#include <QtDBus/QDBusPendingCallWatcher>
#include <QtDBus/QDBusPendingReply>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QImageReader>
#include <QtGui/QPainter>
#include <QtGui/QPolygonF>
#include <QtWidgets/QWidget>

#include <BitMatrix.h>
#include <MultiFormatWriter.h>
#include <ReadBarcode.h>

#include <tesseract/baseapi.h>

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <exception>
#include <thread>

#include <fcntl.h>
#include <linux/videodev2.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>

namespace ChatImageScan {
namespace {

// Whole words of these are single signs, with nothing between them.
bool joined(QChar c) {
	const auto script = c.script();
	return script == QChar::Script_Han || script == QChar::Script_Hiragana || script == QChar::Script_Katakana
		|| (c.unicode() >= 0x3000 && c.unicode() < 0x3040) || c.unicode() >= 0xFF00;
}

// How much was found. The wrong language makes two or three letters out of one Chinese sign, so that one counts for three.
int foundIn(const QList<Line> &lines) {
	auto result = 0;
	for (const auto &line : lines) {
		for (const auto c : line.text) result += !c.isLetterOrNumber() ? 0 : joined(c) || c.script() == QChar::Script_Hangul ? 3 : 1;
	}
	return result;
}

QString known() {
	return QCoreApplication::applicationDirPath() + QStringLiteral("/../share/tessdata");
}

// What is tried one after the other: the person’s own language with English first, then those with other signs.
QStringList readers() {
	static const auto names = QHash<QLocale::Language, QString>{
		{ QLocale::Chinese, QStringLiteral("chi_sim") }, { QLocale::Japanese, QStringLiteral("jpn") },
		{ QLocale::French, QStringLiteral("fra") }, { QLocale::German, QStringLiteral("deu") },
		{ QLocale::Spanish, QStringLiteral("spa") }, { QLocale::Russian, QStringLiteral("rus") },
	};
	const auto locale = QLocale::system();
	const auto here = locale.language() == QLocale::Chinese && locale.script() == QLocale::TraditionalHanScript
		? QStringLiteral("chi_tra") : names.value(locale.language());
	const auto english = QStringLiteral("eng"), chinese = QStringLiteral("chi_sim");
	auto result = QStringList();
	for (const auto &one : { here.isEmpty() ? english : here + u'+' + english, chinese + u'+' + english }) {
		auto all = true;
		for (const auto &name : one.split(u'+')) all = all && QFile::exists(known() + u'/' + name + QStringLiteral(".traineddata"));
		if (all && !result.contains(one)) result.append(one);
	}
	return result;
}

QList<Line> linesOf(tesseract::TessBaseAPI &reader, QSize size) {
	auto result = QList<Line>();
	const auto at = std::unique_ptr<tesseract::ResultIterator>(reader.GetIterator());
	if (!at) return result;
	auto line = Line();
	const auto done = [&] {
		if (!line.text.isEmpty()) result.append(line);
		line = Line();
	};
	do {
		if (at->IsAtBeginningOf(tesseract::RIL_TEXTLINE)) done();
		// Patterns in a photo look like letters to it, but it isn’t sure of them.
		if (at->Empty(tesseract::RIL_SYMBOL) || at->Confidence(tesseract::RIL_WORD) < 50) continue;
		const auto said = std::unique_ptr<char[]>(at->GetUTF8Text(tesseract::RIL_SYMBOL));
		const auto text = QString::fromUtf8(said.get());
		auto left = 0, top = 0, right = 0, bottom = 0;
		if (text.trimmed().isEmpty() || !at->BoundingBox(tesseract::RIL_SYMBOL, &left, &top, &right, &bottom)) continue;
		const auto place = QRectF(double(left) / size.width(), double(top) / size.height(),
			double(right - left) / size.width(), double(bottom - top) / size.height());
		if (at->IsAtBeginningOf(tesseract::RIL_WORD) && !line.text.isEmpty() && !(joined(line.text.back()) && joined(text.front()))) {
			const auto before = line.letters.back();
			line.text.append(QChar(u' '));
			line.letters.append(QRectF(before.right(), before.top(), std::max(place.left() - before.right(), 1. / size.width()), before.height()));
		}
		line.text.append(text);
		for (auto i = 0; i != text.size(); ++i) line.letters.append(place);
		line.rect = line.rect.united(place);
	} while (at->Next(tesseract::RIL_SYMBOL));
	done();
	return result;
}

QList<Line> readText(QImage image, bool *failed) {
	constexpr auto most = 3000;
	if (image.width() > most || image.height() > most) image = image.scaled(most, most, Qt::KeepAspectRatio, Qt::SmoothTransformation);
	image = image.convertToFormat(QImage::Format_Grayscale8);
	auto result = QList<Line>();
	auto best = 0.;
	*failed = true;
	for (const auto &language : readers()) {
		auto reader = tesseract::TessBaseAPI();
		if (reader.Init(QFile::encodeName(known()).constData(), language.toLatin1().constData(), tesseract::OEM_LSTM_ONLY)) continue;
		reader.SetPageSegMode(tesseract::PSM_AUTO);
		reader.SetVariable("debug_file", "/dev/null");
		reader.SetImage(image.constBits(), image.width(), image.height(), 1, int(image.bytesPerLine()));
		reader.SetSourceResolution(150);
		if (reader.Recognize(nullptr)) continue;
		*failed = false;
		auto lines = linesOf(reader, image.size());
		const auto count = foundIn(lines);
		if (count <= best * 1.2) continue;
		best = count;
		result = std::move(lines);
	}
	return result;
}

}

bool readsText() {
	static const auto result = !readers().isEmpty();
	return result;
}

Result recognize(const QByteArray &data, bool withText) {
	auto result = Result();
	auto buffer = QBuffer();
	buffer.setData(data);
	buffer.open(QBuffer::ReadOnly);
	auto reader = QImageReader(&buffer);
	reader.setAutoTransform(true); // Photos lie on their side and say so.
	auto image = reader.read();
	if (image.isNull()) image = WinFiles::decode(data, 4096, false);
	if (image.isNull()) {
		result.failed = true;
		return result;
	}
	// A code with a see-through background is on white for the person who looks at it.
	if (image.hasAlphaChannel()) {
		auto paper = QImage(image.size(), QImage::Format_RGB32);
		paper.fill(Qt::white);
		auto p = QPainter(&paper);
		p.drawImage(0, 0, image);
		p.end();
		image = paper;
	}
	const auto picture = image;
	image = image.convertToFormat(QImage::Format_Grayscale8);
	const auto options = ZXing::ReaderOptions().setFormats(ZXing::BarcodeFormat::QRCode)
		.setTryHarder(true).setTryInvert(true).setReturnErrors(true);
	const auto view = ZXing::ImageView(image.constBits(), image.width(), image.height(),
		ZXing::ImageFormat::Lum, int(image.bytesPerLine()));
	for (const auto &code : ZXing::ReadBarcodes(view, options)) {
		if (!code.isValid()) result.unreadable = true;
		else if (const auto text = QString::fromStdString(code.text()); !text.isEmpty()) {
			auto place = QPolygonF();
			for (const auto &corner : code.position()) place.append(QPointF(double(corner.x) / image.width(), double(corner.y) / image.height()));
			if (!result.codes.contains(text)) result.codes.append(text);
			result.places.append({ text, place.boundingRect() });
		}
	}
	if (!withText) return result;
	result.lines = readText(picture, &result.failed);
	result.lines.removeIf([&](const Line &line) {
		return std::ranges::any_of(result.places, [&](const Code &code) { return code.rect.contains(line.rect.center()); });
	});
	for (const auto &line : std::as_const(result.lines)) result.text += (result.text.isEmpty() ? QString() : QString(QChar(u'\n'))) + line.text;
	return result;
}

// One pixel for each square, with nothing around it. Empty if the text can’t be a code.
QImage code(const QString &text) {
	if (text.isEmpty()) return {};
	try {
		auto writer = ZXing::MultiFormatWriter(ZXing::BarcodeFormat::QRCode);
		writer.setMargin(0).setEccLevel(3); // 3 is what others call M.
		if (std::any_of(text.begin(), text.end(), [](QChar c) { return c.unicode() > 0x7E; })) writer.setEncoding(ZXing::CharacterSet::UTF8);
		const auto squares = writer.encode(text.toStdWString(), 0, 0);
		auto result = QImage(squares.width(), squares.height(), QImage::Format_RGB32);
		for (auto y = 0; y < squares.height(); ++y) {
			for (auto x = 0; x < squares.width(); ++x) result.setPixel(x, y, squares.get(x, y) ? 0xFF000000 : 0xFFFFFFFF);
		}
		return result;
	} catch (const std::exception &) {
		return {}; // Too long.
	}
}

// Not for the clipboard’s history.
bool copy(const QString &value) {
	const auto data = new QMimeData();
	data->setText(value);
	data->setData(QStringLiteral("x-kde-passwordManagerHint"), "secret");
	QGuiApplication::clipboard()->setMimeData(data);
	return true;
}

namespace {

const auto kPortal = QStringLiteral("org.freedesktop.portal.Desktop");

// One question to the desktop for a picture of the screen.
class Taking final : public QObject {
	Q_OBJECT
public:
	explicit Taking(std::function<void(Taken, QByteArray)> done) : QObject(qApp), _done(std::move(done)) {
		auto bus = QDBusConnection::sessionBus();
		const auto name = QStringLiteral("szchat%1").arg(++Count);
		// Said before asking, so that a quick answer isn’t missed.
		const auto path = QStringLiteral("/org/freedesktop/portal/desktop/request/%1/%2")
			.arg(bus.baseService().mid(1).replace(u'.', u'_'), name);
		bus.connect(kPortal, path, QStringLiteral("org.freedesktop.portal.Request"), QStringLiteral("Response"),
			this, SLOT(answered(uint,QVariantMap)));
		auto message = QDBusMessage::createMethodCall(kPortal, QStringLiteral("/org/freedesktop/portal/desktop"),
			QStringLiteral("org.freedesktop.portal.Screenshot"), QStringLiteral("Screenshot"));
		message.setArguments({ QString(), QVariantMap{ { QStringLiteral("handle_token"), name }, { QStringLiteral("interactive"), true } } });
		const auto watcher = new QDBusPendingCallWatcher(bus.asyncCall(message, 10000), this);
		connect(watcher, &QDBusPendingCallWatcher::finished, this, [this, watcher] {
			if (QDBusPendingReply<QDBusObjectPath>(*watcher).isError()) finish(Taken::Missing, {});
		});
	}

private Q_SLOTS:
	void answered(uint how, QVariantMap what) {
		if (how) return finish(how == 1 ? Taken::No : Taken::Missing, {});
		const auto path = QUrl(what.value(QStringLiteral("uri")).toString()).toLocalFile();
		auto file = QFile(path);
		if (path.isEmpty() || !file.open(QIODevice::ReadOnly)) return finish(Taken::Missing, {});
		const auto bytes = file.read(64 * 1024 * 1024);
		file.remove(); // It was only for this.
		finish(Taken::Yes, bytes);
	}

private:
	void finish(Taken how, const QByteArray &bytes) {
		if (const auto done = std::exchange(_done, {})) done(how, bytes);
		deleteLater();
	}

	static inline int Count = 0;
	std::function<void(Taken, QByteArray)> _done;

};

}

void capture(QWidget *window, std::function<void(Taken, QByteArray)> done) {
	const auto top = window ? window->window() : nullptr;
	const auto shown = top && top->isVisible() && !top->isMinimized();
	if (shown) top->showMinimized();
	QTimer::singleShot(400, qApp, [=, weak = QPointer<QWidget>(top), done = std::move(done)] {
		new Taking([=](Taken how, QByteArray bytes) {
			if (shown && weak) {
				weak->showNormal();
				weak->raise();
				weak->activateWindow();
			}
			done(how, bytes);
		});
	});
}

namespace {

int ask(int file, unsigned long what, void *with) {
	auto result = 0;
	do result = ::ioctl(file, what, with); while (result < 0 && errno == EINTR);
	return result;
}

// One open camera, in a way of giving pictures that this file understands.
class Eye {
public:
	~Eye() {
		if (_file < 0) return;
		auto type = int(V4L2_BUF_TYPE_VIDEO_CAPTURE);
		ask(_file, VIDIOC_STREAMOFF, &type);
		for (const auto &[at, size] : _parts) ::munmap(at, size);
		::close(_file);
	}

	bool open(const QString &path, bool *denied) {
		_file = ::open(QFile::encodeName(path).constData(), O_RDWR | O_NONBLOCK | O_CLOEXEC);
		if (_file < 0) {
			if (errno == EACCES || errno == EPERM) *denied = true;
			return false;
		}
		auto about = v4l2_capability();
		if (ask(_file, VIDIOC_QUERYCAP, &about)) return false;
		const auto can = (about.capabilities & V4L2_CAP_DEVICE_CAPS) ? about.device_caps : about.capabilities;
		if (!(can & V4L2_CAP_VIDEO_CAPTURE) || !(can & V4L2_CAP_STREAMING)) return false;
		for (const auto kind : { V4L2_PIX_FMT_MJPEG, V4L2_PIX_FMT_YUYV, V4L2_PIX_FMT_NV12, V4L2_PIX_FMT_YUV420 }) {
			_format = v4l2_format();
			_format.type = V4L2_BUF_TYPE_VIDEO_CAPTURE;
			_format.fmt.pix.width = 1280;
			_format.fmt.pix.height = 720;
			_format.fmt.pix.pixelformat = kind;
			_format.fmt.pix.field = V4L2_FIELD_ANY;
			if (!ask(_file, VIDIOC_S_FMT, &_format) && _format.fmt.pix.pixelformat == kind) return begin();
		}
		return false;
	}

	// Nothing if none came in time.
	QImage look(bool *gone) {
		auto wait = pollfd{ _file, POLLIN, 0 };
		if (::poll(&wait, 1, 200) <= 0) return {};
		if (wait.revents & (POLLERR | POLLHUP | POLLNVAL)) *gone = true;
		auto buffer = v4l2_buffer();
		buffer.type = V4L2_BUF_TYPE_VIDEO_CAPTURE;
		buffer.memory = V4L2_MEMORY_MMAP;
		if (ask(_file, VIDIOC_DQBUF, &buffer)) {
			if (errno != EAGAIN) *gone = true;
			return {};
		}
		auto result = buffer.index < _parts.size() && !(buffer.flags & V4L2_BUF_FLAG_ERROR)
			? image(static_cast<const uchar*>(_parts[buffer.index].first), std::min<size_t>(buffer.bytesused, _parts[buffer.index].second)) : QImage();
		if (ask(_file, VIDIOC_QBUF, &buffer)) *gone = true;
		return result;
	}

private:
	bool begin() {
		auto wanted = v4l2_requestbuffers();
		wanted.count = 4;
		wanted.type = V4L2_BUF_TYPE_VIDEO_CAPTURE;
		wanted.memory = V4L2_MEMORY_MMAP;
		if (ask(_file, VIDIOC_REQBUFS, &wanted) || !wanted.count) return false;
		for (auto i = 0U; i != wanted.count; ++i) {
			auto buffer = v4l2_buffer();
			buffer.type = V4L2_BUF_TYPE_VIDEO_CAPTURE;
			buffer.memory = V4L2_MEMORY_MMAP;
			buffer.index = i;
			if (ask(_file, VIDIOC_QUERYBUF, &buffer)) return false;
			const auto at = ::mmap(nullptr, buffer.length, PROT_READ | PROT_WRITE, MAP_SHARED, _file, buffer.m.offset);
			if (at == MAP_FAILED) return false;
			_parts.emplace_back(at, buffer.length);
			if (ask(_file, VIDIOC_QBUF, &buffer)) return false;
		}
		auto type = int(V4L2_BUF_TYPE_VIDEO_CAPTURE);
		return !ask(_file, VIDIOC_STREAMON, &type);
	}

	QImage image(const uchar *data, size_t size) const {
		const auto &pix = _format.fmt.pix;
		if (pix.pixelformat == V4L2_PIX_FMT_MJPEG) return QImage::fromData(data, int(size), "JPG");
		const auto width = int(pix.width), height = int(pix.height);
		const auto packed = pix.pixelformat == V4L2_PIX_FMT_YUYV;
		const auto line = pix.bytesperline ? int(pix.bytesperline) : packed ? width * 2 : width;
		const auto least = packed ? size_t(line) * height : size_t(line) * height * 3 / 2;
		if (width < 2 || height < 2 || size < least) return {};
		auto result = QImage(width, height, QImage::Format_RGB32);
		if (result.isNull()) return {};
		const auto colors = data + size_t(line) * height;
		for (auto y = 0; y != height; ++y) {
			const auto to = reinterpret_cast<QRgb*>(result.scanLine(y));
			const auto row = data + size_t(line) * y;
			for (auto x = 0; x != width; ++x) {
				auto light = 0, u = 0, v = 0;
				if (packed) {
					const auto pair = row + (x & ~1) * 2;
					light = pair[(x & 1) * 2];
					u = pair[1];
					v = pair[3];
				} else if (pix.pixelformat == V4L2_PIX_FMT_NV12) {
					const auto pair = colors + size_t(line) * (y / 2) + (x & ~1);
					light = row[x];
					u = pair[0];
					v = pair[1];
				} else {
					const auto at = size_t(line / 2) * (y / 2) + x / 2;
					light = row[x];
					u = colors[at];
					v = colors[size_t(line / 2) * (height / 2) + at];
				}
				const auto c = 298 * (light - 16), d = u - 128, e = v - 128;
				to[x] = qRgb(std::clamp((c + 409 * e + 128) >> 8, 0, 255),
					std::clamp((c - 100 * d - 208 * e + 128) >> 8, 0, 255), std::clamp((c + 516 * d + 128) >> 8, 0, 255));
			}
		}
		return result;
	}

	int _file = -1;
	v4l2_format _format = {};
	std::vector<std::pair<void*, size_t>> _parts;

};

QList<Code> codesIn(const QImage &picture) {
	const auto image = picture.convertToFormat(QImage::Format_Grayscale8);
	const auto options = ZXing::ReaderOptions().setFormats(ZXing::BarcodeFormat::QRCode).setTryHarder(true).setTryInvert(true);
	auto result = QList<Code>();
	for (const auto &code : ZXing::ReadBarcodes(ZXing::ImageView(image.constBits(), image.width(), image.height(),
			ZXing::ImageFormat::Lum, int(image.bytesPerLine())), options)) {
		auto place = QPolygonF();
		for (const auto &corner : code.position()) place.append(QPointF(double(corner.x) / image.width(), double(corner.y) / image.height()));
		if (const auto text = QString::fromStdString(code.text()); !text.isEmpty()) result.append({ text, place.boundingRect() });
	}
	return result;
}

}

struct Camera::Session {
	explicit Session(Handlers handlers) : handlers(std::make_shared<Handlers>(std::move(handlers))) {
		thread = std::thread([this] { work(); });
	}
	~Session() {
		stopping = true;
		thread.join();
	}

	// Only while the camera is still wanted.
	void tell(std::function<void(const Handlers &)> what) {
		QMetaObject::invokeMethod(qApp, [weak = std::weak_ptr<Handlers>(handlers), what = std::move(what)] {
			if (const auto strong = weak.lock()) what(*strong);
		}, Qt::QueuedConnection);
	}

	void work() {
		auto eye = std::unique_ptr<Eye>();
		auto denied = false;
		for (const auto &name : QDir(QStringLiteral("/dev")).entryList({ QStringLiteral("video*") }, QDir::System, QDir::Name | QDir::LocaleAware)) {
			eye = std::make_unique<Eye>();
			if (eye->open(QStringLiteral("/dev/") + name, &denied)) break;
			eye.reset();
		}
		auto gone = !eye;
		auto shown = QElapsedTimer(), read = QElapsedTimer(), waited = QElapsedTimer();
		waited.start();
		while (!gone && !stopping) {
			const auto image = eye->look(&gone);
			if (image.isNull()) {
				if (waited.elapsed() > 8000) gone = true;
				continue;
			}
			waited.restart();
			if (!shown.isValid() || shown.elapsed() >= 60) {
				shown.start();
				tell([image](const Handlers &to) { to.picture(image); });
			}
			if (!read.isValid() || read.elapsed() >= 200) {
				if (const auto codes = codesIn(image); !codes.isEmpty()) return tell([codes](const Handlers &to) { to.codes(codes); });
				read.start();
			}
		}
		if (!stopping) tell([denied](const Handlers &to) { to.failed(denied); });
	}

	std::shared_ptr<Handlers> handlers;
	std::thread thread;
	std::atomic<bool> stopping = false;

};

Camera::Camera(Handlers handlers) : _session(std::make_unique<Session>(std::move(handlers))) {
}

Camera::~Camera() = default;

}

#include "LinuxScan.moc"
