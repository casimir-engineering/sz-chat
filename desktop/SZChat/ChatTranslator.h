#pragma once

#include <QtCore/QJsonObject>
#include <functional>

class QWidget;

// Translation by the system itself, on this device. The Mac has it from macOS 26 on.
namespace ChatTranslator {

[[nodiscard]] bool offered();
// The fields of translate_result for one job of the library.
void answer(const QJsonObject &job, std::function<void(QJsonObject)> done);
// The system asks the person, over this window, whether to download what is missing.
void download(QWidget *over, const QString &from, const QString &to, std::function<void()> done);

}
