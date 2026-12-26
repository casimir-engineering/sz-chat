#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import "SZChatMedia-Swift.h"

#include "MacUpdate.h"
#include "UpdateDifference.h"

#include <QtCore/QPointer>
#include <QtGui/QAction>
#include <QtWidgets/QApplication>
#include <QtWidgets/QMainWindow>
#include <QtWidgets/QMenuBar>
#include <QtWidgets/QPushButton>

void StartMacUpdates(
		QPushButton *button,
		std::function<bool(const QString &)> approve,
		std::function<void(const QString &)> notify) {
	const auto action = new QAction(button);
	action->setMenuRole(QAction::ApplicationSpecificRole);
	if (const auto window = qobject_cast<QMainWindow*>(button->window())) {
		window->menuBar()->addMenu(QObject::tr("SZ Chat"))->addAction(action);
	}
	const auto weak = QPointer<QPushButton>(button);
	const auto updater = [SZMacUpdate shared];
	updater.rebuild = ^BOOL(NSString *app, NSString *file, NSString *from, NSInteger size, NSString *sha256, NSString *result, NSString *work) {
		const auto difference = UpdateDifference{
			QString::fromNSString(file), QString::fromNSString(from).toLatin1(), size, QString::fromNSString(sha256).toLatin1() };
		return ApplyUpdateDifference(QString::fromNSString(app), difference, QString::fromNSString(result), QString::fromNSString(work));
	};
	const auto check = QObject::tr("Check for updates");
	button->setText(check);
	action->setText(check);
	updater.changed = ^(NSString *type, NSInteger value, NSString *notes) {
		if (!weak) return;
		const auto state = QString::fromNSString(type);
		const auto ready = state == u"ready";
		auto title = check;
		auto message = QString();
		auto busy = false;
		if (state == u"checking") {
			title = QObject::tr("Checking…");
			busy = true;
		} else if (state == u"downloading") {
			title = QObject::tr("Downloading · %1%").arg(value);
			busy = true;
		} else if (state == u"verifying") {
			title = QObject::tr("Verifying update…");
			busy = true;
		} else if (ready) {
			title = QObject::tr("Restart to update");
			message = QObject::tr("Build %1 is ready.").arg(value);
		} else if (state == u"current") {
			title = QObject::tr("Up to date · %1").arg(value);
		} else {
			title = QObject::tr("Retry update");
			message = (state == u"invalid") ? QObject::tr("Update verification failed.")
				: (state == u"incompatible") ? QObject::tr("This update requires a newer macOS.")
				: (state == u"rollback") ? QObject::tr("Update failed. Your installed version was restored.")
				: (state == u"unprepared") ? QObject::tr("Couldn’t get the update ready to install. Check that your Mac has free space, then try again.")
				: QObject::tr("Couldn’t check for or download an update. Check your internet connection, then try again.");
		}
		weak->setProperty("updateState", state);
		weak->setProperty("updateBuild", ready ? int(value) : 0);
		weak->setProperty("updateNotes", QString::fromNSString(notes));
		weak->setText(title);
		weak->setAccessibleName(title);
		weak->setToolTip(message.isEmpty() ? check : message);
		weak->setEnabled(!busy);
		action->setEnabled(!busy);
		action->setText((state == u"current") ? check : title);
		if (ready || state == u"rollback" || (!message.isEmpty() && weak->isVisible())) notify(message);
	};
	QObject::connect(action, &QAction::triggered, button, &QPushButton::click);
	QObject::connect(button, &QPushButton::clicked, button, [=] {
		const auto build = button->property("updateBuild").toInt();
		if (!build) {
			[updater check];
			return;
		}
		const auto notes = button->property("updateNotes").toString();
		const auto prompt = QObject::tr("Restart SZ Chat to install build %1?").arg(build)
			+ (notes.isEmpty() ? QString() : QString::fromUtf8("\n\n") + notes);
		if (approve(prompt) && [updater approve:build]) QCoreApplication::quit();
	});
	[updater start];
}

void MacUpdateHint(int build) {
	[[SZMacUpdate shared] push:build];
}

void FinishMacUpdates() {
	[[SZMacUpdate shared] finish];
}
