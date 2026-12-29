#include "LinuxSound.h"

#include <QtCore/QFile>

#define MA_NO_ENCODING
#define MA_NO_GENERATION
#define MA_NO_RESOURCE_MANAGER
#define MA_NO_NODE_GRAPH
#define MA_NO_ENGINE
#define MA_NO_FLAC
#define MA_NO_JACK
#define MINIAUDIO_IMPLEMENTATION
#include <miniaudio.h>

#include <atomic>

namespace LinuxSound {

struct Device::State {
	Work work;
	ma_context context;
	ma_device device;
	bool connected = false;
	bool opened = false;
	bool good = false;
	std::atomic<bool> closing = false;
	std::atomic<bool> lost = false;
};

Device::Device(Kind kind, int rate, int period, Work work, bool call) : _state(std::make_unique<State>()) {
	const auto state = _state.get();
	state->work = std::move(work);
	auto about = ma_context_config_init();
	about.pulse.pApplicationName = "SZ Chat";
	about.pulse.tryAutoSpawn = MA_FALSE;
	// Never the one that only pretends.
	const ma_backend known[] = { ma_backend_pulseaudio, ma_backend_alsa };
	state->connected = ma_context_init(known, 2, &about, &state->context) == MA_SUCCESS;
	if (!state->connected) return;
	auto config = ma_device_config_init(kind == Kind::Record ? ma_device_type_capture
		: kind == Kind::Play ? ma_device_type_playback : ma_device_type_duplex);
	config.sampleRate = ma_uint32(rate);
	config.periodSizeInFrames = ma_uint32(period);
	config.periods = call ? 2 : 3;
	config.performanceProfile = call ? ma_performance_profile_low_latency : ma_performance_profile_conservative;
	config.capture.format = config.playback.format = ma_format_s16;
	config.capture.channels = config.playback.channels = 1;
	config.pulse.pStreamNameCapture = "Microphone";
	config.pulse.pStreamNamePlayback = "Sound";
	config.pUserData = state;
	config.dataCallback = [](ma_device *device, void *to, const void *from, ma_uint32 count) {
		static_cast<State*>(device->pUserData)->work(static_cast<qint16*>(to), static_cast<const qint16*>(from), int(count));
	};
	config.notificationCallback = [](const ma_device_notification *what) {
		const auto state = static_cast<State*>(what->pDevice->pUserData);
		if (what->type == ma_device_notification_type_stopped && !state->closing) state->lost = true;
	};
	state->opened = ma_device_init(&state->context, &config, &state->device) == MA_SUCCESS;
	state->good = state->opened && ma_device_start(&state->device) == MA_SUCCESS;
}

Device::~Device() {
	_state->closing = true;
	if (_state->opened) ma_device_uninit(&_state->device);
	if (_state->connected) ma_context_uninit(&_state->context);
}

bool Device::good() const {
	return _state->good;
}

bool Device::lost() const {
	return _state->lost;
}

namespace {

struct Ring {
	Ring() {
		auto file = QFile(QStringLiteral(":/szchat/call_incoming.mp3"));
		if (!file.open(QIODevice::ReadOnly)) return;
		bytes = file.readAll();
		const auto config = ma_decoder_config_init(ma_format_s16, 1, 44100);
		ready = ma_decoder_init_memory(bytes.constData(), size_t(bytes.size()), &config, &decoder) == MA_SUCCESS;
		if (!ready) return;
		device = std::make_unique<Device>(Kind::Play, 44100, 882, [this](qint16 *to, const qint16 *, int count) {
			auto have = ma_uint64();
			ma_decoder_read_pcm_frames(&decoder, to, ma_uint64(count), &have);
			std::fill(to + have, to + count, qint16());
			if (have == ma_uint64(count)) return;
			// A breath before it rings again.
			if ((quiet += count) < 44100) return;
			quiet = 0;
			ma_decoder_seek_to_pcm_frame(&decoder, 0);
		});
	}
	~Ring() {
		device.reset();
		if (ready) ma_decoder_uninit(&decoder);
	}

	QByteArray bytes;
	ma_decoder decoder;
	bool ready = false;
	int quiet = 0;
	std::unique_ptr<Device> device;

};

std::unique_ptr<Ring> Ringing;

}

void ring() {
	Ringing = std::make_unique<Ring>();
}

void silence() {
	Ringing.reset();
}

}
