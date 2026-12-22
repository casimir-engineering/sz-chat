#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import "SZChatMedia-Swift.h"

#include "ChatMedia.h"

#include <QtCore/QJsonDocument>
#include <QtCore/QPointer>

namespace {

QImage ToImage(CGImageRef source) {
	const auto width = CGImageGetWidth(source);
	const auto height = CGImageGetHeight(source);
	if (!width || !height || width > 1920 || height > 1920) return {};
	auto image = QImage(width, height, QImage::Format_ARGB32_Premultiplied);
	if (image.isNull()) return {};
	auto space = CGColorSpaceCreateDeviceRGB();
	auto context = CGBitmapContextCreate(
		image.bits(),
		width,
		height,
		8,
		image.bytesPerLine(),
		space,
		uint32_t(kCGImageAlphaPremultipliedFirst) | uint32_t(kCGBitmapByteOrder32Little));
	CGColorSpaceRelease(space);
	if (!context) return {};
	CGContextSetBlendMode(context, kCGBlendModeCopy);
	CGContextDrawImage(context, CGRectMake(0, 0, width, height), source);
	CGContextRelease(context);
	return image;
}

} // namespace

struct ChatMedia::State {
	SZMediaSession *session = [SZMediaSession new];
};

ChatMedia::ChatMedia(QObject *parent)
: QObject(parent)
, _state(std::make_unique<State>()) {
	const auto weak = QPointer<ChatMedia>(this);
	_state->session.event = ^(NSString *type, NSString *payload) {
		if (!weak) return;
		const auto value = QString::fromNSString(payload);
		if ([type isEqualToString:@"audioReady"]) {
			Q_EMIT weak->audioReady();
		} else if ([type isEqualToString:@"audioFailed"]) {
			Q_EMIT weak->audioFailed(value);
		} else if ([type isEqualToString:@"videoFailed"]) {
			Q_EMIT weak->videoFailed(value);
		} else if ([type isEqualToString:@"viewingFailed"]) {
			Q_EMIT weak->viewingFailed(value);
		} else if ([type isEqualToString:@"sharingChanged"]) {
			Q_EMIT weak->sharingChanged(value);
		}
	};
	_state->session.tile = ^(CGImageRef image, NSString *source) {
		if (weak) Q_EMIT weak->tileFrame(QString::fromNSString(source), ToImage(image));
	};
	_state->session.image = ^(CGImageRef image, NSString *kind, BOOL local) {
		if (weak) Q_EMIT weak->frame(ToImage(image), QString::fromNSString(kind), local);
	};
}

ChatMedia::~ChatMedia() {
	stop();
}

bool ChatMedia::supported() {
	return true;
}

void ChatMedia::requestMicrophone(QObject *context, std::function<void(bool)> done) {
	const auto weak = QPointer<QObject>(context);
	[SZMediaSession requestMicrophone:^(BOOL allowed) {
		if (weak) done(allowed);
	}];
}

void ChatMedia::startAudio() {
	[_state->session startAudio];
}

void ChatMedia::stop() {
	[_state->session stop];
}

void ChatMedia::setMuted(bool muted) {
	[_state->session setMuted:muted];
}

void ChatMedia::setViewing(bool viewing) {
	[_state->session setViewing:viewing];
}

void ChatMedia::setVideo(QString kind) {
	[_state->session setVideo:kind.toNSString()];
}

QJsonObject ChatMedia::poll() {
	@autoreleasepool {
		return QJsonDocument::fromJson(QByteArray::fromNSData([_state->session poll])).object();
	}
}

void ChatMedia::receive(const QJsonObject &response) {
	@autoreleasepool {
		const auto bytes = QJsonDocument(response).toJson(QJsonDocument::Compact);
		[_state->session receive:bytes.toNSData()];
	}
}
