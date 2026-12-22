#pragma once

#include <QtCore/QVariantAnimation>
#include <QtGui/QPainter>
#include <functional>

namespace crl {
using time = qint64;
}

template <typename T>
using Fn = std::function<T>;

namespace anim {

using transition = double (*)(double, double);

inline constexpr transition easeInCirc = [](double delta, double t) {
	return delta * (1. - std::sqrt(1. - t * t));
};
inline constexpr transition easeOutCirc = [](double delta, double t) {
	return delta * std::sqrt(t * (2. - t));
};
inline constexpr transition easeOutQuint = [](double delta, double t) {
	return delta * (1. - std::pow(1. - t, 5.));
};

inline int interpolate(int from, int to, double progress) {
	return from + qRound((to - from) * progress);
}

}

namespace Ui::Animations {

class Simple final {
public:
	void start(Fn<void()> update, double from, double to, crl::time duration,
			anim::transition easing) {
		_tick.setDuration(int(duration));
		_tick.setStartValue(from);
		_tick.setEndValue(to);
		_tick.setEasingCurve(easing == anim::easeOutQuint
			? QEasingCurve::OutQuint
			: QEasingCurve::OutCirc);
		QObject::connect(&_tick, &QVariantAnimation::valueChanged, &_tick, update);
		QObject::connect(&_tick, &QVariantAnimation::finished, &_tick, update);
		_tick.start();
	}

	[[nodiscard]] bool animating() const {
		return _tick.state() == QAbstractAnimation::Running;
	}

	[[nodiscard]] double value(double fallback) const {
		return animating() ? _tick.currentValue().toDouble() : fallback;
	}

private:
	QVariantAnimation _tick;

};

}
