#pragma once

#include <QtCore/QString>

namespace ChatUi::SpokenNames {

// Finds Chinese names by how they are spoken, the same as the library's names.rs: "zhangsan", "zs" and "zhangs" find 张三.

// The library's answer to name_readings: lines such as "zeng,ceng:曾". Until then names are found as they are written.
void take(const QString &lines);
[[nodiscard]] bool taken();

// Whether a typed word is how a part of the text is spoken. Both in small letters and without accents.
[[nodiscard]] bool find(const QString &word, const QString &text);

}
