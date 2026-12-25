#pragma once

#include <QtCore/QJsonObject>
#include <QtCore/QStringList>
#include <functional>

class QWidget;

// Translation by the system itself, on this device. The Mac has it from macOS 26 on.
namespace ChatTranslator {

[[nodiscard]] bool offered();
// The fields of translate_result for one job of the library.
void answer(const QJsonObject &job, std::function<void(QJsonObject)> done);
// Those of the languages that can be translated without downloading anything.
void ready(const QStringList &from, const QString &to, std::function<void(QStringList)> done);
// The system asks the person, over this window, whether to download what is missing.
void download(QWidget *over, const QString &from, const QString &to, std::function<void()> done);

}
