#pragma once

#include <QtCore/QString>
#include <QtCore/QStringList>
#include <functional>

// Writes down what a recording says, on this Mac. It has that from macOS 26 on. Answers come on the main thread.
namespace ChatListener {

[[nodiscard]] bool offered();
// The codes the library uses: “en”, “zh-Hans”.
struct Languages {
	QStringList installed, supported;
	QStringList removable; // Those SZ Chat asked for. The others are here for macOS or another app.
	bool costly = false; // The connection is a phone’s, or another that may cost something.
};
void languages(std::function<void(Languages)> done);

enum class Heard { Words, Nothing, Failed };
// In the installed language that fits best if none is given.
void write(const QString &path, const QString &language, std::function<void(Heard, QString text, QString language)> done);
// Downloads a language. The system doesn’t ask the person, so this is only for after they agreed.
void fetch(const QString &language, std::function<void(bool)> done);
void stopFetching(const QString &language);
// The system deletes it later, unless something else on this Mac uses it.
void remove(const QString &language, std::function<void(bool)> done);

}
