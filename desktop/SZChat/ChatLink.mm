#include "ChatLink.h"

#import <AppKit/AppKit.h>

namespace ChatLink {

namespace {

// Exactly as given, or not at all.
NSURL *address(const QString &url) {
	NSURL *result = [NSURL URLWithString:url.toNSString() encodingInvalidCharacters:NO];
	return result.scheme.length && [result.absoluteString isEqualToString:url.toNSString()] ? result : nil;
}

void give(NSURL *url, NSURL *program, std::function<void()> failed) {
	[NSWorkspace.sharedWorkspace openURLs:@[ url ] withApplicationAtURL:program
		configuration:[NSWorkspaceOpenConfiguration configuration]
		completionHandler:^(NSRunningApplication *, NSError *error) {
			if (error && failed) dispatch_async(dispatch_get_main_queue(), ^{ failed(); });
		}];
}

}

bool browse(const QString &url) {
	NSURL *target = address(url);
	if (!target || [target.scheme caseInsensitiveCompare:@"https"] != NSOrderedSame || !target.host.length) return false;
	// Asked for the kind of address only: the system may give this very one to another app.
	NSURL *browser = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:[NSURL URLWithString:@"https:"]];
	if (!browser) return false;
	give(target, browser, nullptr);
	return true;
}

Program program(const QString &url) {
	NSURL *target = address(url);
	// Web addresses go to the browser, and files aren’t links.
	for (NSString *other in @[ @"http", @"https", @"file" ]) {
		if (!target || [target.scheme caseInsensitiveCompare:other] == NSOrderedSame) return {};
	}
	NSURL *found = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:target];
	NSString *key = found ? [NSBundle bundleWithURL:found].bundleIdentifier : nil;
	if (!key.length || [key isEqualToString:NSBundle.mainBundle.bundleIdentifier]) return {};
	auto name = QString::fromNSString([NSFileManager.defaultManager displayNameAtPath:found.path]);
	if (name.endsWith(QLatin1String(".app"))) name.chop(4);
	return { QString::fromNSString(key), name, QString::fromNSString(found.path) };
}

void open(const QString &url, const Program &program, std::function<void()> failed) {
	NSURL *target = address(url);
	if (!target || program.path.isEmpty()) return failed();
	give(target, [NSURL fileURLWithPath:program.path.toNSString()], failed);
}

}
