#include "ChatFolderTree.h"

#include "ChatFind.h"
#include "ChatRows.h"
#include "TelegramUi.h"

#include <QtCore/QSettings>
#include <QtGui/QKeyEvent>
#include <QtGui/QPainter>
#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>

#include <algorithm>
#include <cmath>

namespace ChatUi {

namespace {

constexpr auto kRow = 56;
constexpr auto kHeading = 40;
constexpr auto kNone = 36;
constexpr auto kLevel = 24;
constexpr auto kLevels = 4; // This many steps to the right fit, more make them smaller.
constexpr auto kArrow = 28;
constexpr auto kLeft = 4;
constexpr auto kRoom = 6; // For the line above the first row and below the last.
constexpr auto kPull = 4;
constexpr auto kEdge = 64;
constexpr auto kFastest = 14; // In 15 ms, so about 900 a second.
constexpr auto kOpens = 500;
constexpr auto kChip = 48;
const auto kShut = u"foldersClosed"_q;

QColor tint(QColor color, int alpha) {
	color.setAlpha(alpha);
	return color;
}

// Under the pointer while a folder is dragged.
class Chip final : public QWidget, public ChatHide::Personal {
public:
	Chip(QWidget *parent, const TreeFolder &folder, int folders, const Colors &c) : QWidget(parent), _folder(folder), _c(c) {
		setAttribute(Qt::WA_TransparentForMouseEvents);
		if (folders > 1) _count = QString::number(folders);
		const auto name = QFontMetrics(ChatUi::font(st::text)).horizontalAdvance(legible(folder.name));
		_badge = _count.isEmpty() ? 0 : std::max(22, QFontMetrics(ChatUi::font(st::meta, true)).horizontalAdvance(_count) + 12);
		_name = std::min(name + 1, 220);
		resize(6 + st::button + 10 + _name + (_badge ? 10 + _badge : 0) + 16 + 2 * kShadow, kChip + 2 * kShadow);
	}
	void setFade(double value) {
		_fade = value;
		update();
	}
	QRegion personal() const override {
		return rect();
	}
	static constexpr auto kShadow = 8;

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		p.setOpacity(_fade);
		const auto body = QRectF(rect()).adjusted(kShadow, kShadow, -kShadow, -kShadow);
		p.setPen(Qt::NoPen);
		for (auto i = kShadow; i > 0; i -= 2) {
			p.setBrush(QColor(0, 0, 0, 10));
			p.drawRoundedRect(body.adjusted(-i, 2 - i, i, 2 + i), kChip / 2. + i, kChip / 2. + i);
		}
		p.setPen(_c.edge);
		p.setBrush(_c.surface);
		p.drawRoundedRect(body, kChip / 2., kChip / 2.);
		if (_c.dark) p.setBrush(_c.hover); // A shadow doesn’t show there.
		p.drawRoundedRect(body, kChip / 2., kChip / 2.);
		const auto face = QRect(kShadow + 6, kShadow + (kChip - st::button) / 2, st::button, st::button);
		_folder.picture.paint(&p, face);
		if (_folder.marked) drawFolderMark(p, face, _c.dark);
		p.setPen(_c.text);
		p.setFont(ChatUi::font(st::text));
		const auto name = QRect(face.right() + 11, kShadow, _name, kChip);
		p.drawText(name, Qt::AlignVCenter, p.fontMetrics().elidedText(legible(_folder.name), Qt::ElideRight, _name));
		if (!_badge) return;
		const auto badge = QRectF(name.right() + 11, kShadow + (kChip - 22) / 2., _badge, 22);
		p.setPen(Qt::NoPen);
		p.setBrush(_c.accent);
		p.drawRoundedRect(badge, 11, 11);
		p.setPen(TelegramUi::contrastText(_c.accent));
		p.setFont(ChatUi::font(st::meta, true));
		p.drawText(badge, Qt::AlignCenter, _count);
	}

private:
	TreeFolder _folder;
	Colors _c;
	QString _count;
	int _badge = 0, _name = 0;
	double _fade = 1.;

};

// Where the folder would go. The ring at its start shows how deep.
class PlaceLine final : public QWidget {
public:
	PlaceLine(QWidget *parent, const Colors *palette) : QWidget(parent), _palette(palette) {
		setAttribute(Qt::WA_TransparentForMouseEvents);
		hide();
	}
	static constexpr auto kSide = 12;

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto middle = height() / 2.;
		p.setPen(QPen(_palette->accent, 2));
		p.drawLine(QPointF(9, middle), QPointF(width() - 2, middle));
		p.setBrush(_palette->surface);
		p.drawEllipse(QPointF(5, middle), 4, 4);
	}

private:
	const Colors *_palette = nullptr;

};

}

bool TreeFolder::operator==(const TreeFolder &other) const {
	return id == other.id && name == other.name && parent == other.parent && tab == other.tab && chats == other.chats
		&& path == other.path && marked == other.marked && avatar == other.avatar;
}

class TreeRow final : public QAbstractButton, public ChatHide::Personal {
public:
	enum class Look { Plain, Held, Into, Parent };

	TreeRow(FolderTree *tree, const QString &id) : QAbstractButton(tree), _tree(tree), _id(id) {
		setObjectName(u"folder-"_q + id);
		setFocusPolicy(Qt::StrongFocus);
		setMouseTracking(true);
		_landing.setDuration(700);
		_landing.setStartValue(1.);
		_landing.setEndValue(0.);
		connect(&_landing, &QVariantAnimation::valueChanged, this, qOverload<>(&QWidget::update));
	}

	// `opens`: folders are in it. `open`: they show.
	void show(const TreeFolder &folder, int level, int left, bool opens, bool open, bool found) {
		_folder = folder;
		_left = left;
		_opens = opens;
		_open = open;
		_found = found;
		auto words = QStringList{ legible(folder.name), detail() };
		if (!found) words.append(tr("level %1").arg(level + 1));
		if (opens) words.append(open ? tr("open") : tr("closed"));
		setAccessibleName(words.join(u", "_q));
		update();
	}
	void setLook(Look look) {
		if (std::exchange(_look, look) != look) update();
	}
	void land() {
		_landing.stop();
		if (TelegramUi::motionEnabled()) _landing.start();
	}
	[[nodiscard]] QRect face() const {
		return QRect(_left + kArrow, (height() - st::button) / 2, st::button, st::button);
	}
	QRegion personal() const override {
		return QRect(face().left(), 0, width() - face().left(), height());
	}

protected:
	void paintEvent(QPaintEvent *) override {
		const auto &c = *_tree->_palette;
		auto p = QPainter(this);
		p.fillRect(rect(), c.surface); // Gliding rows cover each other.
		p.setRenderHint(QPainter::Antialiasing);
		const auto body = QRectF(rect()).adjusted(1, 1, -1, -1);
		const auto wash = [&](QColor color) {
			p.setPen(Qt::NoPen);
			p.setBrush(color);
			p.drawRoundedRect(body, st::gap, st::gap);
		};
		if (_look == Look::Into) wash(tint(c.accent, 46));
		else if (_look == Look::Parent) wash(tint(c.accent, 24));
		else if (_look != Look::Held && !_tree->dragging() && (underMouse() || hasFocus())) wash(c.hover);
		if (_landing.state() == QAbstractAnimation::Running) wash(tint(c.accent, int(56 * _landing.currentValue().toDouble())));
		if (_look == Look::Held) p.setOpacity(.35);
		if (_opens && !_found) {
			p.setPen(QPen(c.muted, 2, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
			p.setBrush(Qt::NoBrush);
			const auto at = QPointF(_left + kArrow / 2., height() / 2.);
			p.drawPolyline(_open ? QPolygonF{ at + QPointF(-5, -2.5), at + QPointF(0, 2.5), at + QPointF(5, -2.5) }
				: QPolygonF{ at + QPointF(-2.5, -5), at + QPointF(2.5, 0), at + QPointF(-2.5, 5) });
		}
		_folder.picture.paint(&p, face());
		if (_folder.marked) drawFolderMark(p, face(), c.dark);
		const auto left = face().right() + 13, room = width() - left - st::gap;
		const auto write = [&](const QString &text, QFont font, QColor color, int top) {
			p.setFont(font);
			p.setPen(color);
			p.drawText(QRect(left, top, room, p.fontMetrics().height()), Qt::AlignVCenter, p.fontMetrics().elidedText(text, Qt::ElideRight, room));
		};
		write(legible(_folder.name), ChatUi::font(st::text), c.text, st::gap);
		write(detail(), ChatUi::font(st::small), c.muted, kRow / 2 + 2);
		if (_look != Look::Into && !(hasFocus() && _keys)) return;
		p.setPen(QPen(c.accent, 2));
		p.setBrush(Qt::NoBrush);
		p.drawRoundedRect(body, st::gap, st::gap);
	}
	bool event(QEvent *event) override {
		// Escape during a drag ends only that, not the window.
		if (event->type() == QEvent::ShortcutOverride && _tree->dragging()) event->accept();
		return QAbstractButton::event(event);
	}
	void enterEvent(QEnterEvent *) override {
		update();
	}
	void leaveEvent(QEvent *) override {
		update();
	}
	void focusInEvent(QFocusEvent *event) override {
		_keys = event->reason() == Qt::TabFocusReason || event->reason() == Qt::BacktabFocusReason || event->reason() == Qt::OtherFocusReason;
		if (_keys) _tree->_area->ensureWidgetVisible(this, 0, st::gap);
		update();
	}
	void focusOutEvent(QFocusEvent *) override {
		update();
	}
	void mousePressEvent(QMouseEvent *event) override {
		if (_tree->dragging()) return; // Another button.
		if (event->button() != Qt::LeftButton || (event->modifiers() & Qt::ControlModifier)) return;
		if (_opens && !_found && event->position().x() < face().left()) return _tree->toggle(_id);
		_tree->press(_id, event->globalPosition().toPoint());
	}
	void mouseMoveEvent(QMouseEvent *event) override {
		if (event->buttons() & Qt::LeftButton) _tree->pull(event->globalPosition().toPoint());
	}
	void mouseReleaseEvent(QMouseEvent *event) override {
		if (event->button() == Qt::LeftButton) _tree->release(true);
	}
	void mouseDoubleClickEvent(QMouseEvent *event) override {
		if (event->button() != Qt::LeftButton || (_opens && !_found && event->position().x() < face().left())) return mousePressEvent(event);
		if (_tree->edit) _tree->edit(_id);
	}
	void contextMenuEvent(QContextMenuEvent *event) override {
		if (_tree->dragging()) return;
		const auto at = event->reason() == QContextMenuEvent::Mouse ? event->globalPos() : mapToGlobal(face().bottomLeft());
		if (_tree->menu) _tree->menu(_id, at);
	}
	void keyPressEvent(QKeyEvent *event) override {
		_keys = true;
		_tree->key(_id, event);
	}

private:
	[[nodiscard]] QString detail() const {
		return _found && !_folder.path.isEmpty() ? _folder.path + u" · "_q + _folder.chats : _folder.chats;
	}

	FolderTree *_tree = nullptr;
	QString _id;
	TreeFolder _folder;
	int _left = 0;
	bool _opens = false, _open = false, _found = false, _keys = false;
	Look _look = Look::Plain;
	QVariantAnimation _landing;

};

FolderTree::FolderTree(QScrollArea *area, const Colors *palette) : _area(area), _palette(palette) {
	setObjectName(u"folderTree"_q);
	const auto shut = QSettings().value(kShut).toStringList();
	_shut = QSet<QString>(shut.cbegin(), shut.cend());
	_line = new PlaceLine(this, palette);
	_glide.setDuration(200);
	_glide.setStartValue(0.);
	_glide.setEndValue(1.);
	_glide.setEasingCurve(QEasingCurve::OutCubic);
	connect(&_glide, &QVariantAnimation::valueChanged, this, [this](const QVariant &part) { place(part.toDouble()); });
	_edge.setInterval(15);
	connect(&_edge, &QTimer::timeout, this, [this] { scroll(); });
	_wait.setSingleShot(true);
	_wait.setInterval(kOpens);
	connect(&_wait, &QTimer::timeout, this, [this] {
		if (!_drag || _waits.isEmpty()) return;
		_shut.remove(_waits);
		arrange(true);
		follow();
	});
}

const TreeFolder *FolderTree::folder(const QString &id) const {
	const auto i = std::ranges::find(_folders, id, &TreeFolder::id);
	return id.isEmpty() || i == _folders.end() ? nullptr : &*i;
}

QList<const TreeFolder*> FolderTree::inside(const QString &parent, const QString &tab) const {
	auto result = QList<const TreeFolder*>();
	for (const auto &one : _folders) if (one.parent == parent && (!parent.isEmpty() || one.tab == tab)) result.append(&one);
	return result;
}

bool FolderTree::closed(const QString &id) const {
	return _shut.contains(id) && !inside(id, {}).isEmpty();
}

bool FolderTree::dragging() const {
	return _drag.has_value();
}

TreePlace FolderTree::placeOf(const QString &id) const {
	const auto one = folder(id);
	if (!one) return {};
	const auto all = inside(one->parent, one->tab);
	const auto next = all.indexOf(one) + 1;
	return { one->parent, one->parent.isEmpty() ? one->tab : QString(), next < all.size() ? all.at(next)->id : QString() };
}

void FolderTree::setFolders(QList<TreeFolder> folders, QList<TreeTab> tabs, bool nested) {
	if (_drag) {
		_later = [=, this] { setFolders(folders, tabs, nested); };
		return;
	}
	if (folders == _folders && tabs == _tabs && nested == _nested) return;
	const auto first = _folders.isEmpty();
	_folders = std::move(folders);
	_tabs = std::move(tabs);
	_nested = nested;
	arrange(!first);
}

int FolderTree::search(const QString &query) {
	cancel();
	if (std::exchange(_query, query) != query) arrange(false);
	return int(std::ranges::count_if(_folders, [&](const TreeFolder &one) { return ListSearch::matches(one.name, query); }));
}

void FolderTree::send(const QString &id, TreePlace to) {
	for (const auto one : inside(to.parent, to.tab)) {
		if (one->id == to.before) break;
		if (one->id != id) to.after = one->id;
	}
	move(id, to);
}

int FolderTree::step() const {
	auto deepest = 0; // Closed ones count, or opening one would move all others sideways.
	for (const auto &one : _folders) {
		auto level = 0;
		for (auto outer = folder(one.parent); outer && level < _folders.size(); outer = folder(outer->parent)) ++level;
		deepest = std::max(deepest, level);
	}
	return deepest > kLevels ? kLevel * kLevels / deepest : kLevel;
}

// Decides where every row belongs. They glide there, but all else counts with these places.
void FolderTree::arrange(bool glide) {
	auto old = QHash<QWidget*, int>();
	for (const auto &line : _lines) old.insert(line.view, line.view->y());
	const auto words = std::exchange(_words, {});
	_lines.clear();
	auto y = _tabs.size() > 1 ? 0 : kRoom;
	const auto caption = [&](const QString &text, const QString &tab, bool heads) {
		const auto view = heads ? heading(text) : label(text, u"meta"_q);
		if (heads) ChatHide::personal(view);
		view->setContentsMargins(st::gap + kLeft, heads ? st::inset : 0, 0, st::gap);
		view->setParent(this);
		_words.append(view);
		_lines.append({ {}, tab, view, 0, y, heads ? kHeading : kNone });
		y += _lines.back().height;
		for (const auto before : words) if (static_cast<QLabel*>(before)->text() == static_cast<QLabel*>(view)->text() && old.contains(before)) {
			old.insert(view, old.take(before));
			break;
		}
	};
	const auto row = [&](const TreeFolder &one, int level) {
		auto &view = _rows[one.id];
		if (!view) view = new TreeRow(this, one.id);
		_lines.append({ one.id, one.tab, view, level, y, kRow });
		y += kRow;
	};
	const auto fill = [&](const auto &self, const QString &parent, const QString &tab, int level) -> void {
		for (const auto one : inside(parent, tab)) {
			row(*one, level);
			// The folders in the one that is dragged go with it.
			if (!_shut.contains(one->id) && !(_drag && _drag->id == one->id) && level < _folders.size()) self(self, one->id, tab, level + 1);
		}
	};
	if (!_query.isEmpty()) {
		for (const auto &one : _folders) if (ListSearch::matches(one.name, _query)) row(one, 0);
	} else {
		for (const auto &tab : _tabs) {
			if (_tabs.size() > 1) caption(tab.name, tab.key, true);
			const auto before = _lines.size();
			fill(fill, {}, tab.key, 0);
			if (_lines.size() == before && _tabs.size() > 1) caption(tr("No folders"), tab.key, false);
		}
	}
	const auto wide = step();
	auto shown = QSet<QWidget*>();
	for (const auto &line : _lines) {
		shown.insert(line.view);
		if (line.id.isEmpty()) continue;
		const auto one = folder(line.id);
		static_cast<TreeRow*>(line.view)->show(*one, line.level, kLeft + line.level * wide,
			!inside(line.id, {}).isEmpty(), !_shut.contains(line.id), !_query.isEmpty());
	}
	for (auto i = _rows.begin(); i != _rows.end();) {
		if (shown.contains(i.value())) {
			++i;
		} else if (folder(i.key())) {
			i.value()->hide();
			++i;
		} else {
			i.value()->hide();
			i.value()->deleteLater();
			i = _rows.erase(i);
		}
	}
	y += kRoom;
	// During a drag it never gets shorter, or the page would jump.
	setFixedHeight(_drag ? std::max(y, height()) : std::max(y, 1));
	_glide.stop();
	_from.clear();
	const auto moves = glide && TelegramUi::motionEnabled() && isVisible();
	auto before = 0, last = 0; // A row that wasn’t there comes out from below the one above it.
	for (const auto &line : _lines) {
		const auto there = line.id.isEmpty() || line.id != _arrives;
		const auto from = !moves || !there ? line.top : old.contains(line.view) && line.view->isVisible() ? old.value(line.view) : line.id.isEmpty() ? line.top - last + before : before;
		_from.insert(line.view, from);
		before = from;
		last = line.top;
	}
	place(moves ? 0. : 1.);
	QWidget *above = nullptr;
	for (const auto &line : _lines) {
		line.view->show();
		line.view->lower();
		if (line.id.isEmpty()) continue;
		if (above) setTabOrder(above, line.view);
		above = line.view;
	}
	for (const auto view : words) {
		view->hide();
		view->deleteLater();
	}
	if (const auto row = _rows.value(_arrives)) row->raise();
	_line->raise();
	paintRows();
	if (moves) _glide.start();
}

void FolderTree::place(double part) {
	for (const auto &line : _lines) {
		const auto from = _from.value(line.view, line.top);
		line.view->setGeometry(0, int(std::lround(from + (line.top - from) * part)), width(), line.height);
	}
}

void FolderTree::resizeEvent(QResizeEvent *) {
	place(_glide.state() == QAbstractAnimation::Running ? _glide.currentValue().toDouble() : 1.);
	if (_drag) follow();
}

bool FolderTree::event(QEvent *event) {
	if (event->type() == QEvent::Hide || event->type() == QEvent::WindowDeactivate) cancel();
	return QWidget::event(event);
}

void FolderTree::open(const QString &id) {
	if (!_shut.remove(id)) return;
	QSettings().setValue(kShut, QStringList(_shut.cbegin(), _shut.cend()));
	arrange(true);
}

void FolderTree::toggle(const QString &id) {
	if (_shut.contains(id)) return open(id);
	_shut.insert(id);
	QSettings().setValue(kShut, QStringList(_shut.cbegin(), _shut.cend()));
	arrange(true);
}

void FolderTree::press(const QString &id, QPoint at) {
	_pressed = _query.isEmpty() && move ? id : QString();
	_pressedAt = at;
	if (const auto row = _rows.value(id)) row->setFocus(Qt::MouseFocusReason);
}

void FolderTree::pull(QPoint at) {
	if (!_drag) {
		if (_pressed.isEmpty() || (at - _pressedAt).manhattanLength() < kPull) return;
		const auto line = std::ranges::find(_lines, _pressed, &Line::id);
		const auto one = folder(_pressed);
		if (line == _lines.end() || !one) return;
		auto folders = 0;
		const auto count = [&](const auto &self, const QString &id) -> void {
			if (++folders > _folders.size()) return;
			for (const auto inner : inside(id, {})) self(self, inner->id);
		};
		count(count, _pressed);
		_drag = Drag{ _pressed, _pressedAt, at, line->level, folders, {} };
		delete _chip;
		_chip = new Chip(window(), *one, folders, *_palette);
		_chip->show();
		arrange(true);
		_edge.start();
	}
	_drag->at = at;
	follow();
}

std::optional<FolderTree::Target> FolderTree::aim() const {
	const auto port = _area->viewport();
	const auto there = port->mapFromGlobal(_drag->at);
	if (!port->rect().adjusted(0, -40, 0, 40).contains(there) || _lines.isEmpty()) return {};
	const auto y = mapFromGlobal(_drag->at).y();
	const auto held = _drag->id;
	// The heading it is under, and the rows there without the one that is dragged.
	auto tab = _lines.front().tab;
	for (const auto &line : _lines) if (line.top <= y) tab = line.tab;
	auto rows = QList<Line>(), here = QList<Line>();
	auto top = 0;
	for (const auto &line : _lines) {
		if (line.tab != tab) continue;
		if (line.id.isEmpty()) {
			top = line.top + line.height;
			continue;
		}
		here.append(line);
		if (line.id != held) rows.append(line);
	}
	if (here.isEmpty()) {
		// “No folders”: right below the heading.
		for (const auto &line : _lines) if (line.tab == tab) return Target{ { {}, tab, {} }, {}, 0, line.top + line.height };
		return {};
	}
	auto gap = qsizetype();
	auto at = here.front().top;
	if (y >= here.front().top) {
		auto on = here.back();
		for (const auto &line : here) if (y < line.top + line.height) {
			on = line;
			break;
		}
		const auto part = double(y - on.top) / on.height;
		const auto index = std::ranges::find(rows, on.id, &Line::id) - rows.begin();
		if (on.id == held) {
			gap = std::ranges::count_if(rows, [&](const Line &line) { return line.top < on.top; });
			at = on.top + on.height;
		} else if (_nested && part >= .25 && part <= .75) {
			return Target{ { on.id, {}, {} }, on.id, on.level + 1, 0 };
		} else {
			const auto after = part > .5;
			gap = index + (after ? 1 : 0);
			at = on.top + (after ? on.height : 0);
		}
	}
	const auto above = gap > 0 ? &rows.at(gap - 1) : nullptr;
	const auto below = gap < rows.size() ? &rows.at(gap) : nullptr;
	const auto least = below ? below->level : 0;
	const auto most = above && _nested ? above->level + (closed(above->id) ? 0 : 1) : 0;
	const auto slid = int(std::lround(double(_drag->at.x() - _drag->from.x()) / step()));
	const auto level = std::max(least, std::min(most, _drag->level + slid));
	auto result = Target{ { {}, tab, {} }, {}, level, at };
	for (auto i = gap - 1; level && i >= 0; --i) {
		if (rows.at(i).level != level - 1) continue;
		result.place.parent = rows.at(i).id;
		result.place.tab.clear();
		break;
	}
	if (below && below->level == level) result.place.before = below->id;
	return result;
}

void FolderTree::follow() {
	if (!_drag) return;
	auto to = aim();
	if (to) {
		// Where it is already, or last in the folder it is last in.
		const auto now = placeOf(_drag->id);
		if (to->place == now) to.reset();
	}
	const auto over = to ? to->into : QString();
	if (over != _waits) {
		_waits = over;
		_wait.stop();
		if (!over.isEmpty() && closed(over)) _wait.start();
	}
	_drag->to = to;
	_line->setVisible(to && to->into.isEmpty());
	if (to && to->into.isEmpty()) {
		const auto left = kLeft + kArrow + to->level * step();
		_line->setGeometry(left, to->y - PlaceLine::kSide / 2, width() - left - st::gap, PlaceLine::kSide);
		_line->raise();
	}
	paintRows();
	if (!_chip) return;
	const auto host = _chip->parentWidget();
	const auto at = host->mapFromGlobal(_drag->at);
	const auto x = std::clamp(at.x() - _chip->width() / 2, 0, std::max(0, host->width() - _chip->width()));
	_chip->move(x, std::min(at.y() + 14 - Chip::kShadow, host->height() - _chip->height()));
	_chip->raise();
}

void FolderTree::paintRows() {
	for (auto i = _rows.cbegin(); i != _rows.cend(); ++i) {
		using Look = TreeRow::Look;
		i.value()->setLook(!_drag ? Look::Plain : i.key() == _drag->id ? Look::Held : !_drag->to ? Look::Plain
			: i.key() == _drag->to->into ? Look::Into
			: _drag->to->into.isEmpty() && i.key() == _drag->to->place.parent ? Look::Parent : Look::Plain);
	}
}

void FolderTree::scroll() {
	if (!_drag) return;
	const auto port = _area->viewport();
	const auto y = port->mapFromGlobal(_drag->at).y();
	const auto over = y < kEdge ? y - kEdge : y > port->height() - kEdge ? y - port->height() + kEdge : 0;
	if (!over) return;
	const auto bar = _area->verticalScrollBar();
	const auto before = bar->value();
	const auto by = std::clamp(double(over) / kEdge, -1., 1.) * kFastest;
	bar->setValue(before + int(by < 0 ? std::floor(by) : std::ceil(by)));
	if (bar->value() != before) follow();
}

void FolderTree::cancel() {
	release(false);
}

void FolderTree::release(bool drop) {
	_pressed.clear();
	if (!_drag) return;
	const auto drag = *_drag;
	_drag.reset();
	_edge.stop();
	_wait.stop();
	_waits.clear();
	_line->hide();
	QSettings().setValue(kShut, QStringList(_shut.cbegin(), _shut.cend()));
	const auto goes = drop && drag.to && folder(drag.id);
	if (goes) {
		_shut.remove(drag.to->place.parent);
		_arrives = drag.id;
		// The new order shows at once, before anything is drawn.
		send(drag.id, drag.to->place);
	}
	if (const auto later = std::exchange(_later, nullptr); later && !goes) later();
	arrange(true);
	_arrives.clear();
	if (goes) land(drag.id);
	if (!_chip) return;
	const auto chip = static_cast<Chip*>(_chip.data());
	if (!TelegramUi::motionEnabled() || !isVisible() || !folder(drag.id)) {
		chip->deleteLater();
		_chip = nullptr;
		return;
	}
	const auto fly = new QVariantAnimation(chip);
	fly->setDuration(180);
	fly->setStartValue(0.);
	fly->setEndValue(1.);
	fly->setEasingCurve(QEasingCurve::OutCubic);
	const auto from = chip->pos();
	const auto to = pictureOf(drag.id) - QPoint(Chip::kShadow + 6, Chip::kShadow + (kChip - st::button) / 2);
	connect(fly, &QVariantAnimation::valueChanged, chip, [=](const QVariant &part) {
		chip->move(from + (to - from) * part.toDouble());
		chip->setFade(1. - .8 * part.toDouble());
	});
	connect(fly, &QVariantAnimation::finished, chip, &QObject::deleteLater);
	fly->start();
}

// In the window, at the place it glides to.
QPoint FolderTree::pictureOf(const QString &id) const {
	const auto line = std::ranges::find(_lines, id, &Line::id);
	const auto row = _rows.value(id);
	return line == _lines.end() || !row ? QPoint() : mapTo(window(), QPoint(0, line->top) + row->face().topLeft());
}

void FolderTree::land(const QString &id) {
	const auto row = _rows.value(id);
	if (!row || std::ranges::find(_lines, id, &Line::id) == _lines.end()) return;
	row->land();
}

void FolderTree::key(const QString &id, QKeyEvent *event) {
	const auto key = event->key();
	if (_drag) {
		if (key == Qt::Key_Escape) cancel();
		return event->accept();
	}
	const auto one = folder(id);
	const auto line = std::ranges::find(_lines, id, &Line::id);
	const auto arrow = key == Qt::Key_Up || key == Qt::Key_Down || key == Qt::Key_Left || key == Qt::Key_Right;
	if (!one || line == _lines.end()) return event->ignore();
	if (key == Qt::Key_Return || key == Qt::Key_Enter) {
		if (edit) edit(id);
		return;
	}
	if (!arrow) return event->ignore();
	const auto focus = [&](int by) {
		for (auto i = line - _lines.begin() + by; i >= 0 && i < _lines.size(); i += by) {
			if (_lines.at(i).id.isEmpty()) continue;
			return _lines.at(i).view->setFocus(Qt::OtherFocusReason);
		}
	};
	if (!(event->modifiers() & Qt::AltModifier)) {
		if (key == Qt::Key_Up || key == Qt::Key_Down) return focus(key == Qt::Key_Up ? -1 : 1);
		const auto inner = !inside(id, {}).isEmpty() && _query.isEmpty();
		if (key == Qt::Key_Right) {
			if (inner && _shut.contains(id)) open(id);
			else if (inner) focus(1);
		} else if (inner && !_shut.contains(id)) {
			toggle(id);
		} else if (const auto outer = _rows.value(one->parent); outer && outer->isVisible()) {
			outer->setFocus(Qt::OtherFocusReason);
		}
		return;
	}
	if (!_query.isEmpty() || !move) return;
	const auto all = inside(one->parent, one->tab);
	const auto at = all.indexOf(one);
	auto to = TreePlace{ one->parent, one->parent.isEmpty() ? one->tab : QString(), {} };
	if (key == Qt::Key_Up) {
		if (!at) return;
		to.before = all.at(at - 1)->id;
	} else if (key == Qt::Key_Down) {
		if (at + 1 >= all.size()) return;
		if (at + 2 < all.size()) to.before = all.at(at + 2)->id;
	} else if (key == Qt::Key_Right) {
		if (!at || !_nested) return;
		to = { all.at(at - 1)->id, {}, {} };
	} else {
		const auto outer = folder(one->parent);
		if (!outer) return;
		to = placeOf(outer->id);
	}
	if (!to.parent.isEmpty()) open(to.parent);
	send(id, to);
	land(id);
	if (const auto row = _rows.value(id)) row->setFocus(Qt::OtherFocusReason);
}

}
