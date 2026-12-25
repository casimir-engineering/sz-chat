// Reads the QR codes in a picture, and makes one. Recognising text and the camera are not on Windows yet, so neither is offered.
#include "ChatImageScan.h"
#include "WinFiles.h"

#include <QtCore/QMimeData>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QPainter>

#include <BitMatrix.h>
#include <MultiFormatWriter.h>
#include <ReadBarcode.h>

#include <algorithm>
#include <exception>

namespace ChatImageScan {

Result recognize(const QByteArray &data, bool) {
	auto result = Result();
	auto image = QImage::fromData(data);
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
	image = image.convertToFormat(QImage::Format_Grayscale8);
	const auto options = ZXing::ReaderOptions().setFormats(ZXing::BarcodeFormat::QRCode)
		.setTryHarder(true).setTryInvert(true).setReturnErrors(true);
	const auto view = ZXing::ImageView(image.constBits(), image.width(), image.height(),
		ZXing::ImageFormat::Lum, int(image.bytesPerLine()));
	for (const auto &code : ZXing::ReadBarcodes(view, options)) {
		if (!code.isValid()) result.unreadable = true;
		else if (const auto text = QString::fromStdString(code.text()); !text.isEmpty()) result.codes.append(text);
	}
	return result;
}

// One pixel for each square, with nothing around it. Empty if the text can’t be a code.
QImage code(const QString &text) {
	if (text.isEmpty()) return {};
	try {
#pragma warning(suppress : 4996) // The newer way would bring one more library along.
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

// Stays on this computer: not in the clipboard history, nor on the person's other computers.
bool copy(const QString &value) {
	const auto data = new QMimeData();
	data->setText(value);
	const auto never = QByteArray(4, '\0');
	for (const auto name : { "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard" }) {
		data->setData(QStringLiteral("application/x-qt-windows-mime;value=\"%1\"").arg(QLatin1String(name)), never);
	}
	QGuiApplication::clipboard()->setMimeData(data);
	return true;
}

}
