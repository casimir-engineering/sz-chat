#include "ChatVoice.h"

#ifndef Q_OS_MACOS

namespace ChatVoice {

bool available() {
	return false;
}

void access(std::function<void(bool)> done) {
	done(false);
}

bool begin(const QString &) {
	return false;
}

void end() {
}

}

#endif
