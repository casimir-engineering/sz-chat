// What the network glue files share (nearby.m, connection.m, resolve.m). Compiled with -fobjc-arc, macOS only.

#ifndef SZF_MAC_NETWORK_INTERNAL_H
#define SZF_MAC_NETWORK_INTERNAL_H

#import <Network/Network.h>

#include "nearby_internal.h"

NS_ASSUME_NONNULL_BEGIN

// The serial queue the discovery, its listeners and connections run on.
dispatch_queue_t SZFNetQueue(void);

// A connection's bytes to the core, and the core's to the connection; everything on NetQueue.
@interface SZFConnectionEnd : NSObject <SZFStreamEnd>
- (instancetype)initWithConnection:(nw_connection_t)connection;
@property(nonatomic) uint64_t identifier;
- (void)startReceiving;
@end

// An AWDL (or llw) interface's name.
BOOL SZFIsPeerToPeerName(const char *_Nullable name);
// Whether a connection's path runs over peer-to-peer Wi-Fi only.
BOOL SZFPathIsPeerToPeer(nw_connection_t connection);
// The address a connection came from: {"ip", "scope"}, or nothing.
NSDictionary *SZFRemoteAddress(nw_connection_t connection);
// Local Network access refused (kDNSServiceErr_PolicyDenied).
BOOL SZFIsPolicyDenied(nw_error_t _Nullable error);
NSString *SZFErrorText(nw_error_t _Nullable error);
// An up awdl or llw interface: peer-to-peer Wi-Fi can still work while no path is satisfied.
BOOL SZFPeerToPeerInterfaceUp(void);
// The interfaces (indexes) other than AWDL the browser saw `name` on, and the service type it browses.
NSArray<NSNumber *> *SZFNetworkLanInterfaces(NSString *name, NSString *_Nullable *_Nonnull serviceType);

NS_ASSUME_NONNULL_END

#endif
