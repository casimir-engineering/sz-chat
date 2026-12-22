// What the Bluetooth glue files share (bluetooth.m, bluetooth_central.m, bluetooth_channel.m): the Friends service's
// UUIDs, the radio's queue and its state, and the L2CAP channel ends. Compiled with -fobjc-arc by build.rs, macOS only.

#ifndef SZF_MAC_BLUETOOTH_INTERNAL_H
#define SZF_MAC_BLUETOOTH_INTERNAL_H

#import <CoreBluetooth/CoreBluetooth.h>

#include "nearby_internal.h"

NS_ASSUME_NONNULL_BEGIN

// The Friends service and its characteristics (szfriends_core::nearby::bluetooth).
static NSString *const kServiceUUID = @"22FB96F7-C35A-45B5-9673-1CAC64EC8E75";
static NSString *const kPublicUUID = @"C8B26601-A773-4E6D-BC10-BA6F596D92C1";
static NSString *const kPresenceCharacteristicUUID = @"9F2BC83C-9A97-49C4-9F30-19D368A135BA";
static NSString *const kPublicCharacteristicUUID = @"E66577A2-9C37-4D7B-876E-03127666B7DA";

// A read is connect, discover, read, disconnect; an open is connect and open. Either gives up after this, so a
// peripheral that walked away cannot hold a read slot.
static const NSTimeInterval kRadioTimeout = 10;

static inline CBUUID *UUID(NSString *string) {
    return [CBUUID UUIDWithString:string];
}

// The serial queue every manager and the radio's state run on.
dispatch_queue_t SZFRadioQueue(void);

// One L2CAP channel's streams, on the shared stream thread (bluetooth_channel.m).
@interface SZFChannelEnd : NSObject <SZFStreamEnd, NSStreamDelegate>
- (instancetype)initWithChannel:(CBL2CAPChannel *)channel;
@property(nonatomic) uint64_t identifier;
@property(nonatomic, readonly) BOOL ended;
- (void)start;
@end

// Whether any of these channels is still open.
BOOL SZFAnyLive(NSHashTable<SZFChannelEnd *> *streams);

// Different apps on one phone can publish the same UUIDs. Keep each service's
// characteristic instances together even if CoreBluetooth interleaves callbacks.
@interface SZFServiceRead : NSObject
@property(nonatomic) CBService *service;
@property(nonatomic) BOOL discovered;
@property(nonatomic, nullable) CBCharacteristic *presence, *publicEntry;
@property(nonatomic, nullable) NSData *value, *publicValue;
@end

@interface SZFPendingRead : NSObject
@property(nonatomic) BOOL wantsPublic;
@property(nonatomic) NSUInteger outstanding;
@property(nonatomic, nullable) NSMutableArray<SZFServiceRead *> *services;
@end

@interface SZFPendingOpen : NSObject
@property(nonatomic) uint16_t psm;
@property(nonatomic) uint64_t dial;
@end

// One published L2CAP channel and the peripheral manager that publishes it, alone: bluetoothd routes an incoming
// connection only to the oldest channel a manager's session still has published (SZFriendsChannelHost).
@interface SZFChannelHost : NSObject
@property(nonatomic) CBPeripheralManager *manager;
@property(nonatomic) BOOL publicEntry, publishAsked, unpublished, systemUnpublished;
@property(nonatomic) uint16_t psm;
@property(nonatomic) NSHashTable<SZFChannelEnd *> *streams;
@end

typedef NS_ENUM(int, SZFPower) { SZFPowerUnknown = 0, SZFPowerOn, SZFPowerOff, SZFPowerUnauthorized, SZFPowerUnsupported };

// The radio, one per process: the peripheral side in bluetooth.m, the central side in bluetooth_central.m.
@interface SZFRadio : NSObject <CBCentralManagerDelegate, CBPeripheralManagerDelegate, CBPeripheralDelegate> {
  @package
    CBCentralManager *_central;
    CBPeripheralManager *_peripheralManager;
    CBMutableService *_service;
    BOOL _serviceAdded, _registering, _wantAdvertising, _advertisingPublic, _wantScanning, _scanning;
    NSUInteger _serviceRetry, _advertisingRetry, _advertisingGeneration;
    NSData *_presenceValue, *_publicValue;
    SZFPower _reportedPower;
    NSMutableArray<SZFChannelHost *> *_channelHosts;
    NSMutableDictionary<NSNumber *, NSNumber *> *_published;
    NSMutableDictionary<NSString *, CBPeripheral *> *_peripherals;
    NSMutableDictionary<NSString *, SZFPendingRead *> *_reads;
    NSMutableDictionary<NSString *, NSMutableArray<SZFPendingOpen *> *> *_opens;
    NSMutableDictionary<NSString *, NSHashTable<SZFChannelEnd *> *> *_channels;
    NSMutableSet<NSString *> *_loggedErrors;
}
+ (SZFRadio *)shared;
- (void)reportPower;
@end

// Defined beside the Central category: a static library's object file holding only a category is never loaded, so
// the radio calls this to pull it in.
void SZFRadioCentralLoaded(void);

@interface SZFRadio (Central)
- (void)startScanning;
- (void)stopScanning;
- (void)read:(NSString *)identifier public:(BOOL)publicEntry;
- (void)open:(NSString *)identifier psm:(uint16_t)psm dial:(uint64_t)dial;
// Every open still waiting for this peripheral fails.
- (void)failOpensFor:(NSString *)identifier;
@end

NS_ASSUME_NONNULL_END

#endif
