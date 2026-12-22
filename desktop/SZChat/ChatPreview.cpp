#include "ChatPreview.h"

#include <QBuffer>
#include <QDialog>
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
	const auto directory = QFileInfo(path).dir().dirName();
	if (name.isEmpty() || (directory != "Downloads" && directory != "received")) {
		return {};
	}
	const auto suffix = "/" + QString::fromLatin1(app) + "/Friends/" + directory + "/" + name;
	if (path != base + suffix && path != real + suffix) {
		return {};
	}
	constexpr auto flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW;
	auto fd = ::open(QFile::encodeName(real).constData(), flags);
	if (fd < 0) {
		return {};
	}
	for (const auto &part : { app, QByteArray("Friends"), directory.toLatin1() }) {
		const auto next = ::openat(fd, part.constData(), flags);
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
		|| info.st_nlink != 1 || info.st_size <= 0 || info.st_size > limit
		|| !input.open(file, QIODevice::ReadOnly, QFileDevice::AutoCloseHandle)) {
		::close(file);
		return {};
	}
	const auto bytes = input.read(limit + 1);
	return (bytes.size() == info.st_size) ? bytes : QByteArray();
#else
	return {};
#endif
}

bool fits(QSize size) {
	return size.width() > 0 && size.height() > 0
		&& size.width() <= 8192 && size.height() <= 8192
		&& qint64(size.width()) * size.height() <= 16000000;
}

QImage decode(QByteArray &bytes, bool png) {
	if (png ? !bytes.startsWith("\x89PNG\r\n\x1a\n") : !bytes.startsWith("\xff\xd8\xff")) {
		return {};
	}
	auto buffer = QBuffer(&bytes);
	if (!buffer.open(QIODevice::ReadOnly)) {
		return {};
	}
	auto reader = QImageReader(&buffer, png ? "png" : "jpeg");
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

}

bool show(QWidget *parent, const QString &path) {
	const auto extension = QFileInfo(path).suffix().toLower();
	const auto text = (extension == "txt");
	if (!text && extension != "png" && extension != "jpg" && extension != "jpeg") {
		return false;
	}
	auto bytes = readPrivate(path, text ? kTextBytes : kImageBytes);
	if (bytes.isEmpty() || (text && (!bytes.isValidUtf8() || bytes.contains('\0')))) {
		return false;
	}
	const auto image = text ? QImage() : decode(bytes, extension == "png");
	if (!text && image.isNull()) {
		return false;
	}
	auto *dialog = new QDialog(parent);
	dialog->setAttribute(Qt::WA_DeleteOnClose);
	dialog->setObjectName("filePreview");
	dialog->setWindowTitle(QFileInfo(path).fileName());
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
	} else {
		auto *area = new QScrollArea(dialog);
		auto *view = new QLabel(area);
		view->setPixmap(QPixmap::fromImage(image));
		view->adjustSize();
		area->setAlignment(Qt::AlignCenter);
		area->setWidget(view);
		layout->addWidget(area);
	}
	auto *buttons = new QDialogButtonBox(QDialogButtonBox::Close, dialog);
	QObject::connect(buttons, &QDialogButtonBox::rejected, dialog, &QDialog::reject);
	layout->addWidget(buttons);
	dialog->resize(720, 520);
	dialog->show();
	return true;
}

}
