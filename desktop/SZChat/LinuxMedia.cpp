// Voice for calls on Linux. The helper codes and sends the sound; this file only takes it from the microphone and
// plays it, 20 ms at a time: 48 kHz, one channel, 16 bits, as ios/Friends/Sources/VoiceFrames.swift does.
#include "ChatMedia.h"
#include "LinuxSound.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QJsonArray>
#include <QtCore/QPointer>
#include <QtCore/QTimer>

#include <webrtc/modules/audio_processing/include/audio_processing.h>
#include <webrtc/modules/interface/module_common_types.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <deque>
#include <mutex>
#include <thread>
#include <vector>

namespace {

constexpr auto kRate = 48000;
constexpr auto kSamples = 960;
constexpr auto kBytes = kSamples * int(sizeof(qint16));
constexpr auto kKept = 6; // Older sound is dropped when the connection cannot keep up.

// Takes out of the microphone’s sound what the loudspeaker plays, and noise.
class Clean {
public:
	Clean() {
		auto options = webrtc::Config();
		options.Set<webrtc::ExtendedFilter>(new webrtc::ExtendedFilter(true));
		options.Set<webrtc::DelayAgnostic>(new webrtc::DelayAgnostic(true));
		_work.reset(webrtc::AudioProcessing::Create(options));
		if (!_work) return;
		_work->high_pass_filter()->Enable(true);
		_work->echo_cancellation()->enable_drift_compensation(false);
		_work->echo_cancellation()->Enable(true);
		_work->noise_suppression()->set_level(webrtc::NoiseSuppression::kModerate);
		_work->noise_suppression()->Enable(true);
		_work->gain_control()->set_mode(webrtc::GainControl::kAdaptiveDigital);
		_work->gain_control()->Enable(true);
	}
	void played(const qint16 *samples, int count) {
		_far.insert(_far.end(), samples, samples + count);
		while (_far.size() >= kPart) {
			take(_far);
			if (_work) _work->AnalyzeReverseStream(&_frame);
		}
	}
	std::vector<qint16> heard(const qint16 *samples, int count) {
		_near.insert(_near.end(), samples, samples + count);
		auto result = std::vector<qint16>();
		while (_near.size() >= kPart) {
			take(_near);
			if (_work) {
				_work->set_stream_delay_ms(60);
				_work->ProcessStream(&_frame);
			}
			result.insert(result.end(), _frame.data_, _frame.data_ + kPart);
		}
		return result;
	}

private:
	static constexpr auto kPart = size_t(kRate / 100);
	void take(std::deque<qint16> &from) {
		_frame.sample_rate_hz_ = kRate;
		_frame.num_channels_ = 1;
		_frame.samples_per_channel_ = int(kPart);
		std::copy_n(from.begin(), kPart, _frame.data_);
		from.erase(from.begin(), from.begin() + kPart);
	}

	std::unique_ptr<webrtc::AudioProcessing> _work;
	webrtc::AudioFrame _frame;
	std::deque<qint16> _far, _near;

};

// Two quiet notes every three seconds while a call waits for the network. The same samples in every app.
class Tone {
public:
	Tone() {
		constexpr auto pi = 3.14159265358979323846;
		constexpr auto level = 2000.;
		constexpr auto edge = 720;
		const auto note = [&](int from, int count, int pitch) {
			for (auto i = 0; i != count; ++i) {
				const auto closest = std::min(i, count - 1 - i);
				const auto rise = closest >= edge ? 1. : .5 - .5 * std::cos(pi * closest / edge);
				_notes[size_t(from + i)] = qint16(std::floor(level * rise * std::sin(2 * pi * pitch * i / kRate) + .5));
			}
		};
		note(0, 5760, 620);
		note(7680, 7680, 480);
	}
	void start() {
		_at = 0;
		_left = kFade;
		_on = true;
	}
	// The rest fades, so that it doesn't click.
	void stop() { _on = false; }
	bool sounds() const { return _on || (_left && _at < int(_notes.size())); }
	void add(qint16 *samples, size_t count) {
		for (auto i = size_t(); i != count && sounds(); ++i) {
			const auto value = _at < int(_notes.size()) ? _notes[size_t(_at)] * _left / kFade : 0;
			samples[i] = qint16(std::clamp(samples[i] + value, -32768, 32767));
			_at = (_at + 1) % (kRate * 3);
			if (!_on) --_left;
		}
	}

private:
	static constexpr auto kFade = kRate / 100;
	std::array<qint16, 15360> _notes = {};
	int _at = 0;
	int _left = 0;
	bool _on = false;

};

} // namespace

struct ChatMedia::State {
	explicit State(ChatMedia *owner) : owner(owner) {
		watch.setInterval(250);
		QObject::connect(&watch, &QTimer::timeout, owner, [this] { look(); });
	}
	~State() { stop(); }

	void start() {
		if (watch.isActive()) return;
		watch.start();
		open();
	}

	void stop() {
		watch.stop();
		device.reset();
	}

	void open() {
		device.reset();
		clean = std::make_unique<Clean>();
		since.start();
		device = std::make_unique<LinuxSound::Device>(LinuxSound::Kind::Both, kRate, kRate / 100,
			[this](qint16 *to, const qint16 *from, int count) { work(to, from, count); }, true);
		if (device->good() && !std::exchange(ready, true)) {
			QMetaObject::invokeMethod(owner, [owner = owner] { Q_EMIT owner->audioReady(); }, Qt::QueuedConnection);
		}
	}

	// Unplugging a headset can end the sound. Another device takes over, unless there is none.
	void look() {
		if (device && device->good() && !device->lost()) return;
		failures = since.elapsed() >= 5000 ? 0 : failures + 1;
		if (failures <= 4) return open();
		stop();
		if (std::exchange(failed, true)) return;
		Q_EMIT owner->audioFailed(QCoreApplication::translate("ChatMedia",
			"SZ Chat can’t use your microphone or speaker. Check them in this computer’s sound settings."));
	}

	void work(qint16 *to, const qint16 *from, int count) {
		{
			const auto lock = std::scoped_lock(mutex);
			const auto have = std::min(size_t(count), received.size());
			std::copy_n(received.begin(), have, to);
			std::fill(to + have, to + count, qint16());
			received.erase(received.begin(), received.begin() + have);
			tone.add(to, size_t(count));
		}
		clean->played(to, count);
		const auto sound = clean->heard(from, count);
		const auto lock = std::scoped_lock(mutex);
		if (muted) return;
		recorded.insert(recorded.end(), sound.begin(), sound.end());
		if (recorded.size() > kSamples * kKept) recorded.erase(recorded.begin(), recorded.end() - kSamples * kKept);
	}

	ChatMedia *owner;
	QTimer watch;
	QElapsedTimer since;
	std::unique_ptr<Clean> clean;
	std::unique_ptr<LinuxSound::Device> device;
	std::mutex mutex;
	std::deque<qint16> recorded;
	std::deque<qint16> received;
	Tone tone;
	int failures = 0;
	bool interrupted = false;
	bool muted = false;
	bool ready = false;
	bool failed = false;

};

ChatMedia::ChatMedia(QObject *parent)
: QObject(parent)
, _state(std::make_unique<State>(this)) {
}

ChatMedia::~ChatMedia() = default;

bool ChatMedia::supported() {
	return true;
}

// Nobody asks on Linux: there is a microphone or there is none.
void ChatMedia::requestMicrophone(QObject *context, std::function<void(bool)> done) {
	const auto weak = QPointer<QObject>(context);
	std::thread([weak, done = std::move(done)] {
		const auto found = LinuxSound::Device(LinuxSound::Kind::Record, kRate, kRate / 100, [](qint16 *, const qint16 *, int) {}).good();
		QMetaObject::invokeMethod(qApp, [=] {
			if (weak) done(found);
		}, Qt::QueuedConnection);
	}).detach();
}

void ChatMedia::startAudio() {
	_state->start();
}

void ChatMedia::stop() {
	_state->stop();
}

void ChatMedia::setMuted(bool muted) {
	const auto lock = std::scoped_lock(_state->mutex);
	_state->muted = muted;
	_state->recorded.clear();
}

QJsonObject ChatMedia::poll() {
	auto packet = QByteArray();
	{
		const auto lock = std::scoped_lock(_state->mutex);
		auto &sound = _state->recorded;
		if (!_state->muted && sound.size() >= kSamples) {
			packet.resize(kBytes);
			std::copy_n(sound.begin(), kSamples, reinterpret_cast<qint16*>(packet.data()));
			sound.erase(sound.begin(), sound.begin() + kSamples);
		}
	}
	// No video formats are offered, so nobody sends a picture here. "video_ready" also says that
	// this side runs the call while it is muted or has no microphone.
	auto result = QJsonObject{ { "video_ready", true }, { "video_encoders", QJsonArray() }, { "video_decoders", QJsonArray() } };
	if (!packet.isEmpty()) result.insert("audio", QString::fromLatin1(packet.toBase64()));
	return result;
}

void ChatMedia::receive(const QJsonObject &response) {
	const auto packets = response["audio"].toArray();
	const auto interrupted = response["interrupted"].toBool() && !response["conference"].toBool();
	const auto lock = std::scoped_lock(_state->mutex);
	// Their sound is back before the library says so. Then the tone stays off until the network goes again.
	if (interrupted && !_state->interrupted && packets.isEmpty()) _state->tone.start();
	else if (!interrupted || !packets.isEmpty()) _state->tone.stop();
	_state->interrupted = interrupted;
	for (auto i = std::max(qsizetype(0), packets.size() - 5); i < packets.size(); ++i) {
		const auto bytes = QByteArray::fromBase64(packets[i].toString().toLatin1());
		if (bytes.size() != kBytes || _state->received.size() >= kSamples * 5) continue;
		const auto samples = reinterpret_cast<const qint16*>(bytes.constData());
		_state->received.insert(_state->received.end(), samples, samples + kSamples);
	}
}

void ChatMedia::setVideo(QString) {}
void ChatMedia::setViewing(bool) {}
