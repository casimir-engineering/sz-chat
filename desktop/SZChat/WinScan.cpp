// Reads the QR codes in a picture. Recognising text and the camera are not on Windows yet, so neither is offered.
#include "ChatImageScan.h"
#include "WinFiles.h"

#include <QtCore/QMimeData>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QPainter>

#include <ReadBarcode.h>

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
