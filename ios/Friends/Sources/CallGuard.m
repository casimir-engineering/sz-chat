#import "CallGuard.h"

NSString *SZGuarded(void (NS_NOESCAPE ^work)(void)) {
    @try { work(); return nil; }
    @catch (NSException *exception) { return exception.name ?: @"exception"; }
}
