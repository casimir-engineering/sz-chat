#include "ChatItems.h"
#include "ChatBackground.h"
#include "TelegramUi.h"
#include "ChatWords.h"

#include <QtCore/QMimeData>
#include <QtGui/QKeyEvent>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QApplication>
#include <QtWidgets/QStyleOption>
#include <algorithm>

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
	_dark = c.dark;
	_own = ChatBackground::chosen();
	_drawn = _lines = {};
	update();
}

void Wallpaper::paintEvent(QPaintEvent *) {
	auto painter = QPainter(this);
	// A picture that goes with feedback shows the usual one: the photo is the person's own.
	if (_own.isEmpty() || ChatHide::taking()) {
		painter.fillRect(rect(), _brush);
		return;
	}
	const auto ratio = devicePixelRatioF();
	if (_drawn.size() != size() * ratio) {
		_drawn = QPixmap(size() * ratio);
		_drawn.setDevicePixelRatio(ratio);
		// At 125 percent the last row may not be reached.
		_drawn.fill(QColor(_dark ? 0x121416 : 0xD5D9DE));
		auto p = QPainter(&_drawn);
		const auto tones = ChatBackground::tones();
		const auto tone = std::find_if(tones.begin(), tones.end(), [&](const auto &one) { return one.key == _own; });
		if (tone != tones.end()) {
			p.fillRect(rect(), ChatBackground::brush(*tone, _dark, size()));
			if (_lines.isNull()) _lines = TelegramUi::wallpaperLines(_dark ? QColor(255, 255, 255, 18) : QColor(0, 0, 0, 22), ratio);
			p.fillRect(rect(), _lines);
		} else if (const auto photo = ChatBackground::shown(); !photo.isNull()) {
			ChatBackground::paintPhoto(p, photo, size(), _dark);
		} else {
			p.fillRect(rect(), _brush);
		}
	}
	painter.drawPixmap(0, 0, _drawn);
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
	const auto content = fontMetrics().elidedText(legible(text().simplified()), Qt::ElideRight, qMax(0, width()-reserved));
	const auto box = _leading ? rect().adjusted(reserved,0,0,0) : rect().adjusted(0,0,-reserved,0);
	if (content.contains(ChatWords::kCovered)) drawLine(painter, box, content);
	else painter.drawText(box, alignment(), content);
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
	if (event->matches(QKeySequence::Copy) && !textCursor().hasSelection() && copyPicked()) return;
	QPlainTextEdit::keyPressEvent(event);
}

bool Composer::canInsertFromMimeData(const QMimeData *data) const {
	// A picture or file that can’t go here is still taken, to say so.
	return (files && (data->hasImage() || data->hasUrls())) || QPlainTextEdit::canInsertFromMimeData(data);
}

void Composer::insertFromMimeData(const QMimeData *data) {
	if (!files || !files(data, true)) QPlainTextEdit::insertFromMimeData(data);
}

int markWidth(const QString &value) {
	return qMax(st::title + st::line, QFontMetrics(ChatUi::font(st::meta, true)).horizontalAdvance(value) + st::gap + st::line);
}

// A number in its bubble, ending at the right edge given. Returns the left one.
int drawMark(QPainter &p, const QString &value, int right, int top, QColor fill, QColor ink) {
	const auto wide = markWidth(value);
	const auto pill = QRect(right - wide, top, wide, st::title + st::line);
	p.setFont(ChatUi::font(st::meta, true));
	p.setPen(Qt::NoPen);
	p.setBrush(fill);
	p.drawRoundedRect(pill, pill.height() / 2., pill.height() / 2.);
	p.setPen(ink);
	p.drawText(pill, Qt::AlignCenter, value);
	return pill.left();
}

QString several(int count) {
	return count > 999 ? u"999+"_q : QString::number(count);
}

// The gray number stands to the right of the other one. One that is 0 is left out.
int drawMarks(QPainter &p, const Unread &unread, int right, int top, QColor loud, QColor muted) {
	if (unread.muted) right = drawMark(p, several(unread.muted), right, top, muted, TelegramUi::contrastText(muted));
	if (unread.muted && unread.loud) right -= st::gap;
	if (unread.loud) right = drawMark(p, several(unread.loud), right, top, loud, TelegramUi::contrastText(loud));
	return right;
}

class FolderRow final : public QAbstractButton, public ChatHide::Personal {
public:
	FolderRow(const QString &key, QString name, const QString &outer, Colors c)
	: _name(std::move(name)), _c(std::move(c)) {
		setObjectName(key);
		setCursor(Qt::PointingHandCursor);
		setAccessibleName(outer.isEmpty() ? QObject::tr("%1, back to the main list").arg(_name)
			: QObject::tr("%1, back to %2").arg(_name, outer));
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
		const auto middle = st::rowLeft + st::avatar / 2;
		TelegramUi::icon(u"back"_q, _c.accent).paint(&p,
			QRect(middle - st::icon / 2, (height() - st::icon) / 2, st::icon, st::icon));
		const auto right = width() - st::inset;
		const auto left = st::rowText;
		p.setFont(ChatUi::font(st::text, true));
		p.setPen(_c.text);
		const auto shown = p.fontMetrics().elidedText(_name.simplified(), Qt::ElideRight, right - left);
		const auto box = QRect(left, 0, right - left, height());
		p.drawText(box, Qt::AlignVCenter, shown);
		_written = p.boundingRect(box, Qt::AlignVCenter, shown).adjusted(-1, 0, 2, 0);
	}

private:
	QString _name;
	Colors _c;
	QRegion _written;

};

class Tile final : public QAbstractButton, public ChatHide::Personal {
public:
	Tile(ChatRow row, Colors c) : _row(std::move(row)), _c(std::move(c)) {
		setObjectName(_row.key);
		setCursor(Qt::PointingHandCursor);
		const auto linked = !_row.source.isEmpty() && !_row.appOnly;
		const auto called = _row.icon == u"folder" ? QObject::tr("Folder, %1").arg(_row.title) : _row.title;
		const auto unread = _row.count ? QObject::tr("%1, %2 unread").arg(called).arg(_row.count)
			: (QStringList{ called } + _row.unreads.words()).join(u", "_q);
		const auto detail = ChatWords::spoken(_row.detail);
		if (_row.folder) setAccessibleName(detail.isEmpty() ? unread : unread + u", "_q + detail);
		else setAccessibleName((linked ? _row.title + u", "_q + _row.app : _row.title) + u", "_q + detail
			+ (_row.sign.isEmpty() ? QString() : u", "_q + (_row.sign == u"read" ? QObject::tr("Read") : _row.sign == u"failed" ? QObject::tr("Not sent")
				: _row.sign == u"waiting" ? QObject::tr("Not sent yet") : QObject::tr("Sent")))
			+ (_row.mentioned ? u", "_q + QObject::tr("mentions you") : QString())
			+ (_row.muted ? u", "_q + QObject::tr("Muted") : QString())
			+ (_row.pinned ? u", "_q + QObject::tr("Pinned") : QString()));
		setAccessibleDescription(_row.routes.accessible);
		setToolTip((linked ? _row.app : _row.routes.tooltip).toHtmlEscaped());
		setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
		setFixedHeight(st::row);
		setFocusPolicy(Qt::StrongFocus);
		const auto avatar = new Avatar(_row.avatar, _row.title, st::avatar);
		if (_row.folder) avatar->setIcon(_row.icon, _c.accent, TelegramUi::contrastText(_c.accent));
		if (_row.folder && _row.icon == u"folder") avatar->setFolder();
		_marked = avatar->marked();
		if (!_row.source.isEmpty()) avatar->setApp(_row.source, _row.app, _row.appOnly);
		const auto place = QPoint(st::rowLeft, (st::row - st::avatar) / 2);
		if (_row.choosing) {
			setCheckable(true);
			setChecked(_row.chosen);
			_row.selected = false;
			_row.face = nullptr;
		}
		if (_row.face) {
			const auto button = new PictureButton(avatar, _row.title + u", "_q + _row.about);
			button->setObjectName(u"info-"_q + _row.key);
			button->setParent(this);
			button->move(place);
			// What opens may replace this row.
			connect(button, &QAbstractButton::clicked, qApp, _row.face, Qt::QueuedConnection);
			return;
		}
		avatar->setParent(this);
		avatar->move(place);
		avatar->setAttribute(Qt::WA_TransparentForMouseEvents);
		if (!_row.choosing) return;
		const auto mark = new PickMark(_row.chosen, true, _row.chosen ? _c.hover : _c.surface);
		mark->setParent(this);
		mark->move(place + QPoint(st::avatar - mark->width() + st::unit, st::avatar - mark->height() + st::unit));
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
			: (_row.chosen || underMouse() || hasFocus()) ? _c.hover : _c.surface;
		const auto fg = _row.selected ? QColor(Qt::white) : _c.text;
		const auto muted = _row.selected ? fg : _c.muted;
		p.fillRect(rect(), bg);
		if (_marked) drawFolderMark(p, QRectF(st::rowLeft, (st::row - st::avatar) / 2, st::avatar, st::avatar), _c.dark);
		const auto left = st::rowText;
		auto right = width() - st::rowLeft - st::unit;
		const auto text = [&](QString value, QColor ink, int x, int y,
				int size, int limit, bool bold = false) {
			p.setFont(ChatUi::font(size, bold));
			p.setPen(ink);
			const auto shown = p.fontMetrics().elidedText(legible(value.simplified()), Qt::ElideRight, limit);
			const auto box = QRect(x, y, limit, st::margin);
			drawLine(p, box, shown);
			if (value != _row.time) _written += p.boundingRect(box, Qt::AlignVCenter, shown).adjusted(-1, 0, 2, 0);
		};
		auto time = QFontMetrics(ChatUi::font(st::meta)).horizontalAdvance(_row.time);
		if (time) {
			time += st::gap;
			text(_row.time, muted, right - time + st::gap, st::rowName,
				st::meta, time);
		}
		if (!_row.sign.isEmpty()) {
			const auto beside = QRect(0, st::rowName, right - time, st::margin);
			time += drawSign(p, _row.sign, beside, _row.selected ? fg : _c.accent) + st::gap;
		}
		if (_row.group) {
			TelegramUi::icon(u"group"_q, fg).paint(&p,
				QRect(left, st::rowName + 2, st::title, st::title));
		}
		const auto start = left + (_row.group ? st::icon : 0);
		auto room = right - time - start;
		if (_row.muted) {
			room -= st::icon;
			const auto wide = std::min(room, QFontMetrics(ChatUi::font(st::text, true)).horizontalAdvance(legible(_row.title.simplified())));
			TelegramUi::icon(u"mute"_q, muted).paint(&p, QRect(start + wide + st::unit, st::rowName + 2, st::title, st::title));
		}
		text(_row.title, fg, start, st::rowName,
			st::text, room, true);
		if (_row.count > 0) {
			const auto fill = _row.selected ? fg : (_row.folder ? _row.quiet : _row.muted) ? _c.muted : _c.accent;
			right = drawMark(p, TelegramUi::unread(_row.count), right, st::rowDetail + 2, fill,
				_row.selected ? _c.selected : TelegramUi::contrastText(fill)) - st::gap;
		} else if (_row.unreads != Unread()) {
			right = drawMarks(p, _row.unreads, right, st::rowDetail + 2, _c.accent, _c.muted) - st::gap;
		} else if (_row.unread) {
			right -= st::dot;
			p.setPen(Qt::NoPen);
			p.setBrush(_row.selected ? fg : _row.muted ? _c.muted : _c.accent);
			p.drawEllipse(right, st::rowDetail + (st::margin - st::dot) / 2, st::dot, st::dot);
			right -= st::gap;
		} else if (_row.pinned) {
			right -= st::title;
			TelegramUi::icon(u"pinned"_q, muted).paint(&p,
				QRect(right, st::rowDetail + 2, st::title, st::title));
			right -= st::gap;
		}
		if (_row.mentioned) {
			const auto side = st::title + st::line;
			right -= side;
			const auto fill = _row.selected ? fg : _c.accent;
			const auto disc = QRect(right, st::rowDetail + 2, side, side);
			p.setPen(Qt::NoPen);
			p.setBrush(fill);
			p.drawEllipse(disc);
			p.setFont(ChatUi::font(st::meta, true));
			p.setPen(_row.selected ? _c.selected : TelegramUi::contrastText(fill));
			p.drawText(disc.adjusted(0, -1, 0, -1), Qt::AlignCenter, u"@"_q);
			right -= st::gap;
		}
		if (!_row.routes.icons.isEmpty()) {
			right -= routesWidth(_row.routes);
			drawRoutes(p, _row.routes, right, st::rowDetail + st::margin / 2, muted, _c.dark);
			right -= st::gap;
		}
		if (!_row.found.isEmpty()) {
			// Signs that are left out move the words to other places.
			const auto detail = legible(_row.detail);
			auto places = QList<qsizetype>{ 0 };
			for (const auto letter : _row.detail) {
				const auto at = places.last();
				places.append(at < detail.size() && detail.at(at) == letter ? at + 1 : at);
			}
			const auto place = [&](qsizetype at) { return places.at(std::clamp<qsizetype>(at, 0, places.size() - 1)); };
			// The color they have in an open chat.
			const auto metrics = QFontMetrics(ChatUi::font(st::text));
			const auto limit = qMax(0, right - left);
			const auto shown = metrics.elidedText(detail, Qt::ElideRight, limit);
			const auto whole = shown == detail ? shown.size() : qMax(qsizetype(0), shown.size() - 1);
			auto wash = _row.selected ? QColor(Qt::white) : _c.dark ? QColor(0x6AB3F3) : QColor(0x156BA4);
			wash.setAlpha(90);
			for (const auto &[first, length] : _row.found) {
				const auto from = place(first), end = qMin(place(first + length), whole);
				if (from >= end) continue;
				const auto start = metrics.horizontalAdvance(shown.left(from));
				p.fillRect(QRect(left + start, st::rowDetail + (st::margin - metrics.height()) / 2,
					metrics.horizontalAdvance(shown.left(end)) - start, metrics.height()), wash);
			}
		}
		text(_row.detail, muted, left, st::rowDetail,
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
	bool _marked = false; // A folder with a picture of its own looks like a chat otherwise.

};

PickMark::PickMark(bool on, bool small, QColor around) : _on(on), _small(small), _around(around) {
	ChatHide::plain(this);
	setAttribute(Qt::WA_TransparentForMouseEvents, small);
	setFixedSize(small ? QSize(st::icon + 2, st::icon + 2) : QSize(st::button, st::button));
}

void PickMark::paintEvent(QPaintEvent *) {
	auto p = QPainter(this);
	p.setRenderHint(QPainter::Antialiasing);
	const auto disc = _small ? QRectF(2, 2, width() - 4, height() - 4) : QRectF(st::gap, st::gap, st::icon, st::icon);
	if (_small) {
		// It lies on a picture, set off from it as the sign of an app is.
		p.setPen(Qt::NoPen);
		p.setBrush(_around);
		p.drawEllipse(rect());
	}
	p.setPen(_small ? QPen(_on ? QColor(0x2481CC) : QColor(0x8A94A0), 1.5) : QPen(Qt::white, 2));
	p.setBrush(_on ? QColor(0x2481CC) : _small ? _around : QColor(0, 0, 0, 50));
	p.drawEllipse(disc);
	if (_on) TelegramUi::icon(u"check"_q, Qt::white).paint(&p, disc.toRect().adjusted(2, 2, -2, -2));
}

QAbstractButton *folderRow(const QString &key, const QString &name, const QString &outer, const Colors &c) {
	return new FolderRow(key, name, outer, c);
}

QAbstractButton *rowButton(const ChatRow &row, const Colors &c) {
	return new Tile(row, c);
}

void Unread::add(int count, bool quiet) {
	(quiet ? muted : loud) += count;
}

QStringList Unread::words() const {
	auto result = QStringList();
	if (loud) result.append(loud == 1 ? QObject::tr("1 unread message") : QObject::tr("%1 unread messages").arg(loud));
	if (muted) {
		result.append(muted == 1 ? QObject::tr("1 unread message in a muted chat")
			: QObject::tr("%1 unread messages in muted chats").arg(muted));
	}
	return result;
}

UnreadMarks::UnreadMarks() {
	ChatHide::plain(this);
	setAttribute(Qt::WA_TransparentForMouseEvents);
}

bool UnreadMarks::setUnread(Unread unread, const Colors &c) {
	_unread = unread;
	_loud = c.accent;
	_muted = c.muted;
	update();
	const auto wide = (unread.loud ? markWidth(several(unread.loud)) : 0) + (unread.muted ? markWidth(several(unread.muted)) : 0)
		+ (unread.loud && unread.muted ? st::gap : 0);
	// A tab ends right after it, and its words stand a little below the middle.
	const auto wanted = QSize(wide + st::gap, st::title + st::line + 2);
	if (size() == wanted) return false;
	setFixedSize(wanted);
	return true;
}

void UnreadMarks::paintEvent(QPaintEvent *) {
	auto p = QPainter(this);
	p.setRenderHint(QPainter::Antialiasing);
	drawMarks(p, _unread, width() - st::gap, 2, _loud, _muted);
}

}
