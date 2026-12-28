#import <Foundation/Foundation.h>

/// The sound engine raises exceptions, which Swift can’t catch, e.g. when iOS stops it between two calls.
/// Answers the exception’s name, nil when all went well.
NSString * _Nullable SZGuarded(void (NS_NOESCAPE ^ _Nonnull work)(void));
