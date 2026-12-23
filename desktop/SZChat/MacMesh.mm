#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import "SZChatMedia-Swift.h"

#include "ChatMesh.h"

void ListenMacMesh(ChatMesh::Receiver receive) {
	if (!receive) {
		[SZMacMesh stop];
		return;
	}
	[SZMacMesh start:^(NSData *packet, NSInteger fanout, void (^done)(NSData *, NSInteger)) {
		receive(QByteArray::fromNSData(packet), int(fanout), [done](QByteArray allowed, int delay) {
			done(allowed.isEmpty() ? nil : allowed.toNSData(), delay);
		});
	}];
}
