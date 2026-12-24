#include "ChatScreen.h"

#include <QtCore/QPointer>

#import <AppKit/AppKit.h>

namespace {

bool locked = false;
bool dark = false;
bool elsewhere = false; // Another user of this Mac is at the screen.

// The block outlives this call, so all it uses comes by value: a block keeps copies of these, but only the address of
// what a lambda around it holds by reference.
void follow(NSMutableArray *tokens, NSNotificationCenter *center, NSNotificationName name, bool *state, bool value,
		QPointer<QObject> guard, std::function<void()> changed) {
	const auto token = [center addObserverForName:name object:nil queue:NSOperationQueue.mainQueue
		usingBlock:^(NSNotification *) {
			const auto before = ChatScreen::away();
			*state = value;
			if (guard && before != ChatScreen::away()) changed();
		}];
	[tokens addObject:@[ center, token ]];
}

}

bool ChatScreen::away() {
	return locked || dark || elsewhere;
}

void ChatScreen::watch(QObject *context, std::function<void()> changed) {
	const auto tokens = [NSMutableArray array];
	const auto system = NSDistributedNotificationCenter.defaultCenter;
	follow(tokens, system, @"com.apple.screenIsLocked", &locked, true, context, changed);
	follow(tokens, system, @"com.apple.screenIsUnlocked", &locked, false, context, changed);
	const auto desk = NSWorkspace.sharedWorkspace.notificationCenter;
	follow(tokens, desk, NSWorkspaceScreensDidSleepNotification, &dark, true, context, changed);
	follow(tokens, desk, NSWorkspaceScreensDidWakeNotification, &dark, false, context, changed);
	follow(tokens, desk, NSWorkspaceSessionDidResignActiveNotification, &elsewhere, true, context, changed);
	follow(tokens, desk, NSWorkspaceSessionDidBecomeActiveNotification, &elsewhere, false, context, changed);
	QObject::connect(context, &QObject::destroyed, [tokens] {
		for (NSArray *each in tokens) [(NSNotificationCenter*)each[0] removeObserver:each[1]];
	});
}
