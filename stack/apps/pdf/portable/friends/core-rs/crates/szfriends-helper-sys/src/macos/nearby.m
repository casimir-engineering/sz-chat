// Nearby on the network for the Rust core (glue.h; ADR 0028 § 1): the iOS shape of NetworkDiscovery.swift with the
// Mac's rules of SZFriendsNetworkAdapter.m and +PeerToPeer.m. Each entry the core registers is an NWListener of its
// own, advertised under the core's name with its TXT; NWBrowser finds others; connections either way are NWConnections
// whose bytes cross into the core as streams. Peer-to-peer Wi-Fi (AWDL) is included in the listeners and the browser
// only while this Mac is on no Wi-Fi network (ADR 0022): AWDL takes the radio off the network's channel for about a
// fifth of the time (ADR 0021). A LAN dial always leaves it out; a peer-to-peer one is pinned to the awdl interface
// the entry was seen on. Also the sink and the stream table every nearby glue file uses.

#include "network_internal.h"

// A connection that is not ready within this is given up.
static const NSTimeInterval kConnectTimeout = 10;

#pragma mark - Discovery

@interface SZFNetwork : NSObject
@end

@implementation SZFNetwork {
    NSString *_serviceType;
    NSMutableDictionary<NSString *, nw_listener_t> *_listeners;
    NSMutableDictionary<NSString *, nw_advertise_descriptor_t> *_services;
    NSMutableSet<NSString *> *_withdrawn;
    nw_browser_t _browser;
    NSUInteger _browserRun;
    BOOL _browsing;
    NSMutableDictionary<NSString *, nw_endpoint_t> *_endpoints;
    NSMutableDictionary<NSString *, nw_interface_t> *_peerToPeerInterfaces;
    NSMutableDictionary<NSString *, NSArray<NSNumber *> *> *_lanInterfaces;
    nw_path_monitor_t _monitor;
    dispatch_source_t _ruleTimer;
    BOOL _peerToPeer, _ruleKnown, _radioKnown, _radio;
}

+ (SZFNetwork *)shared {
    static SZFNetwork *network;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        network = [[SZFNetwork alloc] init];
    });
    return network;
}

- (instancetype)init {
    if ((self = [super init])) {
        _serviceType = @"_szfriends._tcp";
        _listeners = [NSMutableDictionary dictionary];
        _services = [NSMutableDictionary dictionary];
        _withdrawn = [NSMutableSet set];
        _endpoints = [NSMutableDictionary dictionary];
        _peerToPeerInterfaces = [NSMutableDictionary dictionary];
        _lanInterfaces = [NSMutableDictionary dictionary];
    }
    return self;
}

- (nw_parameters_t)parametersIncludingPeerToPeer:(BOOL)peerToPeer {
    nw_parameters_t parameters =
        nw_parameters_create_secure_tcp(NW_PARAMETERS_DISABLE_PROTOCOL, ^(nw_protocol_options_t tcp) {
            nw_tcp_options_set_no_delay(tcp, true);
            nw_tcp_options_set_enable_keepalive(tcp, true);
            nw_tcp_options_set_keepalive_idle_time(tcp, 30);
        });
    nw_parameters_set_include_peer_to_peer(parameters, peerToPeer);
    return parameters;
}

#pragma mark Rule

// Starts following the network (on the queue), the first time Nearby asks for anything: the rule's first answer is
// read at once, so nothing is made twice.
- (void)followNetwork {
    if (_monitor != nil) return;
    _peerToPeer = szf_mac_net_on_wifi() == 0;
    _ruleKnown = YES;
    SZFLog(@"direct Wi-Fi (AWDL) %@: this Mac is on %@", _peerToPeer ? @"on" : @"off",
           _peerToPeer ? @"no Wi-Fi network" : @"a Wi-Fi network");
    _monitor = nw_path_monitor_create();
    nw_path_monitor_set_queue(_monitor, SZFNetQueue());
    nw_path_monitor_set_update_handler(_monitor, ^(nw_path_t path) {
        BOOL usable = nw_path_get_status(path) == nw_path_status_satisfied;
        BOOL radio = usable || SZFPeerToPeerInterfaceUp();
        if (!self->_radioKnown || radio != self->_radio) {
            self->_radioKnown = YES;
            self->_radio = radio;
            SZFEmit(SZF_NET_RADIO, radio ? 1 : 0, nil, NULL, 0);
        }
        [self evaluateRule];
    });
    nw_path_monitor_start(_monitor);
    [self armRuleTimer];
}

// While peer-to-peer Wi-Fi is on, joining a network is watched every second too: one joined without an address
// changes no path the monitor would report.
- (void)armRuleTimer {
    if (_peerToPeer && _ruleTimer == nil) {
        _ruleTimer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, SZFNetQueue());
        dispatch_source_set_timer(_ruleTimer, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), NSEC_PER_SEC,
                                  NSEC_PER_SEC / 10);
        dispatch_source_set_event_handler(_ruleTimer, ^{
            [self evaluateRule];
        });
        dispatch_resume(_ruleTimer);
    } else if (!_peerToPeer && _ruleTimer != nil) {
        dispatch_source_cancel(_ruleTimer);
        _ruleTimer = nil;
    }
}

- (void)evaluateRule {
    BOOL allowed = szf_mac_net_on_wifi() == 0;
    if (allowed == _peerToPeer) return;
    _peerToPeer = allowed;
    SZFLog(@"direct Wi-Fi (AWDL) %@: this Mac is on %@", allowed ? @"on" : @"off",
           allowed ? @"no Wi-Fi network" : @"a Wi-Fi network");
    [self armRuleTimer];
    // The listeners and the browser carry the setting from their creation: made again, under the same names.
    for (NSString *name in _listeners.allKeys) {
        nw_listener_cancel(_listeners[name]);
        [_listeners removeObjectForKey:name];
        if (_services[name] != nil) [self startListenerNamed:name];
    }
    if (_browsing) [self startBrowser];
}

#pragma mark Entries

- (void)startListenerNamed:(NSString *)name {
    nw_listener_t listener = nw_listener_create([self parametersIncludingPeerToPeer:_peerToPeer]);
    if (listener == nil) {
        SZFEmit(SZF_NET_FAILED, 0, @"no listener", NULL, 0);
        return;
    }
    nw_listener_set_queue(listener, SZFNetQueue());
    if (![_withdrawn containsObject:name]) nw_listener_set_advertise_descriptor(listener, _services[name]);
    nw_listener_set_state_changed_handler(listener, ^(nw_listener_state_t state, nw_error_t error) {
        if (self->_listeners[name] != listener) return; // a listener made again says nothing more
        if (SZFIsPolicyDenied(error)) {
            SZFEmit(SZF_NET_DENIED, 0, nil, NULL, 0);
        } else if (state == nw_listener_state_failed) {
            SZFEmit(SZF_NET_FAILED, 0, [@"listener: " stringByAppendingString:SZFErrorText(error)], NULL, 0);
        }
    });
    nw_listener_set_new_connection_handler(listener, ^(nw_connection_t connection) {
        [self accept:connection entry:name];
    });
    _listeners[name] = listener;
    nw_listener_start(listener);
}

- (void)registerName:(NSString *)name type:(NSString *)type fields:(NSDictionary<NSString *, NSString *> *)fields {
    _serviceType = type;
    [self followNetwork];
    nw_advertise_descriptor_t descriptor =
        nw_advertise_descriptor_create_bonjour_service(name.UTF8String, type.UTF8String, "local");
    nw_txt_record_t txt = nw_txt_record_create_dictionary();
    for (NSString *key in fields) {
        NSData *value = [fields[key] dataUsingEncoding:NSUTF8StringEncoding];
        nw_txt_record_set_key(txt, key.UTF8String, value.bytes, value.length);
    }
    nw_advertise_descriptor_set_txt_record_object(descriptor, txt);
    _services[name] = descriptor;
    [_withdrawn removeObject:name];
    nw_listener_t listener = _listeners[name];
    if (listener != nil) {
        nw_listener_set_advertise_descriptor(listener, descriptor);
        return;
    }
    [self startListenerNamed:name];
}

- (void)withdrawName:(NSString *)name {
    [_withdrawn addObject:name];
    nw_listener_t listener = _listeners[name];
    if (listener != nil) nw_listener_set_advertise_descriptor(listener, NULL);
}

- (void)unregisterName:(NSString *)name {
    [_services removeObjectForKey:name];
    [_withdrawn removeObject:name];
    nw_listener_t listener = _listeners[name];
    if (listener != nil) nw_listener_cancel(listener);
    [_listeners removeObjectForKey:name];
}

#pragma mark Connections

- (void)accept:(nw_connection_t)connection entry:(NSString *)name {
    if (_listeners[name] == nil) {
        nw_connection_cancel(connection);
        return;
    }
    nw_connection_set_queue(connection, SZFNetQueue());
    __block BOOL answered = NO;
    nw_connection_set_state_changed_handler(connection, ^(nw_connection_state_t state, nw_error_t error) {
        (void)error;
        if (answered) return;
        if (state == nw_connection_state_ready) {
            answered = YES;
            SZFConnectionEnd *end = [[SZFConnectionEnd alloc] initWithConnection:connection];
            end.identifier = SZFStreamAdd(end);
            NSMutableDictionary *event = [SZFRemoteAddress(connection) mutableCopy];
            event[@"name"] = name;
            event[@"p2p"] = @(SZFPathIsPeerToPeer(connection));
            // Named before its first byte is read, so the core holds the stream when its bytes come.
            SZFEmit(SZF_NET_ACCEPTED, end.identifier, SZFJSON(event), NULL, 0);
            [end startReceiving];
        } else if (state == nw_connection_state_failed || state == nw_connection_state_cancelled) {
            answered = YES;
            nw_connection_cancel(connection);
        }
    });
    nw_connection_start(connection);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kConnectTimeout * NSEC_PER_SEC)), SZFNetQueue(), ^{
        if (answered) return;
        answered = YES;
        nw_connection_cancel(connection);
    });
}

// The LAN where the entry was seen there (never setting up an AWDL data path beside the Wi-Fi one), else peer-to-peer
// Wi-Fi pinned to the awdl interface it was seen on, and only while the rule allows it.
- (void)connectName:(NSString *)name dial:(uint64_t)dial {
    nw_endpoint_t endpoint = _endpoints[name];
    nw_interface_t peerToPeerInterface = _peerToPeerInterfaces[name];
    BOOL lan = _lanInterfaces[name].count > 0 || peerToPeerInterface == nil;
    if (endpoint == nil) {
        endpoint = nw_endpoint_create_bonjour_service(name.UTF8String, _serviceType.UTF8String, "local");
    }
    if (!lan && !_peerToPeer) {
        SZFEmit(SZF_NET_OPENED, dial, SZFJSON(@{@"stream" : @0, @"p2p" : @YES}), NULL, 0);
        return;
    }
    nw_parameters_t parameters = [self parametersIncludingPeerToPeer:!lan];
    if (!lan) nw_parameters_require_interface(parameters, peerToPeerInterface);
    nw_connection_t connection = nw_connection_create(endpoint, parameters);
    nw_connection_set_queue(connection, SZFNetQueue());
    __block BOOL answered = NO;
    void (^answer)(SZFConnectionEnd *) = ^(SZFConnectionEnd *end) {
        if (answered) return;
        answered = YES;
        NSMutableDictionary *event = end ? [SZFRemoteAddress(connection) mutableCopy] : [NSMutableDictionary dictionary];
        event[@"stream"] = @(end ? end.identifier : 0);
        event[@"p2p"] = @(!lan);
        SZFEmit(SZF_NET_OPENED, dial, SZFJSON(event), NULL, 0);
        if (end) {
            [end startReceiving];
        } else {
            nw_connection_cancel(connection);
        }
    };
    nw_connection_set_state_changed_handler(connection, ^(nw_connection_state_t state, nw_error_t error) {
        (void)error;
        if (state == nw_connection_state_ready && !answered) {
            SZFConnectionEnd *end = [[SZFConnectionEnd alloc] initWithConnection:connection];
            end.identifier = SZFStreamAdd(end);
            answer(end);
        } else if (state == nw_connection_state_failed || state == nw_connection_state_cancelled) {
            answer(nil);
        }
    });
    nw_connection_start(connection);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kConnectTimeout * NSEC_PER_SEC)), SZFNetQueue(), ^{
        answer(nil);
    });
}

#pragma mark Browsing

- (void)startBrowser {
    if (_browser != nil) nw_browser_cancel(_browser);
    _browser = nil;
    // What the old browser found is lost first: the new one reports again what it still sees.
    for (NSString *name in [_endpoints.allKeys sortedArrayUsingSelector:@selector(compare:)]) {
        SZFEmit(SZF_NET_LOST, 0, name, NULL, 0);
    }
    [_endpoints removeAllObjects];
    [_peerToPeerInterfaces removeAllObjects];
    [_lanInterfaces removeAllObjects];
    nw_browse_descriptor_t descriptor =
        nw_browse_descriptor_create_bonjour_service(_serviceType.UTF8String, "local");
    nw_browse_descriptor_set_include_txt_record(descriptor, true);
    nw_browser_t browser = nw_browser_create(descriptor, [self parametersIncludingPeerToPeer:_peerToPeer]);
    if (browser == nil) {
        SZFEmit(SZF_NET_FAILED, 0, @"no browser", NULL, 0);
        return;
    }
    NSUInteger run = ++_browserRun;
    nw_browser_set_queue(browser, SZFNetQueue());
    nw_browser_set_state_changed_handler(browser, ^(nw_browser_state_t state, nw_error_t error) {
        if (self->_browserRun != run) return;
        if (state == nw_browser_state_ready) {
            SZFEmit(SZF_NET_READY, 0, nil, NULL, 0);
        } else if (SZFIsPolicyDenied(error)) {
            SZFEmit(SZF_NET_DENIED, 0, nil, NULL, 0);
        } else if (state == nw_browser_state_failed) {
            SZFEmit(SZF_NET_FAILED, 0, [@"browser: " stringByAppendingString:SZFErrorText(error)], NULL, 0);
        }
    });
    nw_browser_set_browse_results_changed_handler(
        browser, ^(nw_browse_result_t old, nw_browse_result_t new, bool done) {
            (void)done;
            if (self->_browserRun != run) return;
            [self resultChangedFrom:old to:new];
        });
    _browser = browser;
    nw_browser_start(browser);
}

static NSString *ServiceName(nw_browse_result_t result) {
    nw_endpoint_t endpoint = result ? nw_browse_result_copy_endpoint(result) : nil;
    const char *name = endpoint ? nw_endpoint_get_bonjour_service_name(endpoint) : NULL;
    // Names are bytes from any device on the LAN: not UTF-8 is not one of ours.
    return name ? [NSString stringWithUTF8String:name] : nil;
}

- (void)forget:(NSString *)name {
    [_endpoints removeObjectForKey:name];
    [_peerToPeerInterfaces removeObjectForKey:name];
    [_lanInterfaces removeObjectForKey:name];
}

- (void)resultChangedFrom:(nw_browse_result_t)old to:(nw_browse_result_t)new {
    nw_browse_result_change_t changes = nw_browse_result_get_changes(old, new);
    if (changes & nw_browse_result_change_result_removed) {
        NSString *name = ServiceName(old);
        if (name != nil && _endpoints[name] != nil) {
            [self forget:name];
            SZFEmit(SZF_NET_LOST, 0, name, NULL, 0);
        }
        return;
    }
    if (new == nil || changes == nw_browse_result_change_identical) return;
    NSString *name = ServiceName(new);
    // Our own entries are never sighted.
    if (name == nil || _listeners[name] != nil) return;
    NSMutableArray *txt = [NSMutableArray array];
    nw_txt_record_t record = nw_browse_result_copy_txt_record_object(new);
    if (record != nil) {
        nw_txt_record_apply(record, ^bool(const char *key, nw_txt_record_find_key_t found, const uint8_t *value,
                                          size_t length) {
            NSString *text = key ? [NSString stringWithUTF8String:key] : nil;
            if (text != nil && found == nw_txt_record_find_key_non_empty_value) {
                [txt addObject:@[ text, SZFHex([NSData dataWithBytes:value length:length]) ]];
            }
            return true;
        });
    }
    // Seen on several interfaces (Wi-Fi and awdl): the LAN where it was seen there (ADR 0021).
    __block nw_interface_t peerToPeerInterface = nil;
    NSMutableArray<NSNumber *> *lanIndexes = [NSMutableArray array];
    NSMutableArray<NSString *> *names = [NSMutableArray array];
    nw_browse_result_enumerate_interfaces(new, ^bool(nw_interface_t interface) {
        const char *interfaceName = nw_interface_get_name(interface);
        [names addObject:interfaceName ? @(interfaceName) : @"?"];
        if (SZFIsPeerToPeerName(interfaceName)) {
            if (peerToPeerInterface == nil) peerToPeerInterface = interface;
        } else {
            [lanIndexes addObject:@(nw_interface_get_index(interface))];
        }
        return true;
    });
    _endpoints[name] = nw_browse_result_copy_endpoint(new);
    if (peerToPeerInterface != nil) {
        _peerToPeerInterfaces[name] = peerToPeerInterface;
    } else {
        [_peerToPeerInterfaces removeObjectForKey:name];
    }
    _lanInterfaces[name] = lanIndexes;
    BOOL peerToPeerOnly = peerToPeerInterface != nil && lanIndexes.count == 0;
    NSDictionary *event = @{
        @"name" : name,
        @"txt" : txt,
        @"p2p" : @(peerToPeerOnly),
        @"interfaces" : [names componentsJoinedByString:@", "],
    };
    SZFEmit(SZF_NET_FOUND, 0, SZFJSON(event), NULL, 0);
}

- (void)browseType:(NSString *)type {
    _serviceType = type;
    _browsing = YES;
    [self followNetwork];
    [self startBrowser];
}

- (void)stop {
    _browsing = NO;
    _browserRun++;
    if (_browser != nil) nw_browser_cancel(_browser);
    _browser = nil;
    for (nw_listener_t listener in _listeners.allValues) nw_listener_cancel(listener);
    [_listeners removeAllObjects];
    [_services removeAllObjects];
    [_withdrawn removeAllObjects];
    [_endpoints removeAllObjects];
    [_peerToPeerInterfaces removeAllObjects];
    [_lanInterfaces removeAllObjects];
    if (_monitor != nil) nw_path_monitor_cancel(_monitor);
    _monitor = nil;
    if (_ruleTimer != nil) dispatch_source_cancel(_ruleTimer);
    _ruleTimer = nil;
    _radioKnown = NO;
}

- (NSArray<NSNumber *> *)lanInterfacesOf:(NSString *)name {
    return _lanInterfaces[name] ?: @[];
}

- (NSString *)serviceType {
    return _serviceType;
}

@end

static NSString *Text(const char *text) {
    return text ? [NSString stringWithUTF8String:text] : nil;
}

int szf_mac_net_register(const char *service_type, const char *name, const char *const *keys,
                         const char *const *values, size_t count) {
    @autoreleasepool {
        NSString *type = Text(service_type), *entry = Text(name);
        if (type == nil || entry == nil) return 0;
        NSMutableDictionary<NSString *, NSString *> *fields = [NSMutableDictionary dictionary];
        for (size_t i = 0; i < count; i++) {
            NSString *key = Text(keys[i]), *value = Text(values[i]);
            if (key && value) fields[key] = value;
        }
        dispatch_async(SZFNetQueue(), ^{
            [[SZFNetwork shared] registerName:entry type:type fields:fields];
        });
        return 1;
    }
}

void szf_mac_net_withdraw(const char *name) {
    NSString *entry = Text(name);
    if (entry == nil) return;
    dispatch_async(SZFNetQueue(), ^{
        [[SZFNetwork shared] withdrawName:entry];
    });
}

void szf_mac_net_unregister(const char *name) {
    NSString *entry = Text(name);
    if (entry == nil) return;
    dispatch_async(SZFNetQueue(), ^{
        [[SZFNetwork shared] unregisterName:entry];
    });
}

void szf_mac_net_browse(const char *service_type) {
    NSString *type = Text(service_type);
    if (type == nil) return;
    dispatch_async(SZFNetQueue(), ^{
        [[SZFNetwork shared] browseType:type];
    });
}

void szf_mac_net_stop(void) {
    dispatch_sync(SZFNetQueue(), ^{
        [[SZFNetwork shared] stop];
    });
}

void szf_mac_net_connect(const char *name, uint64_t dial) {
    NSString *entry = Text(name);
    if (entry == nil) return;
    dispatch_async(SZFNetQueue(), ^{
        [[SZFNetwork shared] connectName:entry dial:dial];
    });
}

NSArray<NSNumber *> *SZFNetworkLanInterfaces(NSString *name, NSString *_Nullable *_Nonnull serviceType) {
    __block NSArray<NSNumber *> *interfaces = nil;
    __block NSString *type = nil;
    dispatch_sync(SZFNetQueue(), ^{
        interfaces = [[SZFNetwork shared] lanInterfacesOf:name];
        type = [SZFNetwork shared].serviceType;
    });
    *serviceType = type;
    return interfaces;
}
