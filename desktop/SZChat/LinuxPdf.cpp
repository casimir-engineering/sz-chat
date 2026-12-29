// Pages of a PDF as pictures, for the assistant. The same as WinPdf.cpp.
#include "ChatAssistantFiles.h"

#include <QtCore/QBuffer>
#include <QtGui/QImage>
#include <QtGui/QPainter>
#include <QtPdf/QPdfDocument>

#include <algorithm>
#include <new>

namespace {

constexpr auto kSide = 1600;

struct Paper {
	explicit Paper(const QByteArray &data) : bytes(data) {
		buffer.setBuffer(&bytes);
		if (!buffer.open(QIODevice::ReadOnly)) throw ChatUi::Damaged();
		document.load(&buffer);
		if (document.error() == QPdfDocument::Error::IncorrectPassword) throw ChatUi::Locked();
		if (document.status() != QPdfDocument::Status::Ready || document.pageCount() <= 0) throw ChatUi::Damaged();
	}
	QByteArray bytes;
	QBuffer buffer;
	QPdfDocument document;
};

}

int ChatUi::pdfPages(const QByteArray &bytes) {
	return Paper(bytes).document.pageCount();
}

QList<QByteArray> ChatUi::pdfPictures(const QByteArray &bytes, int count) {
	auto paper = Paper(bytes);
	auto result = QList<QByteArray>();
	for (auto i = 0; i < std::min(count, paper.document.pageCount()); ++i) {
		const auto size = paper.document.pagePointSize(i);
		if (size.isEmpty()) throw Damaged();
		const auto picture = paper.document.render(i, size.scaled(kSide, kSide, Qt::KeepAspectRatio).toSize().expandedTo({ 1, 1 }));
		if (picture.isNull()) throw Damaged();
		auto flat = QImage(picture.size(), QImage::Format_RGB32);
		if (flat.isNull()) throw std::bad_alloc();
		flat.fill(Qt::white);
		QPainter(&flat).drawImage(0, 0, picture);
		auto packed = QByteArray();
		auto buffer = QBuffer(&packed);
		if (!buffer.open(QBuffer::WriteOnly) || !flat.save(&buffer, "JPG", 82)) throw Damaged();
		result.append(packed);
	}
	return result;
}
