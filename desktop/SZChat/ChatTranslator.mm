#include "ChatTranslator.h"

#include <QtCore/QJsonDocument>
#include <QtWidgets/QWidget>

#import <AppKit/AppKit.h>
#import "SZChatMedia-Swift.h"

namespace ChatTranslator {

bool offered() {
	return [SZTranslator offered];
}

void answer(const QJsonObject &job, std::function<void(QJsonObject)> done) {
	const auto bytes = QJsonDocument(job).toJson(QJsonDocument::Compact);
	[SZTranslator answer:bytes.toNSData() done:^(NSData *result) {
		done(QJsonDocument::fromJson(QByteArray::fromNSData(result)).object());
	}];
}

void ready(const QStringList &from, const QString &to, std::function<void(QStringList)> done) {
	NSMutableArray<NSString*> *codes = [NSMutableArray array];
	for (const auto &code : from) [codes addObject:code.toNSString()];
	[SZTranslator ready:codes to:to.toNSString() done:^(NSArray<NSString*> *here) {
		auto result = QStringList();
		for (NSString *code in here) result.append(QString::fromNSString(code));
		done(result);
	}];
}

void download(QWidget *over, const QString &from, const QString &to, std::function<void()> done) {
	NSView *view = (__bridge NSView*)reinterpret_cast<void*>(over->window()->winId());
	[SZTranslator download:from.toNSString() to:to.toNSString() over:view done:^{ done(); }];
}

}
