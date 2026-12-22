// The sink every nearby glue file reports to and the stream table both kinds of stream share (glue.h).

#import <os/lock.h>

#include <stdarg.h>

#include "nearby_internal.h"

static szf_mac_nearby_fn gSink;
static void *gSinkContext;

void szf_mac_nearby_set_sink(szf_mac_nearby_fn sink, void *context) {
    gSinkContext = context;
    gSink = sink;
}

void SZFEmit(int kind, uint64_t identifier, NSString *text, const void *bytes, size_t length) {
    szf_mac_nearby_fn sink = gSink;
    if (sink == NULL) return;
    @autoreleasepool {
        sink(gSinkContext, kind, identifier, text ? text.UTF8String : "", bytes, bytes ? length : 0);
    }
}

void SZFLog(NSString *format, ...) {
    va_list arguments;
    va_start(arguments, format);
    NSString *line = [[NSString alloc] initWithFormat:format arguments:arguments];
    va_end(arguments);
    SZFEmit(SZF_NEARBY_LOG, 0, line, NULL, 0);
}

NSString *SZFJSON(id object) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:object options:0 error:NULL];
    return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"{}";
}

NSString *SZFHex(NSData *data) {
    if (data == nil) return @"";
    NSMutableString *hex = [NSMutableString stringWithCapacity:data.length * 2];
    const uint8_t *bytes = data.bytes;
    for (NSUInteger i = 0; i < data.length; i++) [hex appendFormat:@"%02x", bytes[i]];
    return hex;
}

#pragma mark - Streams

static os_unfair_lock gStreamsLock = OS_UNFAIR_LOCK_INIT;
static NSMutableDictionary<NSNumber *, id<SZFStreamEnd>> *gStreams;
static uint64_t gNextStream = 1;

uint64_t SZFStreamAdd(id<SZFStreamEnd> end) {
    os_unfair_lock_lock(&gStreamsLock);
    if (gStreams == nil) gStreams = [NSMutableDictionary dictionary];
    uint64_t identifier = gNextStream++;
    gStreams[@(identifier)] = end;
    os_unfair_lock_unlock(&gStreamsLock);
    return identifier;
}

void SZFStreamRemove(uint64_t identifier) {
    os_unfair_lock_lock(&gStreamsLock);
    [gStreams removeObjectForKey:@(identifier)];
    os_unfair_lock_unlock(&gStreamsLock);
}

static id<SZFStreamEnd> SZFStreamFind(uint64_t identifier) {
    os_unfair_lock_lock(&gStreamsLock);
    id<SZFStreamEnd> end = gStreams[@(identifier)];
    os_unfair_lock_unlock(&gStreamsLock);
    return end;
}

void szf_mac_stream_write(uint64_t identifier, const uint8_t *bytes, size_t length) {
    @autoreleasepool {
        if (length == 0) return;
        [SZFStreamFind(identifier) writeData:[NSData dataWithBytes:bytes length:length]];
    }
}

void szf_mac_stream_close(uint64_t identifier) {
    @autoreleasepool {
        [SZFStreamFind(identifier) close];
    }
}
