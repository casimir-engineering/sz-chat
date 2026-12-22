#pragma once

#include <QtGui/QLinearGradient>

namespace style {

inline thread_local auto Ratio = 1.;

inline double DevicePixelRatio() {
	return Ratio;
}

}

namespace st {

inline constexpr auto slideDuration = 185;
inline constexpr auto slideShift = 38;
inline const auto slideFadeOutBg = QColor(0, 0, 0, 34);
inline constexpr struct SlideShadow {
	[[nodiscard]] constexpr int width() const {
		return 11;
	}
	void fill(QPainter &p, QRect rect) const {
		auto fade = QLinearGradient(rect.topLeft(), rect.topRight());
		fade.setColorAt(0., Qt::transparent);
		fade.setColorAt(1., QColor(0, 0, 0, 29));
		p.fillRect(rect, fade);
	}
} slideShadow;

}
