#pragma once

#include <QtCore/QString>

namespace ChatUi {

// A name as it is spoken, for sorting: Chinese as pinyin, without accents. Where the system can’t say, the name itself.
[[nodiscard]] QString spokenName(const QString &name);

}
