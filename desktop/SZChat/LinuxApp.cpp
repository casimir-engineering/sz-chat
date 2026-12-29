// What the app is on a Linux desktop: one copy at a time, an icon in the panel, an entry among the programs, links.
#include "WinApp.h"
#include "ChatWindow.h"
#include "DesktopPch.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDir>
#include <QtCore/QElapsedTimer>
#include <QtCore/QFileInfo>
#include <QtCore/QJsonObject>
#include <QtCore/QPointer>
#include <QtCore/QProcess>
#include <QtCore/QSaveFile>
#include <QtCore/QSettings>
#include <QtCore/QSocketNotifier>
#include <QtCore/QStandardPaths>
#include <QtCore/QTimer>
#include <QtCore/QTranslator>
#include <QtGui/QCloseEvent>
#include <QtGui/QPainter>
#include <QtGui/QScreen>
#include <QtNetwork/QLocalServer>
#include <QtNetwork/QLocalSocket>
#include <QtWidgets/QApplication>
#include <QtWidgets/QDialog>
#include <QtWidgets/QMenu>
#include <QtWidgets/QStyle>
#include <QtWidgets/QStyleFactory>
#include <QtWidgets/QSystemTrayIcon>

#include <csignal>
#include <sys/socket.h>
#include <unistd.h>

namespace {

#ifdef SZCHAT_LOCAL_ONLY
const auto kEntry = u"app.shenzhen.szchat.local"_q;
#else
const auto kEntry = u"app.shenzhen.szchat"_q;
#endif

// Every text of SZ Chat goes through tr(), written for the Mac first.
class Words final : public QTranslator {
public:
	using QTranslator::QTranslator;
	bool isEmpty() const override { return false; }
	QString translate(const char *, const char *source, const char *, int) const override {
		static const auto exact = QHash<QByteArray, QString>{
			{ "Share…", u"Show in folder"_q },
			{ "Allow SZ Chat under System Settings › Privacy & Security › Microphone to record voice messages.",
				u"SZ Chat can’t use the microphone. Check it in this computer’s sound settings."_q },
			{ "Press ⌃⇧⌘4, drag across the code, then choose Paste picture.",
				u"Take a screenshot of the code, copy it, then choose Paste picture."_q },
			{ "This goes to the people who make SZ Chat, with the screen you were on, your language, "
				"your Mac model, and your SZ Chat and macOS versions.",
				u"This goes to the people who make SZ Chat, with the screen you were on, your language, "
				"your computer’s model, and your SZ Chat and Linux versions."_q },
			{ "Your key stays in this Mac’s keychain.", u"Your key stays on this computer."_q },
			{ "SZ Chat can’t open this Mac’s keychain. You’ll need to enter the key again after you quit SZ Chat.",
				u"SZ Chat can’t save your key on this computer. You’ll need to enter it again after you quit SZ Chat."_q },
			{ "Allow camera access in System Settings.",
				u"SZ Chat isn’t allowed to use the camera. Choose or paste a picture of the code instead."_q },
			{ "Open SZ Chat when I sign in to Windows", u"Open SZ Chat when I sign in to this computer"_q },
			{ "Couldn’t get the update ready to install. Check that this PC has free space, then try again.",
				u"Couldn’t get the update ready to install. Check that this computer has free space, then try again."_q },
		};
		const auto key = QByteArray(source);
		if (const auto found = exact.constFind(key); found != exact.cend()) return *found;
		if (!key.contains("Mac")) return {};
		return QString::fromUtf8(key).replace(u"this Mac"_q, u"this computer"_q).replace(u"This Mac"_q, u"This computer"_q);
	}

};

QLocalServer *Server = nullptr;
QSystemTrayIcon *Tray = nullptr;
bool OwnTheme = false;
int Ends[2] = { -1, -1 };

// One per person: the profile's place is in the name, and the folder is the person's own.
QString serverName() {
	const auto place = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation).toUtf8();
	const auto name = QCryptographicHash::hash(place, QCryptographicHash::Sha256).toHex().left(24);
	return QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation) + u'/' + kEntry + u'-' + QString::fromLatin1(name);
}

// Closing the window keeps SZ Chat beside the clock, so messages still arrive. Said once, when it first happens.
class Closing final : public QObject {
public:
	using QObject::QObject;

private:
	bool eventFilter(QObject *window, QEvent *event) override {
		if (event->type() != QEvent::Close) return false;
		QTimer::singleShot(0, this, [window = static_cast<QWidget*>(window)] {
			if (window->isVisible()) return;
			if (!WinApp::staysOpen()) {
				QCoreApplication::quit();
				return;
			}
			auto settings = QSettings();
			if (settings.value(u"window/closed"_q).toBool()) return;
			settings.setValue(u"window/closed"_q, true);
			WinAlerts::note(QObject::tr("SZ Chat is still open"),
				QObject::tr("You keep getting messages. To quit, right-click the SZ Chat icon in the panel."));
		});
		return false;
	}

};

// A dialog that grows, or belongs to a window near the edge, would end under the panel with its buttons.
class Fitting final : public QObject {
public:
	using QObject::QObject;

private:
	bool eventFilter(QObject *object, QEvent *event) override {
		if (event->type() != QEvent::Show && event->type() != QEvent::Resize) return false;
		const auto dialog = qobject_cast<QDialog*>(object);
		if (!dialog || !dialog->isWindow()) return false;
		QTimer::singleShot(0, dialog, [dialog] {
			if (!dialog->isVisible() || dialog->isMaximized() || dialog->isFullScreen()) return;
			const auto free = dialog->screen()->availableGeometry();
			const auto now = dialog->frameGeometry();
			const auto to = QPoint(std::max(free.left(), std::min(now.left(), free.right() + 1 - now.width())),
				std::max(free.top(), std::min(now.top(), free.bottom() + 1 - now.height())));
			if (to != now.topLeft()) dialog->move(to);
		});
		return false;
	}

};

QIcon trayIcon(bool unread) {
	const auto base = QIcon(u":/szchat/launcher.svg"_q);
	if (!unread) return base;
	auto result = QIcon();
	for (const auto size : { 16, 20, 24, 32, 48, 64 }) {
		auto image = base.pixmap(QSize(size, size), 1.);
		auto p = QPainter(&image);
		p.setRenderHint(QPainter::Antialiasing);
		const auto dot = size * 0.42;
		p.setPen(QPen(Qt::white, size / 16.));
		p.setBrush(QColor(0xE53935));
		p.drawEllipse(QRectF(size - dot - 0.5, size - dot - 0.5, dot, dot));
		p.end();
		result.addPixmap(image);
	}
	return result;
}

// The file the person started. What runs is unpacked from it, in another place each time.
QString program() {
	const auto image = qEnvironmentVariable("APPIMAGE");
	return image.isEmpty() ? QCoreApplication::applicationFilePath() : image;
}

QString quoted(QString path) {
	for (const auto sign : { u'\\', u'"', u'`', u'$' }) path.replace(sign, u"\\"_q + sign);
	// Once for the command and once for the file it stands in.
	return u'"' + path.replace(u"\\"_q, u"\\\\"_q).replace(u"%"_q, u"%%"_q) + u'"';
}

bool store(const QString &path, const QByteArray &text) {
	auto old = QFile(path);
	if (old.open(QIODevice::ReadOnly) && old.readAll() == text) return false;
	auto file = QSaveFile(path);
	return QDir().mkpath(QFileInfo(path).path()) && file.open(QIODevice::WriteOnly) && file.write(text) == text.size() && file.commit();
}

QByteArray entry(const QString &more) {
	return (u"[Desktop Entry]\nType=Application\nName=SZ Chat\nComment=Messages and calls with friends\nExec=%1 %2\n"
		"Icon=%3\nTerminal=false\nCategories=Network;InstantMessaging;Qt;\nStartupWMClass=%3\n"_q)
		.arg(quoted(program()), more, kEntry).toUtf8();
}

QString startFile() {
	return QStandardPaths::writableLocation(QStandardPaths::ConfigLocation) + u"/autostart/"_q + kEntry + u".desktop"_q;
}

QByteArray startEntry() {
	return entry(u"--quiet"_q) + "X-GNOME-Autostart-enabled=true\n";
}

// Among the programs, with its icon, and there for the links of linked apps. Looked at at every start: the file may be
// in another place now. Once it is deleted, the entry no longer shows.
void settle() {
#ifndef SZCHAT_LOCAL_ONLY
	if (qEnvironmentVariableIsEmpty("APPIMAGE")) return;
	const auto data = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	const auto icon = data + u"/icons/hicolor/256x256/apps/"_q + kEntry + u".png"_q;
	if (!QFile::exists(icon) && QDir().mkpath(QFileInfo(icon).path())) {
		QIcon(u":/szchat/launcher.svg"_q).pixmap(QSize(256, 256), 1.).save(icon, "PNG");
	}
	const auto folder = data + u"/applications"_q;
	const auto text = entry(u"--open %u"_q) + "TryExec=" + program().replace(u"\\"_q, u"\\\\"_q).toUtf8()
		+ "\nMimeType=x-scheme-handler/szchat;\nStartupNotify=true\n";
	if (!store(folder + u'/' + kEntry + u".desktop"_q, text)) return;
	QProcess::startDetached(u"/bin/sh"_q, { u"-c"_q,
		u"update-desktop-database \"$1\"; xdg-mime default \"$2\" x-scheme-handler/szchat"_q, u"szchat"_q, folder, kEntry + u".desktop"_q });
#endif
}

// The link that this start is for.
QString askedLink() {
	const auto words = QCoreApplication::arguments();
	const auto at = words.indexOf(u"--open"_q);
	return at > 0 ? words.value(at + 1) : QString();
}

// Signing out ends the app like this. What was typed is still saved.
void endWell() {
	if (::socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, Ends)) return;
	const auto notifier = new QSocketNotifier(Ends[1], QSocketNotifier::Read, qApp);
	QObject::connect(notifier, &QSocketNotifier::activated, qApp, [notifier] {
		notifier->setEnabled(false);
		QCoreApplication::quit();
	});
	for (const auto one : { SIGTERM, SIGHUP, SIGINT }) {
		std::signal(one, [](int) {
			const auto sign = 'q';
			[[maybe_unused]] const auto sent = ::write(Ends[0], &sign, 1);
		});
	}
}

}

namespace WinApp {

void prepare() {
	QGuiApplication::setDesktopFileName(kEntry);
	QApplication::setStyle(u"Fusion"_q);
	// Qt’s own part for fcitx isn’t in the app. fcitx also answers where Qt looks for ibus.
	if (qEnvironmentVariable("QT_IM_MODULE").startsWith(u"fcitx")) qputenv("QT_IM_MODULE", "ibus");
	// The desktop’s own windows for choosing files.
	if (!qEnvironmentVariableIsSet("QT_QPA_PLATFORMTHEME")) {
		qputenv("QT_QPA_PLATFORMTHEME", "xdgdesktopportal");
		OwnTheme = true;
	}
}

void speakWindows() {
	// Not for the programs that SZ Chat opens.
	if (OwnTheme) qunsetenv("QT_QPA_PLATFORMTHEME");
	QCoreApplication::installTranslator(new Words(qApp));
	endWell();
}

bool handOver(bool quiet) {
	auto socket = QLocalSocket();
	socket.connectToServer(serverName());
	const auto leaving = QCoreApplication::arguments().contains(u"--quit"_q);
	if (!socket.waitForConnected(500)) {
		if (leaving) return true;
		// What a copy left behind that didn’t end by itself.
		QLocalServer::removeServer(serverName());
		Server = new QLocalServer(qApp);
		Server->setSocketOptions(QLocalServer::UserAccessOption);
		Server->listen(serverName());
		return false;
	}
	if (leaving) {
		socket.write("quit\n");
		socket.waitForBytesWritten(1000);
		socket.waitForDisconnected(5000);
	} else if (!quiet) {
		const auto link = askedLink();
		// With this the desktop lets the window come forward.
		const auto token = qgetenv("XDG_ACTIVATION_TOKEN").toPercentEncoding();
		socket.write((link.isEmpty() ? QByteArray("show") : "open " + link.toUtf8().toBase64()) + ' ' + token + '\n');
		socket.waitForBytesWritten(1000);
		socket.waitForDisconnected(1000);
	}
	return true;
}

bool startsQuietly() {
	if (!QCoreApplication::arguments().contains(u"--quiet"_q)) return false;
	// At sign-in the panel may come after SZ Chat.
	auto waited = QElapsedTimer();
	waited.start();
	while (!QSystemTrayIcon::isSystemTrayAvailable() && waited.elapsed() < 8000) {
		QCoreApplication::processEvents(QEventLoop::AllEvents, 100);
		::usleep(100000);
	}
	return QSystemTrayIcon::isSystemTrayAvailable();
}

bool staysOpen() {
	return Tray && Tray->isVisible() && QSystemTrayIcon::isSystemTrayAvailable();
}

bool startsAtSignIn() {
	auto file = QFile(startFile());
	if (!file.open(QIODevice::ReadOnly)) return false;
	const auto text = file.readAll();
	return !text.contains("Hidden=true") && !text.contains("X-GNOME-Autostart-enabled=false");
}

void setStartsAtSignIn(bool enabled) {
	if (enabled) store(startFile(), startEntry());
	else QFile::remove(startFile());
}

void install(ChatWindow *window) {
	settle();
	if (startsAtSignIn()) store(startFile(), startEntry());
	if (Server) {
		QObject::connect(Server, &QLocalServer::newConnection, window, [window] {
			while (const auto socket = Server->nextPendingConnection()) {
				QObject::connect(socket, &QLocalSocket::disconnected, socket, &QObject::deleteLater);
				const auto read = [=] {
					if (!socket->canReadLine()) return;
					const auto words = socket->readLine().trimmed().split(' ');
					socket->disconnectFromServer();
					if (words[0] == "quit") return QCoreApplication::quit();
					const auto token = QByteArray::fromPercentEncoding(words.size() > 1 ? words.last() : QByteArray());
					if (words[0] == "open" && words.size() == 3) {
						if (!token.isEmpty()) qputenv("XDG_ACTIVATION_TOKEN", token);
						window->useCode(QString::fromUtf8(QByteArray::fromBase64(words[1])));
					} else if (words[0] == "open" && words.size() == 2) {
						window->useCode(QString::fromUtf8(QByteArray::fromBase64(words[1])));
					} else if (words[0] == "show") {
						if (!token.isEmpty()) qputenv("XDG_ACTIVATION_TOKEN", token);
						window->reopen();
					}
				};
				QObject::connect(socket, &QLocalSocket::readyRead, window, read);
				read();
			}
		});
	}
	if (const auto link = askedLink(); !link.isEmpty()) QTimer::singleShot(0, window, [=] { window->useCode(link); });
	// On a small screen the window would reach under the panel, and the message field with it.
	const auto room = window->screen()->availableGeometry().size() - QSize(16, window->style()->pixelMetric(QStyle::PM_TitleBarHeight) + 8);
	window->setMinimumSize(window->minimumSize().boundedTo(room));
	window->resize(window->size().boundedTo(room));
	const auto menu = new QMenu(window);
	menu->addAction(QObject::tr("Open SZ Chat"), window, &ChatWindow::reopen);
	menu->addSeparator();
	menu->addAction(QObject::tr("Quit SZ Chat"), qApp, &QCoreApplication::quit);
	Tray = new QSystemTrayIcon(trayIcon(false), window);
	Tray->setToolTip(QObject::tr("SZ Chat"));
	Tray->setContextMenu(menu);
	QObject::connect(Tray, &QSystemTrayIcon::activated, window, [window](QSystemTrayIcon::ActivationReason reason) {
		if (reason == QSystemTrayIcon::Trigger || reason == QSystemTrayIcon::DoubleClick) window->reopen();
	});
	Tray->show();
	qApp->setQuitOnLastWindowClosed(false);
	window->installEventFilter(new Closing(window));
	qApp->installEventFilter(new Fitting(window));
	WinAlerts::install({
		[weak = QPointer<ChatWindow>(window)](QString token, QString action, QString text) {
			if (!weak) return;
			if (token.isEmpty()) weak->reopen();
			else weak->notificationAction(token, action, text);
		},
		[weak = QPointer<ChatWindow>(window)] {
			return weak && weak->isActiveWindow() && weak->isVisible() && !weak->isMinimized();
		},
	});
	QObject::connect(window, &ChatWindow::postAlert, window, [](QString token, QJsonObject info) {
		WinAlerts::post(token, info);
	});
	QObject::connect(window, &ChatWindow::removeAlert, window, [](QString token) { WinAlerts::withdraw(token); });
	QObject::connect(window, &ChatWindow::unreadBadge, window, [window](int count) {
		Tray->setIcon(trayIcon(count > 0));
		Tray->setToolTip(count > 0 ? QObject::tr("SZ Chat · %1 unread").arg(count) : QObject::tr("SZ Chat"));
		qApp->setBadgeNumber(count);
	});
	QObject::connect(qApp, &QCoreApplication::aboutToQuit, window, [] {
		WinAlerts::stop();
		Tray->hide();
	});
}

}
