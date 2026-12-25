#include "ChatAssistantFiles.h"

#include <windows.h>
#include <roapi.h>
#include <winrt/base.h>
#include <winrt/Windows.Data.Pdf.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Storage.Streams.h>
#include <winrt/Windows.UI.h>

#include <QtCore/QBuffer>
#include <QtGui/QImage>
#include <QtGui/QPainter>

#include <algorithm>
#include <cmath>

// PDF files are read with what comes with Windows.
using namespace winrt::Windows::Data::Pdf;
using namespace winrt::Windows::Storage::Streams;

namespace {

constexpr auto kSide = 1600.;

// For a thread that may never have asked Windows for anything.
class Ready {
public:
	Ready() : _own(SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED))) {}
	~Ready() { if (_own) RoUninitialize(); }
	Ready(const Ready &) = delete;
	Ready &operator=(const Ready &) = delete;

private:
	bool _own = false;

};

PdfDocument opened(const QByteArray &bytes) {
	const auto stream = InMemoryRandomAccessStream();
	const auto writer = DataWriter(stream);
	const auto first = reinterpret_cast<const uint8_t*>(bytes.constData());
	writer.WriteBytes(winrt::array_view<const uint8_t>(first, first + bytes.size()));
	writer.StoreAsync().get();
	writer.DetachStream();
	stream.Seek(0);
	return PdfDocument::LoadFromStreamAsync(stream).get();
}

QByteArray drawn(const PdfPage &page) {
	const auto size = page.Size();
	const auto longer = double(std::max(size.Width, size.Height));
	if (!(longer > 0) || !std::isfinite(longer)) throw ChatUi::Damaged();
	const auto scaled = [&](float side) { return uint32_t(std::clamp(std::round(side * kSide / longer), 1., kSide)); };
	const auto options = PdfPageRenderOptions();
	options.DestinationWidth(scaled(size.Width));
	options.DestinationHeight(scaled(size.Height));
	options.BackgroundColor({ 255, 255, 255, 255 });
	options.IsIgnoringHighContrast(true);
	const auto stream = InMemoryRandomAccessStream();
	page.RenderToStreamAsync(stream, options).get();
	const auto count = uint32_t(stream.Size());
	const auto reader = DataReader(stream.GetInputStreamAt(0));
	reader.LoadAsync(count).get();
	auto bytes = QByteArray(qsizetype(reader.UnconsumedBufferLength()), Qt::Uninitialized);
	const auto first = reinterpret_cast<uint8_t*>(bytes.data());
	reader.ReadBytes(winrt::array_view<uint8_t>(first, first + bytes.size()));
	auto picture = QImage::fromData(bytes);
	if (picture.isNull()) throw ChatUi::Damaged();
	// Windows may draw it larger on a screen with a larger scale.
	if (std::max(picture.width(), picture.height()) > int(kSide)) {
		picture = picture.scaled(int(kSide), int(kSide), Qt::KeepAspectRatio, Qt::SmoothTransformation);
		if (picture.isNull()) throw std::bad_alloc();
	}
	auto flat = QImage(picture.size(), QImage::Format_RGB32);
	if (flat.isNull()) throw std::bad_alloc();
	flat.fill(Qt::white);
	QPainter(&flat).drawImage(0, 0, picture);
	auto result = QByteArray();
	auto buffer = QBuffer(&result);
	if (!buffer.open(QBuffer::WriteOnly) || !flat.save(&buffer, "JPG", 82)) throw ChatUi::Damaged();
	return result;
}

// What Windows says about a file becomes what the app knows.
template <typename Work>
auto read(Work &&work) {
	const auto ready = Ready();
	try {
		return work();
	} catch (const winrt::hresult_error &error) {
		if (error.code() == HRESULT_FROM_WIN32(ERROR_WRONG_PASSWORD)) throw ChatUi::Locked();
		throw ChatUi::Damaged();
	}
}

}

int ChatUi::pdfPages(const QByteArray &bytes) {
	return read([&] {
		const auto count = int(opened(bytes).PageCount());
		if (count <= 0) throw Damaged();
		return count;
	});
}

QList<QByteArray> ChatUi::pdfPictures(const QByteArray &bytes, int count) {
	return read([&] {
		const auto document = opened(bytes);
		auto result = QList<QByteArray>();
		for (auto i = 0; i < std::min(count, int(document.PageCount())); ++i) {
			const auto page = document.GetPage(uint32_t(i));
			result.append(drawn(page));
			page.Close();
		}
		return result;
	});
}
