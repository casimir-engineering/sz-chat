#include "WinApp.h"
#include "ChatWindow.h"
#include "DesktopPch.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDir>
#include <QtCore/QJsonObject>
#include <QtCore/QPointer>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtCore/QTranslator>
#include <QtCore/QTimer>
#include <QtGui/QCloseEvent>
#include <QtGui/QPainter>
#include <QtGui/QScreen>
#include <QtNetwork/QLocalServer>
#include <QtNetwork/QLocalSocket>
#include <QtWidgets/QApplication>
#include <QtWidgets/QDialog>
#include <QtWidgets/QMenu>
#include <QtWidgets/QStyle>
#include <QtWidgets/QSystemTrayIcon>

#include <windows.h>
#include <shobjidl.h>
#include <wrl/client.h>

namespace {

const auto kRun = u"HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run"_q;
// Task Manager and Windows Settings note here that the person turned a start entry off.
const auto kApproved = u"HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"_q;
const auto kEntry = u"SZ Chat"_q;

// Every text of SZ Chat goes through tr(), written for the Mac first.
class Words final : public QTranslator {
public:
	using QTranslator::QTranslator;
	bool isEmpty() const override { return false; }
	QString translate(const char *, const char *source, const char *, int) const override {
		static const auto exact = QHash<QByteArray, QString>{
			{ "Share…", u"Show in folder"_q },
			{ "Allow SZ Chat under System Settings › Privacy & Security › Microphone to record voice messages.",
				u"To record voice messages, turn on “Let desktop apps access your microphone” in Windows Settings › Privacy & security › Microphone."_q },
			{ "Press ⌃⇧⌘4, drag across the code, then choose Paste picture.",
				u"Press Windows+Shift+S, drag across the code, then choose Paste picture."_q },
			{ "This goes to the people who make SZ Chat, with the screen you were on, your language, "
				"your Mac model, and your SZ Chat and macOS versions.",
				u"This goes to the people who make SZ Chat, with the screen you were on, your language, "
				"your computer’s model, and your SZ Chat and Windows versions."_q },
			{ "Your key stays in this Mac’s keychain.", u"Your key stays on this PC, with your other passwords in Windows."_q },
			{ "SZ Chat can’t open this Mac’s keychain. You’ll need to enter the key again after you quit SZ Chat.",
				u"SZ Chat can’t save your key on this PC. You’ll need to enter it again after you quit SZ Chat."_q },
		};
		const auto key = QByteArray(source);
		if (const auto found = exact.constFind(key); found != exact.cend()) return *found;
		if (!key.contains("Mac")) return {};
		return QString::fromUtf8(key).replace(u"this Mac"_q, u"this PC"_q).replace(u"This Mac"_q, u"This PC"_q);
	}

};

QLocalServer *Server = nullptr;
QSystemTrayIcon *Tray = nullptr;

// One per person: the profile's place is in the name.
QString serverName() {
	const auto place = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation).toUtf8();
	const auto name = QCryptographicHash::hash(place, QCryptographicHash::Sha256).toHex().left(24);
#ifdef SZCHAT_LOCAL_ONLY
	return u"szchat-local-"_q + QString::fromLatin1(name);
#else
	return u"szchat-app-"_q + QString::fromLatin1(name);
#endif
}

// Closing the window keeps SZ Chat next to the clock, so messages still arrive. Said once, when it first happens.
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
				QObject::tr("You keep getting messages. To quit, right-click the SZ Chat icon next to the clock."));
		});
		return false;
	}

};

// A dialog that grows, or belongs to a window near the edge, would end under the taskbar with its buttons.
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

QString startCommand() {
	return u"\"%1\" --quiet"_q.arg(QDir::toNativeSeparators(QCoreApplication::applicationFilePath()));
}

// The link that this start is for.
QString askedLink() {
	const auto words = QCoreApplication::arguments();
	const auto at = words.indexOf(u"--open"_q);
	auto link = at > 0 ? words.value(at + 1) : QString();
	// Windows puts a slash of its own before the question mark: szchat://connect/?v=1
	if (const auto query = link.indexOf(u"/?"_q); query > 0 && query == link.indexOf(u'?') - 1) link.remove(query, 1);
	return link;
}

// A link comes from anywhere, so nothing in it may end the program.
bool askedToQuit() {
	const auto words = QCoreApplication::arguments();
	return words.contains(u"--quit"_q) && !words.contains(u"--open"_q);
}

// So that a browser hands over the links of linked apps. Written at every start: the program may be in another place now.
void takeLinks() {
#ifndef SZCHAT_LOCAL_ONLY
	auto links = QSettings(u"HKEY_CURRENT_USER\\Software\\Classes\\szchat"_q, QSettings::NativeFormat);
	const auto command = u"\"%1\" --open \"%2\""_q.arg(QDir::toNativeSeparators(QCoreApplication::applicationFilePath()), u"%1"_q);
	if (links.value(u"shell/open/command/."_q) == command) return;
	links.setValue(u"."_q, u"URL:SZ Chat"_q);
	links.setValue(u"URL Protocol"_q, QString());
	links.setValue(u"shell/open/command/."_q, command);
#endif
}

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

// The number on the taskbar button, as other Windows apps show it.
void taskbarCount(QWidget *window, int count) {
	static auto bar = Microsoft::WRL::ComPtr<ITaskbarList3>();
	if (!bar && (FAILED(CoCreateInstance(CLSID_TaskbarList, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&bar)))
			|| FAILED(bar->HrInit()))) {
		bar.Reset();
		return;
	}
	const auto handle = reinterpret_cast<HWND>(window->winId());
	if (count <= 0) {
		bar->SetOverlayIcon(handle, nullptr, L"");
		return;
	}
	const auto size = GetSystemMetrics(SM_CXSMICON) * 2;
	auto image = QImage(size, size, QImage::Format_ARGB32_Premultiplied);
	image.fill(Qt::transparent);
	auto p = QPainter(&image);
	p.setRenderHint(QPainter::Antialiasing);
	p.setPen(Qt::NoPen);
	p.setBrush(QColor(0xE53935));
	p.drawEllipse(image.rect());
	auto font = QApplication::font();
	font.setPixelSize(count > 9 ? size * 9 / 16 : size * 11 / 16);
	font.setWeight(QFont::DemiBold);
	p.setFont(font);
	p.setPen(Qt::white);
	p.drawText(image.rect(), Qt::AlignCenter, count > 99 ? u"99"_q : QString::number(count));
	p.end();
	const auto icon = image.toHICON();
	const auto words = QObject::tr("%n unread chat(s)", nullptr, count);
	bar->SetOverlayIcon(handle, icon, reinterpret_cast<LPCWSTR>(words.utf16()));
	DestroyIcon(icon);
}

}

namespace WinApp {

void prepare() {
#ifdef SZCHAT_LOCAL_ONLY
	SetCurrentProcessExplicitAppUserModelID(L"Shenzhen.SZChat.Local");
#else
	SetCurrentProcessExplicitAppUserModelID(L"Shenzhen.SZChat");
#endif
}

void speakWindows() {
	QCoreApplication::installTranslator(new Words(qApp));
}

bool handOver(bool quiet) {
	auto socket = QLocalSocket();
	socket.connectToServer(serverName());
	if (!socket.waitForConnected(500)) {
		if (askedToQuit()) return true;
		Server = new QLocalServer(qApp);
		Server->setSocketOptions(QLocalServer::UserAccessOption);
		Server->listen(serverName());
		return false;
	}
	if (askedToQuit()) {
		// From the installer, before it replaces this version. The other SZ Chat saves and leaves.
		socket.write("quit\n");
		socket.waitForBytesWritten(1000);
		socket.waitForDisconnected(5000);
	} else if (!quiet) {
		// Windows lets only the app in front bring a window forward. This start was the person's own click.
		AllowSetForegroundWindow(ASFW_ANY);
		const auto link = askedLink();
		socket.write(link.isEmpty() ? QByteArray("show\n") : "open " + link.toUtf8().toBase64() + '\n');
		socket.waitForBytesWritten(1000);
		socket.waitForDisconnected(1000);
	}
	return true;
}

bool startsQuietly() {
	return QCoreApplication::arguments().contains(u"--quiet"_q) && QSystemTrayIcon::isSystemTrayAvailable();
}

bool staysOpen() {
	return Tray && Tray->isVisible() && QSystemTrayIcon::isSystemTrayAvailable();
}

bool startsAtSignIn() {
	if (!QSettings(kRun, QSettings::NativeFormat).contains(kEntry)) return false;
	const auto approved = QSettings(kApproved, QSettings::NativeFormat).value(kEntry).toByteArray();
	return approved.isEmpty() || !(approved[0] & 1);
}

void setStartsAtSignIn(bool enabled) {
	auto run = QSettings(kRun, QSettings::NativeFormat);
	if (!enabled) {
		run.remove(kEntry);
		return;
	}
	run.setValue(kEntry, startCommand());
	QSettings(kApproved, QSettings::NativeFormat).remove(kEntry);
}

void install(ChatWindow *window) {
	// The program may be in another place than when the person asked for this.
	if (auto run = QSettings(kRun, QSettings::NativeFormat); run.contains(kEntry) && run.value(kEntry) != startCommand()) {
		run.setValue(kEntry, startCommand());
	}
	if (Server) {
		QObject::connect(Server, &QLocalServer::newConnection, window, [window] {
			while (const auto socket = Server->nextPendingConnection()) {
				QObject::connect(socket, &QLocalSocket::disconnected, socket, &QObject::deleteLater);
				QObject::connect(socket, &QLocalSocket::readyRead, window, [=] {
					const auto word = socket->readAll();
					socket->disconnectFromServer();
					if (word.startsWith("show")) window->reopen();
					else if (word.startsWith("open ")) window->useCode(QString::fromUtf8(QByteArray::fromBase64(word.mid(5).trimmed())));
					else if (word.startsWith("quit")) QCoreApplication::quit();
				});
			}
		});
	}
	takeLinks();
	if (const auto link = askedLink(); !link.isEmpty()) QTimer::singleShot(0, window, [=] { window->useCode(link); });
	// On a small screen the window would reach under the taskbar, and the message field with it.
	const auto free = window->screen()->availableGeometry();
	const auto title = window->style()->pixelMetric(QStyle::PM_TitleBarHeight) + 8;
	const auto room = free.size() - QSize(16, title);
	window->setMinimumSize(window->minimumSize().boundedTo(room));
	window->resize(window->size().boundedTo(room));
	window->move(free.x() + (free.width() - window->width()) / 2 - 8, free.y() + (free.height() - title - window->height()) / 2);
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
		taskbarCount(window, count);
	});
	QObject::connect(qApp, &QCoreApplication::aboutToQuit, window, [] {
		WinAlerts::stop();
		Tray->hide();
	});
}

}
