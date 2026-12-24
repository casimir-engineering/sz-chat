#include "ChatScreen.h"

#include <QtCore/QPointer>

#import <AppKit/AppKit.h>

namespace {

bool locked = false;
bool dark = false;
bool elsewhere = false; // Another user of this Mac is at the screen.

}

bool ChatScreen::away() {
	return locked || dark || elsewhere;
}

void ChatScreen::watch(QObject *context, std::function<void()> changed) {
	const auto guard = QPointer<QObject>(context);
	auto tokens = [NSMutableArray array];
	const auto add = [&](NSNotificationCenter *center, NSNotificationName name, bool *state, bool value) {
		[tokens addObject:@[ center, [center addObserverForName:name object:nil queue:NSOperationQueue.mainQueue
			usingBlock:^(NSNotification *) {
				const auto before = away();
				*state = value;
				if (guard && before != away()) changed();
			}] ]];
	};
	const auto system = NSDistributedNotificationCenter.defaultCenter;
	add(system, @"com.apple.screenIsLocked", &locked, true);
	add(system, @"com.apple.screenIsUnlocked", &locked, false);
	const auto desk = NSWorkspace.sharedWorkspace.notificationCenter;
	add(desk, NSWorkspaceScreensDidSleepNotification, &dark, true);
	add(desk, NSWorkspaceScreensDidWakeNotification, &dark, false);
	add(desk, NSWorkspaceSessionDidResignActiveNotification, &elsewhere, true);
	add(desk, NSWorkspaceSessionDidBecomeActiveNotification, &elsewhere, false);
	QObject::connect(context, &QObject::destroyed, [tokens] {
		for (NSArray *each in tokens) [(NSNotificationCenter*)each[0] removeObserver:each[1]];
	});
}
