// The real notification poster for the Rust helper (glue.h), as service/notify/SZFriendsNotifySystemPoster.m posts:
// the notification centre under the process's own bundle, a thread per conversation, Reply on messages, and a click
// opening the remembered app through LaunchServices. Never started in a test home: the service gives those the file
// sink (notify::platform_notifier), so nothing here runs during checks. A test build for someone's own Mac
// (SZFRIENDS_TEST_SILENT_NOTIFICATIONS when compiled) posts without sound.

#import <CoreServices/CoreServices.h>
#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>

#import "glue.h"

static NSString *const ReplyAction = @"reply";
// Reply's placeholder names the friend, so each conversation has its category; the newest few are registered.
static const NSUInteger CategoryMax = 64;
// How often the system's answer is read again, so a change in System Settings reaches Settings' line.
static const CFAbsoluteTime PermissionRefresh = 5;

enum { PermissionNotAsked = 0, PermissionDenied = 1, PermissionGranted = 2 };

@interface SZFMacNotifier : NSObject <UNUserNotificationCenterDelegate>
@end

static SZFMacNotifier *Shared;
static dispatch_queue_t Queue;
static szf_mac_notify_response_fn OnResponse;
static szf_mac_notify_permission_fn OnPermission;
static void *Context;

@implementation SZFMacNotifier {
    UNUserNotificationCenter *_center;
    int _permission;
    CFAbsoluteTime _permissionReadAt;
    NSMutableDictionary<NSString *, UNNotificationCategory *> *_categories;
    NSMutableArray<NSString *> *_categoryOrder;
}

- (instancetype)init {
    if ((self = [super init])) {
        _permission = PermissionNotAsked;
        _categories = [NSMutableDictionary dictionary];
        _categoryOrder = [NSMutableArray array];
        _center = [UNUserNotificationCenter currentNotificationCenter];
        // Before the first response can arrive: a click that launched this helper is delivered to the delegate.
        _center.delegate = self;
        [self readPermission];
    }
    return self;
}

- (void)readPermission {
    _permissionReadAt = CFAbsoluteTimeGetCurrent();
    [_center getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
        int permission = PermissionGranted;
        if (settings.authorizationStatus == UNAuthorizationStatusNotDetermined) permission = PermissionNotAsked;
        else if (settings.authorizationStatus == UNAuthorizationStatusDenied) permission = PermissionDenied;
        dispatch_async(Queue, ^{ [self setPermission:permission]; });
    }];
}

- (void)setPermission:(int)permission {
    if (permission == _permission) return;
    _permission = permission;
    if (OnPermission) OnPermission(Context);
}

- (int)permission {
    if (CFAbsoluteTimeGetCurrent() - _permissionReadAt > PermissionRefresh) [self readPermission];
    return _permission;
}

- (void)ask {
    [_center requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionSound
                           completionHandler:^(BOOL granted, NSError *error) {
                               (void)error;
                               dispatch_async(Queue, ^{
                                   [self setPermission:granted ? PermissionGranted : PermissionDenied];
                               });
                           }];
}

- (NSString *)categoryForRequest:(NSDictionary *)request {
    NSDictionary *reply = [request[@"reply"] isKindOfClass:[NSDictionary class]] ? request[@"reply"] : nil;
    NSString *thread = [request[@"thread"] isKindOfClass:[NSString class]] ? request[@"thread"] : nil;
    if (reply == nil || thread == nil) return nil;
    NSString *identifier = [@"message." stringByAppendingString:thread];
    UNTextInputNotificationAction *action =
        [UNTextInputNotificationAction actionWithIdentifier:ReplyAction
                                                      title:reply[@"label"]
                                                    options:UNNotificationActionOptionNone
                                       textInputButtonTitle:reply[@"send"]
                                       textInputPlaceholder:reply[@"placeholder"]];
    UNNotificationCategory *held = _categories[identifier];
    if (held != nil && [held.actions.firstObject.title isEqualToString:action.title] &&
        [((UNTextInputNotificationAction *)held.actions.firstObject).textInputPlaceholder
            isEqualToString:action.textInputPlaceholder]) {
        return identifier;
    }
    UNNotificationCategory *category = [UNNotificationCategory categoryWithIdentifier:identifier
                                                                              actions:@[ action ]
                                                                    intentIdentifiers:@[]
                                                                              options:UNNotificationCategoryOptionNone];
    [_categoryOrder removeObject:identifier];
    [_categoryOrder addObject:identifier];
    _categories[identifier] = category;
    while (_categoryOrder.count > CategoryMax) {
        [_categories removeObjectForKey:_categoryOrder.firstObject];
        [_categoryOrder removeObjectAtIndex:0];
    }
    [_center setNotificationCategories:[NSSet setWithArray:_categories.allValues]];
    return identifier;
}

- (void)post:(NSString *)json {
    NSDictionary *request = [NSJSONSerialization JSONObjectWithData:[json dataUsingEncoding:NSUTF8StringEncoding]
                                                            options:0
                                                              error:NULL];
    if (![request isKindOfClass:[NSDictionary class]] || ![request[@"key"] isKindOfClass:[NSString class]]) return;
    UNMutableNotificationContent *content = [[UNMutableNotificationContent alloc] init];
    content.title = [request[@"title"] isKindOfClass:[NSString class]] ? request[@"title"] : @"";
    content.body = [request[@"body"] isKindOfClass:[NSString class]] ? request[@"body"] : @"";
    if ([request[@"thread"] isKindOfClass:[NSString class]]) content.threadIdentifier = request[@"thread"];
#if SZFRIENDS_TEST_SILENT_NOTIFICATIONS
    content.sound = nil;
#else
    content.sound = [UNNotificationSound defaultSound];
#endif
    NSString *category = [self categoryForRequest:request];
    if (category != nil) content.categoryIdentifier = category;
    // userInfo takes property lists only: the request as JSON text, read back with a click.
    content.userInfo = @{@"request" : json};
    UNNotificationRequest *notification = [UNNotificationRequest requestWithIdentifier:request[@"key"]
                                                                               content:content
                                                                               trigger:nil];
    [_center addNotificationRequest:notification withCompletionHandler:nil];
}

- (void)withdraw:(NSString *)thread {
    UNUserNotificationCenter *center = _center;
    [center getDeliveredNotificationsWithCompletionHandler:^(NSArray<UNNotification *> *notifications) {
        NSMutableArray<NSString *> *identifiers = [NSMutableArray array];
        for (UNNotification *notification in notifications) {
            if ([notification.request.content.threadIdentifier isEqualToString:thread]) {
                [identifiers addObject:notification.request.identifier];
            }
        }
        if (identifiers.count > 0) [center removeDeliveredNotificationsWithIdentifiers:identifiers];
    }];
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
    didReceiveNotificationResponse:(UNNotificationResponse *)response
             withCompletionHandler:(void (^)(void))completionHandler {
    (void)center;
    NSString *action = nil, *text = nil;
    if ([response.actionIdentifier isEqualToString:UNNotificationDefaultActionIdentifier]) {
        action = @"open";
    } else if ([response.actionIdentifier isEqualToString:ReplyAction] &&
               [response isKindOfClass:[UNTextInputNotificationResponse class]]) {
        action = @"reply";
        text = ((UNTextInputNotificationResponse *)response).userText;
    }
    NSString *key = response.notification.request.identifier;
    if (action != nil && key != nil && OnResponse) {
        dispatch_async(Queue, ^{ OnResponse(Context, key.UTF8String, action.UTF8String, text.UTF8String); });
    }
    completionHandler();
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions options))completionHandler {
    (void)center, (void)notification;
    // The helper is never the app in front: shown as any notification.
#if SZFRIENDS_TEST_SILENT_NOTIFICATIONS
    completionHandler(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
#else
    completionHandler(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList |
                      UNNotificationPresentationOptionSound);
#endif
}

@end

int szf_mac_notify_start(szf_mac_notify_response_fn on_response, szf_mac_notify_permission_fn on_permission,
                         void *context) {
    @autoreleasepool {
        // The notification centre belongs to a bundle; a bare executable has none and the framework would abort.
        if (NSBundle.mainBundle.bundleIdentifier.length == 0) return 0;
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            Queue = dispatch_queue_create("szfriends.notify", DISPATCH_QUEUE_SERIAL);
            OnResponse = on_response;
            OnPermission = on_permission;
            Context = context;
            dispatch_sync(Queue, ^{ Shared = [[SZFMacNotifier alloc] init]; });
        });
        return Shared != nil;
    }
}

int szf_mac_notify_permission(void) {
    if (!Shared) return PermissionNotAsked;
    __block int permission = PermissionNotAsked;
    dispatch_sync(Queue, ^{ permission = [Shared permission]; });
    return permission;
}

void szf_mac_notify_ask(void) {
    if (!Shared) return;
    dispatch_async(Queue, ^{ [Shared ask]; });
}

void szf_mac_notify_post(const char *request_json) {
    NSString *json = request_json ? @(request_json) : nil;
    if (!Shared || json == nil) return;
    dispatch_async(Queue, ^{ [Shared post:json]; });
}

void szf_mac_notify_withdraw(const char *thread) {
    NSString *name = thread ? @(thread) : nil;
    if (!Shared || name.length == 0) return;
    dispatch_async(Queue, ^{ [Shared withdraw:name]; });
}

static BOOL OpenWith(NSURL *url, NSURL *appURL) {
    if (appURL == nil) return LSOpenCFURLRef((__bridge CFURLRef)url, NULL) == noErr;
    LSLaunchURLSpec spec = {(__bridge CFURLRef)appURL, (__bridge CFArrayRef) @[ url ], NULL, kLSLaunchDefaults, NULL};
    return LSOpenFromURLSpec(&spec, NULL) == noErr;
}

static void OpenNow(NSString *link, NSString *appPath) {
    @autoreleasepool {
        NSURL *target = [NSURL URLWithString:link];
        if (target == nil) return;
        BOOL isApp = NO;
        if (appPath.length && [[NSFileManager defaultManager] fileExistsAtPath:appPath isDirectory:&isApp] && isApp &&
            OpenWith(target, [NSURL fileURLWithPath:appPath isDirectory:YES])) {
            return;
        }
        if (OpenWith(target, nil)) return;
        NSURLComponents *fallback = [NSURLComponents componentsWithURL:target resolvingAgainstBaseURL:NO];
        if ([fallback.scheme isEqualToString:@"shenzhenpdf"]) return;
        fallback.scheme = @"shenzhenpdf";
        if (fallback.URL != nil) OpenWith(fallback.URL, nil);
    }
}

void szf_mac_notify_open(const char *url, const char *app_path) {
    NSString *link = url ? @(url) : nil;
    NSString *appPath = app_path ? @(app_path) : nil;
    if (link == nil) return;
    // LaunchServices may take a moment to launch the app: never on the service's thread.
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ OpenNow(link, appPath); });
}

void szf_mac_notify_open_now(const char *url, const char *app_path) {
    if (url == NULL) return;
    OpenNow(@(url), app_path ? @(app_path) : nil);
}

// The response that launched a helper which then found another helper serving (SZFriendsNotifyForwarder).
@interface SZFMacLaunchForwarder : NSObject <UNUserNotificationCenterDelegate>
@property(atomic) BOOL answered;
@property(atomic, copy) NSString *action;
@property(atomic, copy) NSString *text;
@property(atomic, copy) NSString *request;
@end

@implementation SZFMacLaunchForwarder

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
    didReceiveNotificationResponse:(UNNotificationResponse *)response
             withCompletionHandler:(void (^)(void))completionHandler {
    (void)center;
    if ([response.actionIdentifier isEqualToString:UNNotificationDefaultActionIdentifier]) {
        self.action = @"open";
    } else if ([response.actionIdentifier isEqualToString:ReplyAction] &&
               [response isKindOfClass:[UNTextInputNotificationResponse class]]) {
        self.action = @"reply";
        self.text = ((UNTextInputNotificationResponse *)response).userText;
    }
    id request = response.notification.request.content.userInfo[@"request"];
    if ([request isKindOfClass:[NSString class]]) self.request = request;
    self.answered = YES;
    completionHandler();
}

@end

int szf_mac_notify_launch_response(double seconds, szf_mac_notify_launch_fn fn, void *context) {
    @autoreleasepool {
        if (NSBundle.mainBundle.bundleIdentifier.length == 0 || fn == NULL) return 0;
        SZFMacLaunchForwarder *forwarder = [[SZFMacLaunchForwarder alloc] init];
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        center.delegate = forwarder;
        // The response that launched this process comes within moments of launch, if one did.
        CFAbsoluteTime deadline = CFAbsoluteTimeGetCurrent() + seconds;
        while (!forwarder.answered && CFAbsoluteTimeGetCurrent() < deadline) {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, false);
        }
        center.delegate = nil;
        if (!forwarder.answered || forwarder.action == nil) return 0;
        fn(context, forwarder.action.UTF8String, forwarder.text.UTF8String, forwarder.request.UTF8String);
        return 1;
    }
}
