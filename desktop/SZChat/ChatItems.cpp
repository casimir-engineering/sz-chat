#include "ChatItems.h"
#include "TelegramUi.h"

#include <QtCore/QMimeData>
#include <QtGui/QKeyEvent>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QStyleOption>

namespace ChatUi {

namespace {

// Same 12-unit glyphs as Friends' Mac and GTK views, drawn in logical pixels.
constexpr auto iconSide = 15;
constexpr auto pitch = iconSide + 2;

int routesWidth(const RouteStatus &status) {
	return status.icons.isEmpty() ? 0 : int(status.icons.size()) * pitch - 2;
}

void drawRoute(QPainter &p, const RouteIcon &icon, QColor color) {
	QPainterPath path, dots;
	const auto line = [&](double x, double y, double a, double b) {
		path.moveTo(x, y);
		path.lineTo(a, b);
	};
	const auto &method = icon.method;
	if (method == u"lan") {
		for (const auto r : { 3.4, 5.8 }) {
			const auto box = QRectF(6-r, 6-r, 2*r, 2*r);
			for (const auto angle : { 135, -45 }) {
				path.arcMoveTo(box, angle);
				path.arcTo(box, angle, 90);
			}
		}
		dots.addEllipse(QPointF(6,6), 1.4, 1.4);
	} else if (method == u"p2p_wifi") {
		for (const auto x : { 1.3, 7.5 }) path.addRoundedRect(QRectF(x,4.4,3.2,2.6),0.5,0.5);
		line(0.8,9.27,5,9.27);
		line(7,9.27,11.2,9.27);
		path.moveTo(3.4,2.4);
		path.cubicTo(4.8,0.5,7.2,0.5,8.6,2.4);
	} else if (method == u"bluetooth") {
		line(3.5,3.75,8.4,8.25);
		path.lineTo(6.1,10.5);
		path.lineTo(6.1,1.5);
		path.lineTo(8.4,3.75);
		path.lineTo(3.5,8.25);
	} else if (method == u"internet") {
		path.addEllipse(QPointF(6,6),4.6,4.6);
		line(1.4,6,10.6,6);
		path.addEllipse(QRectF(4,1.4,4,9.2));
	} else if (method == u"relay") {
		for (const auto y : { 1.5, 6.5 }) {
			path.addRoundedRect(QRectF(1.5,y,9,4),1,1);
			dots.addEllipse(QPointF(3.6,y+2),0.75,0.75);
		}
	} else if (method == u"offline") {
		path.addEllipse(QPointF(6,6),3.6,3.6);
		line(1.6,10.4,10.4,1.6);
	}
	p.save();
	QPainterPath shield;
	if (icon.vpn) {
		shield.moveTo(9.3,6.2);
		shield.lineTo(11.6,7);
		shield.lineTo(11.6,8.9);
		shield.cubicTo(11.6,10.3,10.6,11.3,9.3,11.9);
		shield.cubicTo(8,11.3,7,10.3,7,8.9);
		shield.lineTo(7,7);
		shield.closeSubpath();
		QPainterPath clip;
		clip.addRect(-2,-2,16,16);
		clip.addPath(QTransform(1.38,0,0,1.33,-3.53,-3).map(shield));
		p.setClipPath(clip, Qt::IntersectClip);
	}
	const auto weight = method == u"lan" || method == u"offline" ? 1.2 : 1.1;
	p.strokePath(path, QPen(color, weight, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
	p.fillPath(dots, color);
	p.restore();
	if (icon.vpn) p.fillPath(shield, color);
}

void drawRoutes(QPainter &p, const RouteStatus &status, int left, int center, QColor idle, bool dark) {
	const auto offline = QColor(dark ? 0x9a9aa3 : 0x7a808a);
	for (const auto &icon : status.icons) {
		p.save();
		p.setRenderHint(QPainter::Antialiasing);
		p.translate(left, center - iconSide / 2.);
		p.scale(iconSide / 12., iconSide / 12.);
		drawRoute(p, icon, routeColor(icon, idle, offline));
		p.restore();
		left += pitch;
	}
}

} // namespace

void Wallpaper::setTheme(const Colors &c) {
	ChatHide::plain(this);
	const auto tile = TelegramUi::wallpaper(c.dark, devicePixelRatioF());
	_brush = tile.isNull()
		? QBrush(QColor(c.dark ? 0x0D1824 : 0xCDE3DD)) : QBrush(tile);
	update();
}

void Wallpaper::paintEvent(QPaintEvent *) {
	auto painter = QPainter(this);
	painter.fillRect(rect(), _brush);
}

Elided::Elided(QString text, QString kind, int align) {
	setTextFormat(Qt::PlainText);
	setProperty("kind", kind);
	setText(text);
	setAlignment(Qt::Alignment(align) | Qt::AlignVCenter);
	setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
}

QSize Elided::minimumSizeHint() const {
	return { st::line, fontMetrics().height() };
}

void Elided::setRoutes(RouteStatus routes, bool leading) {
	_routes = std::move(routes);
	_leading = leading;
	setToolTip(_routes.tooltip.toHtmlEscaped());
	setAccessibleDescription(_routes.accessible);
	update();
}

QRegion Elided::personal() const {
	const auto kind = property("kind").toString();
	const auto name = kind == u"title" || kind == u"name";
	if (!name && !property("personal").toBool() && ChatHide::own(text())) return {};
	return _painted.adjusted(-st::unit, 0, st::unit, 0) & rect();
}

void Elided::paintEvent(QPaintEvent *) {
	auto painter = QPainter(this);
	const auto ink = palette().windowText().color();
	painter.setPen(ink);
	const auto icons = routesWidth(_routes);
	const auto reserved = icons ? icons + st::unit : 0;
	const auto content = fontMetrics().elidedText(text().simplified(), Qt::ElideRight, qMax(0, width()-reserved));
	const auto box = _leading ? rect().adjusted(reserved,0,0,0) : rect().adjusted(0,0,-reserved,0);
	painter.drawText(box, alignment(), content);
	_painted = painter.boundingRect(box, alignment(), content);
	if (icons) {
		const auto dark = ink.lightness() > 140;
		const auto x = _leading ? 0 : qMax(0, qMin(fontMetrics().horizontalAdvance(content) + st::unit, width()-icons));
		drawRoutes(painter, _routes, x, height()/2, QColor(dark ? 0x9AACC0 : 0x65727F), dark);
	}
}

Composer::Composer() {
	setObjectName(u"composer"_q);
	setAccessibleName(tr("Message"));
	setTabChangesFocus(true);
	setFrameShape(QFrame::NoFrame);
	setMinimumHeight(st::entry);
	setMaximumHeight(st::composerHeight);
	setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
	connect(document(), &QTextDocument::contentsChanged, this, [=, this] {
		const auto lines = std::max(1, document()->lineCount());
		const auto height = lines * fontMetrics().lineSpacing() + st::inset;
		setFixedHeight(std::clamp(height, st::entry, st::composerHeight));
	});
}

void Composer::keyPressEvent(QKeyEvent *event) {
	if ((event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter)
		&& !(event->modifiers() & (Qt::ShiftModifier | Qt::AltModifier))) {
		if (submit && !event->isAutoRepeat()) submit();
		return;
	}
	QPlainTextEdit::keyPressEvent(event);
}

bool Composer::canInsertFromMimeData(const QMimeData *data) const {
	return (files && files(data, false)) || QPlainTextEdit::canInsertFromMimeData(data);
}

void Composer::insertFromMimeData(const QMimeData *data) {
	if (!files || !files(data, true)) QPlainTextEdit::insertFromMimeData(data);
}

TabStrip::TabStrip() {
	ChatHide::plain(this);
	setObjectName(u"tabs"_q);
	setAttribute(Qt::WA_StyledBackground);
	setFixedHeight(st::tab);
	const auto row = new QHBoxLayout(this);
	row->setContentsMargins(0, 0, 0, 0);
	row->setSpacing(0);
	for (const auto &name : { u"chats"_q, u"nearby"_q, u"groups"_q }) {
		const auto index = int(_buttons.size());
		const auto tab = button({}, name, u"tab"_q);
		tab->setCheckable(true);
		tab->setFixedHeight(st::tab);
		connect(tab, &QPushButton::clicked, this, [=, this] {
			select(index, true);
			if (changed) changed(index);
		});
		row->addWidget(tab, 1);
		_buttons.push_back(tab);
	}
	_bar = new QWidget(this);
	_bar->setAttribute(Qt::WA_StyledBackground);
	_slide = new QPropertyAnimation(_bar, "geometry", this);
	_slide->setDuration(180);
	_slide->setEasingCurve(QEasingCurve::OutCubic);
	updateCounts(0, 0);
	select(0, false);
}

void TabStrip::setTheme(const Colors &c) {
	_bar->setStyleSheet(u"background: %1;"_q.arg(c.ink.name()));
}

void TabStrip::updateCounts(int requests, int invitations) {
	const auto names = QStringList{ tr("Chats"), tr("Nearby"), tr("Groups") };
	const auto counts = QList<int>{ 0, requests, invitations };
	for (auto i = 0; i < _buttons.size(); ++i) {
		const auto suffix = counts[i]
			? u" · "_q + TelegramUi::unread(counts[i]) : QString();
		_buttons[i]->setText(names[i] + suffix);
		_buttons[i]->setAccessibleName(names[i] + suffix);
	}
}

void TabStrip::select(int index, bool animate) {
	_index = index;
	for (auto i = 0; i < _buttons.size(); ++i) {
		_buttons[i]->setChecked(i == index);
	}
	const auto current = _buttons.at(index)->geometry();
	const auto target = QRect(current.x() + st::gap, height() - st::unit,
		current.width() - 2 * st::gap, st::unit);
	_slide->stop();
	if (!animate) {
		_bar->setGeometry(target);
		return;
	}
	_slide->setStartValue(_bar->geometry());
	_slide->setEndValue(target);
	_slide->start();
}

void TabStrip::resizeEvent(QResizeEvent *event) {
	QWidget::resizeEvent(event);
	select(_index, false);
}

class FolderRow final : public QAbstractButton, public ChatHide::Personal {
public:
	FolderRow(const QString &key, QString name, int unread, bool back, Colors c)
	: _name(std::move(name)), _unread(unread), _back(back), _c(std::move(c)) {
		setObjectName(key);
		setCursor(Qt::PointingHandCursor);
		setAccessibleName(back ? QObject::tr("%1, back to all chats").arg(_name)
			: unread ? QObject::tr("Folder %1, %2 unread").arg(_name).arg(unread) : QObject::tr("Folder %1").arg(_name));
		setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
		setFixedHeight(st::button + st::gap);
		setFocusPolicy(Qt::StrongFocus);
	}

	QRegion personal() const override {
		return _written;
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		p.fillRect(rect(), underMouse() || hasFocus() ? _c.hover : _c.surface);
		const auto middle = st::inset + st::avatar / 2;
		TelegramUi::icon(_back ? u"back"_q : u"folder"_q, _c.accent).paint(&p,
			QRect(middle - st::icon / 2, (height() - st::icon) / 2, st::icon, st::icon));
		auto right = width() - st::inset;
		if (_unread > 0 && !_back) {
			const auto value = TelegramUi::unread(_unread);
			p.setFont(ChatUi::font(st::meta, true));
			const auto wide = qMax(st::title + st::line, p.fontMetrics().horizontalAdvance(value) + st::gap + st::line);
			right -= wide;
			const auto pill = QRect(right, (height() - st::title - st::line) / 2, wide, st::title + st::line);
			p.setPen(Qt::NoPen);
			p.setBrush(_c.accent);
			p.drawRoundedRect(pill, pill.height() / 2., pill.height() / 2.);
			p.setPen(TelegramUi::contrastText(_c.accent));
			p.drawText(pill, Qt::AlignCenter, value);
			right -= st::gap;
		}
		const auto left = st::inset + st::avatar + st::gap + st::unit;
		p.setFont(ChatUi::font(st::text, true));
		p.setPen(_c.text);
		const auto shown = p.fontMetrics().elidedText(_name.simplified(), Qt::ElideRight, right - left);
		const auto box = QRect(left, 0, right - left, height());
		p.drawText(box, Qt::AlignVCenter, shown);
		_written = p.boundingRect(box, Qt::AlignVCenter, shown).adjusted(-1, 0, 2, 0);
	}

private:
	QString _name;
	int _unread = 0;
	bool _back = false;
	Colors _c;
	QRegion _written;

};

class Tile final : public QAbstractButton, public ChatHide::Personal {
public:
	Tile(ChatRow row, Colors c) : _row(std::move(row)), _c(std::move(c)) {
		setObjectName(_row.key);
		setCursor(Qt::PointingHandCursor);
		const auto linked = !_row.source.isEmpty() && !_row.appOnly;
		setAccessibleName((linked ? _row.title + u", "_q + _row.app : _row.title) + u", "_q + _row.detail
			+ (_row.muted ? u", "_q + QObject::tr("Muted") : QString())
			+ (_row.pinned ? u", "_q + QObject::tr("Pinned") : QString()));
		setAccessibleDescription(_row.routes.accessible);
		setToolTip((linked ? _row.app : _row.routes.tooltip).toHtmlEscaped());
		setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
		setFixedHeight(st::row);
		setFocusPolicy(Qt::StrongFocus);
		const auto avatar = new Avatar(_row.avatar, _row.title, st::avatar);
		if (!_row.source.isEmpty()) avatar->setApp(_row.source, _row.app, _row.appOnly);
		avatar->setParent(this);
		avatar->move(st::inset, (st::row - st::avatar) / 2);
		avatar->setAttribute(Qt::WA_TransparentForMouseEvents);
	}

	QRegion personal() const override {
		return _written;
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		_written = {};
		const auto bg = _row.selected ? _c.selected
			: (underMouse() || hasFocus()) ? _c.hover : _c.surface;
		const auto fg = _row.selected ? QColor(Qt::white) : _c.text;
		const auto muted = _row.selected ? fg : _c.muted;
		p.fillRect(rect(), bg);
		auto left = st::inset + st::avatar + st::gap + st::unit;
		auto right = width() - st::inset;
		const auto text = [&](QString value, QColor ink, int x, int y,
				int size, int limit, bool bold = false) {
			p.setFont(ChatUi::font(size, bold));
			p.setPen(ink);
			const auto shown = p.fontMetrics().elidedText(value.simplified(), Qt::ElideRight, limit);
			const auto box = QRect(x, y, limit, st::margin);
			p.drawText(box, Qt::AlignVCenter, shown);
			if (value != _row.time) _written += p.boundingRect(box, Qt::AlignVCenter, shown).adjusted(-1, 0, 2, 0);
		};
		auto time = QFontMetrics(ChatUi::font(st::meta)).horizontalAdvance(_row.time);
		if (time) {
			time += st::gap;
			text(_row.time, muted, right - time + st::gap, st::row/2 - st::margin,
				st::meta, time);
		}
		if (_row.group) {
			TelegramUi::icon(u"group"_q, fg).paint(&p,
				QRect(left, st::inset, st::title, st::title));
		}
		const auto start = left + (_row.group ? st::icon : 0);
		auto room = right - time - start;
		if (_row.muted) {
			room -= st::icon;
			const auto wide = std::min(room, QFontMetrics(ChatUi::font(st::text, true)).horizontalAdvance(_row.title.simplified()));
			TelegramUi::icon(u"mute"_q, muted).paint(&p, QRect(start + wide + st::unit, st::inset, st::title, st::title));
		}
		text(_row.title, fg, start, st::row/2 - st::margin,
			st::text, room, true);
		if (_row.count > 0) {
			const auto value = TelegramUi::unread(_row.count);
			p.setFont(ChatUi::font(st::meta, true));
			const auto wide = qMax(st::title + st::line, p.fontMetrics().horizontalAdvance(value) + st::gap + st::line);
			right -= wide;
			const auto fill = _row.selected ? fg : _row.muted ? _c.muted : _c.accent;
			const auto pill = QRect(right, st::row/2 + st::line, wide, st::title + st::line);
			p.setPen(Qt::NoPen);
			p.setBrush(fill);
			p.drawRoundedRect(pill, pill.height() / 2., pill.height() / 2.);
			p.setPen(_row.selected ? _c.selected : TelegramUi::contrastText(fill));
			p.drawText(pill, Qt::AlignCenter, value);
			right -= st::gap;
		} else if (_row.unread) {
			right -= st::dot;
			p.setPen(Qt::NoPen);
			p.setBrush(_row.selected ? fg : _c.accent);
			p.drawEllipse(right, st::row/2 + st::unit, st::dot, st::dot);
			right -= st::gap;
		} else if (_row.pinned) {
			right -= st::title;
			TelegramUi::icon(u"pinned"_q, muted).paint(&p,
				QRect(right, st::row/2 + st::unit, st::title, st::title));
			right -= st::gap;
		}
		if (!_row.routes.icons.isEmpty()) {
			right -= routesWidth(_row.routes);
			drawRoutes(p, _row.routes, right, st::row/2 + st::line + st::margin/2, muted, _c.dark);
			right -= st::gap;
		}
		text(_row.detail, muted, left, st::row/2 + st::line,
			st::text, qMax(0, right - left));
	}

	void enterEvent(QEnterEvent *event) override {
		QAbstractButton::enterEvent(event);
		update();
	}

	void leaveEvent(QEvent *event) override {
		QAbstractButton::leaveEvent(event);
		update();
	}

private:
	QRegion _written; // The name and the line below it, where they were painted.
	ChatRow _row;
	Colors _c;

};

QAbstractButton *folderRow(const QString &key, const QString &name, int unread, bool back, const Colors &c) {
	return new FolderRow(key, name, unread, back, c);
}

QAbstractButton *rowButton(const ChatRow &row, const Colors &c) {
	return new Tile(row, c);
}

}
