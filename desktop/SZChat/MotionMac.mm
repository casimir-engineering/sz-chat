#import <AppKit/AppKit.h>

namespace TelegramUi {

bool motionEnabled() {
	return !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion;
}

}
