#include "ChatPreview.h"
#include "ChatWindow.h"

#include "ChatPhotoText.h"
#ifdef Q_OS_MACOS
#include "ChatImageScan.h"
#elif defined(Q_OS_WIN)
#include "WinFiles.h"
#endif

#include <QAction>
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
#include <QColorSpace>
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
#include <QImageIOHandler>
#include <QImageReader>
#include <QLabel>
#include <QPlainTextEdit>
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

// A phone’s photo has more colors than the usual ones. Drawn as if it had not, it would be pale.
QImage usual(QImage image) {
	const auto space = image.colorSpace();
	if (space.isValid() && space.colorModel() == QColorSpace::ColorModel::Rgb && space != QColorSpace(QColorSpace::SRgb)) {
		image.convertToColorSpace(QColorSpace::SRgb);
	}
	return image;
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
	return usual(WinFiles::decode(bytes, side, checked));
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

QImage decode(QByteArray &bytes, QSize jpegBox = {}) {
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
	auto limit = QSize(1600, 1200);
	const auto fitJpeg = !png && !gif && !jpegBox.isEmpty();
	if (fitJpeg) {
		// The JPEG reader scales before applying the EXIF orientation.
		if (reader.transformation().testFlag(QImageIOHandler::TransformationRotate90)) {
			jpegBox.transpose();
		}
		limit = limit.boundedTo(jpegBox);
	}
	if (size.width() > limit.width() || size.height() > limit.height()) {
		const auto scaled = size.scaled(limit, Qt::KeepAspectRatio);
		reader.setScaledSize(fitJpeg ? scaled.expandedTo({ 1, 1 }) : scaled);
	}
	const auto image = reader.read();
	return fits(image.size()) ? usual(image) : QImage();
}

class Canvas final : public QGraphicsView {
public:
	// `most`: how far a small picture grows to fill the window.
	Canvas(QWidget *parent, const QImage &image, QWidget *controls, double most)
	: QGraphicsView(parent), _controls(controls) {
		_toggle.callOnTimeout(this, [this] {
			const auto visible = !_controls->isVisible();
			_controls->setVisible(visible);
		});
		setScene(new QGraphicsScene(this));
		setFrameStyle(QFrame::NoFrame);
		setBackgroundBrush(QColor("#101419"));
		setRenderHint(QPainter::SmoothPixmapTransform);
		setDragMode(ScrollHandDrag);
		setTransformationAnchor(AnchorUnderMouse);
		setObjectName("photoView");
		setAccessibleName("Photo");
		show(image, most);
	}
	using QGraphicsView::show;
	// `same`: a better copy of the picture on show. Whoever looks closely at a part of it goes on doing so.
	void show(const QImage &image, double most, bool same = false) {
		const auto before = sceneRect();
		const auto middle = mapToScene(viewport()->rect().center());
		const auto closer = same && !_fit && !before.isEmpty() && image.width() > 0;
		const auto factor = closer ? transform().m11() * before.width() / image.width() : 1.;
		_most = most;
		_text = nullptr;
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
		if (!closer) return fit();
		setTransform(QTransform::fromScale(factor, factor));
		centerOn(middle.x() * image.width() / before.width(), middle.y() * image.height() / before.height());
	}
	// The words and codes on top of the photo. Without any, only the photo.
	void setText(ChatPhotoText *text) {
		delete std::exchange(_text, text);
		if (text) scene()->addItem(text);
	}
	[[nodiscard]] ChatPhotoText *text() const {
		return _text;
	}
	[[nodiscard]] QSize photo() const {
		return sceneRect().size().toSize();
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
		if (onText(event->pos())) return QGraphicsView::mouseDoubleClickEvent(event);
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
		if (event->button() == Qt::LeftButton && (event->pos() - _down).manhattanLength() < 4 && !onText(_down)) {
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
	[[nodiscard]] bool onText(QPoint at) const {
		return _text && _text->takes(mapToScene(at));
	}
	QWidget *_controls;
	ChatPhotoText *_text = nullptr;
	static constexpr auto kSwipe = 60;
	QTimer _toggle;
	QPoint _down, _moved;
	bool _fit = true;
	double _most = 1.;
};

#if defined(Q_OS_MACOS) || defined(Q_OS_WIN)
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

// What a QR code says, beside it. Nothing is opened before the person has read it.
void showCode(QWidget *over, const QString &value, QPoint at) {
	auto *popup = new QFrame(over, Qt::Popup);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName("photoCode");
	auto *box = new QVBoxLayout(popup);
	// A link is shown exactly as it opens, in plain letters: signs that turn or imitate others can’t hide where it leads.
	const auto link = QUrl(value.trimmed(), QUrl::StrictMode);
	const auto web = link.isValid() && !link.host().isEmpty() && (link.scheme() == "https" || link.scheme() == "http");
	const auto address = web ? link.toEncoded() : QByteArray();
	const auto shown = web ? QString::fromLatin1(address) : value;
	auto *field = new ScanField(shown);
	field->setAccessibleName(web ? QObject::tr("Web link") : QObject::tr("QR code"));
	field->setWordWrapMode(QTextOption::WrapAnywhere);
	const auto lines = std::clamp<qsizetype>(shown.count('\n') + shown.size() / 34 + 1, 1, 8);
	field->setFixedSize(300, 32 + int(lines) * field->fontMetrics().lineSpacing());
	box->addWidget(field);
	auto *row = new QHBoxLayout();
	row->addStretch();
	const auto button = [&](const char *name, const QString &words, std::function<void()> run) {
		auto *item = new QPushButton(words);
		item->setObjectName(name);
		QObject::connect(item, &QPushButton::clicked, popup, [=] {
			run();
			popup->close();
		});
		row->addWidget(item);
	};
	button("copyQR", QObject::tr("Copy"), [=] { copyLocal(over, value); });
	if (ChatWindow::isCode(value)) button("useQR", QObject::tr("Use code"), [=] {
		// Only once the picture has gone: using it may ask something first.
		QTimer::singleShot(0, over->window(), &QWidget::close);
		for (const auto one : QApplication::topLevelWidgets()) {
			if (const auto chat = qobject_cast<ChatWindow*>(one)) QTimer::singleShot(0, chat, [=] { chat->useCode(value.trimmed()); });
		}
	});
	if (web) button("openQR", QObject::tr("Open link"), [=] { QDesktopServices::openUrl(QUrl::fromEncoded(address, QUrl::StrictMode)); });
	box->addLayout(row);
	popup->adjustSize();
	const auto room = QRect(over->mapToGlobal(QPoint()), over->size()).adjusted(8, 8, -8, -8);
	popup->move(std::clamp(at.x() - popup->width() / 2, room.left(), std::max(room.left(), room.right() - popup->width())),
		std::clamp(at.y() + 8, room.top(), std::max(room.top(), room.bottom() - popup->height())));
	popup->show();
}

// Gives back what to call when another picture is on screen.
std::function<void(QByteArray)> addRecognition(QDialog *dialog, Canvas *view, QHBoxLayout *toolbar, QByteArray first) {
	auto *status = new QLabel();
	status->setObjectName("scanStatus");
	toolbar->addWidget(status);
	auto *scan = new QPushButton(ChatImageScan::readsText() ? QObject::tr("Text && QR") : QObject::tr("QR code"));
	scan->setObjectName("scanImage");
	scan->setCheckable(true);
	scan->setAutoDefault(false);
	toolbar->addWidget(scan);
	const auto bytes = std::make_shared<QByteArray>(std::move(first));
	const auto turn = std::make_shared<int>(0); // Only the picture on screen is waited for.
	const auto read = [=] {
		view->setText(nullptr);
		status->setText(QObject::tr("Reading the picture…"));
		QThreadPool::globalInstance()->start([=, image = *bytes, mine = ++*turn, guard = QPointer<QWidget>(dialog)] {
			auto result = ChatImageScan::recognize(image);
			QMetaObject::invokeMethod(qApp, [=] {
				if (!guard || mine != *turn || !scan->isChecked()) return;
				if (result.lines.isEmpty() && result.places.isEmpty()) {
					scan->setChecked(false);
					status->setText(result.failed ? QObject::tr("Couldn’t read this picture.")
						: result.unreadable ? QObject::tr("This QR code can’t be read.") : ChatImageScan::readsText() ? QObject::tr("No text or QR code found.") : QObject::tr("No QR code found."));
					return;
				}
				status->clear();
				view->setText(new ChatPhotoText(view->photo(), result, [=](const QString &text) { copyLocal(scan, text); },
					[=](const QString &text, const QRectF &place) {
						const auto shown = view->mapFromScene(place).boundingRect();
						showCode(view, text, view->viewport()->mapToGlobal(QPoint(shown.center().x(), shown.bottom())));
					}));
			}, Qt::QueuedConnection);
		});
	};
	QObject::connect(scan, &QPushButton::toggled, dialog, [=](bool visible) {
		if (visible) return read();
		status->clear();
		view->setText(nullptr);
	});
	QObject::connect(new QShortcut(QKeySequence::Copy, dialog), &QShortcut::activated, view, [=] {
		if (const auto text = view->text() ? view->text()->selected() : QString(); !text.isEmpty()) copyLocal(scan, text);
	});
	QObject::connect(new QShortcut(QKeySequence::SelectAll, dialog), &QShortcut::activated, view, [=] {
		if (view->text()) view->text()->selectAll();
	});
	return [=](QByteArray next) {
		*bytes = std::move(next);
		status->clear();
		if (scan->isChecked()) read();
	};
}
#endif

bool isSmall(const QString &path) {
	return QDir::fromNativeSeparators(path).contains("/thumbnails/");
}

double mostOf(const QString &path) {
	return isSmall(path) ? 4. : 1.;
}

Coming addPhoto(QDialog *dialog, QVBoxLayout *layout, const QImage &image, const QByteArray &bytes, const QString &path, const QStringList &list,
		const QList<Choice> &choices, const QString &words = {}) {
	const auto all = std::make_shared<QStringList>(list);
	auto *controls = new QWidget(dialog);
	auto *toolbar = new QHBoxLayout(controls);
	auto *body = new QHBoxLayout();
	layout->setContentsMargins(0, 0, 0, 0);
	layout->setSpacing(0);
	layout->addLayout(body, 1);
	body->setSpacing(0);
	auto *view = new Canvas(dialog, image, controls, mostOf(path));
	body->addWidget(view, 1);
	layout->addWidget(controls);
	dialog->setStyleSheet(
		"QDialog, QWidget { background: #1d242d; color: #f5f8fb; }"
		"QPushButton { border: none; padding: 7px 11px; border-radius: 6px; color: #77c5ff; font-weight: 600; }"
		"QPushButton:hover, QPushButton:checked { background: #304259; }"
		"QPushButton:focus { border: 1px solid #77c5ff; }"
		"QPushButton:disabled { color: #627387; }"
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
	const auto place = std::make_shared<qsizetype>(all->indexOf(path));
	const auto read = std::make_shared<std::function<void(QByteArray)>>();
	const auto many = *place >= 0 && all->size() > 1;
	const auto ends = std::make_shared<std::array<QPushButton*, 2>>();
	const auto now = [=] { return *place >= 0 ? all->at(*place) : path; };
	const auto whole = std::make_shared<QList<QPushButton*>>(); // Not for a small copy.
	const auto varied = std::make_shared<QList<std::pair<QPushButton*, std::function<QString(const QString &)>>>>();
	auto *note = new QLabel(words);
	note->setObjectName("photoNote");
	auto *said = new QLabel();
	said->setObjectName("photoSaid");
	said->hide();
	const auto told = [=] {
		const auto little = isSmall(now());
		note->setVisible(little && !note->text().isEmpty());
		for (const auto item : *whole) item->setEnabled(!little);
		for (const auto &[item, words] : *varied) {
			const auto text = words(now());
			if (!text.isEmpty()) item->setText(text);
			item->setVisible(!text.isEmpty());
		}
		if (!many) return;
		dialog->setWindowTitle(QObject::tr("%1 of %2").arg(*place + 1).arg(all->size()));
		(*ends)[0]->setEnabled(*place > 0);
		(*ends)[1]->setEnabled(*place + 1 < all->size());
	};
	const auto step = [=](int by) {
		// One that can’t be shown is passed over.
		for (auto i = *place + by; i >= 0 && i < all->size(); i += by) {
			auto next = readPrivate(all->at(i), kImageBytes);
			const auto shown = next.isEmpty() ? QImage() : decode(next);
			if (shown.isNull()) continue;
			*place = i;
			dialog->setProperty("path", all->at(i));
			view->show(shown, mostOf(all->at(i)));
			said->hide();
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
	}
	button("−", "Zoom out", QKeySequence::ZoomOut, [=] { view->zoom(1. / 1.4); });
	button(QObject::tr("Fit"), "Fit photo", QKeySequence("Ctrl+0"), [=] { view->fit(); });
	button("+", "Zoom in", QKeySequence::ZoomIn, [=] { view->zoom(1.4); });
	toolbar->addWidget(note);
	toolbar->addWidget(said);
	toolbar->addStretch();
	auto *again = new QAction(dialog);
	again->setObjectName("photoAgain");
	QObject::connect(again, &QAction::triggered, view, told);
	for (const auto &choice : choices) {
		auto *item = new QPushButton(choice.words);
		item->setObjectName(choice.name);
		item->setAutoDefault(false);
		toolbar->addWidget(item);
		whole->append(item);
		if (choice.wordsFor) varied->append({ item, choice.wordsFor });
		QObject::connect(item, &QPushButton::clicked, view, [=, run = choice.run] { run(dialog, now()); });
	}
#if defined(Q_OS_MACOS) || defined(Q_OS_WIN)
	*read = addRecognition(dialog, view, toolbar, bytes);
#endif
	button(QObject::tr("Close"), "Close", QKeySequence::Close, [=] { dialog->reject(); });
	told();
	const auto open = QPointer<QDialog>(dialog);
	const auto arrived = std::make_shared<std::function<void(const QString &)>>();
	*arrived = [=, again = std::weak_ptr(arrived)](const QString &full) {
		const auto at = open ? all->indexOf(path) : -1;
		if (at < 0) return;
		// Not from under a menu or a hand that is marking words.
		if (QApplication::activePopupWidget() || QApplication::mouseButtons()) {
			QTimer::singleShot(200, open, [=, same = again.lock()] { if (same) (*same)(full); });
			return;
		}
		auto next = readPrivate(full, kImageBytes);
		const auto shown = next.isEmpty() ? QImage() : decode(next);
		if (shown.isNull()) return note->setText(QObject::tr("Couldn’t open the full picture."));
		(*all)[at] = full;
		if (*place != at) return;
		dialog->setProperty("path", full);
		if (!many) dialog->setWindowTitle(QFileInfo(full).fileName());
		view->show(shown, 1., true);
		if (*read) (*read)(next);
		told();
	};
	return { [=](const QString &full) { (*arrived)(full); }, [=](const QString &text) {
		if (!open) return;
		note->setText(text);
		told();
	} };
}

// A message that disappears or was deleted takes its picture along.
void closeWithFile(QDialog *dialog, const QString &path) {
	dialog->setProperty("path", path);
	const auto gone = new QTimer(dialog);
	QObject::connect(gone, &QTimer::timeout, dialog, [=] {
		// Not from under “Save as…”.
		if (dialog->findChild<QDialog*>() || QFileInfo::exists(dialog->property("path").toString())) return;
		dialog->close();
	});
	gone->start(1000);
}

QDialog *window(QWidget *parent, const QString &title) {
	auto *dialog = new QDialog(parent);
	dialog->setAttribute(Qt::WA_DeleteOnClose);
	dialog->setObjectName("filePreview");
	dialog->setWindowTitle(title);
	dialog->setContextMenuPolicy(Qt::PreventContextMenu);
	return dialog;
}

}

void say(QDialog *window, const QString &words) {
	const auto said = window->findChild<QLabel*>("photoSaid");
	const auto again = window->findChild<QAction*>("photoAgain");
	if (!said || !again) return;
	said->setText(words);
	said->setVisible(!words.isEmpty());
	again->trigger();
	// Only this one, not what is said until then, even in the same words.
	const auto turn = said->property("turn").toInt() + 1;
	said->setProperty("turn", turn);
	QTimer::singleShot(5000, said, [=] { if (said->property("turn").toInt() == turn) said->hide(); });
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

QImage chosen(const QString &path, int side, bool checked) {
#ifdef Q_OS_MACOS
	// Knows every kind of picture that a Mac or a phone makes, HEIC and WebP included.
	auto file = QFile(path);
	if (!file.open(QIODevice::ReadOnly)) return {};
	return native(file.readAll(), side, checked);
#else
	auto reader = QImageReader(path);
	reader.setAutoTransform(true);
	if (checked && reader.size().isValid() && !fits(reader.size())) return {};
	if (const auto size = reader.size(); std::max(size.width(), size.height()) > side) {
		reader.setScaledSize(size.scaled(side, side, Qt::KeepAspectRatio));
	}
	auto result = usual(reader.read());
#ifdef Q_OS_WIN
	if (result.isNull()) {
		auto file = QFile(path);
		if (file.open(QIODevice::ReadOnly)) result = native(file.readAll(), side, checked);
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
	auto bytes = readPrivate(path, kImageBytes);
	if (bytes.isEmpty()) return {};
	// Fit thumbnails can use their display bounds during JPEG decode.
	auto image = decode(bytes, fill ? QSize() : box);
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
	auto *dialog = window(parent, title.isEmpty() ? QFileInfo(path).fileName() : title);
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
	if (title.isEmpty() || !all.isEmpty()) closeWithFile(dialog, path);
	dialog->show();
	return true;
}

Coming coming(QWidget *parent, const QString &little, const QString &title, const QString &note, const QStringList &all,
		const QList<Choice> &choices) {
	auto bytes = readPrivate(little, kImageBytes);
	const auto image = bytes.isEmpty() ? QImage() : decode(bytes);
	if (image.isNull()) return {};
	auto *dialog = window(parent, title);
	const auto result = addPhoto(dialog, new QVBoxLayout(dialog), image, bytes, little, all, choices, note);
	dialog->resize(940, 680);
	closeWithFile(dialog, little);
	dialog->show();
	return result;
}

}
