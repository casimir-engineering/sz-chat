// The CoreBluetooth radio for the Rust core's Bluetooth adapter (glue.h; nearby::bluetooth::Radio), as
// SZFriendsCoreBluetoothRadio.m and +Central.m run it: one CBCentralManager scans, reads presence and opens channels;
// one CBPeripheralManager advertises and serves the presence characteristics; one more per L2CAP channel publishes and
// accepts it. L2CAP channels' Foundation streams run on one shared thread (SZFriendsRunLoopByteStream.m), 16 KiB a
// write, and cross into the core as streams. Everything else on one serial queue.

#include "bluetooth_internal.h"

dispatch_queue_t SZFRadioQueue(void) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        dispatch_queue_attr_t attributes =
            dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0);
        queue = dispatch_queue_create("szfriends.bluetooth", attributes);
    });
    return queue;
}

@implementation SZFPendingRead
@end

@implementation SZFPendingOpen
@end

@implementation SZFChannelHost
@end

static SZFPower PowerFromState(CBManagerState state) {
    switch (state) {
    case CBManagerStatePoweredOn:
        return SZFPowerOn;
    case CBManagerStatePoweredOff:
        return SZFPowerOff;
    case CBManagerStateUnauthorized:
        return SZFPowerUnauthorized;
    case CBManagerStateUnsupported:
        return SZFPowerUnsupported;
    default:
        return SZFPowerUnknown;
    }
}

// Retry on the radio queue, backing off to at most once per 30 seconds.
static NSUInteger RetrySeconds(NSUInteger previous) {
    return previous ? MIN(previous * 2, 30u) : 1;
}

@implementation SZFRadio

+ (SZFRadio *)shared {
    static SZFRadio *radio;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        SZFRadioCentralLoaded();
        radio = [[SZFRadio alloc] init];
    });
    return radio;
}

- (instancetype)init {
    if ((self = [super init])) {
        _channelHosts = [NSMutableArray array];
        _published = [NSMutableDictionary dictionary];
        _peripherals = [NSMutableDictionary dictionary];
        _reads = [NSMutableDictionary dictionary];
        _opens = [NSMutableDictionary dictionary];
        _channels = [NSMutableDictionary dictionary];
        _loggedErrors = [NSMutableSet set];
    }
    return self;
}

#pragma mark Power

- (void)powerUp {
    if (_central) return;
    // No power alert: Nearby shows "Bluetooth is off" itself.
    _central = [[CBCentralManager alloc] initWithDelegate:self
                                                    queue:SZFRadioQueue()
                                                  options:@{CBCentralManagerOptionShowPowerAlertKey : @NO}];
    _peripheralManager =
        [[CBPeripheralManager alloc] initWithDelegate:self
                                                queue:SZFRadioQueue()
                                              options:@{CBPeripheralManagerOptionShowPowerAlertKey : @NO}];
    SZFLog(@"Bluetooth: radio powering up (authorization %ld)", (long)CBManager.authorization);
}

- (void)forgetService {
    _service = nil;
    _serviceAdded = _registering = NO;
    _serviceRetry = _advertisingRetry = 0;
    ++_advertisingGeneration;
    // Rust supplies the current window and visibility again on power-up.
    _wantAdvertising = NO;
    _presenceValue = _publicValue = nil;
}

- (void)powerDown {
    if (!_central) return;
    [_central stopScan];
    for (CBPeripheral *peripheral in _peripherals.allValues) [_central cancelPeripheralConnection:peripheral];
    [_peripheralManager stopAdvertising];
    [self releaseChannelHostsReporting:NO];
    [_peripheralManager removeAllServices];
    _central.delegate = nil;
    _peripheralManager.delegate = nil;
    _central = nil;
    _peripheralManager = nil;
    [self forgetService];
    _wantScanning = _scanning = NO;
    _reportedPower = SZFPowerUnknown;
    [_published removeAllObjects];
    for (NSString *peripheral in _opens.allKeys) [self failOpensFor:peripheral];
    [_reads removeAllObjects];
    [_peripherals removeAllObjects];
}

- (void)reportPower {
    SZFPower central = PowerFromState(_central.state), peripheral = PowerFromState(_peripheralManager.state);
    SZFPower power = SZFPowerUnknown;
    if (central == SZFPowerUnauthorized || peripheral == SZFPowerUnauthorized) {
        power = SZFPowerUnauthorized;
    } else if (central == SZFPowerUnsupported || peripheral == SZFPowerUnsupported) {
        power = SZFPowerUnsupported;
    } else if (central == SZFPowerOff || peripheral == SZFPowerOff) {
        power = SZFPowerOff;
    } else if (central == SZFPowerOn && peripheral == SZFPowerOn) {
        power = SZFPowerOn;
    }
    // Services and channels do not survive the peripheral side going away (but its first update, from unknown, is
    // no going away: the central side may simply not have said it is on yet).
    CBManagerState side = _peripheralManager.state;
    if (side != CBManagerStatePoweredOn && (side != CBManagerStateUnknown || _service)) {
        [self forgetService];
        [self releaseChannelHostsReporting:YES];
        [_published removeAllObjects];
    }
    if (power == _reportedPower) return;
    _reportedPower = power;
    static NSString *const names[] = {@"unknown", @"on", @"off", @"unauthorized", @"unsupported"};
    SZFLog(@"Bluetooth: radio %@", names[power]);
    SZFEmit(SZF_BT_POWER, (uint64_t)power, nil, NULL, 0);
}

- (void)centralManagerDidUpdateState:(CBCentralManager *)central {
    (void)central;
    if (_central.state != CBManagerStatePoweredOn) _scanning = NO; // a scan does not survive the radio going away
    if (_central.state == CBManagerStatePoweredOn && _wantScanning) [self startScanning];
    [self reportPower];
}

- (void)peripheralManagerDidUpdateState:(CBPeripheralManager *)peripheral {
    if (peripheral != _peripheralManager) {
        [self channelHostDidUpdateState:peripheral];
        return;
    }
    if (peripheral.state == CBManagerStatePoweredOn && !_service) [self registerService];
    [self reportPower];
}

- (void)retryRegistration {
    _registering = NO;
    _serviceRetry = RetrySeconds(_serviceRetry);
    CBMutableService *failed = _service;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(_serviceRetry * NSEC_PER_SEC)), SZFRadioQueue(), ^{
        // A reset or shutdown discarded this service, and any newer attempt owns another one.
        if (self->_service == failed && self->_peripheralManager.state == CBManagerStatePoweredOn) {
            [self registerService];
        }
    });
}

- (void)registerService {
    NSMutableArray<CBMutableCharacteristic *> *characteristics = [NSMutableArray array];
    for (NSString *uuid in @[ kPresenceCharacteristicUUID, kPublicCharacteristicUUID ]) {
        // No value: dynamic, answered from the current values on every read.
        [characteristics addObject:[[CBMutableCharacteristic alloc] initWithType:UUID(uuid)
                                                                      properties:CBCharacteristicPropertyRead
                                                                           value:nil
                                                                     permissions:CBAttributePermissionsReadable]];
    }
    CBMutableService *service = [[CBMutableService alloc] initWithType:UUID(kServiceUUID) primary:YES];
    service.characteristics = characteristics;
    _service = service;
    _registering = YES;
    [_peripheralManager addService:service];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kRadioTimeout * NSEC_PER_SEC)), SZFRadioQueue(), ^{
        if (self->_service != service || !self->_registering ||
            self->_peripheralManager.state != CBManagerStatePoweredOn) return;
        SZFLog(@"Bluetooth: service registration timed out");
        // This manager owns just the GATT service. Avoid duplicate instances
        // if bluetoothd installed it but never delivered didAddService.
        [self->_peripheralManager removeAllServices];
        [self retryRegistration];
    });
}

#pragma mark Advertising

- (void)advertisePresence:(NSData *)presence public:(NSData *)publicValue {
    _presenceValue = [presence copy];
    _publicValue = [publicValue copy];
    BOOL publicEntry = publicValue != nil;
    BOOL changed = !_wantAdvertising || _advertisingPublic != publicEntry;
    _wantAdvertising = YES;
    _advertisingPublic = publicEntry;
    if (changed) {
        _advertisingRetry = 0;
        [self restartAdvertising];
    }
}

- (void)restartAdvertising {
    if (!_serviceAdded || _peripheralManager.state != CBManagerStatePoweredOn) return; // didAddService resumes
    [_peripheralManager stopAdvertising];
    if (!_wantAdvertising) return;
    NSMutableArray<CBUUID *> *uuids = [NSMutableArray arrayWithObject:UUID(kServiceUUID)];
    if (_advertisingPublic) [uuids addObject:UUID(kPublicUUID)];
    NSUInteger generation = ++_advertisingGeneration;
    [_peripheralManager startAdvertising:@{CBAdvertisementDataServiceUUIDsKey : uuids}];
    // didStartAdvertising has no attempt ID. Verify the current manager's
    // state instead, so a missing or delayed callback cannot restart an old ad.
    _advertisingRetry = RetrySeconds(_advertisingRetry);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(_advertisingRetry * NSEC_PER_SEC)), SZFRadioQueue(), ^{
        if (self->_advertisingGeneration != generation || !self->_wantAdvertising ||
            self->_peripheralManager.state != CBManagerStatePoweredOn) return;
        if (self->_peripheralManager.isAdvertising) {
            self->_advertisingRetry = 0;
        } else {
            [self restartAdvertising];
        }
    });
}

- (void)stopAdvertising {
    ++_advertisingGeneration;
    _wantAdvertising = NO;
    [_peripheralManager stopAdvertising];
}

- (void)peripheralManager:(CBPeripheralManager *)peripheral didAddService:(CBService *)service error:(NSError *)error {
    if (peripheral != _peripheralManager || service != _service || !_registering ||
        peripheral.state != CBManagerStatePoweredOn) return;
    if (error) {
        SZFLog(@"Bluetooth: the Friends service was not added: %@ %ld", error.domain, (long)error.code);
        [self retryRegistration];
        return;
    }
    _registering = NO;
    _serviceRetry = 0;
    _serviceAdded = YES;
    [self restartAdvertising];
}

- (void)peripheralManagerDidStartAdvertising:(CBPeripheralManager *)peripheral error:(NSError *)error {
    if (peripheral != _peripheralManager || !_serviceAdded || !_wantAdvertising ||
        peripheral.state != CBManagerStatePoweredOn) return;
    if (error) {
        SZFLog(@"Bluetooth: advertising did not start: %@ %ld", error.domain, (long)error.code);
    } else {
        SZFLog(@"Bluetooth: advertising%@", _advertisingPublic ? @" (and the public entry)" : @"");
    }
}

- (void)peripheralManager:(CBPeripheralManager *)peripheral didReceiveReadRequest:(CBATTRequest *)request {
    NSData *value = nil;
    CBUUID *asked = request.characteristic.UUID;
    if ([asked isEqual:UUID(kPresenceCharacteristicUUID)]) {
        value = _presenceValue ?: [NSData data];
    } else if ([asked isEqual:UUID(kPublicCharacteristicUUID)]) {
        value = _publicValue ?: [NSData data]; // empty while not visible
    } else {
        [peripheral respondToRequest:request withResult:CBATTErrorRequestNotSupported];
        return;
    }
    if (request.offset > value.length) {
        [peripheral respondToRequest:request withResult:CBATTErrorInvalidOffset];
        return;
    }
    request.value = [value subdataWithRange:NSMakeRange(request.offset, value.length - request.offset)];
    [peripheral respondToRequest:request withResult:CBATTErrorSuccess];
}

#pragma mark Channels

- (SZFChannelHost *)hostOf:(CBPeripheralManager *)manager {
    for (SZFChannelHost *host in _channelHosts) {
        if (host.manager == manager) return host;
    }
    return nil;
}

- (void)releaseHost:(SZFChannelHost *)host {
    if (host.psm && !host.systemUnpublished && host.manager.state == CBManagerStatePoweredOn) {
        [host.manager unpublishL2CAPChannel:host.psm];
        host.systemUnpublished = YES;
    }
    host.manager.delegate = nil;
    [_channelHosts removeObject:host];
}

// Every channel goes with the radio; a publish still waiting is answered as failed, later, so the adapter does not
// wait on it forever when the radio only resets.
- (void)releaseChannelHostsReporting:(BOOL)report {
    for (SZFChannelHost *host in [_channelHosts copy]) {
        if (host.psm == 0 && report) {
            BOOL publicEntry = host.publicEntry;
            dispatch_async(SZFRadioQueue(), ^{
                SZFEmit(SZF_BT_PUBLISHED, 0, publicEntry ? @"1" : @"0", NULL, 0);
            });
        }
        [self releaseHost:host];
    }
}

// A withdrawn channel's manager goes once the channels it accepted have closed: releasing it ends them.
- (void)pruneChannelHosts {
    for (SZFChannelHost *host in [_channelHosts copy]) {
        if (host.unpublished && !SZFAnyLive(host.streams)) [self releaseHost:host];
    }
}

- (void)publishPublic:(BOOL)publicEntry {
    if (_peripheralManager.state != CBManagerStatePoweredOn) {
        dispatch_async(SZFRadioQueue(), ^{
            SZFEmit(SZF_BT_PUBLISHED, 0, publicEntry ? @"1" : @"0", NULL, 0);
        });
        return;
    }
    [self pruneChannelHosts];
    SZFChannelHost *host = [SZFChannelHost new];
    host.publicEntry = publicEntry;
    host.streams = [NSHashTable weakObjectsHashTable];
    [_channelHosts addObject:host];
    // Published once this manager says it is powered on; Bluetooth access belongs to the process, so it asks nobody.
    host.manager = [[CBPeripheralManager alloc] initWithDelegate:self
                                                           queue:SZFRadioQueue()
                                                         options:@{CBPeripheralManagerOptionShowPowerAlertKey : @NO}];
}

- (void)channelHostDidUpdateState:(CBPeripheralManager *)peripheral {
    SZFChannelHost *host = [self hostOf:peripheral];
    if (!host) return;
    switch (peripheral.state) {
    case CBManagerStatePoweredOn:
        if (!host.publishAsked && !host.unpublished) {
            host.publishAsked = YES;
            // No link encryption: Noise encrypts, and encryption here would demand pairing dialogs (ADR 0004).
            [peripheral publishL2CAPChannelWithEncryption:NO];
        }
        break;
    case CBManagerStateUnknown:
    case CBManagerStateResetting:
        break;
    default: {
        BOOL waiting = host.psm == 0, publicEntry = host.publicEntry;
        if (host.psm && !host.unpublished) [_published removeObjectForKey:@(host.psm)];
        [self releaseHost:host];
        if (waiting) SZFEmit(SZF_BT_PUBLISHED, 0, publicEntry ? @"1" : @"0", NULL, 0);
        break;
    }
    }
}

// Withdrawn at once for anyone new, but the PSM stays published while a channel it accepted is open:
// unpublishL2CAPChannel: ends those channels too (sessions died 30 s after each quarter-hour rotation).
- (void)unpublish:(uint16_t)psm {
    [_published removeObjectForKey:@(psm)];
    for (SZFChannelHost *host in _channelHosts) {
        if (host.psm == psm) host.unpublished = YES;
    }
    [self pruneChannelHosts];
}

- (void)peripheralManager:(CBPeripheralManager *)peripheral
    didPublishL2CAPChannel:(CBL2CAPPSM)PSM
                     error:(NSError *)error {
    SZFChannelHost *host = [self hostOf:peripheral];
    if (!host || host.psm) return;
    BOOL publicEntry = host.publicEntry;
    if (error || PSM == 0) {
        [self releaseHost:host];
        SZFEmit(SZF_BT_PUBLISHED, 0, publicEntry ? @"1" : @"0", NULL, 0);
        return;
    }
    host.psm = PSM;
    _published[@(PSM)] = @(publicEntry);
    SZFEmit(SZF_BT_PUBLISHED, PSM, publicEntry ? @"1" : @"0", NULL, 0);
}

- (void)peripheralManager:(CBPeripheralManager *)peripheral
       didOpenL2CAPChannel:(CBL2CAPChannel *)channel
                     error:(NSError *)error {
    if (error || !channel) return;
    SZFChannelHost *host = [self hostOf:peripheral];
    NSNumber *publicEntry = _published[@(channel.PSM)];
    // A channel we no longer offer: dropping it closes it.
    if (!host || host.unpublished || host.psm != channel.PSM || !publicEntry) return;
    SZFChannelEnd *end = [[SZFChannelEnd alloc] initWithChannel:channel];
    end.identifier = SZFStreamAdd(end);
    [host.streams addObject:end];
    NSDictionary *event = @{@"public" : publicEntry, @"peer" : channel.peer.identifier.UUIDString ?: @""};
    SZFEmit(SZF_BT_ACCEPTED, end.identifier, SZFJSON(event), NULL, 0);
    [end start];
}
@end

#pragma mark - C interface

int szf_mac_bt_authorization(void) {
    switch (CBManager.authorization) {
    case CBManagerAuthorizationAllowedAlways:
        return 3;
    case CBManagerAuthorizationDenied:
        return 2;
    case CBManagerAuthorizationRestricted:
        return 1;
    default:
        return 0;
    }
}

static void OnRadio(void (^work)(SZFRadio *radio)) {
    dispatch_async(SZFRadioQueue(), ^{
        work([SZFRadio shared]);
    });
}

void szf_mac_bt_power_up(void) {
    OnRadio(^(SZFRadio *radio) {
        [radio powerUp];
    });
}

void szf_mac_bt_power_down(void) {
    dispatch_sync(SZFRadioQueue(), ^{
        [[SZFRadio shared] powerDown];
    });
}

void szf_mac_bt_start_scanning(void) {
    OnRadio(^(SZFRadio *radio) {
        [radio startScanning];
    });
}

void szf_mac_bt_stop_scanning(void) {
    OnRadio(^(SZFRadio *radio) {
        [radio stopScanning];
    });
}

void szf_mac_bt_advertise(const uint8_t *presence, size_t presence_length, const uint8_t *public_value,
                          size_t public_length, int has_public) {
    NSData *value = [NSData dataWithBytes:presence length:presence_length];
    NSData *publicData = has_public ? [NSData dataWithBytes:public_value length:public_length] : nil;
    OnRadio(^(SZFRadio *radio) {
        [radio advertisePresence:value public:publicData];
    });
}

void szf_mac_bt_stop_advertising(void) {
    OnRadio(^(SZFRadio *radio) {
        [radio stopAdvertising];
    });
}

void szf_mac_bt_publish(int public_entry) {
    OnRadio(^(SZFRadio *radio) {
        [radio publishPublic:public_entry != 0];
    });
}

void szf_mac_bt_unpublish(uint16_t psm) {
    OnRadio(^(SZFRadio *radio) {
        [radio unpublish:psm];
    });
}

void szf_mac_bt_read(const char *peripheral, int public_entry) {
    NSString *identifier = peripheral ? [NSString stringWithUTF8String:peripheral] : nil;
    if (identifier == nil) return;
    OnRadio(^(SZFRadio *radio) {
        [radio read:identifier public:public_entry != 0];
    });
}

void szf_mac_bt_open(const char *peripheral, uint16_t psm, uint64_t dial) {
    NSString *identifier = peripheral ? [NSString stringWithUTF8String:peripheral] : nil;
    if (identifier == nil) {
        SZFEmit(SZF_BT_OPENED, dial, @"0", NULL, 0);
        return;
    }
    OnRadio(^(SZFRadio *radio) {
        [radio open:identifier psm:psm dial:dial];
    });
}
