#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <CoreImage/CoreImage.h>
#import <ImageIO/ImageIO.h>
#import <QuartzCore/QuartzCore.h>
#import <Vision/Vision.h>

#include "ChatImageScan.h"

#include <QTransform>

@interface SZChatCodeCamera : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate>
- (instancetype)initWithHandlers:(ChatImageScan::Camera::Handlers)handlers;
- (void)start;
- (void)stop;
@end

namespace ChatImageScan {
namespace {

VNDetectBarcodesRequest *codeRequest() {
	auto *qr = [VNDetectBarcodesRequest new];
	qr.symbologies = @[ VNBarcodeSymbologyQR, VNBarcodeSymbologyMicroQR ];
	return qr;
}

QRectF placeOf(CGRect box) {
	return { box.origin.x, 1. - box.origin.y - box.size.height, box.size.width, box.size.height };
}

void readCodes(VNDetectBarcodesRequest *qr, Result &result) {
	for (VNBarcodeObservation *item in qr.results) {
		auto *payload = item.payloadStringValue;
		if (payload.length) {
			result.codes.push_back(QString::fromNSString(payload));
			auto raw = QByteArray();
			if ([item.barcodeDescriptor isKindOfClass:CIQRCodeDescriptor.class]) {
				raw = QByteArray::fromNSData(static_cast<CIQRCodeDescriptor*>(item.barcodeDescriptor).errorCorrectedPayload);
			}
			result.places.push_back({ result.codes.back(), placeOf(item.boundingBox), raw });
		}
		else result.unreadable = true;
	}
	result.codes.removeDuplicates();
}

}

bool readsText() {
	return true;
}

Result recognize(const QByteArray &data, bool withText) {
	@autoreleasepool {
		Result result;
		// Work from the same bounded, validated file snapshot as the preview.
		// Respect EXIF orientation, including mirrored captures.
		const auto source = CGImageSourceCreateWithData(
			(__bridge CFDataRef)data.toNSData(), nullptr);
		if (!source) return { .failed = true };
		const auto image = CGImageSourceCreateThumbnailAtIndex(source, 0,
			(__bridge CFDictionaryRef)@{
				(id)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
				(id)kCGImageSourceCreateThumbnailWithTransform: @YES,
				(id)kCGImageSourceThumbnailMaxPixelSize: @4096,
			});
		CFRelease(source);
		if (!image) return { .failed = true };
		auto *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
		CGImageRelease(image);
		auto *qr = codeRequest();
		auto *ocr = [VNRecognizeTextRequest new];
		ocr.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
		ocr.automaticallyDetectsLanguage = YES;
		ocr.usesLanguageCorrection = NO;
		result.failed = ![handler performRequests:(withText ? @[qr, ocr] : @[qr]) error:nil];
		readCodes(qr, result);
		for (VNRecognizedTextObservation *item in ocr.results) {
			bool insideQR = false;
			const auto bounds = item.boundingBox;
			for (VNBarcodeObservation *code in qr.results) {
				if (CGRectContainsPoint(code.boundingBox,
						CGPointMake(CGRectGetMidX(bounds), CGRectGetMidY(bounds)))) {
					insideQR = true;
					break;
				}
			}
			if (insideQR) continue;
			VNRecognizedText *best = [item topCandidates:1].firstObject;
			if (!best.string.length) continue;
			auto line = Line{ QString::fromNSString(best.string), placeOf(bounds) };
			for (auto i = 0; i != line.text.size(); ++i) {
				auto *letter = [best boundingBoxForRange:NSMakeRange(i, 1) error:nil];
				line.letters.push_back(letter ? placeOf(letter.boundingBox) : QRectF());
			}
			result.text += (result.text.isEmpty() ? QString() : QStringLiteral("\n")) + line.text;
			result.lines.push_back(line);
		}
		return result;
	}
}

bool copy(const QString &value) {
	auto *board = NSPasteboard.generalPasteboard;
	[board prepareForNewContentsWithOptions:NSPasteboardContentsCurrentHostOnly];
	return [board setString:value.toNSString() forType:NSPasteboardTypeString];
}

void capture(QWidget *, std::function<void(Taken, QByteArray)> done) {
	if (!CGPreflightScreenCaptureAccess()) {
		CGRequestScreenCaptureAccess();
		return done(Taken::NotAllowed, {});
	}
	auto *path = [NSTemporaryDirectory() stringByAppendingPathComponent:
		[NSString stringWithFormat:@"szchat-%@.png", NSUUID.UUID.UUIDString]];
	auto *task = [NSTask new];
	task.executableURL = [NSURL fileURLWithPath:@"/usr/sbin/screencapture"];
	task.arguments = @[ @"-i", @"-x", path ];
	task.terminationHandler = ^(NSTask *) {
		auto *data = [NSData dataWithContentsOfFile:path];
		[NSFileManager.defaultManager removeItemAtPath:path error:nil];
		const auto bytes = data ? QByteArray::fromNSData(data) : QByteArray();
		dispatch_async(dispatch_get_main_queue(), ^{
			[NSApp unhide:nil];
			[NSApp activateIgnoringOtherApps:YES];
			done(bytes.isEmpty() ? Taken::No : Taken::Yes, bytes); // Esc leaves no file.
		});
	};
	// The code is often behind this window.
	[NSApp hide:nil];
	dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
		if ([task launchAndReturnError:nil]) return;
		[NSApp unhide:nil];
		done(Taken::Missing, {});
	});
}

QImage code(const QString &text) {
	@autoreleasepool {
		auto *filter = [CIFilter filterWithName:@"CIQRCodeGenerator"];
		[filter setValue:text.toUtf8().toNSData() forKey:@"inputMessage"];
		[filter setValue:@"M" forKey:@"inputCorrectionLevel"];
		CIImage *made = filter.outputImage;
		if (!made) return {};
		const auto image = [[CIContext contextWithOptions:nil] createCGImage:made fromRect:made.extent];
		if (!image) return {};
		auto all = QImage(int(CGImageGetWidth(image)), int(CGImageGetHeight(image)), QImage::Format_Grayscale8);
		const auto gray = CGColorSpaceCreateDeviceGray();
		const auto context = CGBitmapContextCreate(all.bits(), all.width(), all.height(), 8, all.bytesPerLine(), gray, kCGImageAlphaNone);
		CGColorSpaceRelease(gray);
		if (context) {
			CGContextDrawImage(context, CGRectMake(0, 0, all.width(), all.height()), image);
			CGContextRelease(context);
		}
		CGImageRelease(image);
		if (!context) return {};
		// Without the white that comes around it.
		auto dark = QRect();
		for (auto y = 0; y != all.height(); ++y) {
			for (auto x = 0; x != all.width(); ++x) if (qGray(all.pixel(x, y)) < 128) dark |= QRect(x, y, 1, 1);
		}
		return all.copy(dark);
	}
}

struct Camera::Session {
	SZChatCodeCamera *camera = nil;
};

Camera::Camera(Handlers handlers) : _session(std::make_unique<Session>()) {
	_session->camera = [[SZChatCodeCamera alloc] initWithHandlers:std::move(handlers)];
	auto *camera = _session->camera;
	[AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL) {
		dispatch_async(dispatch_get_main_queue(), ^{ [camera start]; });
	}];
}

Camera::~Camera() {
	[_session->camera stop];
}

}

@implementation SZChatCodeCamera {
	// Used on the main thread only.
	ChatImageScan::Camera::Handlers _handlers;
	BOOL _stopped;
	// Used on the queue only.
	dispatch_queue_t _queue;
	AVCaptureSession *_session;
	CFTimeInterval _last;
}

- (instancetype)initWithHandlers:(ChatImageScan::Camera::Handlers)handlers {
	if ((self = [super init])) {
		_handlers = std::move(handlers);
		_queue = dispatch_queue_create("app.shenzhen.szchat.scan", DISPATCH_QUEUE_SERIAL);
	}
	return self;
}

- (void)report:(void (^)(void))block {
	dispatch_async(dispatch_get_main_queue(), ^{
		if (!self->_stopped) block();
	});
}

- (void)start {
	if (_stopped) return;
	if ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo] != AVAuthorizationStatusAuthorized) {
		_handlers.failed(true);
		return;
	}
	dispatch_async(_queue, ^{
		auto *session = [AVCaptureSession new];
		auto *device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
		auto *input = device ? [AVCaptureDeviceInput deviceInputWithDevice:device error:nil] : nil;
		auto *output = [AVCaptureVideoDataOutput new];
		output.alwaysDiscardsLateVideoFrames = YES;
		output.videoSettings = @{ (id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA) };
		[output setSampleBufferDelegate:self queue:self->_queue];
		if (input && [session canAddInput:input] && [session canAddOutput:output]) {
			if ([session canSetSessionPreset:AVCaptureSessionPreset1280x720]) {
				session.sessionPreset = AVCaptureSessionPreset1280x720;
			}
			[session addInput:input];
			[session addOutput:output];
			self->_session = session;
			[session startRunning];
		}
		if (!session.running) [self report:^{ self->_handlers.failed(false); }];
	});
}

- (void)stop {
	_stopped = YES;
	_handlers = {};
	dispatch_async(_queue, ^{
		[self->_session stopRunning];
		self->_session = nil;
	});
}

- (void)captureOutput:(AVCaptureOutput *)output didOutputSampleBuffer:(CMSampleBufferRef)sample
		fromConnection:(AVCaptureConnection *)connection {
	const auto now = CACurrentMediaTime();
	const auto pixels = CMSampleBufferGetImageBuffer(sample);
	if (!pixels || now - _last < .08) return;
	_last = now;
	CVPixelBufferLockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
	const auto frame = QImage(static_cast<const uchar*>(CVPixelBufferGetBaseAddress(pixels)),
		int(CVPixelBufferGetWidth(pixels)), int(CVPixelBufferGetHeight(pixels)),
		qsizetype(CVPixelBufferGetBytesPerRow(pixels)), QImage::Format_RGB32);
	// Mirrored, so that moving the code to the left moves it to the left on screen.
	const auto picture = frame.scaledToWidth(640, Qt::SmoothTransformation)
		.transformed(QTransform::fromScale(-1, 1));
	CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
	[self report:^{ self->_handlers.picture(picture); }];
	auto *handler = [[VNImageRequestHandler alloc] initWithCVPixelBuffer:pixels options:@{}];
	auto *request = ChatImageScan::codeRequest();
	auto result = ChatImageScan::Result();
	if ([handler performRequests:@[request] error:nil]) ChatImageScan::readCodes(request, result);
	if (result.codes.isEmpty()) return;
	const auto codes = result.places;
	[self report:^{ self->_handlers.codes(codes); }];
}

@end
