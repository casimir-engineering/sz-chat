#include "ChatMedia.h"

#if !defined(Q_OS_MAC) && !defined(Q_OS_WIN) && !defined(Q_OS_LINUX)
struct ChatMedia::State {};

ChatMedia::ChatMedia(QObject *parent) : QObject(parent) {
}

ChatMedia::~ChatMedia() = default;

bool ChatMedia::supported() {
	return false;
}

void ChatMedia::requestMicrophone(QObject *context, std::function<void(bool)> done) {
	done(false);
}

void ChatMedia::startAudio() {
	Q_EMIT audioFailed(QStringLiteral("Calls are unavailable on this device."));
}

void ChatMedia::stop() {}
void ChatMedia::setMuted(bool) {}
void ChatMedia::setVideo(QString) {}
void ChatMedia::setViewing(bool) {}
void ChatMedia::receive(const QJsonObject &) {}
QJsonObject ChatMedia::poll() { return {}; }
#endif
