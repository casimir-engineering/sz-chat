// What the nearby glue files share: the process-wide sink and the stream table (sink.m).
// Compiled with -fobjc-arc by build.rs, on macOS only.

#ifndef SZF_MAC_NEARBY_INTERNAL_H
#define SZF_MAC_NEARBY_INTERNAL_H

#import <Foundation/Foundation.h>

#include "glue.h"

NS_ASSUME_NONNULL_BEGIN

// One event to the sink, if one is set; `bytes` may be nil.
void SZFEmit(int kind, uint64_t identifier, NSString *_Nullable text, const void *_Nullable bytes, size_t length);
// One line for the helper's log.
void SZFLog(NSString *format, ...) NS_FORMAT_FUNCTION(1, 2);
// `object` as compact JSON text.
NSString *SZFJSON(id object);
NSString *SZFHex(NSData *_Nullable data);

// One end of a byte stream the core reads and writes (SZF_STREAM_BYTES, SZF_STREAM_CLOSED).
@protocol SZFStreamEnd <NSObject>
- (void)writeData:(NSData *)data;
// After everything written before it.
- (void)close;
@end

// Registers an end and returns its id (never 0); the end removes itself once it reported SZF_STREAM_CLOSED.
uint64_t SZFStreamAdd(id<SZFStreamEnd> end);
void SZFStreamRemove(uint64_t identifier);

NS_ASSUME_NONNULL_END

#endif
