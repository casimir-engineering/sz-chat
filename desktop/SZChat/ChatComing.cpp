#include "ChatComing.h"

#include "ChatHide.h"
#include "ChatItems.h"
#include "ChatStyle.h"
#include "TelegramUi.h"

#include <QtCore/QDateTime>
#include <QtCore/QJsonArray>
#include <QtCore/QTimer>
#include <QtGui/QPainter>
#include <QtWidgets/QWidget>

#include <algorithm>
#include <cmath>

namespace ChatUi {
namespace {

QJsonObject offerOf(const QJsonObject &item, QStringView action) {
	for (const auto value : item[u"actions"].toArray()) {
		if (value[u"action"].toString() == action) return value.toObject();
	}
	return {};
}

// The same for all of them, also after the chat was drawn anew.
double beat(int length) {
	return double(QDateTime::currentMSecsSinceEpoch() % length) / length;
}

class Ring final : public QWidget {
public:
	Ring(QWidget *button, Place place) : QWidget(button), _place(std::move(place)) {
		ChatHide::plain(this);
		setAttribute(Qt::WA_TransparentForMouseEvents);
		resize(button->size());
		show();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		drawRing(p, rect(), _place);
		if (_place.done < 0) drawAgain(this);
	}

private:
	const Place _place;

};

}

bool comesOnClick(const QJsonObject &item) {
	const auto media = str(item, "media");
	return !obj(item, "get").isEmpty()
		|| (str(item, "state") == u"receiving" && (media == u"photo" || media == u"video" || media == u"voice"));
}

Place placeOf(const QJsonObject &item, bool inPlace) {
	const auto coming = obj(item, "coming");
	if (!coming.isEmpty()) {
		if (str(coming, "state") != u"failed") return { Place::State::Coming };
		return { Place::State::Failed, -1, str(coming, "label"), offerOf(item, u"load_item") };
	}
	// One sent from another device of the person can be fetched here too.
	if (!inPlace || str(item, "kind") != u"transfer" || flag(item, "too_big") || !filePath(item).isEmpty()) return {};
	const auto accept = offerOf(item, u"accept_offer");
	if (!accept.isEmpty()) return { Place::State::Waiting, -1, {}, accept };
	if (str(item, "state") != u"receiving") return {};
	const auto progress = obj(item, "progress");
	// Without any progress nobody is there to send it, so nothing moves either.
	return { Place::State::Busy, progress.isEmpty() ? 0. : flag(progress, "determinate") ? std::clamp(progress[u"fraction"].toDouble(), 0., 1.) : -1.,
		{}, offerOf(item, u"cancel_transfer") };
}

QJsonObject takeOffer(Place &place) {
	const auto result = std::exchange(place.offer, {});
	if (!result.isEmpty()) place = { Place::State::Busy };
	return result;
}

void drawEmpty(QPainter &p, const QRectF &area, bool moves) {
	const auto depth = moves && TelegramUi::motionEnabled() ? 1 - std::abs(2 * beat(1800) - 1) : .5;
	p.fillRect(area, QColor(128, 128, 128, 36 + int(36 * depth)));
}

void drawRing(QPainter &p, const QRectF &disc, const Place &place) {
	const auto inside = disc.adjusted(3, 3, -3, -3);
	const auto turn = place.done < 0 && TelegramUi::motionEnabled() ? beat(1400) : 0.;
	const auto part = place.done < 0 ? .25 : std::max(place.done, .04);
	p.setRenderHint(QPainter::Antialiasing);
	p.setPen(QPen(Qt::white, 2.5, Qt::SolidLine, Qt::RoundCap));
	p.setBrush(Qt::NoBrush);
	// Clockwise from the top.
	p.drawArc(inside, int((90 - 360 * turn) * 16), -int(360 * part * 16));
}

void drawSignOf(QPainter &p, const QRectF &disc, const Place &place, bool play) {
	const auto busy = place.state == Place::State::Busy;
	const auto name = place.state == Place::State::Waiting ? u"download"_q
		: busy ? (place.offer.isEmpty() ? QString() : u"close"_q) : play ? u"play"_q : QString();
	if (name.isEmpty() && !busy) return;
	p.save();
	p.setRenderHint(QPainter::Antialiasing);
	p.setPen(Qt::NoPen);
	p.setBrush(QColor(0, 0, 0, 120));
	p.drawEllipse(disc);
	if (!name.isEmpty()) {
		const auto side = double(st::icon);
		TelegramUi::icon(name, Qt::white).paint(&p, QRectF(disc.center() - QPointF(side, side) / 2, QSizeF(side, side)).toRect());
	}
	if (busy) drawRing(p, disc, place);
	p.restore();
}

void drawAgain(QWidget *widget) {
	if (!TelegramUi::motionEnabled() || widget->property("drawsAgain").toBool()) return;
	widget->setProperty("drawsAgain", true);
	QTimer::singleShot(33, widget, [widget] {
		widget->setProperty("drawsAgain", false);
		widget->update();
	});
}

QWidget *ringOver(QWidget *button, const Place &place) {
	return new Ring(button, place);
}

}
