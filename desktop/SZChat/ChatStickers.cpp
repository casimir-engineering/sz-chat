#include "ChatHide.h"
#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtGui/QContextMenuEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QMovie>
#include <QtGui/QPainter>
#include <QtGui/QScreen>
#include <QtWidgets/QApplication>
#include <QtWidgets/QMenu>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QWidgetAction>

using namespace ChatUi;

namespace {

constexpr auto kCell = 78;
constexpr auto kAcross = 5;
constexpr auto kLarge = 200;
constexpr auto kShown = 60; // More at once the library doesn’t take.
constexpr auto kPatience = 10 * 1000;

// A sticker as it is, moving if it can. It only moves while somebody can see it.
class StickerPicture : public QAbstractButton, public ChatHide::Personal {
public:
	StickerPicture(const QJsonObject &sticker, int side) : _path(str(sticker, "path")), _moving(flag(sticker, "moving")) {
		setFixedSize(side, side);
		const auto full = QSize(sticker[u"width"].toInt(), sticker[u"height"].toInt());
		const auto room = side - 2 * st::unit;
		_size = full.isEmpty() ? QSize(room, room) : full.scaled(room, room, Qt::KeepAspectRatio);
	}

	QRegion personal() const override {
		return rect();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		auto area = QRect(QPoint(), _size);
		area.moveCenter(rect().center());
		const auto dark = QColor(window()->property("surface").toString()).lightness() < 128;
		if (((!_path.isEmpty() && underMouse()) || hasFocus()) && focusPolicy() != Qt::NoFocus) {
			p.setPen(Qt::NoPen);
			p.setBrush(QColor(dark ? 255 : 0, dark ? 255 : 0, dark ? 255 : 0, 20));
			p.drawRoundedRect(rect(), st::gap, st::gap);
		}
		load();
		const auto frame = _movie ? _movie->currentPixmap() : QPixmap();
		const auto &shown = frame.isNull() ? _picture : frame;
		if (shown.isNull()) {
			p.setPen(Qt::NoPen);
			p.setBrush(QColor(dark ? 255 : 0, dark ? 255 : 0, dark ? 255 : 0, 16));
			p.drawRoundedRect(area, st::gap, st::gap);
			return;
		}
		// Dark letters would vanish on the dark page. A light edge keeps them readable.
		if (dark && shown.hasAlphaChannel()) {
			auto edge = shown;
			auto tint = QPainter(&edge);
			tint.setCompositionMode(QPainter::CompositionMode_SourceIn);
			tint.fillRect(edge.rect(), QColor(0xCFD8E0));
			tint.end();
			for (const auto by : { QPoint(-1, 0), QPoint(1, 0), QPoint(0, -1), QPoint(0, 1) }) p.drawPixmap(area.translated(by), edge);
		}
		p.drawPixmap(area, shown);
		if (_movie) _movie->setPaused(false);
	}

private:
	void load() {
		if (_loaded || _path.isEmpty()) return;
		_loaded = true;
		const auto sharp = devicePixelRatioF();
		_picture = ChatPreview::thumbnail(_path, (QSizeF(_size) * sharp).toSize());
		if (!_moving || !TelegramUi::motionEnabled()) return;
		_movie = ChatPreview::movie(_path, _size * sharp, this);
		if (!_movie) return;
		connect(_movie, &QMovie::frameChanged, this, [this] {
			_movie->setPaused(true);
			update();
		});
		_movie->start();
	}

	QString _path;
	bool _moving = false, _loaded = false;
	QSize _size;
	QPixmap _picture;
	QMovie *_movie = nullptr;

};

// A click beside a popup only closes it. One on “Undo” has to undo as well.
class StickerPanel final : public QFrame {
public:
	explicit StickerPanel(QWidget *parent) : QFrame(parent, Qt::Popup) {}

	std::function<bool(QPoint)> beside; // Whether the click there was for something.

protected:
	void mousePressEvent(QMouseEvent *event) override {
		const auto taken = event->button() == Qt::LeftButton && !rect().contains(event->position().toPoint())
			&& beside && beside(event->globalPosition().toPoint());
		if (!taken) return QFrame::mousePressEvent(event);
		setAttribute(Qt::WA_NoMouseReplay); // Or Qt sends it again, to what is there by then.
		close();
	}

};

class StickerCell final : public StickerPicture {
public:
	StickerCell(const QJsonObject &sticker, const QString &name) : StickerPicture(sticker, kCell), id(str(sticker, "id")), here(!str(sticker, "path").isEmpty()) {
		setObjectName(u"sticker-"_q + id);
		setAccessibleName(here ? name : QObject::tr("%1, not here yet").arg(name));
		setFocusPolicy(Qt::TabFocus);
		if (here) setCursor(Qt::PointingHandCursor);
	}

	const QString id;
	const bool here = false; // Otherwise its picture is still on another device.
	std::function<void(QPoint)> drag; // Where the pointer is among all of them.
	std::function<void()> dropped;
	std::function<void(QPoint)> options;

protected:
	void mousePressEvent(QMouseEvent *event) override {
		_from = event->position().toPoint();
		_dragging = false;
		QAbstractButton::mousePressEvent(event);
	}

	void mouseMoveEvent(QMouseEvent *event) override {
		const auto point = event->position().toPoint();
		if (!_dragging && drag && (event->buttons() & Qt::LeftButton)
			&& (point - _from).manhattanLength() >= QApplication::startDragDistance()) {
			_dragging = true;
			setDown(false);
			raise();
		}
		if (!_dragging) return QAbstractButton::mouseMoveEvent(event);
		move(mapToParent(point) - _from);
		drag(geometry().center());
	}

	void mouseReleaseEvent(QMouseEvent *event) override {
#ifdef Q_OS_WIN
		// The panel is a popup, and there Qt makes no contextMenuEvent of a right click.
		if (event->button() == Qt::RightButton) {
			if (options && rect().contains(event->position().toPoint())) options(event->globalPosition().toPoint());
			return;
		}
#endif
		if (!std::exchange(_dragging, false)) return QAbstractButton::mouseReleaseEvent(event);
		dropped();
	}

	void contextMenuEvent(QContextMenuEvent *event) override {
		if (options) options(event->reason() == QContextMenuEvent::Keyboard ? mapToGlobal(rect().center()) : event->globalPos());
	}

private:
	QPoint _from;
	bool _dragging = false;

};

// The first place in the panel: makes new ones.
class NewSticker final : public QAbstractButton {
public:
	NewSticker() {
		setObjectName(u"newSticker"_q);
		setAccessibleName(QObject::tr("New sticker"));
		setToolTip(accessibleName());
		setFocusPolicy(Qt::TabFocus);
		setCursor(Qt::PointingHandCursor);
		setFixedSize(kCell, kCell);
	}

private:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto dark = QColor(window()->property("surface").toString()).lightness() < 128;
		const auto shade = dark ? 255 : 0;
		p.setPen(Qt::NoPen);
		p.setBrush(QColor(shade, shade, shade, underMouse() || hasFocus() ? 34 : 18));
		p.drawRoundedRect(rect().adjusted(st::unit, st::unit, -st::unit, -st::unit), st::gap, st::gap);
		p.setPen(QPen(QColor(shade, shade, shade, 140), 2.5, Qt::SolidLine, Qt::RoundCap));
		const auto middle = QRectF(rect()).center();
		const auto arm = double(st::inset);
		p.drawLine(middle - QPointF(arm, 0), middle + QPointF(arm, 0));
		p.drawLine(middle - QPointF(0, arm), middle + QPointF(0, arm));
	}
	void enterEvent(QEnterEvent *) override { update(); }
	void leaveEvent(QEvent *) override { update(); }

};

// Rows of stickers. One that is dragged moves the others out of its way.
class StickerGrid final : public QWidget {
public:
	StickerGrid() {
		ChatHide::plain(this);
	}

	// What always stays in the first place.
	void setFirst(QWidget *first) {
		first->setParent(this);
		_first = 1;
		arrange();
	}

	void add(StickerCell *cell, std::function<void(int)> moved) {
		cell->setParent(this);
		_cells.append(cell);
		if (moved) {
			cell->drag = [=, this](QPoint point) {
				const auto column = std::clamp(point.x() / kCell, 0, kAcross - 1);
				const auto to = std::clamp(std::max(point.y(), 0) / kCell * kAcross + column - _first, 0, int(_cells.size()) - 1);
				const auto from = int(_cells.indexOf(cell));
				if (from == to) return;
				_cells.move(from, to);
				arrange(cell);
			};
			cell->dropped = [=, this] {
				arrange();
				moved(int(_cells.indexOf(cell)));
			};
		}
		arrange();
	}

private:
	void arrange(QWidget *except = nullptr) {
		for (auto i = 0; i < _cells.size(); ++i) {
			if (_cells[i] != except) _cells[i]->move((i + _first) % kAcross * kCell, (i + _first) / kAcross * kCell);
		}
		setFixedSize(kAcross * kCell, (int(_cells.size()) + _first + kAcross - 1) / kAcross * kCell);
	}

	int _first = 0;

	QList<StickerCell*> _cells;

};

}

// Whether the open chat takes stickers.
bool ChatWindow::State::canSticker() const {
	return stickers.supported && !id.isEmpty() && !channelChat() && (can("photo") || (linkedChat() && can("sticker")));
}

void ChatWindow::State::takeStickers(const QJsonObject &answer) {
	stickers.list = answer[u"stickers"].toArray();
	stickers.recent = answer[u"recent"].toArray();
	stickers.known = true;
	stickers.failed = false;
	if (stickers.redraw) stickers.redraw();
}

void ChatWindow::State::loadStickers() {
	if (!online || !stickers.supported) return;
	askQuietly(u"stickers"_q, {}, [this](bool ok, QJsonObject answer) {
		if (ok) return takeStickers(answer);
		stickers.failed = !stickers.known;
		if (stickers.redraw) stickers.redraw();
	});
}

void ChatWindow::State::changeStickers(const QString &command, const QJsonObject &fields, const QString &failed, std::function<void()> then) {
	askQuietly(command, fields, [=, this](bool ok, QJsonObject answer) {
		if (ok) {
			takeStickers(answer);
			if (then) then();
			return;
		}
		// The library says itself what is full.
		const auto words = str(answer, "code") == u"limit" ? str(answer, "message") : QString();
		notify(words.isEmpty() ? failed : words);
		loadStickers();
	});
}

void ChatWindow::State::addSticker(const QString &sticker, QDialog *over) {
	changeStickers(u"sticker_add"_q, {{ u"sticker_id"_q, sticker }}, tr("Couldn’t add the sticker. Try again."), [=, this, guard = QPointer<QDialog>(over)] {
		if (guard) ChatPreview::say(guard, tr("Added to your stickers"));
		else notify(tr("Added to your stickers"));
	});
}

void ChatWindow::State::removeSticker(const QString &sticker, QDialog *over) {
	auto index = 0;
	for (auto i = 0; i < stickers.list.size(); ++i) if (stickers.list[i][u"id"].toString() == sticker) index = i;
	const auto failed = tr("Couldn’t remove the sticker. Try again.");
	changeStickers(u"sticker_remove"_q, {{ u"sticker_id"_q, sticker }}, failed, [=, this, guard = QPointer<QDialog>(over)] {
		if (guard) ChatPreview::say(guard, tr("Removed from your stickers"));
		offer(tr("Removed from your stickers"), tr("Undo"), [=, this] {
			changeStickers(u"sticker_add"_q, {{ u"sticker_id"_q, sticker }, { u"index"_q, index }}, tr("Couldn’t undo. Try again."));
		});
	});
}

// By itself: what is being written, and what it answers, stays where it is.
void ChatWindow::State::sendSticker(const QString &sticker) {
	if (!canSticker()) return;
	const auto chat = grouped ? u"group:"_q + id : id;
	askQuietly(u"send_sticker"_q, {{ u"conversation_id"_q, chat }, { u"sticker_id"_q, sticker }, { u"client_token"_q, token() }},
		[=, this](bool ok, QJsonObject) {
			if (!ok) return notify(tr("Couldn’t send the sticker. Try again."));
			loadStickers();
			if (chat != (grouped ? u"group:"_q + id : id)) return;
			const auto bar = history->verticalScrollBar();
			if (flag(conversation, "has_later") || !highlighted.isEmpty()) jumpToMessage({});
			else bar->setValue(bar->maximum());
		});
}

void ChatWindow::State::stickerOptions(const QJsonObject &sticker, bool own, QWidget *over, QPoint point) {
	const auto key = str(sticker, "id");
	const auto menu = new QMenu(over);
	menu->setObjectName(u"stickerMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	menu->setProperty("surface", palette.surface.name());
	if (!str(sticker, "path").isEmpty()) {
		const auto large = new StickerPicture(sticker, kLarge);
		large->setFocusPolicy(Qt::NoFocus);
		large->setAttribute(Qt::WA_TransparentForMouseEvents);
		const auto line = new QWidgetAction(menu);
		line->setDefaultWidget(large);
		menu->addAction(line);
		menu->addAction(tr("Send"), this, [=, this] { sendSticker(key); });
	}
	const auto count = int(stickers.list.size());
	if (own && count > 1) {
		const auto places = menu->addMenu(tr("Move"));
		const auto place = [=, this](int index) {
			changeStickers(u"sticker_place"_q, {{ u"sticker_id"_q, key }, { u"index"_q, index }}, tr("Couldn’t move the sticker. Try again."));
		};
		places->addAction(tr("To the front"), this, [=] { place(0); });
		places->addAction(tr("To the end"), this, [=] { place(count - 1); });
	}
	menu->addAction(tr("Remove"), this, [=, this] { removeSticker(key); });
	menu->popup(point);
}

void ChatWindow::State::showStickers() {
	if (!canSticker()) return;
	loadStickers();
	const auto popup = ChatHide::plain(new StickerPanel(w));
	popup->beside = [this](QPoint point) {
		if (!noticeAction->isVisible() || !noticeAction->rect().contains(noticeAction->mapFromGlobal(point))) return false;
		QTimer::singleShot(0, noticeAction, [this] { noticeAction->click(); });
		return true;
	};
	popup->setObjectName(u"stickerPanel"_q);
	popup->setAccessibleName(tr("Stickers"));
	popup->setProperty("panel", true);
	popup->setProperty("surface", palette.surface.name());
	popup->setAttribute(Qt::WA_StyledBackground);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::gap, st::gap, st::unit, st::gap);
	const auto missing = label(tr("Missing stickers appear when another of your devices is online."), u"meta"_q, true);
	missing->setObjectName(u"missingStickers"_q);
	missing->hide();
	box->addWidget(missing);
	const auto scroll = new QScrollArea();
	scroll->setWidgetResizable(true);
	scroll->setFrameShape(QFrame::NoFrame);
	scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	const auto content = panel();
	const auto parts = new QVBoxLayout(content);
	parts->setContentsMargins(0, 0, 0, 0);
	parts->setSpacing(st::unit);
	scroll->setWidget(content);
	box->addWidget(scroll);
	popup->setFixedSize(kAcross * kCell + st::inset + st::unit, 4 * kCell + st::button);
	const auto guard = QPointer<QWidget>(popup);
	const auto cells = std::make_shared<QList<QPointer<StickerCell>>>();
	// Which ones are on the screen: on a network with a data limit only their pictures come.
	const auto look = new QTimer(popup);
	look->setSingleShot(true);
	connect(look, &QTimer::timeout, popup, [=, this, told = std::make_shared<std::optional<std::pair<int, QStringList>>>(), since = std::make_shared<QHash<QString, qint64>>()] {
		auto shown = QStringList();
		auto empty = QHash<QString, qint64>();
		const auto now = QDateTime::currentMSecsSinceEpoch();
		for (const auto &cell : *cells) {
			if (!cell || !scroll->viewport()->rect().intersects(QRect(cell->mapTo(scroll->viewport(), QPoint()), cell->size()))) continue;
			if (!shown.contains(cell->id) && shown.size() < kShown) shown.append(cell->id);
			if (!cell->here) empty.insert(cell->id, since->value(cell->id, now));
		}
		*since = empty;
		// The library forgets them when the connection drops.
		if (const auto tell = std::pair(stickers.connection, shown); *told != tell) {
			*told = tell;
			askQuietly(u"stickers_shown"_q, {{ u"sticker_ids"_q, QJsonArray::fromStringList(shown) }}, [](bool, QJsonObject) {});
		}
		if (empty.isEmpty()) return missing->hide();
		if (missing->isVisible()) return;
		const auto left = *std::ranges::min_element(empty) + kPatience - now;
		if (left > 0) look->start(int(left));
		else missing->show();
	});
	connect(scroll->verticalScrollBar(), &QScrollBar::valueChanged, look, [=] { look->start(200); });
	connect(qApp, &QGuiApplication::applicationStateChanged, popup, [=](Qt::ApplicationState state) {
		if (state != Qt::ApplicationActive) popup->close();
	});
	connect(popup, &QObject::destroyed, this, [this] {
		if (online) askQuietly(u"stickers_shown"_q, {{ u"sticker_ids"_q, QJsonArray() }}, [](bool, QJsonObject) {});
	});
	stickers.redraw = [=, this, drawn = std::make_shared<std::pair<QJsonArray, QJsonArray>>(), first = std::make_shared<bool>(true)] {
		if (!guard) return;
		if (!stickers.known) {
			if (!stickers.failed) return;
			clear(parts);
			parts->addStretch(1);
			parts->addWidget(label(tr("Couldn’t load your stickers."), u"meta"_q), 0, Qt::AlignCenter);
			const auto again = button(tr("Try again"), u"loadStickers"_q);
			connect(again, &QPushButton::clicked, popup, [this] { loadStickers(); });
			parts->addWidget(again, 0, Qt::AlignCenter);
			parts->addStretch(1);
			showAll(parts);
			return;
		}
		if (!std::exchange(*first, false) && drawn->first == stickers.list && drawn->second == stickers.recent) return look->start(200);
		*drawn = { stickers.list, stickers.recent };
		const auto position = scroll->verticalScrollBar()->value();
		cells->clear();
		clear(parts);
		auto recent = QJsonArray();
		for (const auto id : stickers.recent) {
			for (const auto sticker : stickers.list) if (sticker[u"id"] == id) recent.append(sticker);
		}
		const auto maker = [&] {
			const auto result = new NewSticker();
			connect(result, &QAbstractButton::clicked, popup, [=, this] {
				popup->close();
				// Once the panel is gone: the dialog waits here for an answer.
				QTimer::singleShot(0, this, [this] { chooseStickers(); });
			});
			return result;
		};
		const auto part = [&](const QString &title, const QJsonArray &some, bool own) {
			if (some.isEmpty()) return;
			parts->addWidget(label(title, u"meta"_q));
			const auto grid = new StickerGrid();
			if (stickers.makes && own == recent.isEmpty()) grid->setFirst(maker());
			for (auto i = 0; i < some.size(); ++i) {
				const auto sticker = some[i].toObject();
				const auto key = str(sticker, "id");
				const auto cell = new StickerCell(sticker, tr("Sticker %1 of %2").arg(i + 1).arg(some.size()));
				cells->append(cell);
				if (cell->here) connect(cell, &QAbstractButton::clicked, popup, [=, this] { sendSticker(key); });
				cell->options = [=, this](QPoint point) { stickerOptions(sticker, own, popup, point); };
				grid->add(cell, !own ? std::function<void(int)>() : [=, this](int index) {
					if (index == i) return;
					changeStickers(u"sticker_place"_q, {{ u"sticker_id"_q, key }, { u"index"_q, index }}, tr("Couldn’t move the sticker. Try again."));
				});
			}
			parts->addWidget(grid);
		};
		part(tr("Recent"), recent, false);
		part(tr("My stickers"), stickers.list, true);
		if (stickers.list.isEmpty()) {
			if (stickers.makes) {
				parts->addStretch(1);
				parts->addWidget(maker(), 0, Qt::AlignCenter);
			}
			const auto none = label(stickers.makes
				? tr("Make stickers from your photos and GIFs, or right-click a picture in a chat and choose “Add to stickers”. You’ll have them here on all your devices.")
				: tr("Right-click a sticker in a chat and choose “Add to stickers”. You’ll have it here on all your devices."), u"meta"_q, true);
			none->setObjectName(u"noStickers"_q);
			none->setAlignment(Qt::AlignCenter);
			none->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
			parts->addWidget(none, stickers.makes ? 0 : 1);
			if (stickers.makes) parts->addStretch(1);
		} else {
			parts->addStretch(1);
		}
		showAll(parts);
		parts->activate();
		scroll->verticalScrollBar()->setValue(position);
		look->start(200);
	};
	stickers.redraw();
	auto place = stickers.button->mapToGlobal(QPoint(stickers.button->width() - popup->width(), -popup->height() - st::gap));
	if (const auto screen = w->screen()) {
		const auto area = screen->availableGeometry();
		place.setX(std::clamp(place.x(), area.left(), std::max(area.left(), area.right() - popup->width())));
		place.setY(std::max(place.y(), area.top()));
	}
	popup->move(place);
	popup->show();
}
