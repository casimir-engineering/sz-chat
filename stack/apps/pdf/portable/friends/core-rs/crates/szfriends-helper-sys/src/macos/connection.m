// Network.framework connections as the core's streams, and what the discovery asks of the system: whether a path is
// peer-to-peer Wi-Fi, where a connection came from, and this Mac's side of the owner's direct Wi-Fi rule (ADR 0022).

#import <CoreWLAN/CoreWLAN.h>

#include <ifaddrs.h>
#include <net/if.h>
#include <netdb.h>
#include <netinet/in.h>

#include "network_internal.h"

dispatch_queue_t SZFNetQueue(void) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        dispatch_queue_attr_t attributes =
            dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0);
        queue = dispatch_queue_create("szfriends.nearby.network", attributes);
    });
    return queue;
}

// After the core's end, the peer gets this long to end its side before the connection is cancelled.
static const NSTimeInterval kCloseGrace = 10;

@implementation SZFConnectionEnd {
    nw_connection_t _connection;
    BOOL _ended;
}

- (instancetype)initWithConnection:(nw_connection_t)connection {
    if ((self = [super init])) _connection = connection;
    return self;
}

- (void)startReceiving {
    nw_connection_receive(_connection, 1, 1 << 20,
                          ^(dispatch_data_t content, nw_content_context_t context, bool complete, nw_error_t error) {
                              (void)context;
                              if (content != nil) {
                                  uint64_t identifier = self->_identifier;
                                  dispatch_data_apply(content, ^bool(dispatch_data_t region, size_t offset,
                                                                     const void *buffer, size_t size) {
                                      (void)region;
                                      (void)offset;
                                      SZFEmit(SZF_STREAM_BYTES, identifier, nil, buffer, size);
                                      return true;
                                  });
                              }
                              if (complete || error != nil) {
                                  [self finish];
                              } else {
                                  [self startReceiving];
                              }
                          });
}

- (void)finish {
    if (_ended) return;
    _ended = YES;
    SZFEmit(SZF_STREAM_CLOSED, _identifier, nil, NULL, 0);
    SZFStreamRemove(_identifier);
    nw_connection_cancel(_connection);
}

- (void)writeData:(NSData *)data {
    dispatch_data_t content = dispatch_data_create(data.bytes, data.length, SZFNetQueue(), DISPATCH_DATA_DESTRUCTOR_DEFAULT);
    dispatch_async(SZFNetQueue(), ^{
        if (self->_ended) return;
        nw_connection_send(self->_connection, content, NW_CONNECTION_DEFAULT_MESSAGE_CONTEXT, false,
                           ^(nw_error_t error) {
                               (void)error;
                           });
    });
}

- (void)close {
    dispatch_async(SZFNetQueue(), ^{
        if (self->_ended) return;
        // The end after everything already sent; the peer's end follows, or the grace runs out.
        nw_connection_send(self->_connection, NULL, NW_CONNECTION_FINAL_MESSAGE_CONTEXT, true, ^(nw_error_t error) {
            (void)error;
        });
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kCloseGrace * NSEC_PER_SEC)), SZFNetQueue(), ^{
            [self finish];
        });
    });
}

@end

BOOL SZFIsPeerToPeerName(const char *name) {
    return name != NULL && (strncmp(name, "awdl", 4) == 0 || strncmp(name, "llw", 3) == 0);
}

// Whether a connection's path runs over peer-to-peer Wi-Fi only.
BOOL SZFPathIsPeerToPeer(nw_connection_t connection) {
    nw_path_t path = nw_connection_copy_current_path(connection);
    if (path == nil) return NO;
    __block BOOL any = NO, all = YES;
    nw_path_enumerate_interfaces(path, ^bool(nw_interface_t interface) {
        any = YES;
        if (!SZFIsPeerToPeerName(nw_interface_get_name(interface))) all = NO;
        return true;
    });
    return any && all;
}

// The address a connection came from: numeric host and IPv6 scope.
NSDictionary *SZFRemoteAddress(nw_connection_t connection) {
    // The original endpoint of an outgoing connection is a Bonjour service.
    nw_path_t path = nw_connection_copy_current_path(connection);
    nw_endpoint_t endpoint = path ? nw_path_copy_effective_remote_endpoint(path) : nil;
    if (endpoint == nil || nw_endpoint_get_type(endpoint) != nw_endpoint_type_address) {
        endpoint = nw_connection_copy_endpoint(connection);
    }
    if (endpoint == nil || nw_endpoint_get_type(endpoint) != nw_endpoint_type_address) return @{};
    const struct sockaddr *address = nw_endpoint_get_address(endpoint);
    if (address == NULL) return @{};
    char host[NI_MAXHOST];
    if (getnameinfo(address, address->sa_len, host, sizeof host, NULL, 0, NI_NUMERICHOST) != 0) return @{};
    char *percent = strchr(host, '%');
    if (percent) *percent = '\0';
    uint32_t scope = address->sa_family == AF_INET6 ? ((const struct sockaddr_in6 *)(const void *)address)->sin6_scope_id : 0;
    uint16_t port = nw_endpoint_get_port(endpoint);
    return @{@"ip" : @(host), @"scope" : @(scope), @"port" : @(port)};
}

BOOL SZFIsPolicyDenied(nw_error_t error) {
    return error != nil && nw_error_get_error_domain(error) == nw_error_domain_dns &&
           nw_error_get_error_code(error) == kDNSServiceErr_PolicyDenied;
}

NSString *SZFErrorText(nw_error_t error) {
    if (error == nil) return @"no detail";
    return [NSString stringWithFormat:@"domain %d code %d", (int)nw_error_get_error_domain(error),
                                      (int)nw_error_get_error_code(error)];
}

#pragma mark - The owner's direct Wi-Fi rule

// An up awdl or llw interface: peer-to-peer Wi-Fi can still work while no path is satisfied.
BOOL SZFPeerToPeerInterfaceUp(void) {
    struct ifaddrs *list = NULL;
    if (getifaddrs(&list) != 0) return NO;
    BOOL up = NO;
    for (struct ifaddrs *entry = list; entry && !up; entry = entry->ifa_next) {
        up = SZFIsPeerToPeerName(entry->ifa_name) && (entry->ifa_flags & IFF_UP) && (entry->ifa_flags & IFF_RUNNING);
    }
    freeifaddrs(list);
    return up;
}

// Whether `name` has an address a path could use (IPv4 not link-local, or global IPv6).
static BOOL InterfaceHasRoutableAddress(NSString *name) {
    struct ifaddrs *list = NULL;
    if (name.length == 0 || getifaddrs(&list) != 0) return NO;
    BOOL found = NO;
    for (struct ifaddrs *entry = list; entry && !found; entry = entry->ifa_next) {
        if (entry->ifa_addr == NULL || strcmp(entry->ifa_name, name.UTF8String) != 0) continue;
        if ((entry->ifa_flags & (IFF_UP | IFF_RUNNING)) != (IFF_UP | IFF_RUNNING)) continue;
        if (entry->ifa_addr->sa_family == AF_INET) {
            uint32_t address = ntohl(((const struct sockaddr_in *)(const void *)entry->ifa_addr)->sin_addr.s_addr);
            found = (address & 0xffff0000u) != 0xa9fe0000u;
        } else if (entry->ifa_addr->sa_family == AF_INET6) {
            const struct in6_addr *six = &((const struct sockaddr_in6 *)(const void *)entry->ifa_addr)->sin6_addr;
            found = (six->s6_addr[0] & 0xe0) == 0x20;
        }
    }
    freeifaddrs(list);
    return found;
}

// On a Wi-Fi network of the Mac's own: with an address on it, or joined without one (DHCP still asking, a network that
// gives none), which no path shows but which keeps the radio on the network's channel all the same. CoreWLAN's
// channel and signal need no Location Services, and nothing here scans or prompts (+PeerToPeer's p2pOnWiFi).
int szf_mac_net_on_wifi(void) {
    @autoreleasepool {
        CWInterface *wifi = [CWWiFiClient sharedWiFiClient].interface;
        if (wifi == nil || !wifi.powerOn) return 0;
        if (InterfaceHasRoutableAddress(wifi.interfaceName)) return 1;
        BOOL joined = wifi.interfaceMode == kCWInterfaceModeStation &&
                      (wifi.ssidData != nil || wifi.bssid != nil || (wifi.wlanChannel != nil && wifi.rssiValue != 0));
        return joined ? 1 : 0;
    }
}
