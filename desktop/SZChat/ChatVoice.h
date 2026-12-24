#pragma once

#include <QtCore/QList>
#include <QtCore/QString>
#include <functional>

// Records from the Mac’s microphone, reads and joins recordings, and plays one at a time.
namespace ChatVoice {

[[nodiscard]] bool available();
// Asks the person the first time. Answers on the main thread.
void access(std::function<void(bool)> done);
// The sound is kept as it comes (.caf), so that it can be cut and continued without a gap.
[[nodiscard]] bool begin(const QString &path, double longest);
// False once the time is over or the microphone is gone.
[[nodiscard]] bool running();
[[nodiscard]] double seconds();
[[nodiscard]] double level(); // 0 to 1
void end();

struct Shape {
	double length = 0; // Seconds. 0 if this can’t be read.
	QList<float> levels; // The loudest of each part, 0 to 1.
};
// Slow for long recordings.
[[nodiscard]] Shape shape(const QString &path);

struct Piece {
	QString path;
	double from = 0, to = 1; // Parts of its length.
};
// A .m4a is the same kind of file as the phones make, a .caf keeps the sound as it is.
[[nodiscard]] bool join(const QList<Piece> &pieces, const QString &to);

[[nodiscard]] bool play(const QString &path, double at, double speed);
void pause();
[[nodiscard]] bool resume();
void silence();
void seek(double seconds);
void setSpeed(double speed);
[[nodiscard]] bool playing();
[[nodiscard]] double position();

}
