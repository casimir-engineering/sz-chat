#include "TelegramUi.h"

#include "window/window_slide_animation.h"
#include "styles/style_basic.h"

#include <QtCore/QScopedValueRollback>
#include <QtWidgets/QApplication>
#include <QtWidgets/QStyle>
#include <QtWidgets/QWidget>

namespace TelegramUi {
namespace {

class Overlay final : public QWidget {
public:
	Overlay(QWidget *parent, const QPixmap &before, const QPixmap &after, bool back)
	: QWidget(parent) {
		setObjectName(u"szchatSlide"_q);
		setGeometry(parent->rect());
		setAttribute(Qt::WA_TransparentForMouseEvents);
		setFocusPolicy(Qt::NoFocus);
		_slide.setDirection(back
			? Window::SlideDirection::FromLeft
			: Window::SlideDirection::FromRight);
		_slide.setPixmaps(before, after);
		_slide.setRepaintCallback([this] { update(); });
		_slide.setFinishedCallback([this] {
			hide();
			deleteLater();
		});
		show();
		_slide.start();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		const auto reset = QScopedValueRollback(style::Ratio, devicePixelRatioF());
		auto p = QPainter(this);
		_slide.paintContents(p);
	}

private:
	Window::SlideAnimation _slide;

};

}

#ifndef Q_OS_MACOS
bool motionEnabled() {
	return QApplication::style()->styleHint(QStyle::SH_Widget_Animation_Duration) > 0;
}
#endif

void slide(QWidget *surface, const QPixmap &before, bool back) {
	if (!surface || !surface->isVisible()) {
		return;
	}
	for (auto child : surface->findChildren<QWidget*>(
			u"szchatSlide"_q, Qt::FindDirectChildrenOnly)) {
		child->hide();
		child->deleteLater();
	}
	if (before.isNull() || before.deviceIndependentSize().toSize() != surface->size()
		|| !motionEnabled()) {
		return;
	}
	const auto after = surface->grab();
	if (before.size() == after.size()) {
		new Overlay(surface, before, after, back);
	}
}

}
