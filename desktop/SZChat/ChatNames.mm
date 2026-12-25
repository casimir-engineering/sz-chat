#include "ChatNames.h"

#import <Foundation/Foundation.h>

QString ChatUi::spokenName(const QString &name) {
	@autoreleasepool {
		const auto spoken = [NSMutableString stringWithString:name.toNSString()];
		CFStringTransform((__bridge CFMutableStringRef)spoken, nullptr, kCFStringTransformMandarinLatin, false);
		CFStringTransform((__bridge CFMutableStringRef)spoken, nullptr, kCFStringTransformStripCombiningMarks, false);
		return QString::fromNSString(spoken);
	}
}
