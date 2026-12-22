#pragma once

#include "ChatStyle.h"

#include <QtCore/QTimer>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QAbstractButton>
#include <functional>

class ChatGalleryTile final : public QAbstractButton {
public:
	explicit ChatGalleryTile(QWidget *parent) : QAbstractButton(parent) {
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::StrongFocus);
		_expiry.setSingleShot(true);
		connect(&_expiry, &QTimer::timeout, this, [this] { showFrame({}); });
	}

	QString id() const { return ChatUi::str(_entry, "id"); }

	QImage preview(const QString &name, const QString &kind) const {
		return (ChatUi::str(_entry, "name") == name && ChatUi::str(_entry, "kind") == kind
			&& _expiry.remainingTime() > 3200) ? _image : QImage();
	}

	void configure(const QJsonObject &entry) {
		if (_entry == entry) return;
		_entry = entry;
		const auto local = id() == u"!self";
		_screen = ChatUi::str(entry, "kind") == u"screen";
		_name = ChatUi::str(entry, "name").simplified();
		if (_screen) _name += tr(" · Screen");
		setObjectName("galleryTile_" + id());
		setAccessibleName(local ? _name : tr("Focus on %1").arg(_name));
		setToolTip(local ? QString() : tr("Focus on %1 for higher quality").arg(_name));
		setFocusPolicy(local ? Qt::NoFocus : Qt::StrongFocus);
		setCursor(local ? Qt::ArrowCursor : Qt::PointingHandCursor);
		showFrame({});
	}

	std::function<void(bool)> painted;
	bool isScreen() const { return _screen; }

	void showFrame(const QImage &image, bool remote = false) {
		_pendingPaint = remote && !image.isNull();
		_image = image;
		if (image.isNull()) _expiry.stop();
		else _expiry.start(4300);
		update();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		QPainter p(this);
		p.setRenderHint(QPainter::Antialiasing);
		p.setRenderHint(QPainter::SmoothPixmapTransform);
		QPainterPath clip;
		clip.addRoundedRect(QRectF(rect()).adjusted(1, 1, -1, -1), st::radius, st::radius);
		p.setClipPath(clip);
		p.fillRect(rect(), QColor(0x11273B));
		if (!_image.isNull()) {
			auto size = _image.size().scaled(this->size(), Qt::KeepAspectRatioByExpanding);
			if (_screen || size.width() > 1.35 * width() || size.height() > 1.35 * height()) {
				size = _image.size().scaled(this->size(), Qt::KeepAspectRatio);
			}
			auto area = QRect(QPoint(), size);
			area.moveCenter(rect().center());
			p.drawImage(area, _image);
			if (_pendingPaint && painted) painted(_screen);
			_pendingPaint = false;
		} else {
			p.setPen(QColor(0xB6D0E6));
			p.setFont(ChatUi::font(st::small));
			p.drawText(rect(), Qt::AlignCenter, tr("Waiting for video…"));
		}
		auto fade = QLinearGradient(0, height(), 0, height() - st::callCircle);
		fade.setColorAt(0., QColor(0, 0, 0, 170));
		fade.setColorAt(1., Qt::transparent);
		p.fillRect(rect(), fade);
		p.setFont(ChatUi::font(st::small, true));
		p.setPen(Qt::white);
		p.drawText(rect().adjusted(st::inset, 0, -st::inset, -st::gap),
			Qt::AlignLeft | Qt::AlignBottom,
			p.fontMetrics().elidedText(_name, Qt::ElideRight, width() - 2 * st::inset));
		if ((hasFocus() || underMouse()) && id() != u"!self") {
			p.setClipping(false);
			p.setPen(QPen(QColor(0x86CBFF), 2));
			p.drawPath(clip);
		}
	}

	void enterEvent(QEnterEvent *event) override { QAbstractButton::enterEvent(event); update(); }
	void leaveEvent(QEvent *event) override { QAbstractButton::leaveEvent(event); update(); }

private:
	QTimer _expiry;
	QJsonObject _entry;
	QString _name;
	QImage _image;
	bool _screen = false;
	bool _pendingPaint = false;
};
