#pragma once

#include <QtCore/QString>

namespace ChatUi {

// The library’s rule for a model’s name, such as openai/gpt-4.1-mini.
[[nodiscard]] bool modelName(const QString &text);

}
