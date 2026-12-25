#include "ChatVoiceViews.h"
#include "TelegramUi.h"

#include <QtCore/QFileInfo>
#include <QtCore/QHash>
#include <QtCore/QPointer>
#include <QtCore/QRegularExpression>
#include <QtCore/QSettings>
#include <QtCore/QThreadPool>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QHBoxLayout>

#include <algorithm>
#include <cmath>
#include <memory>

namespace ChatUi {
namespace {

constexpr auto kGrip = 16.;

bool dark(const QWidget *view) {
	return QColor(view->window()->property("surface").toString()).lightness() < 128;
}

QColor accent(const QWidget *view) {
	return QColor(dark(view) ? 0x6AB3F3 : 0x156BA4);
}

QColor inkOf(const QWidget *view) {
	return dark(view) ? QColor(Qt::white) : QColor(Qt::black);
}

QColor faded(QColor color, int alpha) {
	color.setAlpha(alpha);
	return color;
}

// Thin bars, as many as there is room for. Up to `played` in the strong colour.
void bars(QPainter &p, const QRectF &box, const QList<float> &levels, const QColor &strong, const QColor &weak, double played) {
	p.setPen(Qt::NoPen);
	const auto count = int((box.width() + 1) / 3);
	for (auto i = 0; i < count; ++i) {
		auto level = 0.f;
		if (!levels.isEmpty()) {
			const auto from = std::min(i * int(levels.size()) / count, int(levels.size()) - 1);
			const auto to = std::max(from + 1, std::min((i + 1) * int(levels.size()) / count, int(levels.size())));
			level = *std::max_element(levels.cbegin() + from, levels.cbegin() + to);
		}
		const auto height = std::max(2., level * box.height());
		p.setBrush((i + .5) / count <= played ? strong : weak);
		p.drawRoundedRect(QRectF(box.x() + i * 3, box.center().y() - height / 2, 2, height), 1, 1);
	}
}

// Reads the loudness once, away from the main thread.
void shapeOf(const QString &path, QObject *guard, std::function<void(ChatVoice::Shape)> done) {
	static auto known = QHash<QString, ChatVoice::Shape>();
	if (const auto i = known.constFind(path); i != known.cend()) return done(*i);
	QThreadPool::globalInstance()->start([=, guard = QPointer<QObject>(guard)] {
		const auto shape = ChatVoice::shape(path);
		QMetaObject::invokeMethod(&VoicePlayer::get(), [=] {
			if (known.size() > 300) known.clear();
			if (shape.length > 0) known.insert(path, shape);
			if (guard) done(shape);
		}, Qt::QueuedConnection);
	});
}

class VoiceBars final : public QWidget {
public:
	VoiceBars(const QString &path, double seconds) : _path(path), _seconds(seconds) {
		ChatHide::plain(this);
		setObjectName(u"voiceBars"_q);
		connect(&VoicePlayer::get(), &VoicePlayer::changed, this, [this] {
			const auto now = VoicePlayer::get().has(_path);
			if (now || _was) update();
			_was = now;
			setCursor(now ? Qt::PointingHandCursor : Qt::ArrowCursor);
		});
	}

	void setShape(const ChatVoice::Shape &shape) {
		_levels = shape.levels;
		_seconds = shape.length;
		update();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto &player = VoicePlayer::get();
		const auto played = player.has(_path) && _seconds > 0 ? player.time() / _seconds : 0.;
		bars(p, rect(), _levels, accent(this), faded(inkOf(this), 90), played);
	}

	void mousePressEvent(QMouseEvent *event) override {
		if (event->button() != Qt::LeftButton || !VoicePlayer::get().has(_path)) return event->ignore();
		mouseMoveEvent(event);
	}

	void mouseMoveEvent(QMouseEvent *event) override {
		VoicePlayer::get().seek(std::clamp(event->position().x() / width(), 0., 1.) * _seconds);
	}

private:
	QString _path;
	QList<float> _levels;
	double _seconds = 0;
	bool _was = false;

};

}

QString voiceTime(double seconds) {
	const auto whole = int(std::max(0., seconds));
	return u"%1:%2"_q.arg(whole / 60).arg(whole % 60, 2, 10, QChar(u'0'));
}

bool voiceName(const QString &name) {
	static const auto known = QRegularExpression(u"^voice[-_ ()\\d]*\\.(m4a|caf)$"_q, QRegularExpression::CaseInsensitiveOption);
	return known.match(name).hasMatch();
}

VoicePlayer &VoicePlayer::get() {
	static auto result = VoicePlayer();
	return result;
}

VoicePlayer::VoicePlayer() {
	const auto kept = QSettings().value(u"voiceSpeed"_q, 1.).toDouble();
	if (kept == 1.5 || kept == 2.) _speed = kept;
	_tick.setInterval(33);
	connect(&_tick, &QTimer::timeout, this, [this] {
		if (!ChatVoice::playing() || time() >= _to) return stop();
		Q_EMIT changed();
	});
}

bool VoicePlayer::toggle(const QString &path, double from, double to, bool normalSpeed) {
	if (has(path)) {
		if (playing()) pause();
		else if (ChatVoice::resume()) _tick.start();
		else stop();
		Q_EMIT changed();
		return true;
	}
	stop();
	if (!ChatVoice::play(path, from, normalSpeed ? 1. : _speed)) return false;
	_path = path;
	_from = from;
	_to = to > 0 ? to : 1e9;
	_tick.start();
	Q_EMIT changed();
	return true;
}

void VoicePlayer::pause() {
	if (!playing()) return;
	ChatVoice::pause();
	_tick.stop();
	Q_EMIT changed();
}

void VoicePlayer::stop() {
	if (_path.isEmpty()) return;
	_tick.stop();
	ChatVoice::silence();
	_path.clear();
	Q_EMIT changed();
}

void VoicePlayer::seek(double seconds) {
	ChatVoice::seek(std::clamp(seconds, _from, std::max(_from, _to)));
	Q_EMIT changed();
}

void VoicePlayer::nextSpeed() {
	_speed = _speed == 1. ? 1.5 : _speed == 1.5 ? 2. : 1.;
	QSettings().setValue(u"voiceSpeed"_q, _speed);
	ChatVoice::setSpeed(_speed);
	Q_EMIT changed();
}

bool VoicePlayer::playing() const {
	return _tick.isActive();
}

double VoicePlayer::time() const {
	return ChatVoice::position();
}

VoiceStrip::VoiceStrip() {
	ChatHide::plain(this);
	setObjectName(u"voiceStrip"_q);
	setFocusPolicy(Qt::TabFocus);
	setMouseTracking(true);
	setMinimumWidth(160);
	setFixedHeight(st::button);
	connect(&VoicePlayer::get(), &VoicePlayer::changed, this, [this] { if (isVisible()) update(); });
}

void VoiceStrip::load(const QString &path, const ChatVoice::Shape &shape) {
	_path = path;
	_shape = shape;
	_from = 0;
	_to = 1;
	_held = 0;
	setAccessibleName(QObject::tr("Recorded voice message") + u", "_q + voiceTime(shape.length));
	update();
}

void VoiceStrip::listen() {
	VoicePlayer::get().toggle(_path, _from * _shape.length, _to * _shape.length, true);
}

QRectF VoiceStrip::track() const {
	return QRectF(rect()).adjusted(kGrip, 0, -kGrip, 0);
}

// The grips stand outside of what they keep.
int VoiceStrip::grip(QPointF at) const {
	if (_shape.length < 2) return 0;
	const auto box = track();
	const auto left = box.x() + _from * box.width() - kGrip / 2;
	const auto right = box.x() + _to * box.width() + kGrip / 2;
	if (std::abs(at.x() - left) <= kGrip * .75) return 1;
	return std::abs(at.x() - right) <= kGrip * .75 ? 2 : 0;
}

// At least a second stays, and room for the time between the grips.
void VoiceStrip::move(int which, double place) {
	const auto least = std::min(1., std::max(1 / std::max(_shape.length, .1), 64 / std::max(track().width(), 1.)));
	if (which == 1) _from = std::clamp(place, 0., std::max(0., _to - least));
	else _to = std::clamp(place, std::min(1., _from + least), 1.);
	if (VoicePlayer::get().has(_path)) VoicePlayer::get().stop();
	update();
}

void VoiceStrip::paintEvent(QPaintEvent *) {
	auto p = QPainter(this);
	p.setRenderHint(QPainter::Antialiasing);
	const auto strong = accent(this);
	const auto over = TelegramUi::contrastText(strong);
	const auto box = track();
	const auto middle = QRectF(0, 3, width(), height() - 6);
	const auto wave = QRectF(box.x(), middle.center().y() - 8, box.width(), 16);
	const auto round = middle.height() / 2;
	const auto ink = inkOf(this);
	p.setPen(Qt::NoPen);
	p.setBrush(faded(ink, 22));
	p.drawRoundedRect(middle, round, round);
	bars(p, wave, _shape.levels, faded(ink, 90), faded(ink, 90), 1);
	const auto kept = QRectF(box.x() + _from * box.width() - kGrip, middle.y(), (_to - _from) * box.width() + 2 * kGrip, middle.height());
	auto shape = QPainterPath();
	shape.addRoundedRect(kept, round, round);
	p.fillPath(shape, strong);
	const auto &player = VoicePlayer::get();
	const auto current = player.has(_path);
	p.save();
	p.setClipRect(kept.adjusted(kGrip, 0, -kGrip, 0));
	bars(p, wave, _shape.levels, over, faded(over, 130), current && _shape.length > 0 ? player.time() / _shape.length : 1);
	p.restore();
	p.setPen(Qt::NoPen);
	p.setBrush(over);
	if (_shape.length >= 2) {
		for (const auto x : { kept.left() + kGrip / 2, kept.right() - kGrip / 2 }) {
			p.drawRoundedRect(QRectF(x - 1, middle.center().y() - 6, 2, 12), 1, 1);
		}
	}
	const auto text = voiceTime(current ? player.time() - _from * _shape.length : (_to - _from) * _shape.length);
	const auto pill = QRectF(kept.center().x() - 31, middle.center().y() - 11, 62, 22);
	p.setBrush(strong);
	p.drawRoundedRect(pill, 11, 11);
	p.setBrush(faded(over, 40));
	p.drawRoundedRect(pill, 11, 11);
	p.setBrush(over);
	const auto sign = QRectF(pill.x() + 10, pill.center().y() - 5, 9, 10);
	if (current && player.playing()) {
		p.drawRoundedRect(QRectF(sign.x(), sign.y(), 3, 10), 1, 1);
		p.drawRoundedRect(QRectF(sign.x() + 6, sign.y(), 3, 10), 1, 1);
	} else {
		p.drawPolygon(QPolygonF({ sign.topLeft(), QPointF(sign.right(), sign.center().y()), sign.bottomLeft() }));
	}
	p.setPen(over);
	p.setFont(ChatUi::font(st::small, true));
	p.drawText(pill.adjusted(21, 0, -4, 0), Qt::AlignCenter, text);
	if (hasFocus()) {
		p.setBrush(Qt::NoBrush);
		p.setPen(QPen(ink, 1));
		p.drawRoundedRect(middle.adjusted(.5, .5, -.5, -.5), round, round);
	}
}

void VoiceStrip::mousePressEvent(QMouseEvent *event) {
	if (event->button() != Qt::LeftButton) return;
	_held = grip(event->position());
	if (!_held) listen();
}

void VoiceStrip::mouseMoveEvent(QMouseEvent *event) {
	const auto at = event->position();
	if (_held) {
		const auto box = track();
		move(_held, (at.x() + (_held == 1 ? kGrip / 2 : -kGrip / 2) - box.x()) / box.width());
	} else {
		setCursor(grip(at) ? Qt::SizeHorCursor : Qt::PointingHandCursor);
	}
}

void VoiceStrip::mouseReleaseEvent(QMouseEvent *) {
	_held = 0;
}

// Space plays. The arrows cut the end by a second, with Shift the beginning.
void VoiceStrip::keyPressEvent(QKeyEvent *event) {
	const auto step = 1 / std::max(_shape.length, 1.);
	const auto way = event->key() == Qt::Key_Left ? -step : event->key() == Qt::Key_Right ? step : 0.;
	if (event->key() == Qt::Key_Space) listen();
	else if (way == 0. || _shape.length < 2) return QWidget::keyPressEvent(event);
	else if (event->modifiers() & Qt::ShiftModifier) move(1, _from + way);
	else move(2, _to + way);
}

VoiceMeter::VoiceMeter() {
	ChatHide::plain(this);
	setObjectName(u"voiceMeter"_q);
	setFixedHeight(st::button);
	setMinimumWidth(st::button);
}

void VoiceMeter::add(double level) {
	_levels.append(float(level));
	if (_levels.size() > 400) _levels.remove(0, _levels.size() - 400);
	update();
}

void VoiceMeter::clear() {
	_levels.clear();
	update();
}

void VoiceMeter::paintEvent(QPaintEvent *) {
	auto p = QPainter(this);
	p.setRenderHint(QPainter::Antialiasing);
	const auto count = std::min(int(_levels.size()), (width() + 1) / 3);
	// The newest stands at the right end.
	bars(p, QRectF(width() - count * 3 + 1, 6, count * 3 - 1, height() - 12), _levels.last(count), accent(this), accent(this), 1);
}

QWidget *voiceMessage(const QString &path, double seconds, bool mine, const Place &place, std::function<void(QJsonObject)> ask) {
	const auto result = ChatHide::plain(new QWidget());
	result->setObjectName(mine ? u"voiceMine"_q : u"voiceMessage"_q);
	const auto row = new QHBoxLayout(result);
	row->setContentsMargins(0, 0, 0, 0);
	row->setSpacing(st::gap);
	const auto start = iconButton(u"playVoice"_q, QObject::tr("Play"), u"play"_q);
	start->setProperty("symbol", QVariant());
	start->setProperty("plain", true);
	start->setProperty("kind", u"file"_q);
	const auto busy = place.state == Place::State::Busy;
	const auto waits = !path.isEmpty() ? QString() : busy ? (place.offer.isEmpty() ? u"voice"_q : u"close"_q)
		: place.state == Place::State::Waiting ? u"play"_q : u"voice"_q;
	// One that can’t be played yet says what it is, or what a click does.
	start->setIcon(TelegramUi::icon(waits.isEmpty() ? u"play"_q : waits, Qt::white));
	if (waits == u"voice" || waits == u"close") {
		start->setToolTip(waits == u"close" ? QObject::tr("Cancel") : QString());
		start->setAccessibleName(waits == u"close" ? QObject::tr("Cancel") : QObject::tr("Voice message"));
	}
	start->setEnabled(waits != u"voice");
	if (busy) ringOver(start, place);
	row->addWidget(start);
	const auto column = new QVBoxLayout();
	column->setSpacing(st::line);
	const auto wave = new VoiceBars(path, seconds);
	column->addWidget(wave);
	const auto below = new QHBoxLayout();
	below->setSpacing(st::unit);
	const auto time = label({}, u"meta"_q);
	below->addWidget(time);
	below->addStretch();
	const auto faster = button({}, u"voiceSpeed"_q, u"reaction"_q);
	faster->setToolTip(QObject::tr("Speed"));
	faster->setAccessibleName(QObject::tr("Speed"));
	below->addWidget(faster);
	column->addLayout(below);
	row->addLayout(column);
	const auto length = std::make_shared<double>(seconds);
	const auto fit = [=] {
		// Longer messages are wider, up to half a minute.
		const auto wide = 120 + int(90 * (std::clamp(*length, 2., 30.) - 2) / 28);
		wave->setFixedSize(wide, 20);
		result->setFixedSize(st::button + st::gap + wide, std::max(st::button, 20 + st::line + 22));
	};
	const auto refresh = [=] {
		const auto &player = VoicePlayer::get();
		const auto current = player.has(path);
		const auto playing = current && player.playing();
		if (start->property("playing").toBool() != playing) {
			start->setProperty("playing", playing);
			start->setIcon(TelegramUi::icon(playing ? u"pause"_q : u"play"_q, Qt::white));
			start->setAccessibleName(playing ? QObject::tr("Pause") : QObject::tr("Play"));
			start->setToolTip(start->accessibleName());
		}
		// Nothing until its length is known.
		const auto text = current ? voiceTime(player.time()) : *length > 0 ? voiceTime(*length) : QString();
		if (time->text() != text) time->setText(text);
		if (faster->isVisibleTo(result) != current) faster->setVisible(current);
		const auto speed = QString::number(player.speed()) + u"×"_q;
		if (faster->text() != speed) faster->setText(speed);
	};
	fit();
	refresh();
	QObject::connect(&VoicePlayer::get(), &VoicePlayer::changed, result, refresh);
	QObject::connect(start, &QPushButton::clicked, result, [=, now = place]() mutable {
		if (path.isEmpty()) {
			const auto offer = takeOffer(now);
			if (offer.isEmpty()) return;
			start->setIcon(TelegramUi::icon(u"voice"_q, Qt::white));
			ringOver(start, now);
			if (ask) ask(offer);
			return;
		}
		if (VoicePlayer::get().toggle(path)) return;
		time->setText(QObject::tr("Can’t be played"));
	});
	QObject::connect(faster, &QPushButton::clicked, result, [] { VoicePlayer::get().nextSpeed(); });
	if (!path.isEmpty()) shapeOf(path, result, [=](ChatVoice::Shape shape) {
		if (shape.length <= 0) return;
		*length = shape.length;
		wave->setShape(shape);
		fit();
		refresh();
		if (const auto card = result->parentWidget()) card->updateGeometry();
	});
	return result;
}

}
