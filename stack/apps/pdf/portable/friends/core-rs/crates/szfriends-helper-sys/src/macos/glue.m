// The Apple framework calls behind glue.h. Compiled with -fobjc-arc by build.rs, on macOS only.

#import <Foundation/Foundation.h>
#import <IOKit/IOMessage.h>
#import <IOKit/pwr_mgt/IOPMLib.h>
#import <LocalAuthentication/LocalAuthentication.h>
#import <Network/Network.h>
#import <Security/Security.h>

#include <bsm/libbsm.h>
#include <arpa/inet.h>
#include <fcntl.h>
#include <ifaddrs.h>
#include <libproc.h>
#include <net/if.h>
#include <pthread.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include "glue.h"

#pragma mark - Signing

int szf_mac_own_team(char *out, size_t cap) {
    // SZFriendsSigningTeamIdentifier: the team of this process's static code, nil for ad hoc and unsigned builds.
    SecCodeRef selfCode = NULL;
    if (SecCodeCopySelf(kSecCSDefaultFlags, &selfCode) != errSecSuccess || selfCode == NULL) return 0;
    SecStaticCodeRef staticCode = NULL;
    OSStatus status = SecCodeCopyStaticCode(selfCode, kSecCSDefaultFlags, &staticCode);
    CFRelease(selfCode);
    if (status != errSecSuccess || staticCode == NULL) return 0;
    CFDictionaryRef info = NULL;
    status = SecCodeCopySigningInformation(staticCode, kSecCSSigningInformation, &info);
    CFRelease(staticCode);
    if (status != errSecSuccess || info == NULL) return 0;
    NSDictionary *signing = CFBridgingRelease(info);
    id value = signing[(__bridge NSString *)kSecCodeInfoTeamIdentifier];
    if (![value isKindOfClass:[NSString class]] || [value length] == 0) return 0;
    const char *team = [value UTF8String];
    size_t length = team ? strlen(team) : 0;
    if (length == 0) return 0;
    if (length + 1 > cap) return -1;
    memcpy(out, team, length + 1);
    return (int)length;
}

int szf_mac_peer_credentials(int fd, uint32_t *uid, int32_t *pid, uint32_t token[8], int *has_token) {
    uid_t peerUID = 0;
    gid_t peerGID = 0;
    int hasUID = getpeereid(fd, &peerUID, &peerGID) == 0;
    *uid = hasUID ? (uint32_t)peerUID : 0;
    pid_t peerPID = 0;
    socklen_t pidLength = sizeof(peerPID);
    *pid = getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &peerPID, &pidLength) == 0 ? (int32_t)peerPID : 0;
    audit_token_t audit;
    socklen_t tokenLength = sizeof(audit);
    *has_token = getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &audit, &tokenLength) == 0 && tokenLength == sizeof(audit);
    memset(token, 0, 8 * sizeof(uint32_t));
    if (*has_token) memcpy(token, &audit, sizeof(audit));
    return hasUID;
}

int szf_mac_peer_satisfies(const uint32_t token[8], const char *requirement) {
    @autoreleasepool {
        // The peer's code as the kernel knows it, checked against the requirement with no network access (no OCSP
        // or revocation fetch).
        NSData *tokenData = [NSData dataWithBytes:token length:sizeof(audit_token_t)];
        NSDictionary *attributes = @{(__bridge NSString *)kSecGuestAttributeAudit : tokenData};
        SecCodeRef code = NULL;
        if (SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)attributes, kSecCSDefaultFlags, &code) !=
                errSecSuccess ||
            code == NULL) {
            return 0;
        }
        NSString *text = [NSString stringWithUTF8String:requirement];
        SecRequirementRef required = NULL;
        OSStatus status = errSecParam;
        if (text) status = SecRequirementCreateWithString((__bridge CFStringRef)text, kSecCSDefaultFlags, &required);
        int valid = 0;
        if (status == errSecSuccess && required != NULL) {
            valid = SecCodeCheckValidity(code, kSecCSNoNetworkAccess, required) == errSecSuccess;
            CFRelease(required);
        }
        CFRelease(code);
        return valid;
    }
}

int szf_mac_peer_path(const uint32_t token[8], int has_token, int32_t pid, char *out, size_t cap) {
    char path[PROC_PIDPATHINFO_MAXSIZE];
    int length = 0;
    if (has_token) {
        audit_token_t audit;
        memcpy(&audit, token, sizeof(audit));
        length = proc_pidpath_audittoken(&audit, path, sizeof path);
    } else if (pid > 0) {
        length = proc_pidpath(pid, path, sizeof path);
    }
    if (length <= 0 || (size_t)length + 1 > cap) return 0;
    memcpy(out, path, (size_t)length);
    out[length] = '\0';
    return length;
}

#pragma mark - Embedded helper builds

static uint64_t szf_build_of(id value) {
    if ([value isKindOfClass:[NSNumber class]]) return [value unsignedLongLongValue];
    if ([value isKindOfClass:[NSString class]] && [value length] > 0) return strtoull([value UTF8String], NULL, 10);
    return 0;
}

int szf_mac_plist_builds(const char *path, uint64_t out[2]) {
    @autoreleasepool {
        // SZFriendsReadSmallPlist: at most 64 KiB, opened without following a final symlink or blocking on a pipe.
        int fd = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
        if (fd < 0) return 0;
        struct stat info;
        NSData *bytes = nil;
        if (fstat(fd, &info) == 0 && S_ISREG(info.st_mode) && info.st_size > 0 && info.st_size <= 65536) {
            NSMutableData *buffer = [NSMutableData dataWithLength:(NSUInteger)info.st_size];
            ssize_t got = read(fd, buffer.mutableBytes, buffer.length);
            if (got == (ssize_t)buffer.length) bytes = buffer;
        }
        close(fd);
        id plist = bytes ? [NSPropertyListSerialization propertyListWithData:bytes options:0 format:NULL error:NULL]
                         : nil;
        if (![plist isKindOfClass:[NSDictionary class]]) return 0;
        int count = 0;
        uint64_t builds[2] = {szf_build_of(plist[@"SZFriendsBuildNumber"]), szf_build_of(plist[@"CFBundleVersion"])};
        for (int i = 0; i < 2; i++) {
            if (builds[i] != 0) out[count++] = builds[i];
        }
        return count;
    }
}

#pragma mark - Keychain

// kSecUseAuthenticationUI(Fail) and the SecKeychain interaction switch are deprecated, but they are what still stops
// legacy-keychain ACL prompts; LAContext alone covers data-protection items only (SZFriendsKeychainKeyStore.m).
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

// The interaction switch is process-wide, so one lock serialises every Keychain operation: a second thread must not
// restore "allowed" while the first is mid-read. Fails closed: if the switch cannot be read or set, nothing runs.
static OSStatus szf_without_interaction(OSStatus (^operation)(void)) {
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&lock);
    Boolean previous = false;
    OSStatus status = SecKeychainGetUserInteractionAllowed(&previous);
    if (status == errSecSuccess) status = SecKeychainSetUserInteractionAllowed(false);
    if (status == errSecSuccess) {
        status = operation();
        OSStatus restored = SecKeychainSetUserInteractionAllowed(previous);
        if (status == errSecSuccess && restored != errSecSuccess) status = restored;
    }
    pthread_mutex_unlock(&lock);
    return status;
}

static NSMutableDictionary *szf_keychain_query(const char *service, const char *account) {
    NSString *serviceName = [NSString stringWithUTF8String:service];
    NSString *accountName = [NSString stringWithUTF8String:account];
    if (serviceName == nil || accountName == nil) return nil;
    LAContext *context = [[LAContext alloc] init];
    context.interactionNotAllowed = YES;
    return [@{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : serviceName,
        (__bridge id)kSecAttrAccount : accountName,
        (__bridge id)kSecAttrSynchronizable : @NO,
        (__bridge id)kSecUseAuthenticationContext : context,
        (__bridge id)kSecUseAuthenticationUI : (__bridge id)kSecUseAuthenticationUIFail,
    } mutableCopy];
}

int32_t szf_mac_keychain_read(const char *service, const char *account, uint8_t *out, size_t cap, size_t *length) {
    @autoreleasepool {
        *length = 0;
        NSMutableDictionary *query = szf_keychain_query(service, account);
        if (query == nil) return errSecParam;
        query[(__bridge id)kSecReturnData] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        __block NSData *found = nil;
        OSStatus status = szf_without_interaction(^OSStatus {
            CFTypeRef object = NULL;
            OSStatus copied = SecItemCopyMatching((__bridge CFDictionaryRef)query, &object);
            id result = CFBridgingRelease(object);
            if (copied == errSecSuccess) found = [result isKindOfClass:[NSData class]] ? result : nil;
            return copied;
        });
        if (status != errSecSuccess) return status;
        if (found == nil || found.length > cap) return errSecDecode;
        memcpy(out, found.bytes, found.length);
        *length = found.length;
        return errSecSuccess;
    }
}

int32_t szf_mac_keychain_add(const char *service, const char *account, const uint8_t *bytes, size_t length) {
    @autoreleasepool {
        NSMutableDictionary *attributes = szf_keychain_query(service, account);
        if (attributes == nil) return errSecParam;
        NSMutableData *secret = [NSMutableData dataWithBytes:bytes length:length];
        attributes[(__bridge id)kSecValueData] = secret;
        // This device only, readable after the first unlock: a helper relaunched behind a locked screen still starts,
        // and the key never travels in a backup to another Mac.
        attributes[(__bridge id)kSecAttrAccessible] = (__bridge id)kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly;
        // Add only, never SecItemUpdate: an existing item is someone's identity, and replacing it is Reset's job.
        OSStatus status = szf_without_interaction(^OSStatus {
            return SecItemAdd((__bridge CFDictionaryRef)attributes, NULL);
        });
        memset(secret.mutableBytes, 0, secret.length);
        return status;
    }
}

int32_t szf_mac_keychain_delete(const char *service, const char *account) {
    @autoreleasepool {
        // Every item of this name, by reference: finding one needs no access to its secret, and deleting it through
        // the reference works for an item a differently signed helper made (SZFriendsKeychainCalls.h).
        NSMutableDictionary *query = szf_keychain_query(service, account);
        if (query == nil) return errSecParam;
        query[(__bridge id)kSecReturnRef] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitAll;
        return szf_without_interaction(^OSStatus {
            CFTypeRef object = NULL;
            OSStatus copied = SecItemCopyMatching((__bridge CFDictionaryRef)query, &object);
            id found = CFBridgingRelease(object);
            if (copied != errSecSuccess) return copied;
            NSArray *items = [found isKindOfClass:[NSArray class]] ? found : (found ? @[ found ] : @[]);
            for (id item in items) {
                OSStatus deleted = SecKeychainItemDelete((__bridge SecKeychainItemRef)item);
                if (deleted != errSecSuccess && deleted != errSecItemNotFound) return deleted;
            }
            return errSecSuccess;
        });
    }
}

#pragma clang diagnostic pop

#pragma mark - Sleep, wake and network changes

@interface SZFMacWatch : NSObject {
  @public
    dispatch_queue_t queue;
    szf_mac_event_fn callback;
    void *context;
    BOOL stopped;
    NSString *network;
    io_connect_t rootPort;
    IONotificationPortRef port;
    io_object_t notifier;
    nw_path_monitor_t monitor;
}
@end

@implementation SZFMacWatch
@end

static void szf_power_message(void *refcon, io_service_t service, natural_t message, void *argument) {
    (void)service;
    SZFMacWatch *watch = (__bridge SZFMacWatch *)refcon;
    switch (message) {
    case kIOMessageCanSystemSleep:
        // Idle sleep asks first; Friends never holds the Mac awake.
        IOAllowPowerChange(watch->rootPort, (long)argument);
        break;
    case kIOMessageSystemWillSleep:
        if (!watch->stopped) watch->callback(watch->context, 0);
        IOAllowPowerChange(watch->rootPort, (long)argument);
        break;
    case kIOMessageSystemHasPoweredOn:
        if (!watch->stopped) watch->callback(watch->context, 1);
        break;
    default:
        break;
    }
}

void *szf_mac_power_watch(szf_mac_event_fn callback, void *context) {
    SZFMacWatch *watch = [[SZFMacWatch alloc] init];
    watch->queue = dispatch_queue_create("szfriends.power", DISPATCH_QUEUE_SERIAL);
    watch->callback = callback;
    watch->context = context;
    watch->rootPort =
        IORegisterForSystemPower((__bridge void *)watch, &watch->port, szf_power_message, &watch->notifier);
    if (watch->rootPort == MACH_PORT_NULL) return NULL;
    IONotificationPortSetDispatchQueue(watch->port, watch->queue);
    return (void *)CFBridgingRetain(watch);
}

void szf_mac_power_unwatch(void *handle) {
    if (handle == NULL) return;
    SZFMacWatch *watch = CFBridgingRelease(handle);
    // On the watch's own queue, so no message is being handled while it goes, and none runs after.
    dispatch_sync(watch->queue, ^{
        watch->stopped = YES;
        IODeregisterForSystemPower(&watch->notifier);
        IOServiceClose(watch->rootPort);
        IONotificationPortDestroy(watch->port);
    });
}

// What this Mac's network is, as far as a change of it matters to a connection: its interfaces, gateways and addresses.
static NSString *SZFNetworkNow(nw_path_t path) {
    NSMutableArray<NSString *> *parts = [NSMutableArray array];
    [parts addObject:[NSString stringWithFormat:@"%d %d %d %d", (int)nw_path_get_status(path), nw_path_has_ipv4(path),
                                                nw_path_has_ipv6(path), nw_path_has_dns(path)]];
    nw_path_enumerate_interfaces(path, ^bool(nw_interface_t interface) {
        [parts addObject:[NSString stringWithFormat:@"%s %u", nw_interface_get_name(interface),
                                                    nw_interface_get_index(interface)]];
        return true;
    });
    nw_path_enumerate_gateways(path, ^bool(nw_endpoint_t gateway) {
        [parts addObject:[NSString stringWithFormat:@"%@", gateway]];
        return true;
    });
    NSMutableArray<NSString *> *addresses = [NSMutableArray array];
    struct ifaddrs *all = NULL;
    if (getifaddrs(&all) == 0) {
        for (struct ifaddrs *one = all; one != NULL; one = one->ifa_next) {
            if (one->ifa_addr == NULL || !(one->ifa_flags & IFF_UP) || (one->ifa_flags & IFF_LOOPBACK)) continue;
            int family = one->ifa_addr->sa_family;
            const void *in = family == AF_INET    ? (const void *)&((struct sockaddr_in *)one->ifa_addr)->sin_addr
                             : family == AF_INET6 ? (const void *)&((struct sockaddr_in6 *)one->ifa_addr)->sin6_addr
                                                  : NULL;
            char text[INET6_ADDRSTRLEN];
            if (in == NULL || inet_ntop(family, in, text, sizeof text) == NULL) continue;
            [addresses addObject:[NSString stringWithFormat:@"%s %s", one->ifa_name, text]];
        }
        freeifaddrs(all);
    }
    [parts addObjectsFromArray:[addresses sortedArrayUsingSelector:@selector(compare:)]];
    return [parts componentsJoinedByString:@"\n"];
}

void *szf_mac_network_watch(szf_mac_event_fn callback, void *context) {
    SZFMacWatch *watch = [[SZFMacWatch alloc] init];
    watch->queue = dispatch_queue_create("szfriends.network", DISPATCH_QUEUE_SERIAL);
    watch->callback = callback;
    watch->context = context;
    watch->monitor = nw_path_monitor_create();
    if (watch->monitor == nil) return NULL;
    nw_path_monitor_set_queue(watch->monitor, watch->queue);
    // Held by its handler until unwatch lets the monitor go, so a late update never reads a freed watch.
    SZFMacWatch *held = watch;
    nw_path_monitor_set_update_handler(watch->monitor, ^(nw_path_t path) {
        // Some VPNs make the system send updates all the time with nothing different in them (seen: two a second). Each
        // one taken for a change would start every connection anew before it is up. The first one only says how things
        // are at start.
        NSString *before = held->network;
        held->network = SZFNetworkNow(path);
        if (before == nil || [before isEqualToString:held->network]) return;
        if (!held->stopped) held->callback(held->context, 2);
    });
    nw_path_monitor_start(watch->monitor);
    return (void *)CFBridgingRetain(watch);
}

void szf_mac_network_unwatch(void *handle) {
    if (handle == NULL) return;
    SZFMacWatch *watch = CFBridgingRelease(handle);
    dispatch_sync(watch->queue, ^{
        watch->stopped = YES;
        nw_path_monitor_cancel(watch->monitor);
        watch->monitor = nil;
    });
}
