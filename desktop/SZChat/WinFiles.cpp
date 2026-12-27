#include "WinFiles.h"

#include <QtCore/QBuffer>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtGui/QColorSpace>
#include <QtGui/QImageReader>
#include <QtWidgets/QWidget>

#include <windows.h>
#include <shellapi.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <vector>

using namespace Qt::StringLiterals;
using Microsoft::WRL::ComPtr;

namespace {

class Handle {
public:
	explicit Handle(HANDLE value) : _value(value) {}
	~Handle() { if (*this) CloseHandle(_value); }
	Handle(const Handle &) = delete;
	explicit operator bool() const { return _value && _value != INVALID_HANDLE_VALUE; }
	HANDLE get() const { return _value; }

private:
	HANDLE _value;

};

const wchar_t *wide(const QString &text) {
	return reinterpret_cast<const wchar_t*>(text.utf16());
}

// Past the limit of 260 characters, and without Windows' own reading of names such as "con" or "a.".
QString exact(const QString &path) {
	const auto native = QDir::toNativeSeparators(path);
	return native.startsWith(u"\\\\"_qs) ? u"\\\\?\\UNC"_qs + native.mid(1) : u"\\\\?\\"_qs + native;
}

// Where an open file really is, with every link and short name on the way resolved.
QString place(const Handle &file) {
	auto buffer = std::vector<wchar_t>(1024);
	auto size = GetFinalPathNameByHandleW(file.get(), buffer.data(), DWORD(buffer.size()), FILE_NAME_NORMALIZED);
	if (size >= buffer.size()) {
		buffer.resize(size + 1);
		size = GetFinalPathNameByHandleW(file.get(), buffer.data(), DWORD(buffer.size()), FILE_NAME_NORMALIZED);
	}
	return size && size < buffer.size() ? QString::fromWCharArray(buffer.data(), int(size)) : QString();
}

QString folderPlace(const QString &path) {
	const auto folder = Handle(CreateFileW(wide(exact(path)), FILE_READ_ATTRIBUTES,
		FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr));
	return folder ? place(folder) : QString();
}

bool same(const QString &a, const QString &b) {
	return !a.compare(b, Qt::CaseInsensitive);
}

WICBitmapTransformOptions turned(int orientation) {
	switch (orientation) {
	case 2: return WICBitmapTransformFlipHorizontal;
	case 3: return WICBitmapTransformRotate180;
	case 4: return WICBitmapTransformFlipVertical;
	case 5: return WICBitmapTransformOptions(WICBitmapTransformRotate270 | WICBitmapTransformFlipHorizontal);
	case 6: return WICBitmapTransformRotate90;
	case 7: return WICBitmapTransformOptions(WICBitmapTransformRotate90 | WICBitmapTransformFlipHorizontal);
	case 8: return WICBitmapTransformRotate270;
	default: return WICBitmapTransformRotate0;
	}
}

// What the colors of a picture mean, if it says so. Phones’ photos do.
QColorSpace colors(IWICImagingFactory *factory, IWICBitmapFrameDecode *frame) {
	auto count = UINT();
	if (FAILED(frame->GetColorContexts(0, nullptr, &count)) || !count || count > 8) return {};
	auto kept = std::vector<ComPtr<IWICColorContext>>(count);
	auto given = std::vector<IWICColorContext*>();
	for (auto &one : kept) {
		if (FAILED(factory->CreateColorContext(&one))) return {};
		given.push_back(one.Get());
	}
	if (FAILED(frame->GetColorContexts(count, given.data(), &count))) return {};
	for (const auto one : given) {
		auto type = WICColorContextUninitialized;
		auto size = UINT();
		if (FAILED(one->GetType(&type)) || type != WICColorContextProfile
			|| FAILED(one->GetProfileBytes(0, nullptr, &size)) || !size || size > 4 * 1024 * 1024) continue;
		auto profile = QByteArray(qsizetype(size), Qt::Uninitialized);
		if (SUCCEEDED(one->GetProfileBytes(size, reinterpret_cast<BYTE*>(profile.data()), &size))) return QColorSpace::fromIccProfile(profile);
	}
	return {};
}

QImage read(const QByteArray &bytes, int side, bool checked) {
	auto factory = ComPtr<IWICImagingFactory>();
	auto stream = ComPtr<IWICStream>();
	auto decoder = ComPtr<IWICBitmapDecoder>();
	auto frame = ComPtr<IWICBitmapFrameDecode>();
	auto width = UINT();
	auto height = UINT();
	if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory)))
		|| FAILED(factory->CreateStream(&stream))
		|| FAILED(stream->InitializeFromMemory(reinterpret_cast<BYTE*>(const_cast<char*>(bytes.constData())), DWORD(bytes.size())))
		|| FAILED(factory->CreateDecoderFromStream(stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, &decoder))
		|| FAILED(decoder->GetFrame(0, &frame)) || FAILED(frame->GetSize(&width, &height)) || !width || !height) {
		return {};
	}
	if (checked && (width > 8192 || height > 8192 || quint64(width) * height > 50000000)) return {};
	auto orientation = 1;
	auto facts = ComPtr<IWICMetadataQueryReader>();
	if (SUCCEEDED(frame->GetMetadataQueryReader(&facts))) {
		auto value = PROPVARIANT();
		PropVariantInit(&value);
		if (SUCCEEDED(facts->GetMetadataByName(L"System.Photo.Orientation", &value)) && value.vt == VT_UI2) {
			orientation = value.uiVal;
		}
		PropVariantClear(&value);
	}
	const auto most = int(std::max(width, height));
	const auto size = most > side
		? QSize(int(width), int(height)).scaled(side, side, Qt::KeepAspectRatio).expandedTo({ 1, 1 })
		: QSize(int(width), int(height));
	auto scaler = ComPtr<IWICBitmapScaler>();
	auto converter = ComPtr<IWICFormatConverter>();
	auto whole = ComPtr<IWICBitmap>();
	auto rotator = ComPtr<IWICBitmapFlipRotator>();
	if (FAILED(factory->CreateBitmapScaler(&scaler))
		|| FAILED(scaler->Initialize(frame.Get(), UINT(size.width()), UINT(size.height()), WICBitmapInterpolationModeFant))
		|| FAILED(factory->CreateFormatConverter(&converter))
		|| FAILED(converter->Initialize(scaler.Get(), GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone,
			nullptr, 0., WICBitmapPaletteTypeCustom))
		// Turning reads across the picture, which a decoder can do only from the start each time.
		|| FAILED(factory->CreateBitmapFromSource(converter.Get(), WICBitmapCacheOnLoad, &whole))
		|| FAILED(factory->CreateBitmapFlipRotator(&rotator))
		|| FAILED(rotator->Initialize(whole.Get(), turned(orientation)))
		|| FAILED(rotator->GetSize(&width, &height))) {
		return {};
	}
	auto result = QImage(int(width), int(height), QImage::Format_ARGB32_Premultiplied);
	if (result.isNull() || FAILED(rotator->CopyPixels(nullptr, UINT(result.bytesPerLine()),
			UINT(result.sizeInBytes()), result.bits()))) return {};
	if (const auto space = colors(factory.Get(), frame.Get()); space.isValid()) result.setColorSpace(space);
	return result;
}

// Two rules under the name the Friends library looks for (szfriends-core, nearby/firewall.rs): devices on the same
// private network may connect to its ports. Windows asks an administrator.
bool allowNearby(HWND window) {
	auto folder = std::array<wchar_t, MAX_PATH>();
	if (!GetSystemDirectoryW(folder.data(), MAX_PATH)) return false;
	const auto system = QString::fromWCharArray(folder.data());
	const auto netsh = u"\"%1\\netsh.exe\" advfirewall firewall "_qs.arg(system);
	const auto name = u"name=\"Shenzhen Friends (people nearby)\""_qs;
	const auto add = [&](const QString &protocol) {
		return netsh + u"add rule %1 dir=in action=allow protocol=%2 localport=48250-48257 remoteip=localsubnet profile=private,domain"_qs
			.arg(name, protocol);
	};
	const auto program = system + u"\\cmd.exe"_qs;
	const auto line = u"/d /s /c \"%1delete rule %2 & %3 & %4\""_qs.arg(netsh, name, add(u"TCP"_qs), add(u"UDP"_qs));
	auto info = SHELLEXECUTEINFOW();
	info.cbSize = sizeof(info);
	info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE;
	info.hwnd = window;
	info.lpVerb = L"runas";
	info.lpFile = wide(program);
	info.lpParameters = wide(line);
	info.nShow = SW_HIDE;
	if (!ShellExecuteExW(&info) || !info.hProcess) return false;
	const auto process = Handle(info.hProcess);
	auto code = DWORD(1);
	return WaitForSingleObject(process.get(), 60000) == WAIT_OBJECT_0
		&& GetExitCodeProcess(process.get(), &code) && !code;
}

}

namespace WinFiles {

QByteArray readPrivate(const QString &given, int limit) {
	const auto path = QDir::fromNativeSeparators(given.startsWith(u"\\\\?\\"_qs) ? given.mid(4) : given);
	if (!QDir::isAbsolutePath(path) || path.contains(QChar::Null) || path.indexOf(u':', 2) >= 0
		|| QDir::cleanPath(path) != path) return {};
	const auto name = path.section(u'/', -1);
	const auto parent = path.section(u'/', 0, -2);
	if (name.isEmpty()) return {};
#ifdef SZCHAT_LOCAL_ONLY
	const auto home = u"/SZChat-Local/Friends"_qs;
#else
	const auto home = u"/SZChat/Friends"_qs;
#endif
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	// Received files are in the person’s Downloads folder itself, never deeper.
	const auto downloads = QStandardPaths::writableLocation(QStandardPaths::DownloadLocation);
	const auto root = same(parent, downloads) ? downloads : base;
	const auto saved = root == downloads;
	auto inside = QString();
	auto sticker = false;
	if (!saved) {
		if (!path.startsWith(base + home + u'/', Qt::CaseInsensitive)) return {};
		inside = parent.mid(base.size());
		const auto folders = parent.mid(base.size() + home.size() + 1).split(u'/');
		// The files of a linked chat and of a group are one folder deeper, each in its own.
		const auto own = folders[0] == u"received"_qs || folders[0] == u"thumbnails"_qs;
		const auto files = (folders.size() == 1
				&& (own || folders[0] == u"Downloads"_qs || folders[0] == u"avatars"_qs || folders[0] == u"pictures"_qs || folders[0] == u"stickers"_qs))
			|| (own && folders.size() <= 3 && (folders[1] == u"linked"_qs || folders[1] == u"groups"_qs || folders[1] == u"friends"_qs));
		const auto feedback = folders.size() == 3 && folders[0] == u"feedback"_qs && folders[1] == u"in"_qs;
		// Where messages keep the picture of a sticker that was sent.
		const auto sent = folders.size() == 2 && folders[0] == u"stickers"_qs && folders[1] == u"sent"_qs;
		sticker = sent || (folders.size() == 1 && folders[0] == u"stickers"_qs);
		// The copy that a photo in a linked chat was sent from, each in a folder of its own.
		const auto outgoing = folders.size() == 2 && folders[0] == u"Outgoing"_qs;
		if (!files && !feedback && !sent && !outgoing) return {};
	}
	const auto file = Handle(CreateFileW(wide(exact(path)), GENERIC_READ,
		FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING,
		FILE_FLAG_OPEN_REPARSE_POINT, nullptr));
	auto info = BY_HANDLE_FILE_INFORMATION();
	auto tag = FILE_ATTRIBUTE_TAG_INFO();
	if (!file || GetFileType(file.get()) != FILE_TYPE_DISK || !GetFileInformationByHandle(file.get(), &info)
		|| !GetFileInformationByHandleEx(file.get(), FileAttributeTagInfo, &tag, sizeof(tag))
		|| (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)
		// The library gives a sticker’s picture a second name when it is sent.
		|| (!sticker && info.nNumberOfLinks != 1)
		|| ((tag.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) && IsReparseTagNameSurrogate(tag.ReparseTag))) return {};
	// A folder on the way that is a link leads somewhere else than its name says.
	const auto from = folderPlace(root);
	const auto expected = from + QDir::toNativeSeparators(inside + u'/' + name);
	if (from.isEmpty() || !same(place(file), expected)) return {};
	const auto size = (quint64(info.nFileSizeHigh) << 32) | info.nFileSizeLow;
	if (!size || size > quint64(limit)) return {};
	auto bytes = QByteArray(qsizetype(size), Qt::Uninitialized);
	auto done = qsizetype();
	while (done < bytes.size()) {
		auto part = DWORD();
		if (!ReadFile(file.get(), bytes.data() + done, DWORD(bytes.size() - done), &part, nullptr) || !part) return {};
		done += part;
	}
	return bytes;
}

// Not every Windows knows WebP. Qt's reader comes with the app.
QImage webp(const QByteArray &bytes, int side, bool checked) {
	auto buffer = QBuffer();
	buffer.setData(bytes);
	if (!buffer.open(QIODevice::ReadOnly)) return {};
	auto reader = QImageReader(&buffer, "webp");
	const auto size = reader.size();
	if (size.isEmpty() || (checked && (size.width() > 8192 || size.height() > 8192 || qint64(size.width()) * size.height() > 50000000))) return {};
	if (std::max(size.width(), size.height()) > side) reader.setScaledSize(size.scaled(side, side, Qt::KeepAspectRatio).expandedTo({ 1, 1 }));
	return reader.read();
}

QImage decode(const QByteArray &bytes, int side, bool checked) {
	if (bytes.startsWith("RIFF") && bytes.mid(8, 4) == "WEBP") {
		if (const auto result = webp(bytes, side, checked); !result.isNull()) return result;
	}
	const auto ready = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
	const auto result = read(bytes, side, checked);
	if (SUCCEEDED(ready)) CoUninitialize();
	return result;
}

void mark(const QString &path) {
	auto zone = QFile(path + u":Zone.Identifier"_qs);
	if (zone.open(QIODevice::WriteOnly)) zone.write("[ZoneTransfer]\r\nZoneId=3\r\n");
}

QString model() {
	const auto bios = QSettings(u"HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System\\BIOS"_qs, QSettings::NativeFormat);
	return (bios.value(u"SystemManufacturer"_qs).toString().trimmed() + u' '
		+ bios.value(u"SystemProductName"_qs).toString().trimmed()).trimmed().left(64);
}

bool openSettings(QWidget *window, const QString &target) {
	const auto handle = reinterpret_cast<HWND>(window->window()->winId());
	if (target == u"firewall_allow"_qs) return allowNearby(handle);
	const auto page = target == u"bluetooth_privacy"_qs ? L"ms-settings:privacy-radios"
		: target == u"bluetooth"_qs ? L"ms-settings:bluetooth"
		: target == u"wifi"_qs ? L"ms-settings:network-wifi"
		: target == u"notifications"_qs ? L"ms-settings:notifications"
		: target == u"firewall"_qs ? L"windowsdefender://network"
		: L"ms-settings:network-status";
	return INT_PTR(ShellExecuteW(handle, L"open", page, nullptr, nullptr, SW_SHOWNORMAL)) > 32;
}

}
