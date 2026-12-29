// Adapted from Telegram Desktop, platform/mac/notifications_manager_mac_un.mm.
// The opaque route token, user actions and in-flight cancellation follow UNManager.
#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>

#include "ChatWindow.h"
#include "ChatPreview.h"
#include "ChatStyle.h"

#include <QtCore/QTemporaryDir>

#include <QtCore/QPointer>
#include <QtWidgets/QApplication>

namespace {

UNNotificationCategory *category(NSString *name, NSArray<UNNotificationAction *> *actions) {
	return [UNNotificationCategory categoryWithIdentifier:name actions:actions intentIdentifiers:@[]
		options:UNNotificationCategoryOptionCustomDismissAction];
}

NSSet<UNNotificationCategory *> *categories() {
	const auto secure = UNNotificationActionOptionAuthenticationRequired;
	const auto reply = [UNTextInputNotificationAction actionWithIdentifier:@"reply"
		title:@"Reply" options:secure textInputButtonTitle:@"Send" textInputPlaceholder:@""];
	const auto read = [UNNotificationAction actionWithIdentifier:@"markAsRead" title:@"Mark as Read" options:secure];
	const auto answer = [UNNotificationAction actionWithIdentifier:@"answer" title:@"Answer"
		options:secure | UNNotificationActionOptionForeground];
	const auto decline = [UNNotificationAction actionWithIdentifier:@"decline" title:@"Decline"
		options:UNNotificationActionOptionDestructive];
	return [NSSet setWithObjects:category(@"message", @[reply, read]),
		category(@"read", @[read]), category(@"call", @[answer, decline]), nil];
}

} // namespace

@interface SZChatAlerts : NSObject<UNUserNotificationCenterDelegate>
- (instancetype)initWithWindow:(ChatWindow *)window;
- (void)post:(NSString *)token content:(const QJsonObject &)info;
- (void)withdraw:(NSString *)token;
- (void)stop;
@end

@implementation SZChatAlerts {
	QPointer<ChatWindow> _window;
	NSMutableSet<NSString *> *_active;
	UNUserNotificationCenter *_center;
}

- (instancetype)initWithWindow:(ChatWindow *)window {
	self = [super init];
	if (self) {
		_window = window;
		_active = [NSMutableSet set];
		[NSAppleEventManager.sharedAppleEventManager setEventHandler:self
			andSelector:@selector(reopen:reply:)
			forEventClass:kCoreEventClass andEventID:kAEReopenApplication];
		_center = UNUserNotificationCenter.currentNotificationCenter;
		_center.delegate = self;
		// Previous processes' route tokens cannot identify this session.
		[_center removeAllPendingNotificationRequests];
		[_center removeAllDeliveredNotifications];
		[_center setNotificationCategories:categories()];
		[_center requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionSound
			completionHandler:^(BOOL granted, NSError *error) {
				if (error) qWarning("Unable to request notifications (%ld).", long(error.code));
			}];
	}
	return self;
}

- (void)reopen:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
	if (_window) _window->reopen();
}

- (void)withdraw:(NSString *)token {
	[_active removeObject:token];
	[_center removePendingNotificationRequestsWithIdentifiers:@[token]];
	[_center removeDeliveredNotificationsWithIdentifiers:@[token]];
}

- (void)stop {
	for (NSString *token in _active.allObjects) [self withdraw:token];
	[NSAppleEventManager.sharedAppleEventManager removeEventHandlerForEventClass:kCoreEventClass
		andEventID:kAEReopenApplication];
	if (_center.delegate == self) _center.delegate = nil;
}

- (void)post:(NSString *)token content:(const QJsonObject &)info {
	const auto update = info.value("update").toBool();
	if ([_active containsObject:token] != update) return;
	[_active addObject:token];
	const auto content = [UNMutableNotificationContent new];
	content.title = info.value("title").toString().toNSString();
	content.body = info.value("body").toString().toNSString();
	content.threadIdentifier = info.value("group").toString().toNSString();
	content.categoryIdentifier = info.value("category").toString().toNSString();
	if (info.value("sound").toBool()) {
		content.sound = [UNNotificationSound soundNamed:info.value("kind") == "call"
			? @"call_incoming.caf" : @"msg_incoming.caf"];
	}
	// Telegram renders the userpic into a temporary attachment. Keep it
	// private and alive until the notification center takes its copy.
	const auto temp = info.value("private").toBool() ? nullptr : std::make_shared<QTemporaryDir>();
	const auto shown = temp && temp->isValid()
		? ChatPreview::thumbnail(info.value("photo").toString(), ChatPreview::kAlertPhoto) : QPixmap();
	if (!shown.isNull()) {
		const auto path = temp->filePath("photo.png");
		const auto photo = shown.save(path, "PNG") ? [UNNotificationAttachment attachmentWithIdentifier:@"photo"
			URL:[NSURL fileURLWithPath:path.toNSString()] options:nil error:nullptr] : nil;
		if (photo) {
			content.attachments = @[photo];
			if (info.contains("photo_body")) content.body = info.value("photo_body").toString().toNSString();
		}
	}
	if (!content.attachments.count && temp && temp->isValid() && !info.value("title").toString().isEmpty()) {
		ChatUi::Avatar avatar(info.value("avatar").toObject(), info.value("title").toString(), 96);
		if (info.value("channel").toBool()) avatar.setApp(QStringLiteral("!channel"), info.value("title").toString(), true);
		const auto path = temp->filePath("avatar.png");
		if (avatar.grab().save(path, "PNG")) {
			const auto photo = [UNNotificationAttachment attachmentWithIdentifier:@"userpic"
				URL:[NSURL fileURLWithPath:path.toNSString()] options:nil error:nullptr];
			if (photo) content.attachments = @[photo];
		}
	}
	// An update changes what the list says, without a banner.
	if (update) content.interruptionLevel = UNNotificationInterruptionLevelPassive;
	const auto request = [UNNotificationRequest requestWithIdentifier:token content:content trigger:nil];
	__weak SZChatAlerts *weakSelf = self;
	const auto done = ^(NSError *error) {
		dispatch_async(dispatch_get_main_queue(), ^{
			(void)temp;
			SZChatAlerts *owner = weakSelf;
			if (!owner) return;
			if (error) {
				[owner->_active removeObject:token];
				qWarning("Unable to post notification (%ld).", long(error.code));
			}
			// The user may have opened the chat or ended a call while
			// macOS was still processing the asynchronous request.
			if (![owner->_active containsObject:token]) [owner withdraw:token];
		});
	};
	if (!update) {
		[_center addNotificationRequest:request withCompletionHandler:done];
		return;
	}
	const auto center = _center;
	[center getDeliveredNotificationsWithCompletionHandler:^(NSArray<UNNotification *> *shown) {
		// One that is no longer in the list does not come back.
		for (UNNotification *one in shown) {
			if (![one.request.identifier isEqual:token]) continue;
			[center addNotificationRequest:request withCompletionHandler:done];
			return;
		}
	}];
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
		willPresentNotification:(UNNotification *)notification
		withCompletionHandler:(void (^)(UNNotificationPresentationOptions))complete {
	dispatch_async(dispatch_get_main_queue(), ^{
		if (!self->_window || ![self->_active containsObject:notification.request.identifier]) {
			complete(UNNotificationPresentationOptionNone);
			return;
		}
		const auto inPanel = [notification.request.content.categoryIdentifier isEqual:@"call"]
			&& self->_window->isActiveWindow() && self->_window->isVisible() && !self->_window->isMinimized();
		const auto sound = notification.request.content.sound
			? UNNotificationPresentationOptionSound : UNNotificationPresentationOptionNone;
		const auto quiet = notification.request.content.interruptionLevel == UNNotificationInterruptionLevelPassive;
		complete(inPanel ? sound : quiet ? UNNotificationPresentationOptionList
			: sound | UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
	});
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
		didReceiveNotificationResponse:(UNNotificationResponse *)response
		withCompletionHandler:(void (^)(void))complete {
	dispatch_async(dispatch_get_main_queue(), ^{
		const auto token = response.notification.request.identifier;
		const auto identifier = response.actionIdentifier;
		// A typed reply is handled even if its alert was withdrawn meanwhile, so the text is never lost.
		if (self->_window && ([self->_active containsObject:token] || [identifier isEqual:@"reply"])) {
			const auto action = [identifier isEqual:UNNotificationDefaultActionIdentifier] ? @"open"
				: [identifier isEqual:UNNotificationDismissActionIdentifier] ? @"dismiss" : identifier;
			const auto text = [response isKindOfClass:UNTextInputNotificationResponse.class]
				? ((UNTextInputNotificationResponse *)response).userText : @"";
			[self withdraw:token];
			self->_window->notificationAction(QString::fromNSString(token),
				QString::fromNSString(action), QString::fromNSString(text));
		}
		complete();
	});
}

@end

void InstallMacCallAlerts(ChatWindow *window) {
	qApp->setQuitOnLastWindowClosed(false);
	// After an update in place, the system may not know yet that SZ Chat opens szchat links.
	const auto place = NSBundle.mainBundle.bundleURL;
	if ([place.path hasPrefix:@"/Applications/"] || [place.path hasPrefix:[NSHomeDirectory() stringByAppendingString:@"/Applications/"]]) {
		LSRegisterURL((__bridge CFURLRef)place, true);
	}
	// Calls can come in at any time, also with the window closed. This keeps App Nap from
	// delaying the ring until SZ Chat quits and still lets the Mac sleep.
	static const auto awake = [NSProcessInfo.processInfo
		beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep
		reason:@"Ring for incoming calls"];
	(void)awake;
	const auto alerts = [[SZChatAlerts alloc] initWithWindow:window];
	QObject::connect(window, &ChatWindow::unreadBadge, window, [](int count) {
		NSApp.dockTile.badgeLabel = count > 0 ? QString::number(count).toNSString() : nil;
	});
	QObject::connect(window, &ChatWindow::postAlert, window, [alerts](QString token, QJsonObject info) {
		[alerts post:token.toNSString() content:info];
	});
	QObject::connect(window, &ChatWindow::removeAlert, window, [alerts](QString token) {
		[alerts withdraw:token.toNSString()];
	});
	QObject::connect(qApp, &QApplication::aboutToQuit, window, [alerts] { [alerts stop]; });
}
