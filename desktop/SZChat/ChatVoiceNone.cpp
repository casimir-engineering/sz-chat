#include "ChatVoice.h"

#if !defined(Q_OS_MACOS) && !defined(Q_OS_WIN) && !defined(Q_OS_LINUX)

namespace ChatVoice {

bool available() {
	return false;
}

void access(std::function<void(bool)> done) {
	done(false);
}

bool begin(const QString &, double) {
	return false;
}

bool running() {
	return false;
}

double seconds() {
	return 0;
}

double level() {
	return 0;
}

void end() {
}

Shape shape(const QString &) {
	return {};
}

bool join(const QList<Piece> &, const QString &) {
	return false;
}

bool play(const QString &, double, double) {
	return false;
}

void pause() {
}

bool resume() {
	return false;
}

void silence() {
}

void seek(double) {
}

void setSpeed(double) {
}

bool playing() {
	return false;
}

double position() {
	return 0;
}

}

#endif
