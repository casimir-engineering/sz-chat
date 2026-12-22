// A found instance's LAN addresses for a QUIC dial (glue.h: szf_mac_net_resolve), through DNS-SD on the interfaces
// the browser saw it on, never AWDL: the core's own UDP socket cannot reach peer-to-peer Wi-Fi.

#include <dns_sd.h>
#include <netdb.h>
#include <netinet/in.h>
#include <sys/select.h>
#include <time.h>

#include "network_internal.h"

static NSString *Text(const char *text) {
    return text ? [NSString stringWithUTF8String:text] : nil;
}

// One DNS-SD operation's results, collected on the caller's thread.
typedef struct {
    char host[kDNSServiceMaxDomainName];
    uint32_t interface;
    BOOL resolved;
    NSMutableArray<NSString *> *__unsafe_unretained addresses;
    BOOL more;
} SZFResolveState;

static void ResolveReply(DNSServiceRef ref, DNSServiceFlags flags, uint32_t interface, DNSServiceErrorType error,
                         const char *fullname, const char *host, uint16_t port, uint16_t txtLength,
                         const unsigned char *txt, void *context) {
    (void)ref, (void)flags, (void)fullname, (void)port, (void)txtLength, (void)txt;
    SZFResolveState *state = context;
    if (error != kDNSServiceErr_NoError || state->resolved || host == NULL) return;
    strlcpy(state->host, host, sizeof state->host);
    state->interface = interface;
    state->resolved = YES;
}

static void AddressReply(DNSServiceRef ref, DNSServiceFlags flags, uint32_t interface, DNSServiceErrorType error,
                         const char *host, const struct sockaddr *address, uint32_t ttl, void *context) {
    (void)ref, (void)host, (void)ttl;
    SZFResolveState *state = context;
    state->more = (flags & kDNSServiceFlagsMoreComing) != 0;
    if (error != kDNSServiceErr_NoError || !(flags & kDNSServiceFlagsAdd) || address == NULL) return;
    char text[NI_MAXHOST];
    if (getnameinfo(address, address->sa_len, text, sizeof text, NULL, 0, NI_NUMERICHOST) != 0) return;
    char *percent = strchr(text, '%');
    if (percent) *percent = '\0';
    NSString *line = @(text);
    if (address->sa_family == AF_INET6) {
        const struct sockaddr_in6 *six = (const struct sockaddr_in6 *)(const void *)address;
        if (IN6_IS_ADDR_LINKLOCAL(&six->sin6_addr)) {
            uint32_t scope = six->sin6_scope_id ? six->sin6_scope_id : interface;
            line = [NSString stringWithFormat:@"%s%%%u", text, scope];
        }
    }
    if (![state->addresses containsObject:line]) [state->addresses addObject:line];
}

// Runs `ref` until `done` says so or the deadline passes.
static void Run(DNSServiceRef ref, uint64_t deadline, BOOL (^done)(void)) {
    int fd = DNSServiceRefSockFD(ref);
    while (!done()) {
        uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
        if (now >= deadline || fd < 0) return;
        uint64_t left = deadline - now;
        struct timeval wait = {.tv_sec = (long)(left / NSEC_PER_SEC), .tv_usec = (int)((left % NSEC_PER_SEC) / 1000)};
        fd_set readable;
        FD_ZERO(&readable);
        FD_SET(fd, &readable);
        int ready = select(fd + 1, &readable, NULL, NULL, &wait);
        if (ready <= 0) return;
        if (DNSServiceProcessResult(ref) != kDNSServiceErr_NoError) return;
    }
}

int szf_mac_net_resolve(const char *name, int timeout_ms, char *out, size_t cap) {
    @autoreleasepool {
        NSString *entry = Text(name);
        if (entry == nil || cap == 0) return 0;
        NSString *type = nil;
        NSArray<NSNumber *> *interfaces = SZFNetworkLanInterfaces(entry, &type);
        uint64_t deadline = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) + (uint64_t)MAX(timeout_ms, 1) * NSEC_PER_MSEC;
        NSMutableArray<NSString *> *addresses = [NSMutableArray array];
        for (NSNumber *index in interfaces) {
            SZFResolveState state = {.addresses = addresses};
            SZFResolveState *current = &state;
            DNSServiceRef resolve = NULL;
            if (DNSServiceResolve(&resolve, 0, index.unsignedIntValue, entry.UTF8String, type.UTF8String, "local.",
                                  ResolveReply, &state) != kDNSServiceErr_NoError) {
                continue;
            }
            Run(resolve, deadline, ^BOOL {
                return current->resolved;
            });
            DNSServiceRefDeallocate(resolve);
            if (!state.resolved) continue;
            DNSServiceRef lookup = NULL;
            NSUInteger before = addresses.count;
            if (DNSServiceGetAddrInfo(&lookup, 0, state.interface, kDNSServiceProtocol_IPv4 | kDNSServiceProtocol_IPv6,
                                      state.host, AddressReply, &state) != kDNSServiceErr_NoError) {
                continue;
            }
            Run(lookup, deadline, ^BOOL {
                return addresses.count > before && !current->more;
            });
            DNSServiceRefDeallocate(lookup);
        }
        NSData *text = [[addresses componentsJoinedByString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding];
        if (text.length + 1 > cap) return 0;
        memcpy(out, text.bytes, text.length);
        out[text.length] = '\0';
        return (int)text.length;
    }
}
