#pragma once

#include <QtCore/QString>

#include <functional>

class ChatWindow;
class QJsonObject;

namespace WinApp {

// Before the first window: the name Windows groups windows and notifications under.
void prepare();
// The words that differ from the Mac.
void speakWindows();
// True if SZ Chat already runs for this person. That one comes to the front, unless this start is a quiet one.
bool handOver(bool quiet);
// The icon next to the clock, notifications, and the count on the taskbar.
void install(ChatWindow *window);
// Whether closing the window leaves SZ Chat reachable.
bool staysOpen();
// Started by Windows at sign-in, or by an update that began with the window closed.
bool startsQuietly();

bool startsAtSignIn();
void setStartsAtSignIn(bool enabled);

}

namespace WinAlerts {

struct Handlers {
	std::function<void(QString token, QString action, QString text)> action;
	std::function<bool()> watching; // The window is in front of the person.
};

void install(Handlers handlers);
void post(const QString &token, const QJsonObject &info);
void withdraw(const QString &token);
void note(const QString &title, const QString &body);
void stop();

}
