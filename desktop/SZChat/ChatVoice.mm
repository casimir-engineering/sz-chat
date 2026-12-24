#include "ChatVoice.h"

#include <memory>

#import <AVFoundation/AVFoundation.h>

namespace ChatVoice {
namespace {

AVAudioRecorder *current = nil;

}

bool available() {
	return true;
}

void access(std::function<void(bool)> done) {
	const auto answer = std::make_shared<std::function<void(bool)>>(std::move(done));
	[AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
		dispatch_async(dispatch_get_main_queue(), ^{ (*answer)(granted); });
	}];
}

// The same kind of file as the phones make.
bool begin(const QString &path) {
	end();
	NSDictionary *form = @{
		AVFormatIDKey: @(kAudioFormatMPEG4AAC),
		AVNumberOfChannelsKey: @1,
		AVSampleRateKey: @44100,
		AVEncoderBitRateKey: @64000,
	};
	current = [[AVAudioRecorder alloc] initWithURL:[NSURL fileURLWithPath:path.toNSString()] settings:form error:nil];
	if ([current record]) return true;
	current = nil;
	return false;
}

void end() {
	[current stop];
	current = nil;
}

}
