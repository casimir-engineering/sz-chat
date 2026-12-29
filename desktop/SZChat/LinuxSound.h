#pragma once

#include <QtCore/QtGlobal>

#include <functional>
#include <memory>

// What calls, voice messages and the ring share: the person's own choice of microphone and loudspeaker, through
// PulseAudio, PipeWire or ALSA, whichever runs.
namespace LinuxSound {

enum class Kind { Record, Play, Both };

class Device final {
public:
	// One channel, 16 bits. `to` is there for playing, `from` for recording. Called on a thread of its own.
	using Work = std::function<void(qint16 *to, const qint16 *from, int count)>;

	// Runs from the start, if it is good.
	Device(Kind kind, int rate, int period, Work work, bool call = false);
	~Device();

	[[nodiscard]] bool good() const;
	// It ended by itself.
	[[nodiscard]] bool lost() const;

private:
	struct State;
	std::unique_ptr<State> _state;

};

// The sound of an incoming call, again and again until silence().
void ring();
void silence();

}
