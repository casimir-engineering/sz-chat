// Voice messages on Linux: the same as ChatVoice.mm does on the Mac.
#include "ChatVoice.h"
#include "LinuxCoded.h"
#include "LinuxSound.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QFile>
#include <QtCore/QtEndian>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <memory>
#include <vector>

namespace ChatVoice {
namespace {

constexpr auto kRate = 44100;
constexpr auto kPoints = 100;

using Sound = LinuxCoded::Sound;

// Raw sound as Core Audio Format, so that a recording on Windows is the same kind of file as on the Mac. The length of
// the last part is left open: what was written before a crash can still be read.
QByteArray rawHead(int rate) {
	auto head = QByteArray(68, 0);
	const auto at = head.data();
	std::copy_n("caff", 4, at);
	qToBigEndian<quint16>(1, at + 4);
	std::copy_n("desc", 4, at + 8);
	qToBigEndian<qint64>(32, at + 12);
	qToBigEndian<double>(rate, at + 20);
	std::copy_n("lpcm", 4, at + 28);
	qToBigEndian<quint32>(2, at + 32); // Little-endian.
	qToBigEndian<quint32>(2, at + 36);
	qToBigEndian<quint32>(1, at + 40);
	qToBigEndian<quint32>(1, at + 44);
	qToBigEndian<quint32>(16, at + 48);
	std::copy_n("data", 4, at + 52);
	qToBigEndian<qint64>(-1, at + 56);
	return head;
}

Sound readRaw(const QString &path) {
	auto file = QFile(path);
	if (!file.open(QIODevice::ReadOnly) || file.read(8).left(4) != "caff") return {};
	auto result = Sound();
	auto channels = 0;
	auto little = false;
	while (true) {
		const auto head = file.read(12);
		if (head.size() != 12) return {};
		const auto size = qFromBigEndian<qint64>(head.constData() + 4);
		if (head.startsWith("desc")) {
			const auto about = file.read(size);
			if (about.size() < 32 || about.mid(8, 4) != "lpcm") return {};
			result.rate = int(qFromBigEndian<double>(about.constData()));
			little = qFromBigEndian<quint32>(about.constData() + 12) & 2;
			channels = int(qFromBigEndian<quint32>(about.constData() + 24));
			if (qFromBigEndian<quint32>(about.constData() + 28) != 16 || channels < 1 || result.rate < 8000) return {};
		} else if (head.startsWith("data")) {
			if (!channels) return {};
			file.skip(4);
			const auto sound = size < 4 ? file.readAll() : file.read(size - 4);
			const auto values = reinterpret_cast<const qint16*>(sound.constData());
			result.samples.resize(size_t(sound.size() / 2 / channels));
			for (auto i = size_t(); i != result.samples.size(); ++i) {
				const auto value = values[i * channels];
				result.samples[i] = little ? qFromLittleEndian(value) : qFromBigEndian(value);
			}
			return result;
		} else if (size < 0 || !file.skip(size)) {
			return {};
		}
	}
}

Sound read(const QString &path) {
	return path.endsWith(QStringLiteral(".caf"), Qt::CaseInsensitive) ? readRaw(path) : LinuxCoded::read(path);
}

bool writeRaw(const std::vector<qint16> &samples, const QString &to) {
	auto file = QFile(to);
	const auto size = qint64(samples.size() * 2);
	return file.open(QIODevice::WriteOnly) && file.write(rawHead(kRate)) > 0
		&& file.write(reinterpret_cast<const char*>(samples.data()), size) == size && file.flush();
}

class Recorder {
public:
	Recorder(const QString &path, double longest) : _file(path), _longest(qint64(longest * kRate)) {}
	~Recorder() { _device.reset(); }

	bool begin() {
		if (!_file.open(QIODevice::WriteOnly) || _file.write(rawHead(kRate)) < 0) return false;
		_running = true;
		_device = std::make_unique<LinuxSound::Device>(LinuxSound::Kind::Record, kRate, kRate / 50,
			[this](qint16 *, const qint16 *from, int count) { take(from, count); });
		return _device->good();
	}
	bool running() const { return _running && !_device->lost(); }
	double seconds() const { return double(_count) / kRate; }
	double level() { return std::min(1., _peak.exchange(0) / 16000.); }

private:
	// Ends when the disk is full or the time is over.
	void take(const qint16 *from, int count) {
		if (!_running) return;
		const auto now = std::min(qint64(count), _longest - _count);
		auto peak = 0;
		for (auto i = qint64(); i < now; ++i) peak = std::max(peak, std::abs(int(from[i])));
		if (peak > _peak) _peak = peak;
		if (_file.write(reinterpret_cast<const char*>(from), now * 2) != now * 2 || !_file.flush()) {
			_running = false;
			return;
		}
		_count += now;
		if (_count >= _longest) _running = false;
	}

	QFile _file;
	const qint64 _longest;
	std::unique_ptr<LinuxSound::Device> _device;
	std::atomic<bool> _running = false;
	std::atomic<qint64> _count = 0;
	std::atomic<int> _peak = 0;

};

// Plays faster without a higher voice: puts pieces of the sound over each other where they fit best.
class Stretch {
public:
	explicit Stretch(const Sound &sound)
	: _sound(sound), _hop(sound.rate / 50), _reach(sound.rate / 100), _tail(size_t(_hop)) {}

	int hop() const { return _hop; }
	double at() const { return _at; }
	bool over() const { return _at >= double(_sound.samples.size()); }
	void go(double at) { _at = std::max(0., at); }

	void next(double speed, std::vector<qint16> &to) {
		const auto start = best(qint64(_at));
		for (auto i = 0; i != _hop; ++i) {
			const auto rise = .5 - .5 * std::cos(3.14159265358979323846 * i / _hop);
			to.push_back(qint16(std::clamp(_tail[size_t(i)] + rise * sample(start + i), -32768., 32767.)));
			_tail[size_t(i)] = (1 - rise) * sample(start + _hop + i);
		}
		_last = start;
		_at += _hop * speed;
	}

private:
	double sample(qint64 at) const {
		return at >= 0 && at < qint64(_sound.samples.size()) ? _sound.samples[size_t(at)] : 0.;
	}

	qint64 best(qint64 wanted) const {
		if (_last < 0 || wanted == _last + _hop) return wanted;
		auto result = wanted;
		auto most = -1e300;
		for (auto shift = -_reach; shift <= _reach; shift += 2) {
			auto like = 0.;
			auto size = 1.;
			for (auto i = 0; i < _hop; i += 4) {
				const auto value = sample(wanted + shift + i);
				like += value * sample(_last + _hop + i);
				size += value * value;
			}
			like /= std::sqrt(size);
			if (like > most) {
				most = like;
				result = wanted + shift;
			}
		}
		return result;
	}

	const Sound &_sound;
	const int _hop;
	const int _reach;
	std::vector<double> _tail;
	qint64 _last = -1;
	double _at = 0;

};

class Player {
public:
	Player(Sound sound, double at, double speed)
	: _sound(std::move(sound)), _stretch(_sound), _wanted(at), _position(at), _speed(speed) {}
	~Player() { _device.reset(); }

	bool begin() {
		if (_sound.samples.empty()) return false;
		_running = true;
		_device = std::make_unique<LinuxSound::Device>(LinuxSound::Kind::Play, _sound.rate, _sound.rate / 50,
			[this](qint16 *to, const qint16 *, int count) { give(to, count); });
		return _device->good();
	}
	void pause() { _paused = true; }
	bool resume() {
		_paused = false;
		return playing();
	}
	void seek(double seconds) {
		_position = seconds;
		_wanted = seconds;
	}
	void setSpeed(double speed) { _speed = speed; }
	bool playing() const { return _running && !_paused && !_device->lost(); }
	double position() const { return _position; }

private:
	void give(qint16 *to, int count) {
		std::fill(to, to + count, qint16());
		if (const auto at = _wanted.exchange(-1); at >= 0) {
			_stretch.go(at * _sound.rate);
			_ready.clear();
		}
		if (_paused || !_running) return;
		while (_ready.size() < size_t(count) && !_stretch.over()) _stretch.next(_speed, _ready);
		const auto have = std::min(_ready.size(), size_t(count));
		std::copy_n(_ready.begin(), have, to);
		_ready.erase(_ready.begin(), _ready.begin() + have);
		if (_wanted < 0) _position = std::max(0., (_stretch.at() - double(_ready.size()) * _speed) / _sound.rate);
		// What was given last still has to leave the loudspeaker.
		if (!have && ++_silent > 5) _running = false;
	}

	const Sound _sound;
	Stretch _stretch;
	std::vector<qint16> _ready;
	int _silent = 0;
	std::unique_ptr<LinuxSound::Device> _device;
	std::atomic<double> _wanted;
	std::atomic<double> _position;
	std::atomic<double> _speed;
	std::atomic<bool> _running = false;
	std::atomic<bool> _paused = false;

};

std::unique_ptr<Recorder> recorder;
std::unique_ptr<Player> player;

}

bool available() {
	return true;
}

// Linux doesn’t ask for programs that are installed like this one.
void access(std::function<void(bool)> done) {
	QMetaObject::invokeMethod(qApp, [done = std::move(done)] { done(true); }, Qt::QueuedConnection);
}

bool begin(const QString &path, double longest) {
	end();
	recorder = std::make_unique<Recorder>(path, longest);
	if (recorder->begin()) return true;
	recorder.reset();
	return false;
}

bool running() {
	return recorder && recorder->running();
}

double seconds() {
	return recorder ? recorder->seconds() : 0;
}

double level() {
	return recorder ? recorder->level() : 0;
}

void end() {
	recorder.reset();
}

Shape shape(const QString &path) {
	auto result = Shape();
	const auto sound = read(path);
	const auto length = sound.samples.size();
	if (!length) return result;
	auto peaks = QList<float>(kPoints, 0.f);
	for (auto i = size_t(); i != length; ++i) {
		auto &peak = peaks[qsizetype(i * kPoints / length)];
		peak = std::max(peak, std::abs(float(sound.samples[i])));
	}
	// Quiet recordings show as well, but silence stays flat.
	const auto top = std::max(*std::max_element(peaks.cbegin(), peaks.cend()), 600.f);
	for (auto &peak : peaks) peak /= top;
	result.length = double(length) / sound.rate;
	result.levels = peaks;
	return result;
}

bool join(const QList<Piece> &pieces, const QString &to) {
	auto all = std::vector<qint16>();
	for (const auto &piece : pieces) {
		const auto sound = read(piece.path);
		const auto length = double(sound.samples.size());
		if (sound.samples.empty()) return false;
		const auto from = length * std::clamp(piece.from, 0., 1.);
		const auto count = qint64((length * std::clamp(piece.to, 0., 1.) - from) * kRate / sound.rate);
		for (auto i = qint64(); i < count; ++i) {
			const auto at = from + double(i) * sound.rate / kRate;
			const auto left = std::min(size_t(at), sound.samples.size() - 1);
			const auto right = std::min(left + 1, sound.samples.size() - 1);
			const auto part = at - double(left);
			all.push_back(qint16(std::lround(sound.samples[left] * (1 - part) + sound.samples[right] * part)));
		}
	}
	if (all.empty()) return false;
	return to.endsWith(QStringLiteral(".m4a")) ? LinuxCoded::write(all, kRate, to) : writeRaw(all, to);
}

bool play(const QString &path, double at, double speed) {
	silence();
	player = std::make_unique<Player>(read(path), at, speed);
	if (player->begin()) return true;
	player.reset();
	return false;
}

void pause() {
	if (player) player->pause();
}

bool resume() {
	return player && player->resume();
}

void silence() {
	player.reset();
}

void seek(double seconds) {
	if (player) player->seek(seconds);
}

void setSpeed(double speed) {
	if (player) player->setSpeed(speed);
}

bool playing() {
	return player && player->playing();
}

double position() {
	return player ? player->position() : 0;
}

}
