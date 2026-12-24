// Voice messages on Windows: the same as ChatVoice.mm does on the Mac.
#include "ChatVoice.h"
#include "WinSound.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QtEndian>

#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <future>
#include <memory>
#include <mutex>
#include <thread>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace ChatVoice {
namespace {

constexpr auto kRate = 44100;
constexpr auto kPoints = 100;
constexpr auto kSecond = REFERENCE_TIME(10000000);

struct Sound {
	int rate = 0;
	std::vector<qint16> samples;
};

// Media Foundation wants a thread of its own kind, which the window's is not.
template <typename Work>
auto aside(Work &&work) {
	return std::async(std::launch::async, [&] {
		const auto com = WinSound::Com();
		return work();
	}).get();
}

std::wstring native(const QString &path) {
	return QDir::toNativeSeparators(path).toStdWString();
}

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

// Anything Windows can play. Takes the first channel.
Sound readCoded(const QString &path) {
	auto reader = ComPtr<IMFSourceReader>();
	auto wanted = ComPtr<IMFMediaType>();
	auto type = ComPtr<IMFMediaType>();
	constexpr auto stream = DWORD(MF_SOURCE_READER_FIRST_AUDIO_STREAM);
	auto rate = UINT32();
	auto channels = UINT32();
	if (FAILED(MFCreateSourceReaderFromURL(native(path).c_str(), nullptr, &reader))
		|| FAILED(MFCreateMediaType(&wanted))
		|| FAILED(wanted->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio))
		|| FAILED(wanted->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_PCM))
		|| FAILED(wanted->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16))
		|| FAILED(reader->SetStreamSelection(DWORD(MF_SOURCE_READER_ALL_STREAMS), FALSE))
		|| FAILED(reader->SetStreamSelection(stream, TRUE))
		|| FAILED(reader->SetCurrentMediaType(stream, nullptr, wanted.Get()))) return {};
	auto result = Sound();
	while (true) {
		auto flags = DWORD();
		auto sample = ComPtr<IMFSample>();
		if (FAILED(reader->ReadSample(stream, 0, nullptr, &flags, nullptr, &sample))) return {};
		if (!channels || (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED)) {
			if (FAILED(reader->GetCurrentMediaType(stream, type.ReleaseAndGetAddressOf()))
				|| FAILED(type->GetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, &rate))
				|| FAILED(type->GetUINT32(MF_MT_AUDIO_NUM_CHANNELS, &channels)) || !channels || !rate) return {};
			result.rate = int(rate);
		}
		if (sample) {
			auto buffer = ComPtr<IMFMediaBuffer>();
			BYTE *data = nullptr;
			auto size = DWORD();
			if (FAILED(sample->ConvertToContiguousBuffer(&buffer)) || FAILED(buffer->Lock(&data, nullptr, &size))) return {};
			const auto values = reinterpret_cast<const qint16*>(data);
			for (auto i = size_t(); i + channels <= size / 2; i += channels) result.samples.push_back(values[i]);
			buffer->Unlock();
		}
		if (flags & MF_SOURCE_READERF_ENDOFSTREAM) return result;
	}
}

Sound read(const QString &path) {
	return path.endsWith(QStringLiteral(".caf"), Qt::CaseInsensitive) ? readRaw(path) : aside([&] { return readCoded(path); });
}

bool writeRaw(const std::vector<qint16> &samples, const QString &to) {
	auto file = QFile(to);
	const auto size = qint64(samples.size() * 2);
	return file.open(QIODevice::WriteOnly) && file.write(rawHead(kRate)) > 0
		&& file.write(reinterpret_cast<const char*>(samples.data()), size) == size && file.flush();
}

bool writeCoded(const std::vector<qint16> &samples, const QString &to) {
	auto options = ComPtr<IMFAttributes>();
	auto writer = ComPtr<IMFSinkWriter>();
	auto coded = ComPtr<IMFMediaType>();
	auto plain = ComPtr<IMFMediaType>();
	auto stream = DWORD();
	const auto describe = [](IMFMediaType *type, const GUID &kind) {
		return SUCCEEDED(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio)) && SUCCEEDED(type->SetGUID(MF_MT_SUBTYPE, kind))
			&& SUCCEEDED(type->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16))
			&& SUCCEEDED(type->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, kRate))
			&& SUCCEEDED(type->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, 1));
	};
	if (FAILED(MFCreateAttributes(&options, 1))
		|| FAILED(options->SetGUID(MF_TRANSCODE_CONTAINERTYPE, MFTranscodeContainerType_MPEG4))
		|| FAILED(MFCreateSinkWriterFromURL(native(to).c_str(), nullptr, options.Get(), &writer))
		|| FAILED(MFCreateMediaType(&coded)) || !describe(coded.Get(), MFAudioFormat_AAC)
		|| FAILED(coded->SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 12000)) // The least Windows can.
		|| FAILED(MFCreateMediaType(&plain)) || !describe(plain.Get(), MFAudioFormat_PCM)
		|| FAILED(plain->SetUINT32(MF_MT_AUDIO_BLOCK_ALIGNMENT, 2))
		|| FAILED(plain->SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kRate * 2))
		|| FAILED(writer->AddStream(coded.Get(), &stream))
		|| FAILED(writer->SetInputMediaType(stream, plain.Get(), nullptr))
		|| FAILED(writer->BeginWriting())) return false;
	for (auto at = size_t(); at < samples.size();) {
		const auto count = std::min(samples.size() - at, size_t(kRate));
		auto buffer = ComPtr<IMFMediaBuffer>();
		auto sample = ComPtr<IMFSample>();
		BYTE *data = nullptr;
		if (FAILED(MFCreateMemoryBuffer(DWORD(count * 2), &buffer)) || FAILED(buffer->Lock(&data, nullptr, nullptr))) return false;
		std::copy_n(samples.data() + at, count, reinterpret_cast<qint16*>(data));
		buffer->Unlock();
		if (FAILED(buffer->SetCurrentLength(DWORD(count * 2))) || FAILED(MFCreateSample(&sample))
			|| FAILED(sample->AddBuffer(buffer.Get()))
			|| FAILED(sample->SetSampleTime(LONGLONG(at) * kSecond / kRate))
			|| FAILED(sample->SetSampleDuration(LONGLONG(count) * kSecond / kRate))
			|| FAILED(writer->WriteSample(stream, sample.Get()))) return false;
		at += count;
	}
	return SUCCEEDED(writer->Finalize());
}

class Recorder {
public:
	Recorder(const QString &path, double longest) : _file(path), _longest(qint64(longest * kRate)) {}
	~Recorder() {
		_stopping = true;
		if (_thread.joinable()) _thread.join();
	}

	bool begin() {
		if (!_file.open(QIODevice::WriteOnly) || _file.write(rawHead(kRate)) < 0) return false;
		auto started = std::promise<bool>();
		auto answer = started.get_future();
		_thread = std::thread([this, &started] { work(started); });
		return answer.get();
	}
	bool running() const { return _running; }
	double seconds() const { return double(_count) / kRate; }
	double level() { return std::min(1., _peak.exchange(0) / 16000.); }

private:
	void work(std::promise<bool> &started) {
		const auto com = WinSound::Com();
		auto client = ComPtr<IAudioClient>();
		auto reader = ComPtr<IAudioCaptureClient>();
		_running = SUCCEEDED(WinSound::open(eCapture, kRate, kSecond, AudioCategory_Other, client))
			&& SUCCEEDED(client->GetService(IID_PPV_ARGS(&reader))) && SUCCEEDED(client->Start());
		started.set_value(_running);
		while (_running) {
			const auto last = _stopping.load();
			if (!take(reader.Get()) || last) break;
			Sleep(10);
		}
		if (client) client->Stop();
		_file.close();
		_running = false;
	}

	// False once the microphone is gone, the disk is full or the time is over.
	bool take(IAudioCaptureClient *reader) {
		auto next = UINT32();
		while (SUCCEEDED(reader->GetNextPacketSize(&next))) {
			if (!next) return true;
			BYTE *data = nullptr;
			auto frames = UINT32();
			auto flags = DWORD();
			if (FAILED(reader->GetBuffer(&data, &frames, &flags, nullptr, nullptr))) return false;
			auto samples = std::vector<qint16>(size_t(std::min(qint64(frames), _longest - _count)));
			if (!(flags & AUDCLNT_BUFFERFLAGS_SILENT)) {
				std::copy_n(reinterpret_cast<const qint16*>(data), samples.size(), samples.begin());
			}
			if (FAILED(reader->ReleaseBuffer(frames))) return false;
			auto peak = 0;
			for (const auto sample : samples) peak = std::max(peak, std::abs(int(sample)));
			if (peak > _peak) _peak = peak;
			const auto size = qint64(samples.size() * 2);
			if (_file.write(reinterpret_cast<const char*>(samples.data()), size) != size) return false;
			_count += qint64(samples.size());
			if (_count >= _longest) return false;
		}
		return false;
	}

	QFile _file;
	const qint64 _longest;
	std::thread _thread;
	std::atomic<bool> _running = false;
	std::atomic<bool> _stopping = false;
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
	Player(Sound sound, double at, double speed) : _sound(std::move(sound)), _wanted(at), _position(at), _speed(speed) {}
	~Player() {
		_stopping = true;
		if (_thread.joinable()) _thread.join();
	}

	bool begin() {
		if (_sound.samples.empty()) return false;
		auto started = std::promise<bool>();
		auto answer = started.get_future();
		_thread = std::thread([this, &started] { work(started); });
		return answer.get();
	}
	void pause() { _paused = true; }
	bool resume() {
		_paused = false;
		return _running;
	}
	void seek(double seconds) {
		_position = seconds;
		_wanted = seconds;
	}
	void setSpeed(double speed) { _speed = speed; }
	bool playing() const { return _running && !_paused; }
	double position() const { return _position; }

private:
	void work(std::promise<bool> &started) {
		const auto com = WinSound::Com();
		auto client = ComPtr<IAudioClient>();
		auto writer = ComPtr<IAudioRenderClient>();
		auto size = UINT32();
		const auto rate = _sound.rate;
		_running = SUCCEEDED(WinSound::open(eRender, rate, kSecond / 5, AudioCategory_Media, client))
			&& SUCCEEDED(client->GetBufferSize(&size)) && SUCCEEDED(client->GetService(IID_PPV_ARGS(&writer)))
			&& SUCCEEDED(client->Start());
		started.set_value(_running);
		auto stretch = Stretch(_sound);
		auto still = false;
		const auto enough = std::min(size, UINT32(rate / 10));
		while (_running && !_stopping) {
			if (_paused != still) {
				still = !still;
				if (FAILED(still ? client->Stop() : client->Start())) break;
			}
			auto waiting = UINT32();
			if (FAILED(client->GetCurrentPadding(&waiting))) break;
			if (const auto at = _wanted.exchange(-1); at >= 0) stretch.go(at * rate);
			else if (!still) _position = std::max(0., (stretch.at() - waiting * _speed) / rate);
			if (!still && stretch.over() && !waiting) break;
			if (!still && !stretch.over() && waiting + UINT32(stretch.hop()) <= enough) {
				auto samples = std::vector<qint16>();
				stretch.next(_speed, samples);
				BYTE *data = nullptr;
				if (FAILED(writer->GetBuffer(UINT32(samples.size()), &data))) break;
				std::copy(samples.begin(), samples.end(), reinterpret_cast<qint16*>(data));
				if (FAILED(writer->ReleaseBuffer(UINT32(samples.size()), 0))) break;
				continue;
			}
			Sleep(5);
		}
		if (client) client->Stop();
		_running = false;
	}

	const Sound _sound;
	std::thread _thread;
	std::atomic<double> _wanted;
	std::atomic<double> _position;
	std::atomic<double> _speed;
	std::atomic<bool> _running = false;
	std::atomic<bool> _paused = false;
	std::atomic<bool> _stopping = false;

};

std::unique_ptr<Recorder> recorder;
std::unique_ptr<Player> player;

}

// Some editions of Windows come without the part that reads and writes these files.
bool available() {
	static const auto result = LoadLibraryW(L"mfplat.dll") && LoadLibraryW(L"mfreadwrite.dll")
		&& SUCCEEDED(MFStartup(MF_VERSION, MFSTARTUP_LITE));
	return result;
}

// Windows does not ask for desktop apps. It refuses when the person turned the microphone off for them.
void access(std::function<void(bool)> done) {
	std::thread([done = std::move(done)] {
		const auto refused = [] {
			const auto com = WinSound::Com();
			auto client = ComPtr<IAudioClient>();
			return WinSound::open(eCapture, kRate, kSecond, AudioCategory_Other, client) == E_ACCESSDENIED;
		}();
		QMetaObject::invokeMethod(qApp, [=] { done(!refused); }, Qt::QueuedConnection);
	}).detach();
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
	return to.endsWith(QStringLiteral(".m4a")) ? aside([&] { return writeCoded(all, to); }) : writeRaw(all, to);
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
