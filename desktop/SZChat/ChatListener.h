#pragma once

#include <QtCore/QString>
#include <QtCore/QStringList>
#include <functional>

// Writes down what a recording says, on this Mac. It has that from macOS 26 on. Answers come on the main thread.
namespace ChatListener {

[[nodiscard]] bool offered();
// The codes the library uses: “en”, “zh-Hans”.
void languages(std::function<void(QStringList installed, QStringList supported)> done);

enum class Heard { Words, Nothing, Failed };
// In the installed language that fits best if none is given.
void write(const QString &path, const QString &language, std::function<void(Heard, QString text, QString language)> done);
// Downloads a language. The system doesn’t ask the person, so this is only for after they agreed.
void fetch(const QString &language, std::function<void(bool)> done);
void stopFetching(const QString &language);

}
