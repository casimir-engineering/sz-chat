#pragma once

#include <algorithm>
#include <array>
#include <cmath>
#include <optional>
#include <QtCore/QString>
#include <QtGui/QColor>

using float64 = double;

inline QString operator""_q(const char16_t *text, size_t size) {
	return QString::fromUtf16(text, qsizetype(size));
}
