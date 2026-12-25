#pragma once

#include <QtCore/QJsonObject>
#include <QtCore/QRectF>
#include <QtCore/QString>

class QPainter;
class QWidget;

namespace ChatUi {

// What stands in the place of a picture, sticker, video or voice message that isn’t here yet.
struct Place {
	enum class State {
		Here,    // Nothing to say: it is here, or its message says what is wrong.
		Coming,  // It comes by itself.
		Waiting, // It comes after a click.
		Busy,    // It is being loaded.
		Failed,
	};
	State state = State::Here;
	double done = -1; // From 0 to 1. Less if nobody knows.
	QString label;
	QJsonObject offer; // What a click asks for.
};

// A friend’s photo, video or voice message: one click gets it, without accepting it first.
[[nodiscard]] bool comesOnClick(const QJsonObject &item);
// `inPlace`: nothing has to be accepted first.
[[nodiscard]] Place placeOf(const QJsonObject &item, bool inPlace);
// The action after a click, once. From then on it is being loaded.
[[nodiscard]] QJsonObject takeOffer(Place &place);
// A quiet gray that comes and goes, for a place that is still empty.
void drawEmpty(QPainter &p, const QRectF &area, bool moves);
// How far it is, as a ring inside `disc`.
void drawRing(QPainter &p, const QRectF &disc, const Place &place);
// The round sign in the middle of a picture.
void drawSignOf(QPainter &p, const QRectF &disc, const Place &place, bool play);
// It moves only while somebody sees it: the next frame waits until this one was painted.
void drawAgain(QWidget *widget);
// A ring over a round button.
QWidget *ringOver(QWidget *button, const Place &place);

}
