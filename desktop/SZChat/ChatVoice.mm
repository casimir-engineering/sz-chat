#include "ChatVoice.h"

#include <algorithm>
#include <cmath>
#include <memory>

#import <AVFoundation/AVFoundation.h>

namespace ChatVoice {
namespace {

constexpr auto kRate = 44100.;
constexpr auto kPoints = 100;

AVAudioRecorder *current = nil;
AVAudioPlayer *player = nil;

NSDictionary *raw() {
	return @{
		AVFormatIDKey: @(kAudioFormatLinearPCM),
		AVNumberOfChannelsKey: @1,
		AVSampleRateKey: @(kRate),
		AVLinearPCMBitDepthKey: @16,
		AVLinearPCMIsFloatKey: @NO,
		AVLinearPCMIsBigEndianKey: @NO,
	};
}

NSDictionary *coded() {
	return @{
		AVFormatIDKey: @(kAudioFormatMPEG4AAC),
		AVNumberOfChannelsKey: @1,
		AVSampleRateKey: @(kRate),
		AVEncoderBitRateKey: @64000,
	};
}

NSURL *file(const QString &path) {
	return [NSURL fileURLWithPath:path.toNSString()];
}

AVAudioFile *reading(const QString &path) {
	return [[AVAudioFile alloc] initForReading:file(path) commonFormat:AVAudioPCMFormatInt16 interleaved:YES error:nil];
}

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

bool begin(const QString &path, double longest) {
	end();
	current = [[AVAudioRecorder alloc] initWithURL:file(path) settings:raw() error:nil];
	current.meteringEnabled = YES;
	if ([current recordForDuration:longest]) return true;
	current = nil;
	return false;
}

bool running() {
	return current.recording;
}

double seconds() {
	return current ? current.currentTime : 0;
}

double level() {
	if (!current) return 0;
	[current updateMeters];
	return std::min(1., 32768 * std::pow(10., [current peakPowerForChannel:0] / 20.) / 16000);
}

void end() {
	[current stop];
	current = nil;
}

Shape shape(const QString &path) {
	@autoreleasepool {
		auto result = Shape();
		AVAudioFile *input = reading(path);
		const auto rate = input.processingFormat.sampleRate;
		const auto length = input.length;
		if (!input || length <= 0 || rate <= 0) return result;
		AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc] initWithPCMFormat:input.processingFormat frameCapacity:32768];
		const auto channels = int(input.processingFormat.channelCount);
		auto peaks = QList<float>(kPoints, 0.f);
		auto at = AVAudioFramePosition(0);
		while (input.framePosition < length && [input readIntoBuffer:buffer error:nil] && buffer.frameLength > 0) {
			const auto samples = buffer.int16ChannelData[0];
			for (auto i = 0; i < int(buffer.frameLength); ++i) {
				auto &peak = peaks[std::min(int((at + i) * kPoints / length), kPoints - 1)];
				peak = std::max(peak, std::abs(float(samples[i * channels])));
			}
			at += buffer.frameLength;
		}
		// Quiet recordings show as well, but silence stays flat.
		const auto top = std::max(*std::max_element(peaks.cbegin(), peaks.cend()), 600.f);
		for (auto &peak : peaks) peak /= top;
		result.length = length / rate;
		result.levels = peaks;
		return result;
	}
}

bool join(const QList<Piece> &pieces, const QString &to) {
	@autoreleasepool {
		AVAudioFile *output = [[AVAudioFile alloc] initForWriting:file(to) settings:(to.endsWith(QStringLiteral(".m4a")) ? coded() : raw())
			commonFormat:AVAudioPCMFormatInt16 interleaved:YES error:nil];
		if (!output) return false;
		for (const auto &piece : pieces) {
			AVAudioFile *input = reading(piece.path);
			if (!input) return false;
			AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc] initWithPCMFormat:input.processingFormat frameCapacity:65536];
			input.framePosition = AVAudioFramePosition(input.length * piece.from);
			const auto last = AVAudioFramePosition(input.length * piece.to);
			while (input.framePosition < last) {
				const auto count = AVAudioFrameCount(std::min<AVAudioFramePosition>(65536, last - input.framePosition));
				if (![input readIntoBuffer:buffer frameCount:count error:nil]) return false;
				if (!buffer.frameLength) break;
				if (![output writeFromBuffer:buffer error:nil]) return false;
			}
		}
		return output.length > 0;
	}
}

bool play(const QString &path, double at, double speed) {
	silence();
	player = [[AVAudioPlayer alloc] initWithContentsOfURL:file(path) error:nil];
	player.enableRate = YES;
	player.rate = float(speed);
	player.currentTime = at;
	return resume();
}

void pause() {
	[player pause];
}

bool resume() {
	return player && [player play];
}

void silence() {
	[player stop];
	player = nil;
}

void seek(double seconds) {
	player.currentTime = seconds;
}

void setSpeed(double speed) {
	player.rate = float(speed);
}

bool playing() {
	return player.playing;
}

double position() {
	return player ? player.currentTime : 0;
}

}
