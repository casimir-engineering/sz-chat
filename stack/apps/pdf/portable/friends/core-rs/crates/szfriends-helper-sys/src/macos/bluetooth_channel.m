// The L2CAP channels' streams (SZFriendsRunLoopByteStream.m): every channel's Foundation streams on one shared thread
// that only runs a run loop, 16 KiB a write and a read at most, crossing into the core as streams (glue.h).

#include <time.h>

#include "bluetooth_internal.h"

// One stream write and one read at most: the session sizes Bluetooth parts itself (16 KiB PARTs, ADR 0018).
enum { kL2CAPWriteSize = 16384 };
// After the core's end, queued writes (the session's CLOSE) get this long to drain before the streams close.
static const NSTimeInterval kDrainTimeout = 2;
// While a channel moves bytes the helper holds a latency-critical activity, released after this long without one.
static const NSTimeInterval kAwakeIdle = 5;

// L2CAP streams are run-loop streams with no dispatch API: every channel is scheduled on one thread that only runs a
// run loop, at user-initiated QoS, since the Mac hands the sender more credit only once the last SDU was read.
static CFRunLoopRef StreamRunLoop(void) {
    static CFRunLoopRef runLoop;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        NSThread *thread = [[NSThread alloc] initWithBlock:^{
            runLoop = CFRunLoopGetCurrent();
            CFRetain(runLoop);
            [[NSRunLoop currentRunLoop] addPort:[NSMachPort port] forMode:NSDefaultRunLoopMode];
            dispatch_semaphore_signal(ready);
            for (;;) {
                @autoreleasepool {
                    [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode beforeDate:[NSDate distantFuture]];
                }
            }
        }];
        thread.name = @"Shenzhen Friends streams";
        thread.qualityOfService = NSQualityOfServiceUserInitiated;
        [thread start];
        dispatch_semaphore_wait(ready, DISPATCH_TIME_FOREVER);
    });
    return runLoop;
}

static void OnStreamThread(dispatch_block_t block) {
    CFRunLoopRef runLoop = StreamRunLoop();
    CFRunLoopPerformBlock(runLoop, kCFRunLoopDefaultMode, block);
    CFRunLoopWakeUp(runLoop);
}

// The helper has no windows, so App Nap applies to it: without the activity a phone's 2 KiB SDUs were read about every
// 75 ms (SZFriendsRunLoopByteStream.m). On the stream thread only.
static id<NSObject> sAwake;
static uint64_t sLastMoved;
static BOOL sAwakeCheckPending;

static void CheckAwake(void) {
    sAwakeCheckPending = NO;
    double idle = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - sLastMoved) / 1e9;
    if (idle >= kAwakeIdle) {
        if (sAwake) [[NSProcessInfo processInfo] endActivity:sAwake];
        sAwake = nil;
        return;
    }
    sAwakeCheckPending = YES;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)((kAwakeIdle - idle + 0.1) * NSEC_PER_SEC)),
                   dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
                       OnStreamThread(^{
                           CheckAwake();
                       });
                   });
}

static void KeepAwake(void) {
    sLastMoved = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    if (sAwake == nil) {
        sAwake = [[NSProcessInfo processInfo]
            beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical
                              reason:@"Moving Friends data over Bluetooth"];
    }
    if (!sAwakeCheckPending) CheckAwake();
}

@implementation SZFChannelEnd {
    CBL2CAPChannel *_channel;
    NSInputStream *_input;
    NSOutputStream *_output;
    NSMutableData *_pending;
    BOOL _started, _closing, _spaceSignalled;
}

- (instancetype)initWithChannel:(CBL2CAPChannel *)channel {
    if ((self = [super init])) {
        _channel = channel;
        _input = channel.inputStream;
        _output = channel.outputStream;
        _pending = [NSMutableData data];
    }
    return self;
}

- (void)start {
    OnStreamThread(^{
        if (self->_started || self->_ended) return;
        self->_started = YES;
        for (NSStream *stream in @[ self->_input, self->_output ]) {
            stream.delegate = self;
            [stream scheduleInRunLoop:[NSRunLoop currentRunLoop] forMode:NSDefaultRunLoopMode];
            [stream open];
        }
    });
}

- (void)writeData:(NSData *)data {
    OnStreamThread(^{
        if (self->_ended || self->_closing) return;
        [self->_pending appendData:data];
        [self flush];
    });
}

- (void)close {
    OnStreamThread(^{
        if (self->_ended) return;
        self->_closing = YES;
        if (self->_pending.length == 0 || !self->_started) {
            [self finish];
            return;
        }
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kDrainTimeout * NSEC_PER_SEC)),
                       dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
                           OnStreamThread(^{
                               [self finish];
                           });
                       });
    });
}

// Either side's end, said to the core once.
- (void)finish {
    if (_ended) return;
    _ended = YES;
    for (NSStream *stream in @[ _input, _output ]) {
        stream.delegate = nil;
        [stream close];
        [stream removeFromRunLoop:[NSRunLoop currentRunLoop] forMode:NSDefaultRunLoopMode];
    }
    SZFEmit(SZF_STREAM_CLOSED, _identifier, nil, NULL, 0);
    SZFStreamRemove(_identifier);
}

- (void)flush {
    while (_pending.length > 0 && (_spaceSignalled || _output.hasSpaceAvailable)) {
        _spaceSignalled = NO;
        NSUInteger size = MIN(_pending.length, (NSUInteger)kL2CAPWriteSize);
        NSInteger count = [_output write:_pending.bytes maxLength:size];
        if (count < 0) {
            [self finish];
            return;
        }
        if (count == 0) break;
        KeepAwake();
        [_pending replaceBytesInRange:NSMakeRange(0, (NSUInteger)count) withBytes:NULL length:0];
    }
    if (_closing && _pending.length == 0) [self finish];
}

// At the end of the stream hasBytesAvailable can already say NO with bytes still buffered; reading cannot block then.
- (void)readAvailableAtEnd:(BOOL)atEnd {
    uint8_t buffer[kL2CAPWriteSize];
    while (!_ended && (atEnd || _input.hasBytesAvailable)) {
        NSInteger count = [_input read:buffer maxLength:sizeof buffer];
        if (count <= 0) break;
        KeepAwake();
        SZFEmit(SZF_STREAM_BYTES, _identifier, nil, buffer, (size_t)count);
    }
}

- (void)stream:(NSStream *)stream handleEvent:(NSStreamEvent)event {
    if (_ended) return;
    switch (event) {
    case NSStreamEventHasBytesAvailable:
        [self readAvailableAtEnd:NO];
        break;
    case NSStreamEventHasSpaceAvailable:
        // Signalled once per write; remembered, because it may arrive while nothing is queued.
        _spaceSignalled = YES;
        [self flush];
        break;
    case NSStreamEventEndEncountered:
        if (stream == _input) [self readAvailableAtEnd:YES];
        [self finish];
        break;
    case NSStreamEventErrorOccurred:
        [self finish];
        break;
    default:
        break;
    }
}

@end

BOOL SZFAnyLive(NSHashTable<SZFChannelEnd *> *streams) {
    for (SZFChannelEnd *end in streams.allObjects) {
        if (!end.ended) return YES;
    }
    return NO;
}
