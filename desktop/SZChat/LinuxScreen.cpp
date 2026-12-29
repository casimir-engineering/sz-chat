// When nobody can see the screen on Linux: locked, or with the screen saver on.
#include "ChatScreen.h"

#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusPendingCallWatcher>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusPendingReply>

namespace {

bool hidden = false;

class Watch final : public QObject {
	Q_OBJECT
public:
	Watch(QObject *parent, std::function<void()> tell) : QObject(parent), _tell(std::move(tell)) {
		// Desktops differ in which of these they speak.
		for (const auto &[service, path] : {
				std::pair(QStringLiteral("org.freedesktop.ScreenSaver"), QStringLiteral("/org/freedesktop/ScreenSaver")),
				std::pair(QStringLiteral("org.gnome.ScreenSaver"), QStringLiteral("/org/gnome/ScreenSaver")),
				std::pair(QStringLiteral("org.cinnamon.ScreenSaver"), QStringLiteral("/org/cinnamon/ScreenSaver")),
				std::pair(QStringLiteral("org.mate.ScreenSaver"), QStringLiteral("/org/mate/ScreenSaver")) }) {
			QDBusConnection::sessionBus().connect({}, path, service, QStringLiteral("ActiveChanged"), this, SLOT(changed(bool)));
		}
	}
	~Watch() override { hidden = false; }

private Q_SLOTS:
	void changed(bool active) {
		if (std::exchange(hidden, active) != active) _tell();
	}

private:
	std::function<void()> _tell;

};

}

bool ChatScreen::away() {
	return hidden;
}

void ChatScreen::watch(QObject *context, std::function<void()> changed) {
	new Watch(context, std::move(changed));
}

#include "LinuxScreen.moc"
