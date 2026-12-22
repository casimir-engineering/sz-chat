#include "DesktopPch.h"
#include "ChatWindow.h"
#include "FriendsClient.h"
#include "MacUpdate.h"

#include <QtCore/QStandardPaths>
#include <QtWidgets/QApplication>

#if defined(Q_OS_MACOS) && !defined(SZCHAT_LOCAL_ONLY)
void InstallMacCallAlerts(ChatWindow *window);
#endif

int main(int argc, char *argv[]) {
	auto app = QApplication(argc, argv);
#ifdef SZCHAT_LOCAL_ONLY
	QStandardPaths::setTestModeEnabled(true);
#endif
	app.setApplicationName(u"SZ Chat"_q);
	app.setApplicationDisplayName(u"SZ Chat"_q);
	app.setOrganizationName(u"Shenzhen"_q);
#ifdef SZCHAT_LOCAL_ONLY
	app.setOrganizationDomain(u"local.shenzhen.app"_q);
#else
	app.setOrganizationDomain(u"shenzhen.app"_q);
#endif
	app.setApplicationVersion(QString::fromLatin1(SZCHAT_VERSION));
	app.setWindowIcon(QIcon(u":/szchat/launcher.svg"_q));

	auto client = FriendsClient();
	auto window = ChatWindow(&client);
#if defined(Q_OS_MACOS) && !defined(SZCHAT_LOCAL_ONLY)
	if (app.platformName() == u"cocoa") InstallMacCallAlerts(&window);
#endif
	window.show();
	client.start();
	const auto result = app.exec();
	client.stop();
#ifdef SZCHAT_MAC_UPDATES
	FinishMacUpdates();
#endif
	return result;
}
