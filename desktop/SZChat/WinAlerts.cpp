// Notifications in Windows' own style, with a reply box, and buttons to answer a call. What a click does travels as a
// random token that means something to this run of SZ Chat only, as on the Mac (MacCallAlerts.mm).
#include <unknwn.h>
#include <winrt/base.h>
#include <winrt/Windows.Data.Xml.Dom.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.UI.Notifications.h>

#include <mmsystem.h>
#include <notificationactivationcallback.h>
#undef small // Windows' name for a char.

#include "WinApp.h"
#include "ChatPreview.h"
#include "ChatStyle.h"
#include "DesktopPch.h"

#include <QtCore/QDir>
#include <QtCore/QJsonObject>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtCore/QTemporaryDir>
#include <QtCore/QUrl>
#include <QtCore/QTimer>
#include <QtWidgets/QApplication>

using namespace winrt::Windows::UI::Notifications;
using winrt::Windows::Data::Xml::Dom::XmlDocument;

namespace {

#ifdef SZCHAT_LOCAL_ONLY
constexpr auto kApp = L"Shenzhen.SZChat.Local";
constexpr auto kClass = GUID{ 0x6f1c2f0e, 0x52a4, 0x4b0c, { 0x9d, 0x5b, 0x0e, 0x4f, 0x5a, 0x62, 0x1d, 0x71 } };
#else
constexpr auto kApp = L"Shenzhen.SZChat";
constexpr auto kClass = GUID{ 0x6f1c2f0e, 0x52a4, 0x4b0c, { 0x9d, 0x5b, 0x0e, 0x4f, 0x5a, 0x62, 0x1d, 0x70 } };
#endif
constexpr auto kGroup = L"chats";

WinAlerts::Handlers Handler;
QHash<QString, ToastNotification> Active;
std::unique_ptr<QTemporaryDir> Pictures;
QString Ringing;
QHash<QString, QJsonObject> Later;
DWORD Registration = 0;

winrt::hstring wide(const QString &text) {
	return winrt::hstring(reinterpret_cast<const wchar_t*>(text.utf16()), uint32_t(text.size()));
}

QString narrow(const winrt::hstring &text) {
	return QString::fromWCharArray(text.c_str(), int(text.size()));
}

QString escaped(QString text) {
	text.removeIf([](QChar c) { return c.unicode() < 0x20 && c != u'\n'; });
	return text.toHtmlEscaped();
}

void silence(const QString &token) {
	if (Ringing.isEmpty() || (!token.isEmpty() && Ringing != token)) return;
	Ringing.clear();
	PlaySoundW(nullptr, nullptr, 0);
}

void removeShown(const QString &token) {
	try {
		ToastNotificationManager::History().Remove(wide(token), kGroup, kApp);
	} catch (const winrt::hresult_error &) {
	}
}

// Arguments are "action|token". Windows may report one click twice, so only the first counts.
void activated(const QString &arguments, const QString &text) {
	QMetaObject::invokeMethod(qApp, [=] {
		const auto action = arguments.section(u'|', 0, 0);
		const auto token = arguments.section(u'|', 1);
		if (!Handler.action) return;
		if (token.isEmpty()) {
			Handler.action({}, u"open"_q, {});
			return;
		}
		// A typed reply is handled even if its notification was taken back meanwhile, so the text is never lost.
		if (!Active.contains(token) && action != u"reply") return;
		WinAlerts::withdraw(token);
		Handler.action(token, action, text);
	}, Qt::QueuedConnection);
}

// Windows calls this for a click in the notification centre, long after the banner has gone.
struct Activator : winrt::implements<Activator, INotificationActivationCallback> {
	HRESULT STDMETHODCALLTYPE Activate(LPCWSTR, LPCWSTR arguments, const NOTIFICATION_USER_INPUT_DATA *data, ULONG count) noexcept override {
		auto text = QString();
		for (auto i = ULONG(); i != count; ++i) {
			if (!wcscmp(data[i].Key, L"text")) text = QString::fromWCharArray(data[i].Value);
		}
		activated(QString::fromWCharArray(arguments), text);
		return S_OK;
	}
};

struct Factory : winrt::implements<Factory, IClassFactory> {
	HRESULT STDMETHODCALLTYPE CreateInstance(IUnknown *outer, REFIID id, void **result) noexcept override {
		*result = nullptr;
		if (outer) return CLASS_E_NOAGGREGATION;
		return winrt::make<Activator>()->QueryInterface(id, result);
	}
	HRESULT STDMETHODCALLTYPE LockServer(BOOL) noexcept override { return S_OK; }
};

QString classText() {
	wchar_t text[64] = {};
	StringFromGUID2(kClass, text, 64);
	return QString::fromWCharArray(text);
}

// The name and icon that Windows shows with our notifications, and what it starts when one is clicked after SZ Chat quit.
void describe() {
	const auto root = u"HKEY_CURRENT_USER\\Software\\Classes\\"_q;
	const auto folder = QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
	const auto icon = folder + u"/icon.png"_q;
	if (!QFile::exists(icon) && QDir().mkpath(folder)) {
		QIcon(u":/szchat/launcher.svg"_q).pixmap(QSize(256, 256), 1.).save(icon, "PNG");
	}
	auto app = QSettings(root + u"AppUserModelId\\"_q + QString::fromWCharArray(kApp), QSettings::NativeFormat);
	app.setValue(u"DisplayName"_q, u"SZ Chat"_q);
	app.setValue(u"IconUri"_q, QDir::toNativeSeparators(icon));
	app.setValue(u"CustomActivator"_q, classText());
	auto server = QSettings(root + u"CLSID\\"_q + classText() + u"\\LocalServer32"_q, QSettings::NativeFormat);
	server.setValue(u"."_q, u"\"%1\""_q.arg(QDir::toNativeSeparators(QCoreApplication::applicationFilePath())));
}

QString picture(const QString &token, const QJsonObject &info) {
	const auto title = info.value("title").toString();
	if (info.value("private").toBool() || title.isEmpty() || !Pictures || !Pictures->isValid()) return {};
	const auto path = Pictures->filePath(token + u".png"_q);
	ChatUi::Avatar avatar(info.value("avatar").toObject(), title, 96);
	if (info.value("channel").toBool()) avatar.setApp(u"!channel"_q, title, true);
	return avatar.grab().save(path, "PNG")
		? u"<image placement=\"appLogoOverride\" hint-crop=\"circle\" src=\"%1\"/>"_q
			.arg(QUrl::fromLocalFile(path).toString(QUrl::FullyEncoded).toHtmlEscaped())
		: QString();
}

QString photoPath(const QString &token) {
	return Pictures->filePath(token + u"-photo.png"_q);
}

void forgetPictures(const QString &token) {
	if (!Pictures) return;
	QFile::remove(Pictures->filePath(token + u".png"_q));
	QFile::remove(photoPath(token));
}

QString photo(const QString &token, const QJsonObject &info) {
	if (!Pictures || !Pictures->isValid()) return {};
	const auto shown = info.value("private").toBool() ? QPixmap()
		: ChatPreview::thumbnail(info.value("photo").toString(), ChatPreview::kAlertPhoto);
	if (shown.isNull() || !shown.save(photoPath(token), "PNG")) {
		// The one it had may have been taken back.
		QFile::remove(photoPath(token));
		return {};
	}
	return u"<image src=\"%1\"/>"_q.arg(QUrl::fromLocalFile(photoPath(token)).toString(QUrl::FullyEncoded).toHtmlEscaped());
}

void show(const QString &token, const QString &xml, bool quiet) {
	try {
		auto document = XmlDocument();
		document.LoadXml(wide(xml));
		auto toast = ToastNotification(document);
		if (!token.isEmpty()) {
			toast.Tag(wide(token));
			toast.Group(kGroup);
		}
		toast.SuppressPopup(quiet);
		// What was shown belongs to this run. SZ Chat shows the chats themselves after a restart.
		toast.ExpiresOnReboot(true);
		toast.Activated([](const ToastNotification &, const winrt::Windows::Foundation::IInspectable &value) {
			const auto how = value.try_as<ToastActivatedEventArgs>();
			if (!how) return;
			auto text = QString();
			if (const auto typed = how.UserInput().TryLookup(L"text")) {
				text = narrow(winrt::unbox_value_or<winrt::hstring>(typed, L""));
			}
			activated(narrow(how.Arguments()), text);
		});
		toast.Dismissed([token](const ToastNotification &, const ToastDismissedEventArgs &how) {
			if (token.isEmpty() || how.Reason() != ToastDismissalReason::UserCanceled) return;
			QMetaObject::invokeMethod(qApp, [token] {
				if (!Active.contains(token) || !Handler.action) return;
				Active.remove(token);
				silence(token);
				forgetPictures(token);
				Handler.action(token, u"dismiss"_q, {});
			}, Qt::QueuedConnection);
		});
		if (!token.isEmpty()) Active.insert(token, toast);
		ToastNotificationManager::CreateToastNotifier(kApp).Show(toast);
	} catch (const winrt::hresult_error &error) {
		if (!token.isEmpty()) Active.remove(token);
		qWarning("Unable to post a notification (0x%08x).", unsigned(error.code()));
	}
}

// The person is in a notification, maybe writing an answer there.
bool inUse() {
	wchar_t name[64] = {};
	const auto window = GetForegroundWindow();
	return window && GetClassNameW(window, name, 64) && !wcscmp(name, L"Windows.UI.Core.CoreWindow");
}

bool listed(const QString &token) {
	try {
		for (const auto &toast : ToastNotificationManager::History().GetHistory(kApp)) {
			if (narrow(toast.Tag()) == token) return true;
		}
	} catch (const winrt::hresult_error &) {
	}
	return false;
}

}

namespace WinAlerts {

void install(Handlers handlers) {
	Handler = std::move(handlers);
	Pictures = std::make_unique<QTemporaryDir>();
	describe();
	CoRegisterClassObject(kClass, winrt::make<Factory>().get(), CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE, &Registration);
	// The tokens of an earlier run mean nothing now.
	try {
		ToastNotificationManager::History().Clear(kApp);
	} catch (const winrt::hresult_error &) {
	}
}

void post(const QString &token, const QJsonObject &info) {
	const auto update = info.value("update").toBool();
	if (Active.contains(token) != update) return;
	// One that the person already cleared does not come back.
	if (update && !listed(token)) return;
	// A new version takes the place of the old one, and with it what is being written there.
	if (update && inUse()) {
		const auto waits = Later.contains(token);
		Later.insert(token, info);
		if (!waits) QTimer::singleShot(1000, qApp, [token] {
			if (Later.contains(token)) post(token, Later.take(token));
		});
		return;
	}
	Later.remove(token);
	const auto call = info.value("kind") == "call";
	const auto sound = info.value("sound").toBool();
	const auto category = info.value("category").toString();
	// Also for a reply: when it can't go out, the window has to come to the front with its text.
	const auto button = [&](const QString &text, const QString &action, const QString &more = {}) {
		return u"<action activationType=\"foreground\" content=\"%1\" arguments=\"%2|%3\"%4/>"_q
			.arg(escaped(text), action, token, more);
	};
	auto actions = QString();
	if (call) {
		actions = button(QObject::tr("Answer"), u"answer"_q, u" hint-buttonStyle=\"Success\""_q)
			+ button(QObject::tr("Decline"), u"decline"_q, u" hint-buttonStyle=\"Critical\""_q);
	} else if (category == u"message") {
		actions = u"<input id=\"text\" type=\"text\" placeHolderContent=\"%1\"/>"_q.arg(escaped(QObject::tr("Reply")))
			+ button(QObject::tr("Send"), u"reply"_q, u" hint-inputId=\"text\""_q)
			+ button(QObject::tr("Mark as read"), u"markAsRead"_q);
	} else if (category == u"read") {
		actions = button(QObject::tr("Mark as read"), u"markAsRead"_q);
	}
	if (call && sound && Handler.watching()) {
		// The call is already on the screen. Only the ring is missing.
		auto folder = std::array<wchar_t, MAX_PATH>();
		GetWindowsDirectoryW(folder.data(), MAX_PATH);
		const auto ring = std::wstring(folder.data()) + L"\\Media\\Ring01.wav";
		Ringing = token;
		PlaySoundW(ring.c_str(), nullptr, SND_FILENAME | SND_ASYNC | SND_LOOP | SND_NODEFAULT);
	}
	const auto here = call && Handler.watching();
	const auto image = photo(token, info);
	// Windows doesn't say whether it shows the picture, so there is always something to read.
	const auto beside = image.isEmpty() ? QString() : info.value("photo_body").toString();
	const auto body = beside.isEmpty() ? info.value("body").toString() : beside;
	const auto xml = u"<toast launch=\"open|%1\"%2><visual><binding template=\"ToastGeneric\">"
		"<text hint-maxLines=\"1\">%3</text><text>%4</text>%5</binding></visual><actions>%6</actions>%7</toast>"_q
		.arg(token, call ? u" scenario=\"incomingCall\" useButtonStyle=\"true\""_q : QString(),
			escaped(info.value("title").toString()), escaped(body),
			image + picture(token, info), actions,
			!sound || here || update ? u"<audio silent=\"true\"/>"_q
			: call ? u"<audio src=\"ms-winsoundevent:Notification.Looping.Call\" loop=\"true\"/>"_q
			: u"<audio src=\"ms-winsoundevent:Notification.IM\"/>"_q);
	show(token, xml, update || here);
}

void withdraw(const QString &token) {
	silence(token);
	Later.remove(token);
	if (!Active.remove(token)) return;
	removeShown(token);
	forgetPictures(token);
}

void note(const QString &title, const QString &body) {
	show({}, u"<toast launch=\"open|\"><visual><binding template=\"ToastGeneric\"><text>%1</text><text>%2</text>"
		"</binding></visual><audio silent=\"true\"/></toast>"_q.arg(escaped(title), escaped(body)), false);
}

void stop() {
	silence({});
	for (const auto &token : Active.keys()) withdraw(token);
	if (Registration) CoRevokeClassObject(std::exchange(Registration, 0));
	Handler = {};
	Pictures.reset();
}

}
