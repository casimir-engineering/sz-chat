#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>

#include "ChatWindow.h"

#include <QtCore/QPointer>
#include <QtWidgets/QApplication>

// The main thread owns the current invitation. No peer, call or account
// identifiers leave the app. A click may reopen the UI but never answer.
@interface SZCallAlerts : NSObject<UNUserNotificationCenterDelegate>
- (instancetype)initWithWindow:(ChatWindow *)window;
- (void)ring;
- (void)stop;
@end

@implementation SZCallAlerts {
	QPointer<ChatWindow> _window;
	NSString *_token;
}

- (instancetype)initWithWindow:(ChatWindow *)window {
	self = [super init];
	if (self) {
		_window = window;
		[NSAppleEventManager.sharedAppleEventManager setEventHandler:self
			andSelector:@selector(reopen:reply:)
			forEventClass:kCoreEventClass andEventID:kAEReopenApplication];
		const auto center = UNUserNotificationCenter.currentNotificationCenter;
		center.delegate = self;
		[center requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionSound
			completionHandler:^(BOOL granted, NSError *error) {
				if (error) qWarning("Unable to request call notifications (%ld).", long(error.code));
			}];
	}
	return self;
}

- (void)reopen:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
	if (_window) _window->reopen();
}

- (void)removeAlert:(NSString *)token {
	const auto center = UNUserNotificationCenter.currentNotificationCenter;
	[center removePendingNotificationRequestsWithIdentifiers:@[token]];
	[center removeDeliveredNotificationsWithIdentifiers:@[token]];
}

- (void)stop {
	if (!_token) return;
	[self removeAlert:_token];
	_token = nil;
}

- (void)ring {
	if (_token) return;
	NSString *token = _token = NSUUID.UUID.UUIDString;
	const auto content = [UNMutableNotificationContent new];
	content.title = @"Incoming call";
	content.body = @"Open SZ Chat to answer or decline.";
	// Use the notification sound path so macOS can honor Focus and mute.
	content.sound = UNNotificationSound.defaultSound;
	const auto request = [UNNotificationRequest requestWithIdentifier:token content:content trigger:nil];
	[UNUserNotificationCenter.currentNotificationCenter addNotificationRequest:request
		withCompletionHandler:^(NSError *error) {
			if (error) qWarning("Unable to post call notification (%ld).", long(error.code));
			dispatch_async(dispatch_get_main_queue(), ^{
				// Cancellation may have raced with delivery to Notification Center.
				if (![self->_token isEqual:token]) [self removeAlert:token];
			});
		}];
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
		willPresentNotification:(UNNotification *)notification
		withCompletionHandler:(void (^)(UNNotificationPresentationOptions))complete {
	dispatch_async(dispatch_get_main_queue(), ^{
		if (![self->_token isEqual:notification.request.identifier]) {
			complete(UNNotificationPresentationOptionNone);
			return;
		}
		// The active call panel is already a full visual alert.
		complete(self->_window && self->_window->isActiveWindow() && self->_window->isVisible()
				&& !self->_window->isMinimized()
			? UNNotificationPresentationOptionSound
			: UNNotificationPresentationOptionSound | UNNotificationPresentationOptionBanner);
	});
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
		didReceiveNotificationResponse:(UNNotificationResponse *)response
		withCompletionHandler:(void (^)(void))complete {
	dispatch_async(dispatch_get_main_queue(), ^{
		if (self->_window && [self->_token isEqual:response.notification.request.identifier]
				&& [response.actionIdentifier isEqual:UNNotificationDefaultActionIdentifier]) {
			self->_window->reopen();
		}
		complete();
	});
}

@end

void InstallMacCallAlerts(ChatWindow *window) {
	qApp->setQuitOnLastWindowClosed(false);
	const auto alerts = [[SZCallAlerts alloc] initWithWindow:window];
	QObject::connect(window, &ChatWindow::ringingChanged, window, [alerts](bool ringing) {
		if (ringing) [alerts ring];
		else [alerts stop];
	});
	QObject::connect(qApp, &QApplication::applicationStateChanged, window, [window](Qt::ApplicationState state) {
		if (state == Qt::ApplicationActive && window->isHidden()) window->reopen();
	});
	QObject::connect(qApp, &QApplication::aboutToQuit, window, [alerts] { [alerts stop]; });
}
