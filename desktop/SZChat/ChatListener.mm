#include "ChatListener.h"

#import <AppKit/AppKit.h>
#import "SZChatMedia-Swift.h"

namespace ChatListener {
namespace {

QStringList list(NSArray<NSString*> *codes) {
	auto result = QStringList();
	for (NSString *code in codes) result.append(QString::fromNSString(code));
	return result;
}

}

bool offered() {
	return [SZListener offered];
}

void languages(std::function<void(Languages)> done) {
	[SZListener languages:^(NSArray<NSString*> *installed, NSArray<NSString*> *supported, NSArray<NSString*> *removable, BOOL costly) {
		done({ list(installed), list(supported), list(removable), bool(costly) });
	}];
}

void write(const QString &path, const QString &language, std::function<void(Heard, QString, QString)> done) {
	[SZListener write:path.toNSString() language:language.toNSString() done:^(BOOL worked, NSString *text, NSString *spoken) {
		done(!worked ? Heard::Failed : text.length ? Heard::Words : Heard::Nothing,
			QString::fromNSString(text), QString::fromNSString(spoken));
	}];
}

void fetch(const QString &language, std::function<void(bool)> done) {
	[SZListener fetch:language.toNSString() done:^(BOOL worked) { done(worked); }];
}

void remove(const QString &language, std::function<void(bool)> done) {
	[SZListener remove:language.toNSString() done:^(BOOL worked) { done(worked); }];
}

void stopFetching(const QString &language) {
	[SZListener stopFetching:language.toNSString()];
}

}
