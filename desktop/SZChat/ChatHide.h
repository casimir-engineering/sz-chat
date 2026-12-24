#pragma once

#include <QtGui/QImage>
#include <QtGui/QRegion>

class QWidget;

// Makes the picture that goes with feedback, as it is and with everything personal painted over.
//
// Nothing has to be marked as personal to be hidden. A text stays visible only if it is one of the
// app’s own (it came out of tr() word for word, or is a time or a count), and a view only if its
// type is known here. Everything else is covered.
namespace ChatHide {

// For views that paint words, names or faces themselves: where they did.
class Personal {
public:
	virtual ~Personal() = default;
	[[nodiscard]] virtual QRegion personal() const = 0;
};

// Hides a text even if it happens to read like one of the app’s own.
template <typename Widget>
Widget *personal(Widget *widget) {
	widget->setProperty("personal", true);
	return widget;
}

// For a view of our own that paints nothing personal. Its children are still checked.
template <typename Widget>
Widget *plain(Widget *widget) {
	widget->setProperty("plain", true);
	return widget;
}

struct Picture {
	QImage open;
	QImage hidden;
};

// Call before the first text is made.
void install();
[[nodiscard]] bool own(const QString &text);
[[nodiscard]] Picture take(QWidget *window);
// True while a picture is made. The feedback buttons stay out of it.
[[nodiscard]] bool taking();

}
