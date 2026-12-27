#include "ChatWindowState.h"

#include <QtCore/QPropertyAnimation>
#include <QtGui/QMouseEvent>
#include <QtWidgets/QApplication>
#include <QtWidgets/QGraphicsDropShadowEffect>
#include <QtWidgets/QScrollBar>

#include <algorithm>

// Dragging pinned chats and folders to another place in the chat list.
using namespace ChatUi;

namespace {

constexpr auto kSlide = 120;
constexpr auto kScroll = 15;

class RowDrag final : public QObject {
public:
	// `done` gets the order of the rows from top to bottom, or nothing when they stay as they were.
	RowDrag(QAbstractButton *tile, QScrollArea *list, std::function<void(QObject*)> begun, std::function<void(QList<QWidget*>)> done)
	: QObject(tile), _tile(tile), _list(list), _begun(std::move(begun)), _done(std::move(done)) {
		tile->installEventFilter(this);
		// The picture on it is a button of its own.
		for (const auto child : tile->findChildren<QWidget*>()) child->installEventFilter(this);
		_edge.setInterval(kScroll);
		connect(&_edge, &QTimer::timeout, this, [this] { scroll(); });
	}

	void stop(bool keep) {
		if (!_active) return;
		_active = false;
		_pressed = false;
		_edge.stop();
		_done(keep ? _order : QList<QWidget*>());
	}

protected:
	bool eventFilter(QObject *object, QEvent *event) override {
		const auto type = event->type();
		// Another button, while the first one holds the row. Windows asks for the menu only after that button is up again.
		if (_active && (type == QEvent::MouseButtonPress || type == QEvent::ContextMenu)) return true;
		if (type == QEvent::MouseButtonPress) {
			const auto mouse = static_cast<QMouseEvent*>(event);
			_pressed = mouse->button() == Qt::LeftButton && !(mouse->modifiers() & Qt::ControlModifier);
			_from = _at = mouse->globalPosition().toPoint();
		} else if (type == QEvent::MouseMove && _pressed) {
			_at = static_cast<QMouseEvent*>(event)->globalPosition().toPoint();
			if (!_active && std::abs(_at.y() - _from.y()) >= QApplication::startDragDistance()) begin();
			if (_active) follow();
			return _active;
		} else if (type == QEvent::MouseButtonRelease && _pressed) {
			if (static_cast<QMouseEvent*>(event)->button() != Qt::LeftButton) return _active;
			_pressed = false;
			if (!_active) return false;
			stop(true);
			return true;
		} else if (_active && object == _tile && (type == QEvent::Hide || type == QEvent::WindowDeactivate)) {
			stop(false);
		}
		return false;
	}

private:
	void begin() {
		const auto among = _tile->property("among").toString();
		_order.clear();
		for (const auto child : _tile->parentWidget()->findChildren<QAbstractButton*>(Qt::FindDirectChildrenOnly)) {
			if (child->isVisible() && child->property("among").toString() == among) _order.append(child);
		}
		if (_order.size() < 2) {
			_pressed = false;
			return;
		}
		std::ranges::sort(_order, {}, [](QWidget *row) { return row->y(); });
		_top = _order.first()->y();
		_held = _tile->mapFromGlobal(_from).y();
		_active = true;
		_begun(this);
		const auto shadow = new QGraphicsDropShadowEffect(_tile);
		shadow->setBlurRadius(st::inset);
		shadow->setOffset(0, 2);
		shadow->setColor(QColor(0, 0, 0, 90));
		_tile->setGraphicsEffect(shadow);
		_tile->raise();
		_edge.start();
	}

	void follow() {
		const auto step = _tile->height();
		const auto last = _top + (int(_order.size()) - 1) * step;
		const auto y = std::clamp(_tile->parentWidget()->mapFromGlobal(_at).y() - _held, _top, last);
		_tile->move(_tile->x(), y);
		const auto to = (y - _top + step / 2) / step;
		const auto now = _order.indexOf(_tile);
		if (to == now) return;
		_order.move(now, to);
		for (auto i = 0; i < _order.size(); ++i) {
			const auto row = _order[i];
			if (row == _tile || row->property("goes").toInt() == _top + i * step + 1) continue;
			row->setProperty("goes", _top + i * step + 1); // Never 0, which stands for none.
			const auto slide = new QPropertyAnimation(row, "pos", row);
			slide->setDuration(kSlide);
			slide->setEndValue(QPoint(row->x(), _top + i * step));
			slide->setEasingCurve(QEasingCurve::OutCubic);
			slide->start(QAbstractAnimation::DeleteWhenStopped);
		}
	}

	void scroll() {
		const auto y = _list->viewport()->mapFromGlobal(_at).y();
		const auto by = y < st::inset ? -st::unit : y > _list->viewport()->height() - st::inset ? st::unit : 0;
		const auto bar = _list->verticalScrollBar();
		const auto before = bar->value();
		if (by) bar->setValue(before + by);
		if (bar->value() != before) follow();
	}

	QAbstractButton *_tile = nullptr;
	QScrollArea *_list = nullptr;
	std::function<void(QObject*)> _begun;
	std::function<void(QList<QWidget*>)> _done;
	QList<QWidget*> _order;
	QTimer _edge;
	QPoint _from, _at;
	int _top = 0, _held = 0;
	bool _pressed = false, _active = false;

};

}

bool ChatWindow::State::handsOn(const QWidget *area) {
	for (auto one = QApplication::activePopupWidget(); one; one = one->parentWidget()) {
		if (one == area) return true;
	}
	if (QApplication::mouseButtons() == Qt::NoButton) return handsLost = false;
	// A release that never arrived must not hold up new messages for long.
	if (handsOff.isActive() && handsSince.elapsed() > 20000) handsLost = true;
	return !handsLost;
}

void ChatWindow::State::waitForHands() {
	if (handsOff.isActive()) return;
	handsSince.start();
	handsOff.setInterval(50);
	handsOff.disconnect(this);
	handsOff.callOnTimeout(this, [this] {
		if (dragged || handsOn(list) || handsOn(history)) return;
		handsOff.stop();
		if (std::exchange(listWaits, false)) refreshList();
		if (std::exchange(threadWaits, false) && !id.isEmpty() && !conversation.isEmpty()) refreshThread();
	});
	handsOff.start();
}

void ChatWindow::State::letDrag(QAbstractButton *tile, const QString &ref, const QString &among) {
	tile->setProperty("among", among);
	tile->setProperty("ref", ref);
	new RowDrag(tile, list, [this](QObject *drag) { dragged = drag; }, [=, this](QList<QWidget*> rows) {
		auto order = QStringList();
		for (const auto row : rows) order.append(row->property("ref").toString());
		dragged = nullptr;
		listWaits = false;
		if (!order.isEmpty() && online) reorder(ref, order, among);
		refreshList();
	});
}

void ChatWindow::State::reorder(const QString &moved, const QStringList &order, const QString &among) {
	if (among != u"folders") {
		// Those shown here change places. The other pinned ones keep theirs.
		auto next = order.cbegin();
		for (auto &pin : kept.pins) {
			if (order.contains(pin) && next != order.cend()) pin = *next++;
		}
		saveKept();
		return;
	}
	const auto key = moved.mid(7);
	const auto at = order.indexOf(moved);
	const auto before = at + 1 < order.size() ? order[at + 1].mid(7) : QString();
	const auto after = at > 0 ? order[at - 1].mid(7) : QString();
	const auto was = folderState[u"folders"_q].toArray();
	auto left = QJsonArray();
	for (const auto value : was) if (value[u"id"].toString() != key) left.append(value);
	auto index = 0, place = 0, siblings = 0;
	for (auto i = 0; i < left.size(); ++i) {
		const auto other = left[i][u"id"].toString();
		if (parentOf(other) != currentFolder) continue;
		if (other == before || other == after) {
			index = other == before ? siblings : siblings + 1;
			place = other == before ? i : i + 1;
			if (other == before) break;
		}
		++siblings;
	}
	auto now = left;
	now.insert(place, folder(key));
	if (now == was) return;
	// Shown at once. The library’s answer has the last word.
	folderState.insert(u"folders"_q, now);
	auto action = QJsonObject{ { u"op"_q, u"place"_q }, { u"folder_id"_q, key }, { u"index"_q, index } };
	if (!currentFolder.isEmpty()) action.insert(u"parent_id"_q, currentFolder);
	applyFolders({ action });
}
