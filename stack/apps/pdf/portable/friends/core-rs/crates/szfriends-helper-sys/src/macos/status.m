// This Mac's side of STATUS for the Rust core (glue.h: szf_mac_local_status), as SZFriendsLocalStatus.m reads it:
// Wi-Fi through CoreWLAN's state (no scan, no prompt; the SSID only where the system already lets this process read
// it), Ethernet and the Internet through Network.framework's path monitors, gateways from the routing table, addresses
// from getifaddrs, power from IOKit's power sources. A VPN is told by the routes: a tunnel interface holding the route
// toward the Internet is a full tunnel, or a proxy TUN when its address is in sing-box's or Clash's ranges
// (198.18.0.0/15, 172.19.0.0/16); a tunnel with an IPv4 address that holds no such route is a split tunnel; it keeps
// this Mac off the LAN when the LAN's gateway is routed through it. While a tunnel holds the route and the physical
// interface beneath keeps a default route of its own, the Rust helper's direct QUIC paths can bind that interface and
// go around it (ADR 0027 rule 6): "bypassable", with the interface's name and index. The interfaces holding each
// family's route ("route4", "route6") stay on this Mac: they decide which host addresses a QUIC path may offer.
// Written as the JSON object nearby::platform_status reads.

#import <CoreWLAN/CoreWLAN.h>
#import <IOKit/ps/IOPSKeys.h>
#import <IOKit/ps/IOPowerSources.h>
#import <Network/Network.h>

#include <arpa/inet.h>
#include <ifaddrs.h>
#include <net/if.h>
#include <net/route.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <unistd.h>

#include "nearby_internal.h"

static BOOL IsTunnel(const char *name) {
    static const char *const tunnels[] = {"utun", "ipsec", "ppp", "tun", "tap", "wg"};
    for (size_t i = 0; i < sizeof tunnels / sizeof tunnels[0]; i++) {
        if (strncmp(name, tunnels[i], strlen(tunnels[i])) == 0) return YES;
    }
    return NO;
}

// Each interface's default gateway (IPv4, network order), by interface name, from the routing table's default routes,
// the scoped ones (one per interface, kept while a VPN holds the unscoped route) included.
static NSDictionary<NSString *, NSNumber *> *DefaultGateways(void) {
    int mib[6] = {CTL_NET, PF_ROUTE, 0, AF_INET, NET_RT_FLAGS, RTF_GATEWAY};
    size_t length = 0;
    if (sysctl(mib, 6, NULL, &length, NULL, 0) != 0 || length == 0) return @{};
    NSMutableData *buffer = [NSMutableData dataWithLength:length + 1024];
    length = buffer.length;
    if (sysctl(mib, 6, buffer.mutableBytes, &length, NULL, 0) != 0) return @{};
    NSMutableDictionary<NSString *, NSNumber *> *gateways = [NSMutableDictionary dictionary];
    const uint8_t *cursor = buffer.bytes, *end = cursor + length;
    while (cursor + sizeof(struct rt_msghdr) <= end) {
        const struct rt_msghdr *header = (const struct rt_msghdr *)(const void *)cursor;
        if (header->rtm_msglen == 0 || cursor + header->rtm_msglen > end) break;
        const uint8_t *at = cursor + sizeof *header, *stop = cursor + header->rtm_msglen;
        const struct sockaddr *addresses[RTAX_MAX] = {NULL};
        for (int bit = 0; bit < RTAX_MAX && at < stop; bit++) {
            if (!(header->rtm_addrs & (1 << bit))) continue;
            const struct sockaddr *address = (const struct sockaddr *)(const void *)at;
            addresses[bit] = address;
            at += address->sa_len > 0 ? (address->sa_len + 3u) & ~3u : sizeof(uint32_t);
        }
        const struct sockaddr *destination = addresses[RTAX_DST], *gateway = addresses[RTAX_GATEWAY];
        const struct sockaddr *mask = addresses[RTAX_NETMASK];
        BOOL toAny = destination != NULL && destination->sa_family == AF_INET &&
                     ((const struct sockaddr_in *)(const void *)destination)->sin_addr.s_addr == 0;
        // A default route's mask is empty, or all zero.
        if (toAny && mask != NULL && mask->sa_len > offsetof(struct sockaddr_in, sin_addr)) {
            const struct sockaddr_in *bits = (const struct sockaddr_in *)(const void *)mask;
            size_t available = mask->sa_len - offsetof(struct sockaddr_in, sin_addr);
            uint32_t value = 0;
            memcpy(&value, &bits->sin_addr, MIN(available, sizeof value));
            toAny = value == 0;
        }
        char name[IF_NAMESIZE];
        if (toAny && gateway != NULL && gateway->sa_family == AF_INET && if_indextoname(header->rtm_index, name)) {
            NSString *key = @(name);
            uint32_t address = ((const struct sockaddr_in *)(const void *)gateway)->sin_addr.s_addr;
            if (gateways[key] == nil) gateways[key] = @(address);
        }
        cursor += header->rtm_msglen;
    }
    return gateways;
}

// The interface the system would send to `address` from (IPv4, network order): a UDP socket connected there, which
// sends nothing, and the interface holding the source address it was given.
static NSString *RouteInterfaceTo(uint32_t address) {
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) return nil;
    struct sockaddr_in to = {.sin_len = sizeof to, .sin_family = AF_INET, .sin_port = htons(9)};
    to.sin_addr.s_addr = address;
    struct sockaddr_in local = {0};
    socklen_t length = sizeof local;
    BOOL known = connect(fd, (const struct sockaddr *)&to, sizeof to) == 0 &&
                 getsockname(fd, (struct sockaddr *)&local, &length) == 0 && local.sin_addr.s_addr != 0;
    close(fd);
    if (!known) return nil;
    NSString *found = nil;
    struct ifaddrs *list = NULL;
    if (getifaddrs(&list) != 0) return nil;
    for (const struct ifaddrs *entry = list; entry != NULL && found == nil; entry = entry->ifa_next) {
        if (entry->ifa_addr == NULL || entry->ifa_addr->sa_family != AF_INET || entry->ifa_name == NULL) continue;
        if (((const struct sockaddr_in *)(const void *)entry->ifa_addr)->sin_addr.s_addr == local.sin_addr.s_addr) {
            found = @(entry->ifa_name);
        }
    }
    freeifaddrs(list);
    return found;
}

// The interface the system would send to `address` from (IPv6), as RouteInterfaceTo.
static NSString *RouteInterfaceTo6(const char *address) {
    int fd = socket(AF_INET6, SOCK_DGRAM, 0);
    if (fd < 0) return nil;
    struct sockaddr_in6 to = {.sin6_len = sizeof to, .sin6_family = AF_INET6, .sin6_port = htons(9)};
    struct sockaddr_in6 local = {0};
    socklen_t length = sizeof local;
    BOOL known = inet_pton(AF_INET6, address, &to.sin6_addr) == 1 &&
                 connect(fd, (const struct sockaddr *)&to, sizeof to) == 0 &&
                 getsockname(fd, (struct sockaddr *)&local, &length) == 0 &&
                 !IN6_IS_ADDR_UNSPECIFIED(&local.sin6_addr);
    close(fd);
    if (!known) return nil;
    NSString *found = nil;
    struct ifaddrs *list = NULL;
    if (getifaddrs(&list) != 0) return nil;
    for (const struct ifaddrs *entry = list; entry != NULL && found == nil; entry = entry->ifa_next) {
        if (entry->ifa_addr == NULL || entry->ifa_addr->sa_family != AF_INET6 || entry->ifa_name == NULL) continue;
        const struct sockaddr_in6 *six = (const struct sockaddr_in6 *)(const void *)entry->ifa_addr;
        if (memcmp(&six->sin6_addr, &local.sin6_addr, sizeof local.sin6_addr) == 0) found = @(entry->ifa_name);
    }
    freeifaddrs(list);
    return found;
}

// Whether an interface may be the LAN's: a physical one (Wi-Fi, Ethernet, a USB or Thunderbolt adapter), not a
// tunnel, bridge, AWDL or the loopback.
static BOOL IsPhysical(NSString *name) {
    return [name hasPrefix:@"en"];
}

// The path monitors run for the life of the process from the first read: a read waits for their first answer only.
@interface SZFStatusPaths : NSObject
@property(atomic) BOOL satisfied, expensive, wired, answered, wiredAnswered;
@end

@implementation SZFStatusPaths {
    nw_path_monitor_t _main, _wiredMonitor;
}

+ (SZFStatusPaths *)shared {
    static SZFStatusPaths *paths;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        paths = [[SZFStatusPaths alloc] init];
    });
    return paths;
}

- (instancetype)init {
    if ((self = [super init])) {
        dispatch_queue_t queue = dispatch_queue_create("szfriends.status", DISPATCH_QUEUE_SERIAL);
        __weak SZFStatusPaths *weakSelf = self;
        _main = nw_path_monitor_create();
        nw_path_monitor_set_queue(_main, queue);
        nw_path_monitor_set_update_handler(_main, ^(nw_path_t path) {
            SZFStatusPaths *paths = weakSelf;
            paths.satisfied = nw_path_get_status(path) == nw_path_status_satisfied;
            paths.expensive = nw_path_is_expensive(path) || nw_path_is_constrained(path);
            paths.answered = YES;
        });
        nw_path_monitor_start(_main);
        _wiredMonitor = nw_path_monitor_create_with_type(nw_interface_type_wired);
        nw_path_monitor_set_queue(_wiredMonitor, queue);
        nw_path_monitor_set_update_handler(_wiredMonitor, ^(nw_path_t path) {
            SZFStatusPaths *paths = weakSelf;
            paths.wired = nw_path_get_status(path) == nw_path_status_satisfied;
            paths.wiredAnswered = YES;
        });
        nw_path_monitor_start(_wiredMonitor);
    }
    return self;
}

- (void)waitForFirstAnswer {
    for (int i = 0; i < 50 && !(self.answered && self.wiredAnswered); i++) usleep(10 * 1000);
}

@end

static NSString *IPv4Text(uint32_t address) {
    char text[INET_ADDRSTRLEN];
    struct in_addr in = {.s_addr = address};
    return inet_ntop(AF_INET, &in, text, sizeof text) ? @(text) : nil;
}

static NSDictionary *LocalStatus(void) {
    SZFStatusPaths *paths = [SZFStatusPaths shared];
    [paths waitForFirstAnswer];
    NSMutableDictionary *status = [NSMutableDictionary dictionary];

    CWInterface *wifi = [CWWiFiClient sharedWiFiClient].interface;
    BOOL onWiFi = wifi.powerOn && wifi.serviceActive;
    NSString *wifiName = onWiFi ? wifi.interfaceName : nil;
    status[@"wifi"] = @(onWiFi);
    if (paths.wiredAnswered) status[@"ethernet"] = @(paths.wired);
    if (paths.answered) {
        status[@"validated"] = @(paths.satisfied);
        status[@"metered"] = @(paths.expensive);
    }
    status[@"cellular"] = @NO;
    status[@"lowPower"] = @(NSProcessInfo.processInfo.lowPowerModeEnabled);
    NSData *ssid = onWiFi ? wifi.ssidData : nil;
    if (ssid.length) status[@"ssid"] = SZFHex(ssid);

    BOOL mains = YES;
    CFTypeRef info = IOPSCopyPowerSourcesInfo();
    if (info != NULL) {
        CFStringRef providing = IOPSGetProvidingPowerSourceType(info);
        mains = providing == NULL || CFStringCompare(providing, CFSTR(kIOPSACPowerValue), 0) == kCFCompareEqualTo;
        CFArrayRef sources = IOPSCopyPowerSourcesList(info);
        for (CFIndex i = 0; sources != NULL && i < CFArrayGetCount(sources); i++) {
            NSDictionary *source =
                (__bridge NSDictionary *)IOPSGetPowerSourceDescription(info, CFArrayGetValueAtIndex(sources, i));
            if (![source[@kIOPSTypeKey] isEqual:@kIOPSInternalBatteryType]) continue;
            double now = [source[@kIOPSCurrentCapacityKey] doubleValue];
            double max = [source[@kIOPSMaxCapacityKey] doubleValue];
            if (max > 0) status[@"battery"] = @((int)MIN(100.0, round(100.0 * now / max)));
            break;
        }
        if (sources != NULL) CFRelease(sources);
        CFRelease(info);
    }
    status[@"charging"] = @(mains);

    // The physical interface the LAN is on: Wi-Fi first, else the first other with a default gateway of its own.
    NSDictionary<NSString *, NSNumber *> *gateways = DefaultGateways();
    NSString *physical = wifiName;
    NSArray<NSString *> *names = [gateways.allKeys sortedArrayUsingSelector:@selector(localizedStandardCompare:)];
    for (NSString *name in names) {
        if (physical == nil && IsPhysical(name)) physical = name;
    }
    uint32_t lanGateway = physical ? gateways[physical].unsignedIntValue : 0;
    NSMutableOrderedSet<NSString *> *tunnelNames = [NSMutableOrderedSet orderedSet];
    NSMutableDictionary<NSString *, NSNumber *> *tunnelIPv4 = [NSMutableDictionary dictionary];
    struct ifaddrs *list = NULL;
    if (getifaddrs(&list) == 0) {
        for (const struct ifaddrs *entry = list; entry != NULL; entry = entry->ifa_next) {
            if (entry->ifa_addr == NULL || entry->ifa_name == NULL) continue;
            if ((entry->ifa_flags & (IFF_UP | IFF_RUNNING)) != (IFF_UP | IFF_RUNNING)) continue;
            int family = entry->ifa_addr->sa_family;
            NSString *name = @(entry->ifa_name);
            if (IsTunnel(entry->ifa_name)) {
                // macOS keeps utun interfaces of its own with only link-local IPv6: not a VPN.
                if (family == AF_INET) {
                    [tunnelNames addObject:name];
                    tunnelIPv4[name] = @(((const struct sockaddr_in *)(const void *)entry->ifa_addr)->sin_addr.s_addr);
                } else if (family == AF_INET6) {
                    const struct in6_addr *six =
                        &((const struct sockaddr_in6 *)(const void *)entry->ifa_addr)->sin6_addr;
                    if ((six->s6_addr[0] & 0xe0) == 0x20) [tunnelNames addObject:name];
                }
                continue;
            }
            if (![name isEqualToString:physical]) continue;
            if (family == AF_INET && status[@"lan4"] == nil && entry->ifa_netmask != NULL) {
                uint32_t address = ((const struct sockaddr_in *)(const void *)entry->ifa_addr)->sin_addr.s_addr;
                uint32_t mask = ((const struct sockaddr_in *)(const void *)entry->ifa_netmask)->sin_addr.s_addr;
                NSString *text = IPv4Text(address);
                if (text) {
                    status[@"lan4"] = @{
                        @"address" : text,
                        @"prefix" : @(__builtin_popcount(mask)),
                        @"gateway" : IPv4Text(lanGateway) ?: @"0.0.0.0",
                    };
                }
            } else if (family == AF_INET6 && status[@"lan6"] == nil) {
                const struct in6_addr *six = &((const struct sockaddr_in6 *)(const void *)entry->ifa_addr)->sin6_addr;
                char text[INET6_ADDRSTRLEN];
                if ((six->s6_addr[0] & 0xe0) == 0x20 && inet_ntop(AF_INET6, six, text, sizeof text)) {
                    status[@"lan6"] = @(text);
                }
            }
        }
        freeifaddrs(list);
    }

    // The VPN, from the routes: who holds the route toward the Internet (1.1.1.1 stands for any public address).
    NSString *holder = RouteInterfaceTo(htonl(0x01010101));
    NSString *holder6 = RouteInterfaceTo6("2001:db8::1");
    if (holder) status[@"route4"] = holder;
    if (holder6) status[@"route6"] = holder6;
    if (holder != nil && !IsTunnel(holder.UTF8String)) holder = nil;
    NSString *kind = nil;
    if (holder != nil) {
        uint32_t address = ntohl(tunnelIPv4[holder].unsignedIntValue);
        BOOL proxy = (address & 0xfffe0000u) == 0xc6120000u || (address & 0xffff0000u) == 0xac130000u;
        kind = proxy ? @"proxy" : @"full";
    } else if (tunnelIPv4.count > 0) {
        kind = @"split";
    }
    if (kind != nil) {
        NSMutableDictionary *vpn = [NSMutableDictionary dictionaryWithObject:kind forKey:@"kind"];
        if (lanGateway != 0) {
            NSString *through = RouteInterfaceTo(lanGateway);
            if (through != nil && IsTunnel(through.UTF8String)) vpn[@"lanBlocked"] = @YES;
        }
        if (tunnelNames.count) vpn[@"interfaces"] = [tunnelNames.array componentsJoinedByString:@","];
        unsigned aroundIndex = physical != nil && gateways[physical] != nil ? if_nametoindex(physical.UTF8String) : 0;
        if (holder != nil && aroundIndex != 0) {
            vpn[@"bypassable"] = @YES;
            vpn[@"around"] = physical;
            vpn[@"aroundIndex"] = @(aroundIndex);
        }
        status[@"vpn"] = vpn;
    } else {
        status[@"vpn"] = @{@"kind" : @"none"};
    }
    return status;
}

int szf_mac_local_status(char *out, size_t cap) {
    @autoreleasepool {
        NSData *json = [SZFJSON(LocalStatus()) dataUsingEncoding:NSUTF8StringEncoding];
        if (json.length + 1 > cap) return 0;
        memcpy(out, json.bytes, json.length);
        out[json.length] = '\0';
        return (int)json.length;
    }
}
