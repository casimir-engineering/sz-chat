// Finding the letter under the pointer, the reading order and what is selected are Telegram Desktop’s, from
// media/view/media_view_recognition_selection.cpp (GPL 3 with OpenSSL exception).
#include "ChatPhotoText.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QPointer>
#include <QtGui/QCursor>
#include <QtGui/QPainter>
#include <QtWidgets/QGraphicsSceneMouseEvent>
#include <QtWidgets/QMenu>

#include <algorithm>
#include <limits>
#include <utility>

ChatPhotoText::ChatPhotoText(QSize photo, ChatImageScan::Result found, std::function<void(QString)> copy,
	std::function<void(QString, QRectF)> code)
: _photo(QPointF(), QSizeF(photo))
, _lines(std::move(found.lines))
, _codes(std::move(found.places))
, _copy(std::move(copy))
, _code(std::move(code)) {
	setAcceptHoverEvents(true);
	setAcceptedMouseButtons(Qt::LeftButton);
	const auto whole = QTransform::fromScale(photo.width(), photo.height());
	for (auto &line : _lines) {
		line.rect = whole.mapRect(line.rect);
		for (auto &letter : line.letters) letter = whole.mapRect(letter);
	}
	for (auto &one : _codes) one.rect = whole.mapRect(one.rect);
	_lines.removeIf([](const ChatImageScan::Line &line) { return line.text.isEmpty() || line.rect.isEmpty(); });
	arrange();
}

void ChatPhotoText::arrange() {
	using Line = ChatImageScan::Line;
	std::ranges::stable_sort(_lines, {}, [](const Line &line) { return line.rect.center().y(); });
	auto rows = QList<std::pair<int, Line>>();
	for (const auto &line : std::as_const(_lines)) {
		auto row = 0;
		if (!rows.isEmpty()) {
			const auto &before = rows.back().second.rect;
			const auto next = line.rect.center().y() - before.center().y() > std::max(before.height(), line.rect.height()) / 2.;
			row = rows.back().first + (next ? 1 : 0);
		}
		rows.append({ row, line });
	}
	std::ranges::stable_sort(rows, [](const auto &a, const auto &b) {
		return a.first != b.first ? a.first < b.first : a.second.rect.x() < b.second.rect.x();
	});
	_lines.clear();
	for (const auto &[row, line] : std::as_const(rows)) {
		_rows.append(row);
		_lines.append(line);
		const auto length = int(line.text.size());
		auto boxes = line.letters;
		if (boxes.size() != length || std::ranges::any_of(boxes, &QRectF::isEmpty)) boxes = QList<QRectF>(length, line.rect);
		auto edges = QList<qreal>();
		// Letters that share one box, a word for example, share it evenly.
		for (auto i = 0; i != length;) {
			auto end = i + 1;
			while (end != length && boxes[end] == boxes[i]) ++end;
			for (auto k = i; k != end; ++k) edges.append(boxes[i].left() + boxes[i].width() * (k - i) / (end - i));
			i = end;
		}
		edges.append(boxes.back().right());
		for (auto i = 1; i != edges.size(); ++i) edges[i] = std::max(edges[i], edges[i - 1]);
		_edges.append(edges);
	}
}

QRectF ChatPhotoText::boundingRect() const {
	return _photo;
}

void ChatPhotoText::paint(QPainter *p, const QStyleOptionGraphicsItem *, QWidget *) {
	p->setRenderHint(QPainter::Antialiasing);
	const auto pixel = 1. / std::max(p->worldTransform().m11(), .001);
	if (_shadeAt != pixel) {
		_shadeAt = pixel;
		auto open = QPainterPath();
		open.setFillRule(Qt::WindingFill);
		const auto rounded = [&](QRectF rect) {
			rect.adjust(-2. * pixel, -2. * pixel, 2. * pixel, 2. * pixel);
			open.addRoundedRect(rect, 4. * pixel, 4. * pixel);
		};
		for (const auto &line : _lines) rounded(line.rect);
		for (const auto &code : _codes) rounded(code.rect);
		_shade = QPainterPath();
		_shade.addRect(_photo);
		_shade = _shade.subtracted(open);
	}
	p->fillPath(_shade, QColor(0, 0, 0, 140));
	for (const auto &span : spans()) {
		const auto &edges = _edges[span.line];
		const auto &rect = _lines[span.line].rect;
		p->fillRect(QRectF(edges[span.from], rect.y(), edges[span.till] - edges[span.from], rect.height()), QColor(47, 148, 255, 110));
	}
	p->setPen(QPen(QColor("#77c5ff"), 3. * pixel));
	p->setBrush(Qt::NoBrush);
	for (const auto &code : _codes) p->drawRoundedRect(code.rect, 6. * pixel, 6. * pixel);
}

int ChatPhotoText::codeAt(QPointF at) const {
	for (auto i = 0; i != _codes.size(); ++i) if (_codes[i].rect.contains(at)) return i;
	return -1;
}

ChatPhotoText::Place ChatPhotoText::placeAt(QPointF at, bool outside) const {
	auto found = -1;
	auto best = std::pair(std::numeric_limits<qreal>::max(), std::numeric_limits<qreal>::max());
	for (auto i = 0; i != _lines.size(); ++i) {
		const auto &rect = _lines[i].rect;
		if (rect.contains(at)) {
			found = i;
			break;
		} else if (outside) {
			const auto away = std::pair(std::max({ rect.top() - at.y(), at.y() - rect.bottom(), 0. }),
				std::max({ rect.left() - at.x(), at.x() - rect.right(), 0. }));
			if (away < best) {
				best = away;
				found = i;
			}
		}
	}
	if (found < 0) return {};
	const auto &edges = _edges[found];
	auto letter = 0;
	while (letter + 1 < edges.size() && at.x() >= (edges[letter] + edges[letter + 1]) / 2.) ++letter;
	return { found, letter };
}

QList<ChatPhotoText::Span> ChatPhotoText::spans() const {
	auto result = QList<Span>();
	if (_from.line < 0 || _till.line < 0) return result;
	auto from = _from, till = _till;
	if (std::pair(till.line, till.letter) < std::pair(from.line, from.letter)) std::swap(from, till);
	for (auto i = from.line; i <= till.line; ++i) {
		const auto start = i == from.line ? from.letter : 0;
		const auto end = i == till.line ? till.letter : int(_lines[i].text.size());
		if (end > start) result.append({ i, start, end, result.isEmpty() || _rows[i] != _rows[result.back().line] });
	}
	return result;
}

QString ChatPhotoText::selected() const {
	auto result = QString();
	for (const auto &span : spans()) {
		if (!result.isEmpty()) result += QChar(span.fresh ? u'\n' : u' ');
		result += _lines[span.line].text.mid(span.from, span.till - span.from);
	}
	return result;
}

void ChatPhotoText::select(Place from, Place till) {
	_from = from;
	_till = till;
	update();
}

void ChatPhotoText::selectAll() {
	if (!_lines.isEmpty()) select({ 0, 0 }, { int(_lines.size()) - 1, int(_lines.back().text.size()) });
}

bool ChatPhotoText::takes(QPointF at) const {
	return codeAt(at) >= 0 || placeAt(at, false).line >= 0;
}

void ChatPhotoText::hoverMoveEvent(QGraphicsSceneHoverEvent *event) {
	if (codeAt(event->pos()) >= 0) setCursor(Qt::PointingHandCursor);
	else if (placeAt(event->pos(), false).line >= 0) setCursor(Qt::IBeamCursor);
	else unsetCursor();
}

void ChatPhotoText::mousePressEvent(QGraphicsSceneMouseEvent *event) {
	const auto at = placeAt(event->pos(), false);
	select(at, at);
	// Beside the words the photo is moved.
	event->setAccepted(at.line >= 0 || codeAt(event->pos()) >= 0);
}

void ChatPhotoText::mouseMoveEvent(QGraphicsSceneMouseEvent *event) {
	if (_from.line >= 0) select(_from, placeAt(event->pos(), true));
}

void ChatPhotoText::mouseReleaseEvent(QGraphicsSceneMouseEvent *event) {
	const auto code = codeAt(event->pos());
	if (code >= 0 && spans().isEmpty() && codeAt(event->buttonDownPos(Qt::LeftButton)) == code) {
		_code(_codes[code].text, _codes[code].rect);
	}
}

// A double click selects the word.
void ChatPhotoText::mouseDoubleClickEvent(QGraphicsSceneMouseEvent *event) {
	const auto at = placeAt(event->pos(), false);
	if (at.line < 0) return event->setAccepted(codeAt(event->pos()) >= 0);
	const auto &text = _lines[at.line].text;
	auto from = std::min(at.letter, int(text.size()) - 1), till = from;
	if (event->pos().x() < _edges[at.line][from] && from) till = --from;
	while (from > 0 && !text[from - 1].isSpace()) --from;
	while (till < text.size() && !text[till].isSpace()) ++till;
	select({ at.line, from }, { at.line, till });
}

void ChatPhotoText::contextMenuEvent(QGraphicsSceneContextMenuEvent *event) {
	const auto some = selected();
	if (_lines.isEmpty()) return event->ignore();
	auto menu = QMenu();
	const auto part = some.isEmpty() ? nullptr : menu.addAction(QCoreApplication::translate("QObject", "Copy"));
	const auto all = menu.addAction(QCoreApplication::translate("QObject", "Copy all text"));
	// The window can close while the menu is open, and this layer with it.
	const auto view = QPointer<QWidget>(event->widget());
	const auto chosen = menu.exec(event->screenPos());
	if (!chosen || !view) return;
	if (chosen == all) selectAll();
	if (chosen == all || chosen == part) _copy(chosen == all ? selected() : some);
}
