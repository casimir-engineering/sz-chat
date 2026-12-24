// Voice for calls on Windows. The helper codes and sends the sound; this file only takes it from the microphone and
// plays it, 20 ms at a time: 48 kHz, one channel, 16 bits, as ios/Friends/Sources/VoiceFrames.swift does.
#include "ChatMedia.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QJsonArray>
#include <QtCore/QPointer>

#include <windows.h>
#include <audioclient.h>
#include <dmo.h>
#include <mfapi.h>
#include <mmdeviceapi.h>
#include <propsys.h>
#include <uuids.h>
#include <wmcodecdsp.h>
#include <wrl/client.h>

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

struct Com {
	Com() : ready(SUCCEEDED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) {}
	~Com() { if (ready) CoUninitialize(); }
	const bool ready;
};

WAVEFORMATEX format(int rate) {
	auto result = WAVEFORMATEX();
	result.wFormatTag = WAVE_FORMAT_PCM;
	result.nChannels = 1;
	result.nSamplesPerSec = DWORD(rate);
	result.wBitsPerSample = 16;
	result.nBlockAlign = 2;
	result.nAvgBytesPerSec = DWORD(rate * 2);
	return result;
}

HRESULT openDevice(EDataFlow flow, ComPtr<IAudioClient> &client) {
	auto devices = ComPtr<IMMDeviceEnumerator>();
	auto device = ComPtr<IMMDevice>();
	auto result = CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, IID_PPV_ARGS(&devices));
	if (SUCCEEDED(result)) result = devices->GetDefaultAudioEndpoint(flow, eConsole, &device);
	if (SUCCEEDED(result)) {
		result = device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
			reinterpret_cast<void**>(client.ReleaseAndGetAddressOf()));
	}
	if (FAILED(result)) return result;
	// Windows lowers other sound during the call and uses the device's own echo and noise handling.
	auto second = ComPtr<IAudioClient2>();
	if (SUCCEEDED(client.As(&second))) {
		auto wanted = AudioClientProperties();
		wanted.cbSize = sizeof(wanted);
		wanted.eCategory = AudioCategory_Communications;
		second->SetClientProperties(&wanted);
	}
	const auto pcm = format(kRate);
	return client->Initialize(AUDCLNT_SHAREMODE_SHARED,
		AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
		400000, 0, &pcm, nullptr);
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
				}
				if (FAILED(writer->ReleaseBuffer(room, 0))) break;
			}
			Sleep(5);
		}
		--running;
		client->Stop();
		return true;
	}

	ChatMedia *owner;
	std::thread capture;
	std::thread playback;
	std::mutex mutex;
	std::deque<qint16> recorded;
	std::deque<qint16> received;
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
	// No video formats are offered, so nobody sends a picture here.
	auto result = QJsonObject{ { "video_encoders", QJsonArray() }, { "video_decoders", QJsonArray() } };
	if (!packet.isEmpty()) result.insert("audio", QString::fromLatin1(packet.toBase64()));
	return result;
}

void ChatMedia::receive(const QJsonObject &response) {
	const auto packets = response["audio"].toArray();
	const auto lock = std::scoped_lock(_state->mutex);
	for (auto i = std::max(qsizetype(0), packets.size() - 5); i < packets.size(); ++i) {
		const auto bytes = QByteArray::fromBase64(packets[i].toString().toLatin1());
		if (bytes.size() != kBytes || _state->received.size() >= kSamples * 5) continue;
		const auto samples = reinterpret_cast<const qint16*>(bytes.constData());
		_state->received.insert(_state->received.end(), samples, samples + kSamples);
	}
}

void ChatMedia::setVideo(QString) {}
void ChatMedia::setViewing(bool) {}
