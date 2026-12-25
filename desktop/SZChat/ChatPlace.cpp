#include "ChatScreen.h"
#include "ChatWindowState.h"

#include <QtGui/QPainter>
#include <QtWidgets/QAbstractButton>
#include <QtWidgets/QApplication>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

namespace {

constexpr auto kRound = 44;
constexpr auto kPages = 5; // Of earlier messages, to find the first new one.
constexpr auto kRest = 300; // Milliseconds without movement: the list is at rest.

bool incoming(const QJsonObject &item) {
	return str(item, "direction") == u"in";
}

// The way down to the newest message, with how many new ones are still below.
class Down final : public QAbstractButton {
public:
	Down(QWidget *parent, const Colors *colors) : QAbstractButton(parent), _colors(colors) {
		setObjectName(u"latest"_q);
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::NoFocus);
		setFixedSize(kRound + st::unit, kRound + st::inset);
		parent->installEventFilter(this);
		hide();
	}
	void setCount(int count) {
		const auto name = !count ? QObject::tr("Go to the newest message")
			: count == 1 ? QObject::tr("1 new message below") : QObject::tr("%1 new messages below").arg(count);
		setToolTip(name);
		setAccessibleName(name);
		_count = count;
		update();
	}

private:
	bool eventFilter(QObject *object, QEvent *event) override {
		if (object == parent() && event->type() == QEvent::Resize) place();
		return QAbstractButton::eventFilter(object, event);
	}
	void showEvent(QShowEvent *) override {
		place();
		raise();
	}
	void place() {
		const auto within = parentWidget()->size();
		move(within.width() - width() - st::margin, within.height() - height() - st::gap);
	}
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto disc = QRectF((width() - kRound) / 2., height() - kRound - 1, kRound, kRound).adjusted(1, 1, -1, -1);
		p.setPen(QPen(_colors->edge, 1));
		p.setBrush(underMouse() ? _colors->hover : _colors->surface);
		p.drawEllipse(disc);
		p.setPen(QPen(_colors->muted, 2, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
		p.setBrush(Qt::NoBrush);
		const auto c = disc.center();
		p.drawPolyline(QPolygonF{ { c.x() - 7, c.y() - 3 }, { c.x(), c.y() + 4 }, { c.x() + 7, c.y() - 3 } });
		if (!_count) return;
		const auto text = _count > 999 ? u"999+"_q : QString::number(_count);
		p.setFont(ChatUi::font(st::small, true));
		const auto high = 22., wide = std::max(high, p.fontMetrics().horizontalAdvance(text) + 12.);
		const auto badge = QRectF(c.x() - wide / 2, 0, wide, high);
		p.setPen(Qt::NoPen);
		p.setBrush(_colors->accent);
		p.drawRoundedRect(badge, high / 2, high / 2);
		p.setPen(TelegramUi::contrastText(_colors->accent));
		p.drawText(badge, Qt::AlignCenter, text);
	}

	const Colors *_colors;
	int _count = 0;

};

}

void ChatWindow::State::buildDown() {
	latest = new Down(wall, &palette);
	connect(latest, &QAbstractButton::clicked, this, [this] {
		if (flag(conversation, "has_later")) return jumpToMessage({});
		const auto bar = history->verticalScrollBar();
		bar->setValue(bar->maximum());
	});
	connect(history->verticalScrollBar(), &QScrollBar::valueChanged, this, &State::showDown);
	seen.timer.setSingleShot(true);
	connect(&seen.timer, &QTimer::timeout, this, &State::reportSeen);
	connect(history->verticalScrollBar(), &QScrollBar::valueChanged, this, &State::watchSeen);
}

// Whether the messages can be shown. Not yet if the first new one is further up than what is loaded.
bool ChatWindow::State::findNew() {
	const auto items = shownItems();
	if (fresh.unread <= 0 || !fresh.from.isEmpty() || items.isEmpty()) return true;
	auto left = fresh.unread;
	auto first = QString();
	for (auto i = items.size(); i-- > 0 && left > 0;) {
		const auto item = grouped ? groupItem(items.at(i).toObject()) : items.at(i).toObject();
		if (!incoming(item)) continue;
		first = itemKey(item);
		--left;
	}
	if (left > 0 && flag(conversation, "has_earlier") && fresh.pages < kPages) {
		if (fresh.loaded == items.size()) return false;
		fresh.loaded = items.size();
		++fresh.pages;
		const auto active = chatToken;
		send(u"load_earlier"_q, {{ u"subscription"_q, active }}, [=, this](bool ok, QJsonObject) {
			if (ok || chatToken != active) return;
			fresh.pages = kPages;
			refreshThread();
		});
		return false;
	}
	fresh.unread = 0;
	fresh.from = fresh.line = first;
	return true;
}

QWidget *ChatWindow::State::lineOf(const QString &key) const {
	for (auto i = 0; i < messages->count() && !key.isEmpty(); ++i) {
		const auto line = messages->itemAt(i)->widget();
		if (keysOf(line).contains(key)) return line;
	}
	return nullptr;
}

// What arrived while the person reads further up.
void ChatWindow::State::noteNew(bool atEnd) {
	const auto items = shownItems();
	const auto last = items.isEmpty() ? QString() : itemKey(items.last().toObject());
	if (!atEnd && fresh.from.isEmpty() && !fresh.last.isEmpty() && last != fresh.last) {
		auto after = false;
		for (const auto value : items) {
			const auto item = grouped ? groupItem(value.toObject()) : value.toObject();
			if (after && incoming(item)) {
				fresh.from = itemKey(item);
				break;
			}
			after |= itemKey(item) == fresh.last;
		}
	}
	fresh.last = last;
}

// Only so many of the newest messages are there at first. More come before the person gets to the top,
// and before new ones push out what they are reading.
void ChatWindow::State::loadAbove() {
	const auto items = shownItems();
	if (items.isEmpty() || fresh.opening || place.waiting || !flag(conversation, "has_earlier")) return;
	if (history->verticalScrollBar()->value() > history->viewport()->height()) return;
	auto first = QString();
	for (const auto value : items) {
		// The line with the day keeps its key wherever it goes.
		if (str(value.toObject(), "kind") == u"day") continue;
		first = itemKey(value.toObject());
		break;
	}
	if (first.isEmpty() || first == place.asked) return;
	place.asked = first;
	askQuietly(u"load_earlier"_q, {{ u"subscription"_q, chatToken }}, [](bool, QJsonObject) {});
}

// Every movement starts the wait anew, so only a list at rest counts.
void ChatWindow::State::watchSeen() {
	if (seen.supported) seen.timer.start(kRest);
}

// Tells which message is the newest on the screen, in a chat with a friend.
void ChatWindow::State::reportSeen() {
	const auto front = online && !id.isEmpty() && !grouped && !linkedChat() && !channelChat() && str(conversation, "conversation_id") == id
		&& pages->currentWidget() == thread && !layers->currentIndex() && thread->isVisible() && !w->isMinimized()
		&& w->isActiveWindow() && !ChatScreen::away() && !QApplication::activeModalWidget();
	if (!front || seen.chat != id) {
		seen.chat = front ? id : QString();
		seen.newest.clear();
		seen.told.clear();
	}
	if (!front) return;
	if (place.waiting || history->verticalScrollBar()->isSliderDown()) return watchSeen();
	const auto view = history->viewport();
	auto newest = QString();
	auto theirs = QSet<QString>();
	for (auto i = messages->count(); i-- > 0;) {
		const auto line = messages->itemAt(i)->widget();
		const auto key = line ? line->property("item").toString() : QString();
		if (key.isEmpty()) continue;
		// Half of it, or half a screen of a long one. A sliver at the edge isn’t read.
		const auto shown = QRect(line->mapTo(view, QPoint()), line->size()).intersected(view->rect()).height();
		if (shown <= 0 || 2 * shown < std::min(line->height(), view->height())) continue;
		const auto item = itemWith(key);
		const auto kind = str(item, "kind");
		if (kind != u"message" && kind != u"transfer") continue;
		if (newest.isEmpty()) newest = key;
		if (incoming(item)) for (const auto &each : keysOf(line)) theirs.insert(each);
	}
	if (newest.isEmpty() || (newest == seen.newest && seen.told.contains(theirs))) return;
	seen.newest = newest;
	seen.told = theirs;
	askQuietly(u"seen"_q, { { u"conversation_id"_q, id }, { u"item_id"_q, newest } }, [=, this, chat = id](bool ok, QJsonObject) {
		// Told again with the next movement.
		if (!ok && seen.chat == chat && seen.newest == newest) seen.newest.clear();
	});
}

void ChatWindow::State::showDown() {
	if (!latest || id.isEmpty()) return;
	const auto bar = history->verticalScrollBar();
	const auto later = flag(conversation, "has_later");
	const auto away = bar->maximum() - bar->value() > st::row;
	auto count = 0;
	if (!later && !away) {
		fresh.from.clear();
	} else if (!fresh.from.isEmpty()) {
		const auto end = bar->value() + history->viewport()->height();
		auto counting = !lineOf(fresh.from);
		for (auto i = 0; i < messages->count(); ++i) {
			const auto line = messages->itemAt(i)->widget();
			const auto key = line ? line->property("item").toString() : QString();
			if (key.isEmpty()) continue;
			const auto keys = keysOf(line);
			counting |= keys.contains(fresh.from);
			if (counting && line->y() + line->height() / 2 > end && line->property("incoming").toBool()) {
				count += int(keys.size() - std::max(qsizetype(), keys.indexOf(fresh.from)));
			}
		}
	}
	static_cast<Down*>(latest)->setCount(count);
	latest->setVisible(later || away);
	if (away) loadAbove();
}
