#include "ChatItems.h"
#include "TelegramUi.h"

#include <QtCore/QJsonArray>
#include <QtGui/QKeyEvent>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QMenu>
#include <QtWidgets/QProgressBar>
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

void Elided::paintEvent(QPaintEvent *) {
	auto painter = QPainter(this);
	const auto ink = palette().windowText().color();
	painter.setPen(ink);
	const auto icons = routesWidth(_routes);
	const auto reserved = icons ? icons + st::unit : 0;
	const auto content = fontMetrics().elidedText(text().simplified(), Qt::ElideRight, qMax(0, width()-reserved));
	const auto box = _leading ? rect().adjusted(reserved,0,0,0) : rect().adjusted(0,0,-reserved,0);
	painter.drawText(box, alignment(), content);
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
	setAcceptDrops(false);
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

TabStrip::TabStrip() {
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

class Tile final : public QAbstractButton {
public:
	Tile(ChatRow row, Colors c) : _row(std::move(row)), _c(std::move(c)) {
		setObjectName(_row.key);
		setCursor(Qt::PointingHandCursor);
		setAccessibleName(_row.title + u", "_q + _row.detail);
		setAccessibleDescription(_row.routes.accessible);
		setToolTip(_row.routes.tooltip.toHtmlEscaped());
		setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
		setFixedHeight(st::row);
		setFocusPolicy(Qt::StrongFocus);
		const auto avatar = new Avatar(_row.avatar, _row.title, st::avatar);
		avatar->setParent(this);
		avatar->move(st::inset, (st::row - st::avatar) / 2);
		avatar->setAttribute(Qt::WA_TransparentForMouseEvents);
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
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
			p.drawText(QRect(x, y, limit, st::margin), Qt::AlignVCenter,
				p.fontMetrics().elidedText(value.simplified(), Qt::ElideRight, limit));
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
		text(_row.title, fg, start, st::row/2 - st::margin,
			st::text, right - time - start, true);
		if (_row.unread) {
			right -= st::dot;
			p.setPen(Qt::NoPen);
			p.setBrush(_row.selected ? fg : _c.accent);
			p.drawEllipse(right, st::row/2 + st::unit, st::dot, st::dot);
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
	ChatRow _row;
	Colors _c;

};

QAbstractButton *rowButton(const ChatRow &row, const Colors &c) {
	return new Tile(row, c);
}

QJsonObject groupItem(const QJsonObject &message) {
	auto result = message;
	const auto mine = flag(result, "outgoing");
	const auto state = str(result, "state");
	const auto status = !mine ? QString()
		: state == u"accepted_by_owner" ? u"Accepted by creator"_q
		: state == u"delivered" ? u"Delivered"_q
		: state == u"failed" ? u"Failed"_q
		: state == u"queued" ? u"Queued"_q : QString();
	result.insert(u"kind"_q, u"message"_q);
	result.insert(u"direction"_q, mine ? u"out"_q : u"in"_q);
	result.insert(u"status_label"_q, status);
	return result;
}

class MessageText final : public QLabel {
public:
	explicit MessageText(QString body) {
		setTextFormat(Qt::PlainText);
		setWordWrap(true);
		setMinimumWidth(st::gap);
		setText(body);
	}

	int heightForWidth(int width) const override {
		if (width <= 0) return fontMetrics().height();
		const auto area = QRect(0, 0, width, QWIDGETSIZE_MAX);
		return fontMetrics().boundingRect(area,
			Qt::TextWordWrap | Qt::TextWrapAnywhere, text()).height() + st::line;
	}

	void paintEvent(QPaintEvent *) override {
		auto painter = QPainter(this);
		painter.setPen(palette().windowText().color());
		painter.drawText(rect(), Qt::TextWordWrap | Qt::TextWrapAnywhere, text());
	}

};

class BubbleCard final : public QWidget {
public:
	BubbleCard(QString name, int limit) : _limit(limit) {
		setObjectName(name);
		setAttribute(Qt::WA_StyledBackground);
		setMaximumWidth(limit);
	}

	QSize sizeHint() const override {
		auto width = st::button;
		for (const auto text : findChildren<QLabel*>()) {
			const auto metrics = text->fontMetrics();
			for (const auto &line : text->text().split(u'\n')) {
				width = std::max(width, metrics.horizontalAdvance(line));
			}
		}
		width = std::min(_limit, width + 2 * st::radius + st::unit);
		return { width, layout()->heightForWidth(width) };
	}

private:
	int _limit;

};

QWidget *bubble(
		const QJsonObject &item,
		int limit,
		bool canReply,
		bool canInspect,
		std::function<void(QString, QJsonObject)> action) {
	const auto root = new QWidget();
	const auto line = new QHBoxLayout(root);
	line->setContentsMargins(0, 0, 0, 0);
	line->setSpacing(0);
	const auto kind = str(item, "kind");
	if (kind != u"message" && kind != u"transfer") {
		const auto text = str(item, "label");
		if (!text.isEmpty()) {
			line->addWidget(label(text, u"day"_q, true), 0, Qt::AlignCenter);
		}
		return root;
	}
	const auto mine = str(item, "direction") == u"out";
	const auto card = new BubbleCard(mine ? u"outgoing"_q : u"incoming"_q, limit);
	card->setAccessibleName(str(item, "accessibility_label"));
	const auto column = new QVBoxLayout(card);
	column->setContentsMargins(st::radius, st::gap, st::radius, st::gap);
	column->setSpacing(st::unit);
	const auto sender = str(item, "sender");
	if (!mine && !sender.isEmpty()) {
		column->addWidget(label(sender, u"section"_q, true));
	}
	if (kind == u"transfer") {
		const auto file = obj(item, "file");
		column->addWidget(label(str(file, "name"), u"name"_q, true));
		column->addWidget(label(str(item, "meta_label"), u"meta"_q, true));
		const auto progress = obj(item, "progress");
		if (flag(progress, "determinate")) {
			const auto bar = new QProgressBar();
			bar->setAccessibleName(str(progress, "accessibility_label"));
			bar->setFixedHeight(st::unit);
			bar->setTextVisible(false);
			bar->setRange(0, 100);
			bar->setValue(qRound(100 * progress[u"fraction"].toDouble()));
			column->addWidget(bar);
		}
	} else {
		auto body = str(item, "text");
		const auto quote = body.indexOf(u"\n\n");
		if (body.startsWith(u"> ") && quote > 0 && quote < 512) {
			auto excerpt = body.left(quote).replace(u"\n> "_q, u"\n"_q).mid(2);
			column->addWidget(label(excerpt, u"section"_q, true));
			body = body.mid(quote + 2);
		}
		column->addWidget(new MessageText(body));
	}
	if ((canReply && kind == u"message") || canInspect) {
		card->setContextMenuPolicy(Qt::CustomContextMenu);
		QObject::connect(card, &QWidget::customContextMenuRequested, card, [=](QPoint pos) {
			const auto menu = new QMenu(card);
			menu->setAttribute(Qt::WA_DeleteOnClose);
			if (canReply && kind == u"message") {
				menu->addAction(u"Reply"_q, card, [=] { action(u"reply"_q, {}); });
			}
			if (canInspect) {
				const auto info = menu->addAction(u"Info"_q, card, [=] { action(u"info"_q, {}); });
				info->setObjectName(u"messageInfoAction"_q);
			}
			menu->popup(card->mapToGlobal(pos));
		});
	}
	auto meta = str(item, "status_label");
	if (meta.isEmpty()) meta = str(obj(item, "status"), "label");
	const auto stamp = timeLabel(item);
	if (!stamp.isEmpty()) meta += (meta.isEmpty() ? QString() : u"   "_q) + stamp;
	if (!meta.isEmpty()) {
		const auto footer = label(meta, u"meta"_q, true);
		footer->setAlignment(Qt::AlignRight);
		column->addWidget(footer);
	}
	for (const auto value : item[u"actions"].toArray()) {
		const auto offer = value.toObject();
		const auto command = str(offer, "action");
		const auto preview = (command == u"open_file" && kind == u"transfer"
			&& str(item, "state") == u"received" && !mine);
		if (!preview && command != u"accept_offer" && command != u"decline_offer"
			&& command != u"retry_item" && command != u"cancel_transfer"
			&& command != u"cancel_message") continue;
		const auto control = button(preview ? u"Preview"_q : str(offer, "label"), command);
		QObject::connect(control, &QPushButton::clicked, card,
			[=] { action(command, offer); });
		column->addWidget(control);
	}
	if (mine) line->addStretch();
	line->addWidget(card);
	if (!mine) line->addStretch();
	return root;
}

}
