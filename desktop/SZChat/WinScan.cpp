// Reads the text and the QR codes in a picture, and makes a code. The camera is not on Windows yet, so it isn’t offered.
#include "ChatImageScan.h"
#include "WinFiles.h"

#include <windows.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <roapi.h>
#include <winrt/base.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Globalization.h>
#include <winrt/Windows.Graphics.Imaging.h>
#include <winrt/Windows.Media.Ocr.h>
#include <winrt/Windows.Storage.Streams.h>

#include <QtCore/QBuffer>
#include <QtCore/QMimeData>
#include <QtCore/QTimer>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QImageReader>
#include <QtGui/QPainter>
#include <QtGui/QPolygonF>
#include <QtGui/QTransform>
#include <QtWidgets/QWidget>

#include <BitMatrix.h>
#include <MultiFormatWriter.h>
#include <ReadBarcode.h>

#include <algorithm>
#include <exception>
#include <memory>
#include <vector>

using namespace winrt::Windows::Graphics::Imaging;
using namespace winrt::Windows::Media::Ocr;

namespace ChatImageScan {
namespace {

// Whole words of these are single signs, with nothing between them.
bool joined(QChar c) {
	const auto script = c.script();
	return script == QChar::Script_Han || script == QChar::Script_Hiragana || script == QChar::Script_Katakana
		|| (c.unicode() >= 0x3000 && c.unicode() < 0x3040) || c.unicode() >= 0xFF00;
}

// The person’s own languages first. Windows reads only those it has the files for.
std::vector<OcrEngine> readers() {
	auto result = std::vector<OcrEngine>();
	const auto add = [&](const OcrEngine &one) {
		if (!one || result.size() == 4) return;
		const auto tag = one.RecognizerLanguage().LanguageTag();
		for (const auto &other : result) if (other.RecognizerLanguage().LanguageTag() == tag) return;
		result.push_back(one);
	};
	add(OcrEngine::TryCreateFromUserProfileLanguages());
	for (const auto &language : OcrEngine::AvailableRecognizerLanguages()) add(OcrEngine::TryCreateFromLanguage(language));
	return result;
}

QList<Line> linesOf(const OcrResult &read, QSize size) {
	auto result = QList<Line>();
	// Windows straightens the text first and says where the words are then. This is the way back.
	auto turned = QTransform();
	if (const auto angle = read.TextAngle()) {
		turned.translate(size.width() / 2., size.height() / 2.);
		turned.rotate(angle.Value());
		turned.translate(-size.width() / 2., -size.height() / 2.);
	}
	for (const auto &found : read.Lines()) {
		auto line = Line();
		auto before = QRectF();
		for (const auto &word : found.Words()) {
			const auto said = word.Text();
			const auto text = QStringView(reinterpret_cast<const char16_t*>(said.c_str()), qsizetype(said.size())).toString();
			const auto box = word.BoundingRect();
			const auto there = turned.mapRect(QRectF(box.X, box.Y, box.Width, box.Height));
			const auto place = QRectF(there.x() / size.width(), there.y() / size.height(), there.width() / size.width(), there.height() / size.height());
			if (text.isEmpty() || place.isEmpty()) continue;
			if (!line.text.isEmpty() && !(joined(line.text.back()) && joined(text.front()))) {
				line.text.append(QChar(u' '));
				const auto gap = std::max(place.left() - before.right(), 1. / size.width());
				line.letters.append(QRectF(before.right(), before.top(), gap, before.height()));
			}
			line.text.append(text);
			for (auto i = 0; i != text.size(); ++i) line.letters.append(place);
			line.rect = line.rect.united(place);
			before = place;
		}
		if (!line.text.isEmpty()) result.append(line);
	}
	return result;
}

// How much was found. The wrong language makes two or three letters out of one Chinese sign, so that one counts for three.
int foundIn(const QList<Line> &lines) {
	auto result = 0;
	for (const auto &line : lines) {
		for (const auto c : line.text) result += !c.isLetterOrNumber() ? 0 : joined(c) || c.script() == QChar::Script_Hangul ? 3 : 1;
	}
	return result;
}

// One engine knows one language, and the wrong one finds less.
QList<Line> readText(QImage image) {
	const auto most = int(OcrEngine::MaxImageDimension());
	if (image.width() > most || image.height() > most) image = image.scaled(most, most, Qt::KeepAspectRatio, Qt::SmoothTransformation);
	image = image.convertToFormat(QImage::Format_RGB32);
	const auto writer = winrt::Windows::Storage::Streams::DataWriter();
	for (auto y = 0; y != image.height(); ++y) {
		const auto row = reinterpret_cast<const uint8_t*>(image.constScanLine(y));
		writer.WriteBytes(winrt::array_view<const uint8_t>(row, row + image.width() * 4));
	}
	const auto picture = SoftwareBitmap::CreateCopyFromBuffer(writer.DetachBuffer(), BitmapPixelFormat::Bgra8, image.width(), image.height());
	auto result = QList<Line>();
	auto best = 0.;
	for (const auto &reader : readers()) {
		auto lines = linesOf(reader.RecognizeAsync(picture).get(), image.size());
		const auto count = foundIn(lines);
		if (count <= best * 1.2) continue;
		best = count;
		result = std::move(lines);
	}
	return result;
}

}

bool readsText() {
	try {
		return OcrEngine::AvailableRecognizerLanguages().Size() > 0;
	} catch (const winrt::hresult_error &) {
		return false;
	}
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
	const auto own = SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED));
	try {
		result.lines = readText(picture);
	} catch (const winrt::hresult_error &) {
		result.failed = true;
	}
	if (own) RoUninitialize();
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

// The system's own snipping puts what was marked on the clipboard.
void capture(QWidget *window, std::function<void(Taken, QByteArray)> done) {
	wchar_t name[MAX_PATH];
	auto size = DWORD(MAX_PATH);
	if (FAILED(AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME, L"ms-screenclip", nullptr, name, &size))) {
		return done(Taken::Missing, {});
	}
	// The code is often behind this window. Not minimized: Windows doesn't tell when nothing was marked.
	window->lower();
	const auto waiting = new QObject(window);
	const auto finish = [=](Taken taken, const QByteArray &bytes) {
		waiting->deleteLater();
		waiting->disconnect();
		if (taken == Taken::Yes) {
			window->raise();
			window->activateWindow();
		}
		done(taken, bytes);
	};
	const auto clipboard = QGuiApplication::clipboard();
	const auto over = std::make_shared<bool>(false);
	QObject::connect(clipboard, &QClipboard::dataChanged, waiting, [=] {
		const auto data = clipboard->mimeData();
		if (*over || !data || !data->hasImage()) return;
		*over = true;
		auto bytes = QByteArray();
		auto buffer = QBuffer(&bytes);
		buffer.open(QIODevice::WriteOnly);
		qvariant_cast<QImage>(data->imageData()).save(&buffer, "PNG", 90);
		finish(Taken::Yes, bytes);
	});
	// The button works again when the person is back here without a picture.
	QObject::connect(qApp, &QGuiApplication::applicationStateChanged, waiting, [=](Qt::ApplicationState state) {
		if (state != Qt::ApplicationActive) return;
		QTimer::singleShot(1500, waiting, [=] {
			if (*over) return;
			*over = true;
			finish(Taken::No, {});
		});
	});
	// A picture that is copied much later is meant for something else.
	QTimer::singleShot(60000, waiting, [=] {
		if (*over) return;
		*over = true;
		finish(Taken::No, {});
	});
	if (INT_PTR(ShellExecuteW(nullptr, L"open", L"ms-screenclip:", nullptr, nullptr, SW_SHOWNORMAL)) <= 32) {
		*over = true;
		finish(Taken::Missing, {});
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
