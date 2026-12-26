#include "ChatPreview.h"

#ifdef Q_OS_MACOS
#include "ChatImageScan.h"
#elif defined(Q_OS_WIN)
#include "WinFiles.h"
#endif

#include <QApplication>
#include <QGraphicsView>
#include <QMouseEvent>
#include <QMimeData>
#include <QMenu>
#include <QMovie>
#include <QNativeGestureEvent>
#include <QPainter>
#include <QPointer>
#include <QPushButton>
#include <QShortcut>
#include <QThreadPool>
#include <QTimer>
#include <QWheelEvent>
#include <algorithm>
#include <array>
#include <functional>
#include <memory>
#include <utility>
#include <QBuffer>
#include <QDateTime>
#include <QDesktopServices>
#include <QDialog>
#include <QPixmapCache>
#include <QSaveFile>
#include <QUrl>
#include <QDialogButtonBox>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QImageReader>
#include <QLabel>
#include <QPlainTextEdit>
#include <QScrollArea>
#include <QStandardPaths>
#include <QVBoxLayout>

#ifdef Q_OS_UNIX
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#endif
#ifdef Q_OS_MACOS
#include <ImageIO/ImageIO.h>
#include <sys/xattr.h>
#endif

namespace ChatPreview {
namespace {

constexpr auto kTextBytes = 512 * 1024;
constexpr auto kImageBytes = 12 * 1024 * 1024;

QByteArray readPrivate(const QString &path, int limit) {
#ifdef Q_OS_UNIX
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	const auto real = QFileInfo(base).canonicalFilePath();
	if (real.isEmpty() || !QDir::isAbsolutePath(path)
		|| path.contains(QChar::Null) || QDir::cleanPath(path) != path) {
		return {};
	}
#ifdef SZCHAT_LOCAL_ONLY
	const auto app = QByteArray("SZChat-Local");
#else
	const auto app = QByteArray("SZChat");
#endif
	const auto name = QFileInfo(path).fileName();
	// Received files are in the person’s Downloads folder itself, never deeper.
	const auto downloads = QStandardPaths::writableLocation(QStandardPaths::DownloadLocation);
	const auto realDownloads = QFileInfo(downloads).canonicalFilePath();
	const auto parent = QFileInfo(path).path();
	const auto saved = !name.isEmpty() && !realDownloads.isEmpty() && (parent == downloads || parent == realDownloads);
	const auto home = "/" + QString::fromLatin1(app) + "/Friends/";
	const auto start = path.startsWith(base + home) ? base.size() : path.startsWith(real + home) ? real.size() : -1;
	if (name.isEmpty() || (start < 0 && !saved)) {
		return {};
	}
	auto folders = saved ? QStringList() : path.mid(start + home.size()).split('/');
	if (!saved) folders.removeLast();
	// The files of a linked chat and of a group are one folder deeper, each in its own. Those that came by themselves are in one for all friends.
	const auto own = !folders.isEmpty() && (folders[0] == "received" || folders[0] == "thumbnails");
	const auto files = (folders.size() == 1 && (own || folders[0] == "Downloads" || folders[0] == "avatars" || folders[0] == "pictures" || folders[0] == "stickers"))
		|| (own && (folders[1] == "linked" || folders[1] == "groups" || folders[1] == "friends") && folders.size() <= 3);
	const auto feedback = folders.size() == 3 && folders[0] == "feedback" && folders[1] == "in";
	// In `sent` is what messages show, also after the sticker has left the collection. It is one file under several names.
	const auto sticker = !folders.isEmpty() && folders[0] == "stickers" && (folders.size() == 1 || (folders.size() == 2 && folders[1] == "sent"));
	if (!files && !feedback && !sticker && !saved) {
		return {};
	}
	constexpr auto flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW;
	auto fd = ::open(QFile::encodeName(saved ? realDownloads : real).constData(), flags);
	if (fd < 0) {
		return {};
	}
	const auto inside = saved ? QStringList() : QStringList{ QString::fromLatin1(app), "Friends" } + folders;
	for (const auto &part : inside) {
		const auto next = ::openat(fd, QFile::encodeName(part).constData(), flags);
		::close(fd);
		if (next < 0) {
			return {};
		}
		fd = next;
	}
	const auto file = ::openat(fd, QFile::encodeName(name).constData(),
		O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
	::close(fd);
	if (file < 0) {
		return {};
	}
	struct stat info;
	auto input = QFile();
	if (::fstat(file, &info) || !S_ISREG(info.st_mode) || info.st_uid != ::geteuid()
		|| (info.st_nlink != 1 && !sticker) || info.st_size <= 0 || info.st_size > limit
		|| !input.open(file, QIODevice::ReadOnly, QFileDevice::AutoCloseHandle)) {
		::close(file);
		return {};
	}
	const auto bytes = input.read(limit + 1);
	return (bytes.size() == info.st_size) ? bytes : QByteArray();
#elif defined(Q_OS_WIN)
	return WinFiles::readPrivate(path, limit);
#else
	return {};
#endif
}

bool fits(QSize size) {
	return size.width() > 0 && size.height() > 0
		&& size.width() <= 8192 && size.height() <= 8192
		&& qint64(size.width()) * size.height() <= 50000000; // The largest that phones make.
}

#ifdef Q_OS_MACOS
// With the system’s own reader, upright and at most this wide or high. A picture that came
// from someone else is checked: a small file can claim a huge size.
QImage native(const QByteArray &bytes, int side, bool checked = false) {
	const auto data = bytes.toCFData();
	const auto source = CGImageSourceCreateWithData(data, nullptr);
	CFRelease(data);
	if (!source) return {};
	auto size = QSize();
	if (const auto facts = CGImageSourceCopyPropertiesAtIndex(source, 0, nullptr)) {
		const auto number = [&](CFStringRef key) {
			auto result = 0;
			const auto value = CFNumberRef(CFDictionaryGetValue(facts, key));
			if (value) CFNumberGetValue(value, kCFNumberIntType, &result);
			return result;
		};
		size = { number(kCGImagePropertyPixelWidth), number(kCGImagePropertyPixelHeight) };
		CFRelease(facts);
	}
	if (checked && !fits(size)) {
		CFRelease(source);
		return {};
	}
	const auto most = CFNumberCreate(nullptr, kCFNumberIntType, &side);
	const void *keys[] = { kCGImageSourceCreateThumbnailFromImageAlways,
		kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize };
	const void *values[] = { kCFBooleanTrue, kCFBooleanTrue, most };
	const auto how = CFDictionaryCreate(nullptr, keys, values, 3,
		&kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
	const auto image = CGImageSourceCreateThumbnailAtIndex(source, 0, how);
	CFRelease(how);
	CFRelease(most);
	CFRelease(source);
	if (!image) return {};
	auto result = QImage(int(CGImageGetWidth(image)), int(CGImageGetHeight(image)), QImage::Format_ARGB32_Premultiplied);
	result.fill(Qt::transparent);
	const auto space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
	const auto canvas = CGBitmapContextCreate(result.bits(), result.width(), result.height(), 8, result.bytesPerLine(),
		space, uint32_t(kCGImageAlphaPremultipliedFirst) | uint32_t(kCGBitmapByteOrder32Host));
	CGColorSpaceRelease(space);
	if (canvas) CGContextDrawImage(canvas, CGRectMake(0, 0, result.width(), result.height()), image);
	CGContextRelease(canvas);
	const auto alpha = CGImageGetAlphaInfo(image);
	const auto clear = alpha != kCGImageAlphaNone && alpha != kCGImageAlphaNoneSkipFirst && alpha != kCGImageAlphaNoneSkipLast;
	CGImageRelease(image);
	if (!canvas) return {};
	return clear ? result : result.convertToFormat(QImage::Format_RGB32);
}
#elif defined(Q_OS_WIN)
QImage native(const QByteArray &bytes, int side, bool checked = false) {
	return WinFiles::decode(bytes, side, checked);
}
#endif

#if defined(Q_OS_MACOS) || defined(Q_OS_WIN)
// WebP, and HEIC as phones make it. Qt has no reader for these in the app.
bool nativeOnly(const QByteArray &bytes) {
	if (bytes.startsWith("RIFF")) return bytes.mid(8, 4) == "WEBP";
	static const auto known = QByteArrayList{ "heic", "heix", "heim", "heis", "hevc", "hevx", "mif1", "msf1" };
	return bytes.mid(4, 4) == "ftyp" && known.contains(bytes.mid(8, 4));
}
#endif

QImage decode(QByteArray &bytes) {
#if defined(Q_OS_MACOS) || defined(Q_OS_WIN)
	if (nativeOnly(bytes)) return native(bytes, 1600, true);
#endif
	const auto png = bytes.startsWith("\x89PNG\r\n\x1a\n");
	const auto gif = bytes.startsWith("GIF8");
	if (!png && !gif && !bytes.startsWith("\xff\xd8\xff")) {
		return {};
	}
	auto buffer = QBuffer(&bytes);
	if (!buffer.open(QIODevice::ReadOnly)) {
		return {};
	}
	auto reader = QImageReader(&buffer, png ? "png" : gif ? "gif" : "jpeg");
	reader.setAutoDetectImageFormat(false);
	reader.setDecideFormatFromContent(false);
	reader.setAutoTransform(true);
	const auto size = reader.size();
	if (!fits(size)) {
		return {};
	}
	if (size.width() > 1600 || size.height() > 1200) {
		reader.setScaledSize(size.scaled(1600, 1200, Qt::KeepAspectRatio));
	}
	auto image = reader.read();
	return fits(image.size()) ? image : QImage();
}

class Canvas final : public QGraphicsView {
public:
	// `most`: how far a small picture grows to fill the window.
	Canvas(QWidget *parent, const QImage &image, QWidget *controls, double most)
	: QGraphicsView(parent), _controls(controls), _most(most) {
		_toggle.callOnTimeout(this, [this] {
			const auto visible = !_controls->isVisible();
			_controls->setVisible(visible);
			if (auto *scan = _controls->findChild<QPushButton*>("scanImage")) {
				auto *results = window()->findChild<QScrollArea*>("scanPanel");
				if (results) results->setVisible(visible && scan->isChecked());
			}
		});
		setScene(new QGraphicsScene(this));
		setFrameStyle(QFrame::NoFrame);
		setBackgroundBrush(QColor("#101419"));
		setRenderHint(QPainter::SmoothPixmapTransform);
		setDragMode(ScrollHandDrag);
		setTransformationAnchor(AnchorUnderMouse);
		setAccessibleName("Photo");
		show(image);
	}
	using QGraphicsView::show;
	void show(const QImage &image) {
		scene()->clear();
		if (image.hasAlphaChannel()) {
			// Dark parts of a transparent picture would vanish on the dark page, white ones on a white ground.
			auto squares = QPixmap(16, 16);
			squares.fill(Qt::white);
			auto p = QPainter(&squares);
			p.fillRect(0, 0, 8, 8, QColor("#d9dfe5"));
			p.fillRect(8, 8, 8, 8, QColor("#d9dfe5"));
			p.end();
			scene()->addRect(QRectF(image.rect()), Qt::NoPen, squares);
		}
		scene()->addPixmap(QPixmap::fromImage(image));
		setSceneRect(image.rect());
		fit();
	}
	// To the next picture or the one before, when two fingers move sideways.
	std::function<void(int)> step;
	void fit() {
		_fit = true;
		fitInView(sceneRect(), Qt::KeepAspectRatio);
		if (transform().m11() > _most) setTransform(QTransform::fromScale(_most, _most));
	}
	void zoom(double factor) {
		_fit = false;
		const auto current = transform().m11();
		const auto next = std::clamp(current * factor, .01, 8.);
		scale(next / current, next / current);
	}
private:
	void resizeEvent(QResizeEvent *event) override {
		QGraphicsView::resizeEvent(event);
		if (_fit) fit();
	}
	void mouseDoubleClickEvent(QMouseEvent *event) override {
		_toggle.stop();
		if (_fit) zoom(2.); else fit();
		_down = QPoint(-100, -100);
		event->accept();
	}
	void mousePressEvent(QMouseEvent *event) override {
		_down = event->pos();
		QGraphicsView::mousePressEvent(event);
	}
	void mouseReleaseEvent(QMouseEvent *event) override {
		QGraphicsView::mouseReleaseEvent(event);
		if (event->button() == Qt::LeftButton && (event->pos() - _down).manhattanLength() < 4) {
			_toggle.setSingleShot(true);
			_toggle.start(QApplication::doubleClickInterval());
		}
	}
	void wheelEvent(QWheelEvent *event) override {
		if (!_fit || !step || event->pixelDelta().isNull()) return QGraphicsView::wheelEvent(event);
		if (event->phase() == Qt::ScrollBegin) _moved = {};
		// One picture for one movement, however far it goes on by itself.
		if (event->phase() != Qt::ScrollMomentum && std::abs(_moved.x()) < kSwipe) {
			_moved += event->pixelDelta();
			if (std::abs(_moved.x()) >= kSwipe && std::abs(_moved.x()) > 2 * std::abs(_moved.y())) step(_moved.x() < 0 ? 1 : -1);
		}
		event->accept();
	}
	bool viewportEvent(QEvent *event) override {
		if (event->type() == QEvent::NativeGesture) {
			auto gesture = static_cast<QNativeGestureEvent*>(event);
			if (gesture->gestureType() == Qt::ZoomNativeGesture) {
				zoom(1. + gesture->value());
				return true;
			}
		}
		return QGraphicsView::viewportEvent(event);
	}
	QWidget *_controls;
	static constexpr auto kSwipe = 60;
	QTimer _toggle;
	QPoint _down, _moved;
	bool _fit = true;
	double _most = 1.;
};

#ifdef Q_OS_MACOS
bool copyLocal(QWidget *source, const QString &value) {
#ifdef SZCHAT_LOCAL_ONLY
	if (QApplication::platformName() == "offscreen") {
		source->setProperty("testCopy", value);
		return true;
	}
#endif
	return ChatImageScan::copy(value);
}

// A selection must follow the same local-only copy policy as the explicit action.
class ScanField final : public QPlainTextEdit {
public:
	explicit ScanField(const QString &value) : QPlainTextEdit(), _original(value) {
		setReadOnly(true);
		setPlainText(value);
		setAcceptDrops(false);
	}
private:
	QMimeData *createMimeDataFromSelection() const override { return new QMimeData(); }
	void contextMenuEvent(QContextMenuEvent *event) override {
		QMenu menu;
		auto *copy = menu.addAction("Copy");
		copy->setEnabled(textCursor().hasSelection());
		auto *all = menu.addAction("Select All");
		const auto selected = menu.exec(event->globalPos());
		if (selected == copy) copySelection();
		else if (selected == all) selectAll();
	}
	void keyPressEvent(QKeyEvent *event) override {
		if (event->matches(QKeySequence::Copy)) copySelection();
		else QPlainTextEdit::keyPressEvent(event);
	}
	void copySelection() {
		const auto cursor = textCursor();
		if (!cursor.hasSelection()) return;
		const auto entire = cursor.selectionStart() == 0
			&& cursor.selectionEnd() == document()->characterCount() - 1;
		copyLocal(this, entire ? _original : cursor.selectedText().replace(QChar::ParagraphSeparator, '\n'));
	}
	const QString _original;
};

void addResult(QVBoxLayout *list, const QString &title, const QString &value, bool qr) {
	auto *row = new QHBoxLayout();
	row->addWidget(new QLabel(title));
	row->addStretch();
	auto *button = new QPushButton(qr ? QObject::tr("Copy QR content") : QObject::tr("Copy text"));
	button->setObjectName(qr ? "copyQR" : "copyText");
	button->setAutoDefault(false);
	row->addWidget(button);
	list->addLayout(row);
	auto *field = new ScanField(value);
	field->setAccessibleName(title);
	const auto line = field->fontMetrics().lineSpacing();
	const auto count = std::max<qsizetype>(value.count('\n') + 1, (value.size() + 29) / 30);
	field->setFixedHeight(28 + int(std::clamp<qsizetype>(count, 2, qr ? 5 : 15)) * line);
	list->addWidget(field);
	const auto label = button->text();
	QObject::connect(button, &QPushButton::clicked, button, [=] {
		button->setText(copyLocal(button, value) ? "Copied" : "Copy failed");
		QTimer::singleShot(1500, button, [=] { button->setText(label); });
	});
}

// Gives back what to call when another picture is on screen.
std::function<void(QByteArray)> addRecognition(QDialog *dialog, QHBoxLayout *body, QHBoxLayout *toolbar, QByteArray first) {
	auto *scan = new QPushButton(QObject::tr("Text && QR"));
	scan->setObjectName("scanImage");
	scan->setCheckable(true);
	scan->setAutoDefault(false);
	toolbar->addWidget(scan);
	auto *panel = new QScrollArea(dialog);
	panel->setFixedWidth(300);
	panel->setObjectName("scanPanel");
	panel->setFrameShape(QFrame::NoFrame);
	panel->setWidgetResizable(true);
	panel->hide();
	body->addWidget(panel);
	const auto bytes = std::make_shared<QByteArray>(std::move(first));
	const auto read = [=] {
		auto *content = new QWidget();
		auto *results = new QVBoxLayout(content);
		auto *status = new QLabel();
		status->setObjectName("scanStatus");
		status->setWordWrap(true);
		results->addWidget(status);
		auto *retry = new QPushButton(QObject::tr("Retry"));
		retry->setAutoDefault(false);
		results->addWidget(retry);
		results->addStretch();
		panel->setWidget(content);
		auto start = [=, image = *bytes, guard = QPointer<QWidget>(content)] {
			status->setText("Reading image…");
			retry->hide();
			QThreadPool::globalInstance()->start([=] {
				auto result = ChatImageScan::recognize(image);
				QMetaObject::invokeMethod(qApp, [=] {
					if (!guard) return;
					if (result.codes.isEmpty() && result.text.isEmpty()) {
						status->setText(result.failed ? "Couldn’t read this image."
							: result.unreadable ? "Unreadable QR code" : "No text or QR codes found.");
						retry->setVisible(result.failed);
						return;
					}
					if (result.failed) status->setText("Some results may be missing.");
					else if (result.unreadable) status->setText("Unreadable QR code");
					else status->hide();
					delete results->takeAt(2);
					for (auto i = 0; i < result.codes.size(); ++i) {
						addResult(results, result.codes.size() == 1 ? "QR code"
							: QString("QR code %1").arg(i + 1), result.codes.at(i), true);
					}
					if (!result.text.isEmpty()) addResult(results, "Text", result.text, false);
					results->addStretch();
				}, Qt::QueuedConnection);
			});
		};
		QObject::connect(retry, &QPushButton::clicked, content, start);
		start();
	};
	QObject::connect(scan, &QPushButton::toggled, dialog, [=](bool visible) {
		panel->setVisible(visible);
		if (visible && !panel->widget()) read();
	});
	return [=](QByteArray next) {
		*bytes = std::move(next);
		delete panel->takeWidget();
		if (scan->isChecked()) read();
	};
}
#endif

void addPhoto(QDialog *dialog, QVBoxLayout *layout, const QImage &image, const QByteArray &bytes, const QString &path, const QStringList &all,
		const QList<Choice> &choices) {
	auto *controls = new QWidget(dialog);
	auto *toolbar = new QHBoxLayout(controls);
	auto *body = new QHBoxLayout();
	layout->setContentsMargins(0, 0, 0, 0);
	layout->setSpacing(0);
	layout->addLayout(body, 1);
	body->setSpacing(0);
	auto *view = new Canvas(dialog, image, controls, QDir::fromNativeSeparators(path).contains("/thumbnails/") ? 4. : 1.);
	body->addWidget(view, 1);
	layout->addWidget(controls);
	dialog->setStyleSheet(
		"QDialog, QWidget { background: #1d242d; color: #f5f8fb; }"
		"QPushButton { border: none; padding: 7px 11px; border-radius: 6px; color: #77c5ff; font-weight: 600; }"
		"QPushButton:hover, QPushButton:checked { background: #304259; }"
		"QPushButton:focus { border: 1px solid #77c5ff; }"
		"QPlainTextEdit { background: #101419; border: none; border-radius: 6px; padding: 7px; }");
	auto button = [=](QString label, QString hint, QKeySequence key, auto action) {
		auto *item = new QPushButton(label);
		item->setAccessibleName(hint);
		item->setToolTip(hint);
		item->setAutoDefault(false);
		toolbar->addWidget(item);
		QObject::connect(item, &QPushButton::clicked, view, action);
		QObject::connect(new QShortcut(key, dialog), &QShortcut::activated, view, action);
		return item;
	};
	const auto place = std::make_shared<qsizetype>(all.indexOf(path));
	const auto read = std::make_shared<std::function<void(QByteArray)>>();
	const auto many = *place >= 0 && all.size() > 1;
	const auto ends = std::make_shared<std::array<QPushButton*, 2>>();
	const auto told = [=] {
		if (!many) return;
		dialog->setWindowTitle(QObject::tr("%1 of %2").arg(*place + 1).arg(all.size()));
		(*ends)[0]->setEnabled(*place > 0);
		(*ends)[1]->setEnabled(*place + 1 < all.size());
	};
	const auto step = [=](int by) {
		// One that can’t be shown is passed over.
		for (auto i = *place + by; i >= 0 && i < all.size(); i += by) {
			auto next = readPrivate(all.at(i), kImageBytes);
			const auto shown = next.isEmpty() ? QImage() : decode(next);
			if (shown.isNull()) continue;
			*place = i;
			dialog->setProperty("path", all.at(i));
			view->show(shown);
			if (*read) (*read)(next);
			return told();
		}
	};
	if (many) {
		view->step = step;
		(*ends)[0] = button("‹", QObject::tr("Previous photo"), Qt::Key_Left, [=] { step(-1); });
		(*ends)[0]->setObjectName("previousPhoto");
		(*ends)[1] = button("›", QObject::tr("Next photo"), Qt::Key_Right, [=] { step(1); });
		(*ends)[1]->setObjectName("nextPhoto");
		told();
	}
	button("−", "Zoom out", QKeySequence::ZoomOut, [=] { view->zoom(1. / 1.4); });
	button(QObject::tr("Fit"), "Fit photo", QKeySequence("Ctrl+0"), [=] { view->fit(); });
	button("+", "Zoom in", QKeySequence::ZoomIn, [=] { view->zoom(1.4); });
	toolbar->addStretch();
	const auto now = [=] { return *place >= 0 ? all.at(*place) : path; };
	for (const auto &choice : choices) {
		auto *item = new QPushButton(choice.words);
		item->setObjectName(choice.name);
		item->setAutoDefault(false);
		toolbar->addWidget(item);
		QObject::connect(item, &QPushButton::clicked, view, [=, run = choice.run] { run(dialog, now()); });
	}
#ifdef Q_OS_MACOS
	*read = addRecognition(dialog, body, toolbar, bytes);
#endif
	button(QObject::tr("Close"), "Close", QKeySequence::Close, [=] { dialog->reject(); });
}

}

bool isPicture(const QString &extension) {
	static const auto known = QStringList{ "png", "jpg", "jpeg", "webp", "heic", "heif" };
	return known.contains(extension.toLower());
}

QImage picture(const QString &path) {
	auto bytes = readPrivate(path, kImageBytes);
	return bytes.isEmpty() ? QImage() : decode(bytes);
}

QImage received(QByteArray bytes) {
	return bytes.isEmpty() ? QImage() : decode(bytes);
}

QImage chosen(const QString &path, int side) {
#ifdef Q_OS_MACOS
	// Knows every kind of picture that a Mac or a phone makes, HEIC and WebP included.
	auto file = QFile(path);
	if (!file.open(QIODevice::ReadOnly)) return {};
	return native(file.readAll(), side);
#else
	auto reader = QImageReader(path);
	reader.setAutoTransform(true);
	if (const auto size = reader.size(); std::max(size.width(), size.height()) > side) {
		reader.setScaledSize(size.scaled(side, side, Qt::KeepAspectRatio));
	}
	auto result = reader.read();
#ifdef Q_OS_WIN
	if (result.isNull()) {
		auto file = QFile(path);
		if (file.open(QIODevice::ReadOnly)) result = native(file.readAll(), side);
	}
#endif
	return result;
#endif
}

QPixmap thumbnail(const QString &path, QSize box, bool fill) {
	if (path.isEmpty() || box.isEmpty()) return {};
	const auto info = QFileInfo(path);
	const auto key = QString("szchat/thumb/%1/%2x%3/%4/%5/%6").arg(fill).arg(box.width()).arg(box.height())
		.arg(info.size()).arg(info.lastModified().toMSecsSinceEpoch()).arg(path);
	auto result = QPixmap();
	if (QPixmapCache::find(key, &result)) return result;
	auto image = picture(path);
	if (image.isNull()) return {};
	if (fill) {
		image = image.scaled(box, Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
		image = image.copy((image.width() - box.width()) / 2, (image.height() - box.height()) / 2, box.width(), box.height());
	} else if (image.width() > box.width() || image.height() > box.height()) {
		image = image.scaled(box, Qt::KeepAspectRatio, Qt::SmoothTransformation);
	}
	result = QPixmap::fromImage(image);
	QPixmapCache::insert(key, result);
	return result;
}

QMovie *movie(const QString &path, QSize size, QObject *parent) {
	const auto bytes = readPrivate(path, kImageBytes);
	const auto format = bytes.startsWith("GIF8") ? QByteArray("gif")
		: bytes.startsWith("RIFF") && bytes.mid(8, 4) == "WEBP" ? QByteArray("webp") : QByteArray();
	if (format.isEmpty() || !QImageReader::supportedImageFormats().contains(format)) return nullptr;
	const auto result = new QMovie(parent);
	const auto buffer = new QBuffer(result);
	buffer->setData(bytes);
	buffer->open(QIODevice::ReadOnly);
	{
		auto reader = QImageReader(buffer, format);
		const auto full = reader.size();
		if (!fits(full) || full.width() > 2048 || full.height() > 2048 || reader.imageCount() < 2) {
			delete result;
			return nullptr;
		}
	}
	buffer->seek(0);
	result->setDevice(buffer);
	result->setFormat(format);
	result->setScaledSize(size);
	return result;
}

bool open(const QString &path) {
	static const auto known = QStringList{ "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "rtf", "pages",
		"numbers", "key", "md", "gif", "heic", "heif", "webp", "tif", "tiff", "bmp", "png", "jpg", "jpeg", "txt", "mp4", "mov", "m4v",
		"m4a", "mp3", "aac", "wav", "caf", "aiff", "ogg", "opus", "zip" };
	const auto info = QFileInfo(path);
	return info.isFile() && !info.isSymLink() && known.contains(info.suffix().toLower())
		&& QDesktopServices::openUrl(QUrl::fromLocalFile(path));
}

bool save(const QString &path, const QString &target) {
	auto from = QFile(path);
	auto to = QSaveFile(target);
	if (!from.open(QIODevice::ReadOnly) || !to.open(QIODevice::WriteOnly)) return false;
	while (!from.atEnd()) {
		const auto part = from.read(1 << 20);
		if (part.isEmpty() || to.write(part) != part.size()) return false;
	}
	if (!to.commit()) return false;
#ifdef Q_OS_MACOS
	// As for any file that came from someone else, the Mac asks before running it.
	const auto mark = QByteArray("0081;") + QByteArray::number(QDateTime::currentSecsSinceEpoch(), 16) + ";SZ Chat;";
	setxattr(QFile::encodeName(target).constData(), "com.apple.quarantine", mark.constData(), size_t(mark.size()), 0, 0);
#elif defined(Q_OS_WIN)
	WinFiles::mark(target);
#endif
	return true;
}

#ifndef Q_OS_MACOS
QString computerName() {
	return QSysInfo::machineHostName();
}

bool share(QWidget *, const QString &path, const QString &) {
	return QDesktopServices::openUrl(QUrl::fromLocalFile(QFileInfo(path).absolutePath()));
}
#endif

bool show(QWidget *parent, const QString &path, const QString &title, const QStringList &all,
		const QList<Choice> &choices) {
	const auto extension = QFileInfo(path).suffix().toLower();
	const auto text = title.isEmpty() && (extension == "txt");
	if (title.isEmpty() && !text && !extension.isEmpty() && !isPicture(extension)) {
		return false;
	}
	auto bytes = readPrivate(path, text ? kTextBytes : kImageBytes);
	if (bytes.isEmpty() || (text && (!bytes.isValidUtf8() || bytes.contains('\0')))) {
		return false;
	}
	const auto image = text ? QImage() : decode(bytes);
	if (!text && image.isNull()) {
		return false;
	}
	auto *dialog = new QDialog(parent);
	dialog->setAttribute(Qt::WA_DeleteOnClose);
	dialog->setObjectName("filePreview");
	dialog->setWindowTitle(title.isEmpty() ? QFileInfo(path).fileName() : title);
	dialog->setContextMenuPolicy(Qt::PreventContextMenu);
	auto *layout = new QVBoxLayout(dialog);
	if (text) {
		auto *view = new QPlainTextEdit(dialog);
		view->setReadOnly(true);
		view->setTextInteractionFlags(Qt::NoTextInteraction);
		view->setContextMenuPolicy(Qt::PreventContextMenu);
		view->setLineWrapMode(QPlainTextEdit::NoWrap);
		view->setPlainText(QString::fromUtf8(bytes));
		layout->addWidget(view);
		auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, dialog);
		QObject::connect(buttons, &QDialogButtonBox::rejected, dialog, &QDialog::reject);
		layout->addWidget(buttons);
		dialog->resize(720, 520);
	} else {
		addPhoto(dialog, layout, image, bytes, path, all, choices);
		dialog->resize(940, 680);
	}
	if (title.isEmpty() || !all.isEmpty()) {
		// A message that disappears or was deleted takes its picture along.
		dialog->setProperty("path", path);
		const auto gone = new QTimer(dialog);
		QObject::connect(gone, &QTimer::timeout, dialog, [=] {
			// Not from under “Save as…”.
			if (dialog->findChild<QDialog*>() || QFileInfo::exists(dialog->property("path").toString())) return;
			dialog->close();
		});
		gone->start(1000);
	}
	dialog->show();
	return true;
}

}
