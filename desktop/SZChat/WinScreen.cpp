// When nobody can see the screen on Windows: locked, dark, or with another user at it.
#include "ChatScreen.h"

#include <QtCore/QPointer>

#include <windows.h>
#include <wtsapi32.h>

namespace {

bool locked = false;
bool dark = false;
bool elsewhere = false;
std::function<void()> tell;

LRESULT CALLBACK heard(HWND window, UINT message, WPARAM what, LPARAM more) {
	const auto before = ChatScreen::away();
	if (message == WM_WTSSESSION_CHANGE) {
		if (what == WTS_SESSION_LOCK) locked = true;
		else if (what == WTS_SESSION_UNLOCK) locked = false;
		else if (what == WTS_CONSOLE_DISCONNECT || what == WTS_REMOTE_DISCONNECT) elsewhere = true;
		else if (what == WTS_CONSOLE_CONNECT || what == WTS_REMOTE_CONNECT) elsewhere = false;
	} else if (message == WM_POWERBROADCAST && what == PBT_POWERSETTINGCHANGE) {
		const auto setting = reinterpret_cast<const POWERBROADCAST_SETTING*>(more);
		if (setting->PowerSetting == GUID_SESSION_DISPLAY_STATUS) dark = !setting->Data[0];
	}
	if (tell && before != ChatScreen::away()) tell();
	return DefWindowProcW(window, message, what, more);
}

}

bool ChatScreen::away() {
	return locked || dark || elsewhere;
}

void ChatScreen::watch(QObject *context, std::function<void()> changed) {
	auto kind = WNDCLASSW();
	kind.lpfnWndProc = heard;
	kind.hInstance = GetModuleHandleW(nullptr);
	kind.lpszClassName = L"SZChatScreen";
	RegisterClassW(&kind);
	const auto window = CreateWindowExW(0, kind.lpszClassName, L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, kind.hInstance, nullptr);
	if (!window) return;
	tell = std::move(changed);
	WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
	const auto power = RegisterPowerSettingNotification(window, &GUID_SESSION_DISPLAY_STATUS, DEVICE_NOTIFY_WINDOW_HANDLE);
	QObject::connect(context, &QObject::destroyed, [=] {
		tell = nullptr;
		if (power) UnregisterPowerSettingNotification(power);
		WTSUnRegisterSessionNotification(window);
		DestroyWindow(window);
	});
}
