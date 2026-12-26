#pragma once

#include "ChatImageScan.h"

#include <QtGui/QPainterPath>
#include <QtWidgets/QGraphicsItem>

#include <functional>

// The words and QR codes found in a photo, to select on the photo itself.
class ChatPhotoText final : public QGraphicsItem {
public:
	// `copy` puts text on the clipboard, `code` shows what a QR code says; it gets the code’s place in the photo.
	ChatPhotoText(QSize photo, ChatImageScan::Result found, std::function<void(QString)> copy,
		std::function<void(QString, QRectF)> code);

	// Whether a click there is for this layer, not for the photo.
	[[nodiscard]] bool takes(QPointF at) const;
	[[nodiscard]] QString selected() const;
	void selectAll();

	QRectF boundingRect() const override;
	void paint(QPainter *p, const QStyleOptionGraphicsItem *, QWidget *) override;

protected:
	void hoverMoveEvent(QGraphicsSceneHoverEvent *event) override;
	void mousePressEvent(QGraphicsSceneMouseEvent *event) override;
	void mouseMoveEvent(QGraphicsSceneMouseEvent *event) override;
	void mouseReleaseEvent(QGraphicsSceneMouseEvent *event) override;
	void mouseDoubleClickEvent(QGraphicsSceneMouseEvent *event) override;
	void contextMenuEvent(QGraphicsSceneContextMenuEvent *event) override;

private:
	struct Place {
		int line = -1;
		int letter = 0;
	};
	// Part of a line, `fresh` when it begins a row.
	struct Span {
		int line = 0;
		int from = 0;
		int till = 0;
		bool fresh = false;
	};

	void arrange();
	[[nodiscard]] Place placeAt(QPointF at, bool outside) const;
	[[nodiscard]] int codeAt(QPointF at) const;
	[[nodiscard]] QList<Span> spans() const;
	void select(Place from, Place till);

	QRectF _photo;
	QPainterPath _shade; // Over everything but the words and codes, for one size on screen.
	qreal _shadeAt = 0.;
	QList<ChatImageScan::Line> _lines; // In reading order, where they are in the photo.
	QList<ChatImageScan::Code> _codes;
	QList<int> _rows; // The row of each line.
	QList<QList<qreal>> _edges; // Between the letters of each line.
	Place _from, _till;
	std::function<void(QString)> _copy;
	std::function<void(QString, QRectF)> _code;

};
