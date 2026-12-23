#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>
#import <Vision/Vision.h>

#include "ChatImageScan.h"

namespace ChatImageScan {

Result recognize(const QByteArray &data) {
	@autoreleasepool {
		Result result;
		// Work from the same bounded, validated file snapshot as the preview.
		// Respect EXIF orientation, including mirrored captures.
		const auto source = CGImageSourceCreateWithData(
			(__bridge CFDataRef)data.toNSData(), nullptr);
		if (!source) return { {}, {}, true };
		const auto image = CGImageSourceCreateThumbnailAtIndex(source, 0,
			(__bridge CFDictionaryRef)@{
				(id)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
				(id)kCGImageSourceCreateThumbnailWithTransform: @YES,
				(id)kCGImageSourceThumbnailMaxPixelSize: @4096,
			});
		CFRelease(source);
		if (!image) return { {}, {}, true };
		auto *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
		CGImageRelease(image);
		auto *qr = [VNDetectBarcodesRequest new];
		qr.symbologies = @[ VNBarcodeSymbologyQR, VNBarcodeSymbologyMicroQR ];
		auto *ocr = [VNRecognizeTextRequest new];
		ocr.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
		ocr.automaticallyDetectsLanguage = YES;
		ocr.usesLanguageCorrection = NO;
		result.failed = ![handler performRequests:@[qr, ocr] error:nil];
		for (VNBarcodeObservation *item in qr.results) {
			auto *payload = item.payloadStringValue;
			if (payload.length) result.codes.push_back(QString::fromNSString(payload));
			else result.unreadable = true;
		}
		result.codes.removeDuplicates();
		QStringList lines;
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
			auto *value = [item topCandidates:1].firstObject.string;
			if (value.length) lines.push_back(QString::fromNSString(value));
		}
		result.text = lines.join('\n');
		return result;
	}
}

bool copy(const QString &value) {
	auto *board = NSPasteboard.generalPasteboard;
	[board prepareForNewContentsWithOptions:NSPasteboardContentsCurrentHostOnly];
	return [board setString:value.toNSString() forType:NSPasteboardTypeString];
}

}
