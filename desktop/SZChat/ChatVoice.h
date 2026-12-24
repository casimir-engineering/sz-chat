#pragma once

#include <QtCore/QString>
#include <functional>

// Records from the Mac’s microphone into a file. One recording at a time.
namespace ChatVoice {

[[nodiscard]] bool available();
// Asks the person the first time. Answers on the main thread.
void access(std::function<void(bool)> done);
[[nodiscard]] bool begin(const QString &path);
void end();

}
