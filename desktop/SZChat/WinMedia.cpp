// Voice for calls on Windows. The helper codes and sends the sound; this file only takes it from the microphone and
// plays it, 20 ms at a time: 48 kHz, one channel, 16 bits, as ios/Friends/Sources/VoiceFrames.swift does.
#include "ChatMedia.h"
#include "WinSound.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QJsonArray>
#include <QtCore/QPointer>

#include <dmo.h>
#include <mfapi.h>
#include <propsys.h>
#include <uuids.h>
#include <wmcodecdsp.h>

#include <array>
#include <atomic>
#include <cmath>
#include <deque>
#include <mutex>
#include <thread>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace {

constexpr auto kRate = 48000;
constexpr auto kSamples = 960;
constexpr auto kBytes = kSamples * int(sizeof(qint16));
constexpr auto kKept = 6; // Older sound is dropped when the connection cannot keep up.
constexpr auto kEchoRate = 16000;
constexpr auto kStep = kRate / kEchoRate;

using WinSound::Com;
using WinSound::format;

// Windows lowers other sound during the call and uses the device's own echo and noise handling.
HRESULT openDevice(EDataFlow flow, ComPtr<IAudioClient> &client) {
	return WinSound::open(flow, kRate, 400000, AudioCategory_Communications, client);
}

// 16 kHz to 48 kHz. Each output sample is a windowed sinc over the eight input samples around it.
class Upsampler {
public:
	Upsampler() {
		constexpr auto pi = 3.14159265358979323846;
		for (auto phase = 0; phase != kStep; ++phase) {
			auto sum = 0.;
			for (auto tap = 0; tap != kTaps; ++tap) {
				const auto at = tap - (kTaps / 2 - 1) - double(phase) / kStep;
				const auto sinc = std::abs(at) < 1e-9 ? 1. : std::sin(pi * at) / (pi * at);
				const auto window = .5 + .5 * std::cos(pi * at / (kTaps / 2));
				sum += _weights[phase][tap] = sinc * window;
			}
			for (auto &weight : _weights[phase]) weight /= sum;
		}
	}
	std::vector<qint16> convert(const qint16 *input, int count) {
		auto all = std::vector<qint16>(_last.begin(), _last.end());
		all.insert(all.end(), input, input + count);
		auto result = std::vector<qint16>();
		result.reserve(size_t(count) * kStep);
		for (auto i = 0; i != count; ++i) {
			for (const auto &weights : _weights) {
				auto value = 0.;
				for (auto tap = 0; tap != kTaps; ++tap) value += weights[tap] * all[size_t(i + tap)];
				result.push_back(qint16(std::clamp(value, -32768., 32767.)));
			}
		}
		std::copy(all.end() - (kTaps - 1), all.end(), _last.begin());
		return result;
	}

private:
	static constexpr auto kTaps = 8;
	std::array<std::array<double, kTaps>, kStep> _weights = {};
	std::array<qint16, kTaps - 1> _last = {};

};

// What the echo canceller writes into.
class Block final : public IMediaBuffer {
public:
	STDMETHODIMP QueryInterface(REFIID id, void **object) override {
		if (id != __uuidof(IUnknown) && id != __uuidof(IMediaBuffer)) {
			*object = nullptr;
			return E_NOINTERFACE;
		}
		*object = static_cast<IMediaBuffer*>(this);
		return S_OK;
	}
	// Lives on the stack of the thread that reads it.
	STDMETHODIMP_(ULONG) AddRef() override { return 2; }
	STDMETHODIMP_(ULONG) Release() override { return 1; }
	STDMETHODIMP SetLength(DWORD length) override {
		if (length > sizeof(data)) return E_INVALIDARG;
		used = length;
		return S_OK;
	}
	STDMETHODIMP GetMaxLength(DWORD *length) override {
		*length = sizeof(data);
		return S_OK;
	}
	STDMETHODIMP GetBufferAndLength(BYTE **buffer, DWORD *length) override {
		if (buffer) *buffer = reinterpret_cast<BYTE*>(data);
		if (length) *length = used;
		return S_OK;
	}

	qint16 data[kEchoRate / 5] = {};
	DWORD used = 0;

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
	explicit State(ChatMedia *owner) : owner(owner) {}
	~State() { stop(); }

	void start() {
		if (capture.joinable() || playback.joinable()) return;
		capture = std::thread([this] { run(&State::record); });
		playback = std::thread([this] { run(&State::play); });
	}

	void stop() {
		stopping = true;
		if (capture.joinable()) capture.join();
		if (playback.joinable()) playback.join();
	}

	// Unplugging a headset ends a stream. Another device takes over, unless there is none.
	void run(bool (State::*work)()) {
		const auto com = Com();
		auto failures = 0;
		while (!stopping) {
			const auto began = GetTickCount64();
			(this->*work)();
			if (stopping) return;
			failures = GetTickCount64() - began >= 5000 ? 0 : failures + 1;
			if (failures > 4) return report();
			for (auto i = 0; i != 25 && !stopping; ++i) Sleep(10);
		}
	}

	void report() {
		if (failed.exchange(true)) return;
		const auto weak = QPointer<ChatMedia>(owner);
		QMetaObject::invokeMethod(qApp, [weak] {
			if (weak) Q_EMIT weak->audioFailed(QCoreApplication::translate("ChatMedia",
				"SZ Chat can’t use your microphone or speaker. Check them under Sound in Windows Settings."));
		}, Qt::QueuedConnection);
	}

	void started() {
		if (++running != 2 || ready.exchange(true)) return;
		const auto weak = QPointer<ChatMedia>(owner);
		QMetaObject::invokeMethod(qApp, [weak] {
			if (weak) Q_EMIT weak->audioReady();
		}, Qt::QueuedConnection);
	}

	void append(const qint16 *data, size_t count) {
		const auto lock = std::scoped_lock(mutex);
		if (muted) return;
		recorded.insert(recorded.end(), data, data + count);
		if (recorded.size() > kSamples * kKept) {
			recorded.erase(recorded.begin(), recorded.end() - kSamples * kKept);
		}
	}

	bool record() {
		return withoutEcho() || plain();
	}

	// The voice capture part of Windows: reads the microphone and takes out what the speaker plays.
	bool withoutEcho() {
		auto voice = ComPtr<IMediaObject>();
		auto options = ComPtr<IPropertyStore>();
		if (FAILED(CoCreateInstance(CLSID_CWMAudioAEC, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&voice)))
			|| FAILED(voice.As(&options))) return false;
		auto mode = PROPVARIANT();
		mode.vt = VT_I4;
		mode.lVal = SINGLE_CHANNEL_AEC;
		if (FAILED(options->SetValue(MFPKEY_WMAAECMA_SYSTEM_MODE, mode))) return false;
		auto pcm = format(kEchoRate);
		auto type = DMO_MEDIA_TYPE();
		type.majortype = MEDIATYPE_Audio;
		type.subtype = MEDIASUBTYPE_PCM;
		type.formattype = FORMAT_WaveFormatEx;
		type.bFixedSizeSamples = TRUE;
		type.lSampleSize = 2;
		type.cbFormat = sizeof(pcm);
		type.pbFormat = reinterpret_cast<BYTE*>(&pcm);
		if (FAILED(voice->SetOutputType(0, &type, 0)) || FAILED(voice->AllocateStreamingResources())) return false;
		auto rate = Upsampler();
		auto silent = 0;
		started();
		while (!stopping) {
			auto more = false;
			do {
				auto block = Block();
				auto output = DMO_OUTPUT_DATA_BUFFER{ &block };
				auto status = DWORD();
				const auto result = voice->ProcessOutput(0, 1, &output, &status);
				if (FAILED(result)) {
					--running;
					voice->FreeStreamingResources();
					return true;
				}
				if (result == S_OK && block.used) {
					const auto sound = rate.convert(block.data, int(block.used / 2));
					append(sound.data(), sound.size());
					silent = 0;
				}
				more = output.dwStatus & DMO_OUTPUT_DATA_BUFFERF_INCOMPLETE;
			} while (more && !stopping);
			// A microphone that went away gives nothing more, without an error.
			if (++silent > 300) break;
			Sleep(10);
		}
		--running;
		voice->FreeStreamingResources();
		return true;
	}

	bool plain() {
		auto client = ComPtr<IAudioClient>();
		auto reader = ComPtr<IAudioCaptureClient>();
		if (FAILED(openDevice(eCapture, client)) || FAILED(client->GetService(IID_PPV_ARGS(&reader)))
			|| FAILED(client->Start())) return false;
		started();
		auto good = true;
		while (!stopping && good) {
			auto next = UINT32();
			good = SUCCEEDED(reader->GetNextPacketSize(&next));
			while (good && next) {
				BYTE *data = nullptr;
				auto frames = UINT32();
				auto flags = DWORD();
				good = SUCCEEDED(reader->GetBuffer(&data, &frames, &flags, nullptr, nullptr));
				if (!good) break;
				if (flags & AUDCLNT_BUFFERFLAGS_SILENT) {
					append(std::vector<qint16>(frames).data(), frames);
				} else {
					append(reinterpret_cast<const qint16*>(data), frames);
				}
				good = SUCCEEDED(reader->ReleaseBuffer(frames)) && SUCCEEDED(reader->GetNextPacketSize(&next));
			}
			Sleep(5);
		}
		--running;
		client->Stop();
		return true;
	}

	bool play() {
		auto client = ComPtr<IAudioClient>();
		auto writer = ComPtr<IAudioRenderClient>();
		auto size = UINT32();
		if (FAILED(openDevice(eRender, client)) || FAILED(client->GetBufferSize(&size))
			|| FAILED(client->GetService(IID_PPV_ARGS(&writer))) || FAILED(client->Start())) return false;
		started();
		const auto wanted = std::min(size, UINT32(kSamples * 2));
		while (!stopping) {
			auto waiting = UINT32();
			if (FAILED(client->GetCurrentPadding(&waiting))) break;
			if (const auto room = wanted > waiting ? wanted - waiting : 0) {
				BYTE *data = nullptr;
				if (FAILED(writer->GetBuffer(room, &data))) break;
				const auto samples = reinterpret_cast<qint16*>(data);
				{
					const auto lock = std::scoped_lock(mutex);
					const auto have = std::min(size_t(room), received.size());
					std::copy_n(received.begin(), have, samples);
					std::fill(samples + have, samples + room, qint16());
					received.erase(received.begin(), received.begin() + have);
					tone.add(samples, room);
				}
				if (FAILED(writer->ReleaseBuffer(room, 0))) break;
			}
			Sleep(5);
		}
		if (stopping) quiet(client.Get(), writer.Get(), size);
		--running;
		client->Stop();
		return true;
	}

	// The call is over in the middle of a note: its last 10 ms, and what the device still has.
	void quiet(IAudioClient *client, IAudioRenderClient *writer, UINT32 size) {
		const auto lock = std::scoped_lock(mutex);
		tone.stop();
		constexpr auto count = UINT32(kRate / 100);
		auto waiting = UINT32();
		BYTE *data = nullptr;
		if (!tone.sounds() || FAILED(client->GetCurrentPadding(&waiting)) || size - waiting < count
			|| FAILED(writer->GetBuffer(count, &data))) return;
		const auto samples = reinterpret_cast<qint16*>(data);
		std::fill(samples, samples + count, qint16());
		tone.add(samples, count);
		if (FAILED(writer->ReleaseBuffer(count, 0))) return;
		for (auto i = 0; i != 12 && SUCCEEDED(client->GetCurrentPadding(&waiting)) && waiting; ++i) Sleep(5);
	}

	ChatMedia *owner;
	std::thread capture;
	std::thread playback;
	std::mutex mutex;
	std::deque<qint16> recorded;
	std::deque<qint16> received;
	Tone tone;
	bool interrupted = false;
	bool muted = false;
	std::atomic<int> running = 0;
	std::atomic<bool> stopping = false;
	std::atomic<bool> ready = false;
	std::atomic<bool> failed = false;

};

ChatMedia::ChatMedia(QObject *parent)
: QObject(parent)
, _state(std::make_unique<State>(this)) {
}

ChatMedia::~ChatMedia() = default;

bool ChatMedia::supported() {
	return true;
}

// Windows does not ask for desktop apps. It refuses when the person turned the microphone off for them.
void ChatMedia::requestMicrophone(QObject *context, std::function<void(bool)> done) {
	const auto weak = QPointer<QObject>(context);
	std::thread([weak, done = std::move(done)] {
		const auto com = Com();
		auto client = ComPtr<IAudioClient>();
		const auto allowed = SUCCEEDED(openDevice(eCapture, client));
		client.Reset();
		QMetaObject::invokeMethod(qApp, [=] {
			if (weak) done(allowed);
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
