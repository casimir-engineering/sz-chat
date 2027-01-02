#include "ChatVoiceViews.h"
#include "ChatCard.h"
#include "ChatComing.h"
#include "ChatItems.h"
#include "ChatPlaces.h"
#include "ChatPreview.h"
#include "ChatWords.h"
#include "TelegramUi.h"

#include <QtCore/QSet>
#include <QtCore/QDir>
#include <QtCore/QJsonArray>
#include <QtCore/QElapsedTimer>
#include <QtCore/QPointer>
#include <QtCore/QRegularExpression>
#include <QtCore/QTextBoundaryFinder>
#include <QtCore/QUrl>
#include <QtGui/QClipboard>
#include <QtGui/QDesktopServices>
#include <QtGui/QMouseEvent>
#include <QtGui/QMovie>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtGui/QShortcut>
#include <QtGui/QTextLayout>
#include <QtWidgets/QApplication>
#include <QtWidgets/QDialog>
#include <QtWidgets/QGridLayout>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QMenu>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QWidgetAction>
#include <QtWidgets/QProgressBar>

#include <algorithm>
#include <optional>
#include <cmath>

namespace ChatUi {

QJsonObject groupItem(const QJsonObject &message) {
	auto result = message;
	const auto mine = flag(result, "outgoing");
	const auto state = str(result, "state");
	const auto status = !mine ? QString()
		: state == u"accepted_by_owner" ? QObject::tr("Accepted by creator")
		: state == u"delivered" ? QObject::tr("Delivered")
		: state == u"failed" ? QObject::tr("Failed")
		: state == u"queued" ? QObject::tr("Queued") : QString();
	const auto kind = str(result, "kind");
	if (kind != u"event" && kind != u"transfer") result.insert(u"kind"_q, u"message"_q);
	result.insert(u"direction"_q, mine ? u"out"_q : u"in"_q);
	// How far one’s own message is, but where the file is that somebody else sent.
	const auto file = kind == u"transfer" && !mine;
	if (file) result.insert(u"state"_q, str(result, "transfer_state"));
	result.insert(u"status_label"_q, file ? str(result, "transfer_label") : status);
	return result;
}

namespace {

QString statusWords(const QJsonObject &item) {
	if (flag(item, "read")) return QObject::tr("Read");
	const auto words = str(item, "status_label");
	return words.isEmpty() ? str(obj(item, "status"), "label") : words;
}

}

QString signOf(const QJsonObject &item) {
	if (str(item, "direction") != u"out") return {};
	const auto status = obj(item, "status");
	const auto state = status.isEmpty() ? str(item, "state") : str(status, "state");
	const auto sent = status.contains(u"sent"_q) ? status.value(u"sent"_q) : item.value(u"sent"_q);
	// One’s own file that was sent from another device, but can’t be fetched here, did arrive.
	if ((state == u"failed" && !sent.toBool()) || state == u"declined") return u"failed"_q;
	if (state == u"cancelled") return {};
	if (flag(item, "read")) return u"read"_q;
	if (state == u"delivered" || state == u"sent" || state == u"accepted_by_owner" || sent.toBool()) return u"sent"_q;
	return sent.isBool() || state == u"queued" || state == u"connecting" || state == u"sending" || state == u"offered"
		? u"waiting"_q : QString();
}

bool canGoAgain(const QJsonObject &item) {
	const auto offers = item[u"actions"].toArray();
	return signOf(item) == u"failed" && std::any_of(offers.begin(), offers.end(), [](const QJsonValue &offer) {
		return offer[u"action"].toString() == u"retry_item";
	});
}

QJsonObject editQuestion(const QJsonObject &item) {
	for (const auto value : item[u"actions"].toArray()) {
		if (value[u"action"].toString() == u"edit_message") return obj(value.toObject(), "confirm");
	}
	return {};
}

QString callWords(const QString &text) {
	static const auto form = QRegularExpression(u"^(语音通话|视频通话)Duration: (?:(\\d+):)?(\\d\\d):(\\d\\d)$"_q);
	const auto call = form.match(text);
	if (!call.hasMatch()) return {};
	const auto hours = call.captured(2).toInt(), minutes = call.captured(3).toInt();
	const auto length = hours && minutes ? QObject::tr("%1 h %2 min").arg(hours).arg(minutes) : hours ? QObject::tr("%1 h").arg(hours)
		: minutes ? QObject::tr("%1 min").arg(minutes) : QObject::tr("%1 s").arg(call.captured(4).toInt());
	return (call.captured(1) == u"语音通话" ? QObject::tr("Voice call, %1") : QObject::tr("Video call, %1")).arg(length);
}

int drawSign(QPainter &p, const QString &sign, const QRect &area, QColor ink) {
	if (sign.isEmpty()) return 0;
	if (sign == u"failed") {
		const auto side = 14;
		const auto disc = QRectF(area.right() + 1 - side, area.center().y() + .5 - side / 2., side, side);
		p.setPen(Qt::NoPen);
		p.setBrush(QColor(0xD94A4F));
		p.drawEllipse(disc);
		p.setPen(Qt::white);
		p.setFont(font(11, true));
		p.drawText(disc, Qt::AlignCenter, u"!"_q);
		return side;
	}
	const auto size = sign == u"read" ? QSize(17, 10) : sign == u"sent" ? QSize(12, 10) : QSize(11, 11);
	const auto name = sign == u"read" ? u"ticks"_q : sign == u"sent" ? u"tick"_q : u"waiting"_q;
	TelegramUi::icon(name, ink).paint(&p, QRect(QPoint(area.right() + 1 - size.width(),
		area.top() + (area.height() - size.height()) / 2), size));
	return size.width();
}

Quote quoted(const QJsonObject &item, bool whole) {
	auto result = Quote{ {}, {}, {}, str(item, str(item, "kind") == u"transfer" ? "caption" : "text") };
	const auto quote = obj(item, "quote");
	if (!quote.isEmpty()) {
		result.sender = str(quote, "sender");
		result.text = str(quote, "text");
		result.item = str(quote, "item_id");
	}
	// Its text is only the word for what is coming.
	if (const auto coming = obj(item, "coming"); !coming.isEmpty()) result.body = str(coming, "caption");
	auto end = result.body.indexOf(u"\n\n");
	if (end < 0 && str(item, "kind") == u"transfer") {
		// A photo or file can be an answer without words of its own.
		const auto lines = result.body.split(u'\n');
		if (std::all_of(lines.begin(), lines.end(), [](const QString &line) { return line.startsWith(u"> "); })) end = result.body.size();
	}
	if (result.body.startsWith(u"> ") && end > 0 && (whole || end < 512)) {
		if (quote.isEmpty()) result.text = result.body.left(end).replace(u"\n> "_q, u"\n"_q).mid(2);
		result.body = result.body.mid(end + 2);
	}
	return result;
}

QString voiceWords(const QJsonObject &item) {
	return str(obj(item, "transcript"), "text");
}

QString translated(const QJsonObject &item) {
	const auto state = obj(item, "translation");
	if (str(state, "state") != u"ready") return {};
	const auto body = quoted(item, true).body;
	return ChatWords::covering(body.isEmpty() ? voiceWords(item) : body, quoted({ { u"text"_q, str(state, "text") } }, true).body);
}

bool arriving(const QJsonObject &item) {
	const auto state = obj(item, "translation");
	return str(state, "state") == u"waiting" && flag(state, "new");
}

QString translatedQuote(const QJsonObject &item) {
	const auto state = obj(item, "translation");
	if (str(state, "state") != u"ready" || flag(state, "uncertain")) return {};
	return ChatWords::covering(quoted(item, true).text, quoted({ { u"text"_q, str(state, "text") } }, true).text);
}

bool isPicture(const QJsonObject &item) {
	if (flag(item, "sticker")) return true;
	const auto media = str(item, "media");
	if (!media.isEmpty()) return media == u"photo";
	const auto file = obj(item, "file");
	const auto kind = str(file, "extension");
	return ChatPreview::isPicture(kind.isEmpty() ? str(file, "name").section(u'.', -1) : kind);
}

bool canBeSticker(const QJsonObject &item) {
	if (filePath(item).isEmpty() || str(item, "media") == u"video") return false;
	return isPicture(item) || QFileInfo(filePath(item)).suffix().compare(u"gif"_q, Qt::CaseInsensitive) == 0;
}

QString filePath(const QJsonObject &item) {
	const auto path = str(obj(item, "file"), "path");
	if (!path.isEmpty()) return path;
	for (const auto value : item[u"actions"].toArray()) {
		const auto offer = value.toObject();
		const auto command = str(offer, "action");
		if (command == u"open_file" || command == u"show_file") return str(offer, "path");
	}
	return {};
}

QString plainText(const QJsonObject &item) {
	const auto body = quoted(item).body;
	if (!body.isEmpty()) return body;
	const auto coming = str(obj(item, "coming"), "kind");
	const auto media = coming.isEmpty() ? str(item, "media") : coming;
	if (media == u"sticker" || flag(item, "sticker")) return QObject::tr("Sticker");
	if (media == u"photo") return QObject::tr("Photo");
	if (media == u"video") return QObject::tr("Video");
	if (media == u"voice") return QObject::tr("Voice message");
	return str(obj(item, "file"), "name");
}

namespace {

// What the search compares, and where each letter of it stands in the text.
struct Folded {
	QString text;
	QList<int> places;
};

Folded folded(const QString &text) {
	auto result = Folded();
	for (auto i = 0; i < text.size(); ++i) {
		auto letter = text.at(i);
		if (letter.category() == QChar::Mark_NonSpacing) continue;
		for (auto tag = letter.decompositionTag(); tag == QChar::Canonical || tag == QChar::Wide || tag == QChar::Narrow;
				tag = letter.decompositionTag()) {
			const auto parts = letter.decomposition();
			// Korean syllables stay whole.
			if (parts.isEmpty() || letter.script() == QChar::Script_Hangul) break;
			letter = parts.at(0);
		}
		result.text.append(letter.toCaseFolded());
		result.places.append(i);
	}
	return result;
}

// Lies over the red mark of a message that wasn’t sent. A click opens the message’s menu.
class MarkButton final : public QAbstractButton {
public:
	MarkButton(QWidget *parent, std::function<void(QPoint)> open) : QAbstractButton(parent) {
		setObjectName(u"notSentMark"_q);
		setAccessibleName(QObject::tr("Not sent"));
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::TabFocus);
		QObject::connect(this, &QAbstractButton::clicked, this, [=, this] { open(mapToGlobal(QPoint(0, height()))); });
	}

protected:
	void paintEvent(QPaintEvent *) override {
		if (!hasFocus()) return;
		auto p = QPainter(this);
		p.setPen(palette().windowText().color());
		p.drawRect(rect().adjusted(0, 0, -1, -1));
	}

};

// The words about sending below a message. As wide as they are, up to `limit`.
class BelowText final : public QLabel {
public:
	BelowText(const QString &text, int limit, bool failed) : QLabel(text), _limit(limit) {
		setObjectName(u"belowText"_q);
		setTextFormat(Qt::PlainText);
		setProperty("kind", failed ? u"warning"_q : u"meta"_q);
		setWordWrap(true);
		auto policy = QSizePolicy(QSizePolicy::Maximum, QSizePolicy::Preferred);
		policy.setHeightForWidth(true);
		setSizePolicy(policy);
		setMinimumWidth(st::gap);
	}

	QSize sizeHint() const override {
		const auto width = std::min(_limit, QFontMetrics(ChatUi::font(st::small)).horizontalAdvance(text()) + st::unit);
		return { width, heightForWidth(width) };
	}

private:
	const int _limit;

};

void drawRetry(QPainter &p, const QRect &area, const QString &words, QColor ink) {
	const auto side = 16;
	p.setPen(ink);
	p.setFont(ChatUi::font(st::small, true));
	TelegramUi::icon(u"again"_q, ink).paint(&p, QRect(area.left(), area.center().y() + 1 - side / 2, side, side));
	p.drawText(area.adjusted(side + st::unit, 0, 0, 0), Qt::AlignLeft | Qt::AlignVCenter, words);
}

int retryWidth(const QString &words) {
	return 16 + st::unit + QFontMetrics(ChatUi::font(st::small, true)).horizontalAdvance(words) + 1;
}

class RetryButton final : public QPushButton {
public:
	explicit RetryButton(const QString &words) : _words(words) {
		setObjectName(u"retry_item"_q);
		setAccessibleName(words);
		setAutoDefault(false);
		setCursor(Qt::PointingHandCursor);
		setFixedSize(retryWidth(words) + 2 * st::gap, 32);
	}

protected:
	void paintEvent(QPaintEvent *event) override {
		QPushButton::paintEvent(event);
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		const auto dark = QColor(window()->property("surface").toString()).lightness() < 128;
		drawRetry(p, rect().adjusted(st::gap, 0, -st::gap, 0), _words, dark ? QColor(0xFF9F9F) : QColor(0xBA3D41));
	}

private:
	const QString _words;

};

// When it was sent, and at the end of it how far it got.
class TimeText final : public QLabel {
public:
	// Longer words than `widest` go on below, such as those of an app about why a message couldn’t be sent.
	// Those longer than `least` can do it too, once the window is smaller.
	TimeText(const QString &text, QString sign, int widest, int least) : QLabel(text), _sign(std::move(sign)) {
		setTextFormat(Qt::PlainText);
		setProperty("kind", u"time"_q);
		setAlignment(Qt::AlignLeft | Qt::AlignVCenter);
		setAttribute(Qt::WA_TransparentForMouseEvents);
		const auto natural = room(1 << 14);
		_long = natural.width() > std::min(widest, least);
		if (!_long) {
			setFixedSize(natural);
			return;
		}
		setWordWrap(true);
		setContentsMargins(0, 0, _sign.isEmpty() ? 0 : kSign, 0);
		_widest = widest;
	}

	bool isLong() const {
		return _long;
	}

	void setOpens(std::function<void(QPoint)> open) {
		setAttribute(Qt::WA_TransparentForMouseEvents, false);
		_mark = new MarkButton(this, std::move(open));
		_mark->setGeometry(width() - kSign - 2, 0, kSign + 2, height());
	}

	// What it takes where there is so much width.
	QSize room(int width) const {
		const auto metrics = QFontMetrics(ChatUi::font(st::small));
		const auto beside = _sign.isEmpty() ? 0 : kSign;
		const auto words = text().isEmpty() ? 0 : metrics.horizontalAdvance(text()) + st::unit;
		if (words + beside <= width) return { words + beside, metrics.height() };
		const auto area = QRect(0, 0, std::max(width - beside - st::unit, 1), 1 << 14);
		return { width, metrics.boundingRect(area, Qt::TextWordWrap, text()).height() };
	}

	QSize sizeHint() const override {
		return _long ? room(_widest) : size();
	}

	QSize minimumSizeHint() const override {
		return _long ? QSize(0, 0) : size();
	}

	int heightForWidth(int width) const override {
		return _long ? room(width).height() : height();
	}

protected:
	void paintEvent(QPaintEvent *event) override {
		QLabel::paintEvent(event);
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto line = QFontMetrics(ChatUi::font(st::small)).height();
		drawSign(p, _sign, QRect(0, height() - line, width(), line), palette().windowText().color());
	}

	void resizeEvent(QResizeEvent *event) override {
		QLabel::resizeEvent(event);
		if (_mark) _mark->setGeometry(width() - kSign - 2, 0, kSign + 2, height());
	}

private:
	MarkButton *_mark = nullptr;
	static constexpr auto kSign = 18;
	QString _sign;
	bool _long = false;
	int _widest = 0;

};

class MessageText final : public QLabel, public ChatHide::Personal {
public:
	explicit MessageText(QString raw, const QJsonArray &places = {}) : _raw(std::move(raw)), _words(ChatWords::read(_raw)) {
		findPlaces(places);
		setTextFormat(Qt::PlainText);
		setWordWrap(true);
		setMinimumWidth(st::gap);
		setMouseTracking(true);
		showWords();
	}

	// Whether something in it is hidden until the person wants to see it.
	bool covered() const {
		return _words.hidden() && !Uncovered.contains(_raw);
	}

	void uncover() {
		if (!covered()) return;
		Uncovered.insert(_raw);
		showWords();
		updateGeometry();
		update();
	}

	// Of the longest line and of the last one, if some words are wider than usual.
	std::optional<std::pair<int, int>> widths() const {
		if (_styles.isEmpty()) return {};
		auto area = QTextLayout();
		arrange(area, 1 << 16);
		auto result = std::pair(0, 0);
		for (auto i = 0; i < area.lineCount(); ++i) {
			result.second = int(std::ceil(area.lineAt(i).naturalTextWidth()));
			result.first = std::max(result.first, result.second);
		}
		return result;
	}

	// The one with a part chosen to be copied. Only one at a time has it.
	static inline QPointer<MessageText> Chosen;
	// What the person wanted to see, until the app is closed.
	static inline QSet<QString> Uncovered;

	QString chosen() const {
		return _arriving ? QString() : text().mid(std::min(_from, _to), std::abs(_to - _from));
	}

	PickedText picked() const {
		auto row = parentWidget();
		while (row && !row->property("item").isValid()) row = row->parentWidget();
		return { row ? row->property("item").toString() : QString(), text(), _from, _to, _dragging };
	}

	void choose(int from, int to, bool dragging = false) {
		_from = std::clamp(from, 0, int(text().size()));
		_to = std::clamp(to, 0, int(text().size()));
		_dragging = dragging;
		if (_from != _to && Chosen != this) {
			if (Chosen) Chosen->choose(0, 0);
			Chosen = this;
			qApp->installEventFilter(this);
			// Where no field has the keyboard. The message field asks by itself.
			_keys = new QShortcut(QKeySequence::Copy, this);
			_keys->setContext(Qt::WindowShortcut);
			connect(_keys, &QShortcut::activated, this, [] { copyPicked(); });
		} else if (_from == _to && Chosen == this) {
			Chosen = nullptr;
			qApp->removeEventFilter(this);
			delete _keys;
		}
		update();
	}

	QRegion personal() const override {
		return rect();
	}

	int heightForWidth(int width) const override {
		if (width <= 0) return fontMetrics().height();
		auto area = QTextLayout();
		const auto high = arrange(area, width) + st::line;
		if (!_time || !area.lineCount()) return high;
		const auto last = area.lineAt(area.lineCount() - 1);
		const auto time = _time->room(width);
		const auto beside = !area.text().isRightToLeft() && last.naturalTextWidth() + st::gap + time.width() <= width;
		return beside ? high : high + time.height();
	}

	// Stands behind the last word, or below it where there is no room.
	void setTime(TimeText *time) {
		_time = time;
		time->setParent(this);
		setProperty("time", st::gap + time->sizeHint().width());
		updateGeometry();
	}

	// Gray lines in place of the words, as long as they are.
	void setArriving() {
		_arriving = true;
		_links.clear();
		_places.clear();
		setAccessibleName(QObject::tr("New message"));
	}

	void setTerms(const QStringList &terms) {
		auto found = QList<QPair<int, int>>();
		const auto here = _arriving || terms.isEmpty() ? Folded() : folded(text());
		for (const auto &term : terms) {
			const auto before = found.size();
			for (auto at = here.text.indexOf(term); at >= 0; at = here.text.indexOf(term, at + term.size())) {
				const auto from = here.places.at(at);
				found.append({ from, here.places.at(at + term.size() - 1) + 1 - from });
			}
			if (found.size() > before) continue;
			found.clear();
			break;
		}
		if (_found == found) return;
		_found = found;
		update();
	}

	std::optional<ChatPlaces::Place> addressAt(QPoint point) const {
		if (_places.isEmpty()) return {};
		const auto at = letterAt(point);
		for (const auto &one : _places) {
			if (at >= one.start && at < one.start + one.length && !coveredIn(one.start, one.length)) return one;
		}
		return {};
	}

	QUrl linkAt(QPoint point) const {
		if (_links.isEmpty()) return {};
		const auto at = letterAt(point);
		for (const auto &link : _links) {
			if (at >= link.start && at < link.start + link.length) return link.address;
		}
		return {};
	}

protected:
	// A click elsewhere ends it, but not one in the menu that copies.
	bool eventFilter(QObject *object, QEvent *event) override {
		if (event->type() == QEvent::MouseButtonPress && object->isWidgetType()) {
			const auto widget = static_cast<QWidget*>(object);
			const auto left = static_cast<QMouseEvent*>(event)->button() == Qt::LeftButton;
			if (left && widget != this && !isAncestorOf(widget) && !qobject_cast<QMenu*>(widget)) choose(0, 0);
		}
		return QLabel::eventFilter(object, event);
	}

	void resizeEvent(QResizeEvent *event) override {
		QLabel::resizeEvent(event);
		if (!_time) return;
		if (_time->isLong()) _time->resize(_time->room(width()));
		_time->move(width() - _time->width(), height() - _time->height());
	}

	void paintEvent(QPaintEvent *) override {
		auto painter = QPainter(this);
		const auto ink = palette().windowText().color();
		painter.setPen(ink);
		auto area = QTextLayout();
		auto formats = QList<QTextLayout::FormatRange>();
		const auto drawLink = [&](int start, int length) {
			auto format = QTextCharFormat();
			format.setForeground(QColor(ink.lightness() > 140 ? 0x8CC8FF : 0x156BA4));
			format.setFontUnderline(true);
			formats.append({ start, length, format });
		};
		for (const auto &link : _links) drawLink(link.start, link.length);
		for (const auto &place : _places) if (!coveredIn(place.start, place.length)) drawLink(place.start, place.length);
		for (const auto &[from, length] : _found) {
			auto format = QTextCharFormat();
			auto wash = QColor(ink.lightness() > 140 ? 0x6AB3F3 : 0x156BA4);
			wash.setAlpha(90);
			format.setBackground(wash);
			formats.append({ from, length, format });
		}
		if (covered()) {
			for (const auto &one : _words.marks) {
				if (one.mark != ChatWords::Mark::Hidden) continue;
				auto format = QTextCharFormat();
				format.setForeground(Qt::transparent);
				formats.append({ one.start, one.end - one.start, format });
			}
		}
		for (const auto &one : _words.marks) {
			if (one.mark != ChatWords::Mark::Code && one.mark != ChatWords::Mark::Block) continue;
			auto format = QTextCharFormat();
			auto wash = ink;
			wash.setAlpha(26);
			format.setBackground(wash);
			formats.prepend({ one.start, one.end - one.start, format });
		}
		arrange(area, width(), formats);
		if (_arriving) {
			painter.setRenderHint(QPainter::Antialiasing);
			for (auto i = 0; i < area.lineCount(); ++i) {
				const auto line = area.lineAt(i).naturalTextRect();
				const auto high = line.height() * .55;
				auto shape = QPainterPath();
				shape.addRoundedRect(QRectF(line.x(), line.center().y() - high / 2, line.width(), high), high / 2, high / 2);
				painter.setClipPath(shape);
				drawEmpty(painter, line, true);
			}
			drawAgain(this);
			return;
		}
		auto marked = QList<QTextLayout::FormatRange>();
		if (_from != _to) {
			auto format = QTextCharFormat();
			auto wash = QColor(ink.lightness() > 140 ? 0x8CC8FF : 0x3390EC);
			wash.setAlpha(100);
			format.setBackground(wash);
			marked.append({ std::min(_from, _to), std::abs(_to - _from), format });
		}
		area.draw(&painter, {}, marked);
		if (covered()) drawCovered(painter, area, ink);
	}

	void mouseMoveEvent(QMouseEvent *event) override {
		if (_arriving) return event->ignore();
		if (!(event->buttons() & Qt::LeftButton)) _dragging = false;
		if (_dragging) {
			const auto at = placeAt(event->pos());
			// A hand that shakes a little still clicks.
			const auto far = (event->pos() - _downAt).manhattanLength() >= QApplication::startDragDistance();
			if (_from != _to || (far && at != _from)) {
				_pressed.clear();
				choose(_from, at, true);
			}
			return;
		}
		setCursor(opensAt(event->pos()).isEmpty() && !hiddenAt(event->pos()) ? Qt::IBeamCursor : Qt::PointingHandCursor);
		event->ignore();
	}

	void mousePressEvent(QMouseEvent *event) override {
		if (_arriving || event->button() != Qt::LeftButton) return event->ignore();
		if (_sinceWord.isValid() && _sinceWord.elapsed() < QApplication::doubleClickInterval()
			&& (event->pos() - _wordAt).manhattanLength() < QApplication::startDragDistance()) {
			// The third click in a row takes the whole message.
			_sinceWord.invalidate();
			return choose(0, int(text().size()));
		}
		_pressed = opensAt(event->pos());
		_uncovers = hiddenAt(event->pos());
		_downAt = event->pos();
		const auto at = placeAt(event->pos());
		choose(event->modifiers() & Qt::ShiftModifier && Chosen == this ? _from : at, at, true);
	}

	void mouseDoubleClickEvent(QMouseEvent *event) override {
		if (_arriving || event->button() != Qt::LeftButton) return event->ignore();
		const auto words = text();
		const auto at = placeAt(event->pos(), QTextLine::CursorOnCharacter);
		auto finder = QTextBoundaryFinder(QTextBoundaryFinder::Word, words);
		finder.setPosition(at);
		const auto from = finder.isAtBoundary() && at < words.size() ? at : int(finder.toPreviousBoundary());
		finder.setPosition(from);
		const auto to = int(finder.toNextBoundary());
		if (from >= 0 && to > from) choose(from, to);
		_pressed.clear();
		_sinceWord.start();
		_wordAt = event->pos();
	}

	void mouseReleaseEvent(QMouseEvent *event) override {
		if (event->button() != Qt::LeftButton) return event->ignore();
		_dragging = false;
		const auto pressed = std::exchange(_pressed, {});
		if (std::exchange(_uncovers, false) && _from == _to && hiddenAt(event->pos())) return uncover();
		if (!pressed.isEmpty() && opensAt(event->pos()) == pressed) QDesktopServices::openUrl(pressed);
	}

private:
	// What a click there opens.
	QUrl opensAt(QPoint point) const {
		if (const auto link = linkAt(point); !link.isEmpty()) return link;
		const auto place = addressAt(point);
		return place ? place->map : QUrl();
	}

	// Not in a link, and not in code.
	void findPlaces(const QJsonArray &places) {
		if (places.isEmpty()) return;
		_places = ChatPlaces::in(_words.text, places);
		_places.removeIf([&](const ChatPlaces::Place &place) {
			const auto meets = [&](int from, int to) { return from < place.start + place.length && place.start < to; };
			return std::any_of(_words.links.begin(), _words.links.end(), [&](const ChatWords::Link &link) { return meets(link.start, link.start + link.length); })
				|| std::any_of(_words.marks.begin(), _words.marks.end(), [&](const ChatWords::Marked &one) {
					return (one.mark == ChatWords::Mark::Code || one.mark == ChatWords::Mark::Block) && meets(one.start, one.end);
				});
		});
	}

	// Whether some of it is hidden until the person wants to see it.
	bool coveredIn(int start, int length) const {
		return covered() && std::any_of(_words.marks.begin(), _words.marks.end(), [&](const ChatWords::Marked &one) {
			return one.mark == ChatWords::Mark::Hidden && one.start < start + length && start < one.end;
		});
	}

	// Between which letters the pointer is. Above the words is their start, below them their end.
	int placeAt(QPoint point, QTextLine::CursorPosition how = QTextLine::CursorBetweenCharacters) const {
		auto area = QTextLayout();
		const auto high = arrange(area, width());
		if (point.y() < 0) return 0;
		for (auto i = 0; i < area.lineCount(); ++i) {
			const auto line = area.lineAt(i);
			const auto below = i + 1 < area.lineCount() ? area.lineAt(i + 1).y() : qreal(high);
			if (point.y() < below) return line.xToCursor(point.x(), how);
		}
		return int(text().size());
	}

	// The one under the pointer, or -1.
	int letterAt(QPoint point) const {
		auto area = QTextLayout();
		arrange(area, width());
		for (auto i = 0; i < area.lineCount(); ++i) {
			const auto line = area.lineAt(i);
			if (line.naturalTextRect().contains(point)) return line.xToCursor(point.x(), QTextLine::CursorOnCharacter);
		}
		return -1;
	}

	bool hiddenAt(QPoint point) const {
		if (_arriving || !covered()) return false;
		const auto at = letterAt(point);
		return std::any_of(_words.marks.begin(), _words.marks.end(), [&](const ChatWords::Marked &one) {
			return one.mark == ChatWords::Mark::Hidden && at >= one.start && at < one.end;
		});
	}

	// What is still hidden isn't in the label at all, so nothing can read it out or copy it.
	void showWords() {
		const auto closed = covered();
		setText(closed ? _words.masked() : _words.text);
		setAccessibleName(closed ? ChatWords::spoken(text()) : QString());
		_links = _words.links;
		if (closed) _links.removeIf([&](const ChatWords::Link &link) { return coveredIn(link.start, link.length); });
		_styles.clear();
		// So many would make every drawing slow.
		if (_words.marks.size() > 1000) return;
		for (const auto &one : _words.marks) {
			if (one.mark == ChatWords::Mark::Hidden) continue;
			_styles.append({ one.start, one.end - one.start, wordsFormat(one.mark) });
		}
	}

	int arrange(QTextLayout &area, int width, const QList<QTextLayout::FormatRange> &colors = {}) const {
		auto body = text();
		body.replace(u'\n', QChar::LineSeparator);
		area.setText(body);
		area.setFont(font());
		area.setFormats(_styles + colors);
		auto option = QTextOption();
		option.setWrapMode(QTextOption::WrapAtWordBoundaryOrAnywhere);
		option.setTextDirection(body.isRightToLeft() ? Qt::RightToLeft : Qt::LeftToRight);
		area.setTextOption(option);
		area.beginLayout();
		auto y = 0.;
		for (auto line = area.createLine(); line.isValid(); line = area.createLine()) {
			line.setLineWidth(width);
			line.setPosition({ 0, y });
			y += std::max(line.height(), qreal(fontMetrics().height()));
		}
		area.endLayout();
		return int(std::ceil(y));
	}

	const QString _raw; // With the signs.
	const ChatWords::Words _words;
	QList<QTextLayout::FormatRange> _styles;
	QList<ChatWords::Link> _links;
	QList<ChatPlaces::Place> _places;
	QList<QPair<int, int>> _found; // Where the words somebody searches for stand.
	QUrl _pressed;
	bool _uncovers = false;
	int _from = 0, _to = 0; // Chosen to be copied, in the direction of the mouse.
	bool _dragging = false;
	QElapsedTimer _sinceWord;
	QPoint _wordAt, _downAt;
	QPointer<QShortcut> _keys;
	TimeText *_time = nullptr;
	bool _arriving = false;

};

// The message that is being answered: a bar in front, who wrote it and up to three lines.
class QuoteBox final : public QAbstractButton, public ChatHide::Personal {
public:
	QuoteBox(Quote quote, bool opens) : _quote(std::move(quote)) {
		setObjectName(u"quote"_q);
		_quote.text = ChatWords::preview(_quote.text);
		setAccessibleName(QObject::tr("In reply to %1").arg((_quote.sender + u" "_q + ChatWords::spoken(_quote.text)).trimmed()));
		setFocusPolicy(opens ? Qt::TabFocus : Qt::NoFocus);
		setAttribute(Qt::WA_TransparentForMouseEvents, !opens);
		if (opens) setCursor(Qt::PointingHandCursor);
		const auto lines = std::clamp(int(_quote.text.count(u'\n')) + 1, 1, 3);
		setFixedHeight((lines + (_quote.sender.isEmpty() ? 0 : 1)) * QFontMetrics(ChatUi::font(st::small)).lineSpacing() + st::gap);
	}

	QSize sizeHint() const override {
		auto width = QFontMetrics(ChatUi::font(st::small, true)).horizontalAdvance(_quote.sender);
		for (const auto &line : _quote.text.split(u'\n')) {
			width = std::max(width, QFontMetrics(ChatUi::font(st::small)).horizontalAdvance(line));
		}
		return { width + st::inset + st::unit, height() };
	}

	QRegion personal() const override {
		return rect();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto ink = palette().windowText().color();
		const auto dark = ink.lightness() > 140;
		const auto accent = QColor(dark ? 0x6AB3F3 : 0x156BA4);
		auto wash = accent;
		wash.setAlpha(30);
		auto shape = QPainterPath();
		shape.addRoundedRect(rect(), st::unit, st::unit);
		p.setClipPath(shape);
		p.fillRect(rect(), wash);
		p.fillRect(QRect(0, 0, st::unit - st::line, height()), accent);
		auto line = QRect(st::gap + st::unit, st::unit, width() - st::inset - st::unit,
			QFontMetrics(ChatUi::font(st::small)).lineSpacing());
		if (!_quote.sender.isEmpty()) {
			p.setFont(ChatUi::font(st::small, true));
			p.setPen(accent);
			p.drawText(line, Qt::AlignVCenter, p.fontMetrics().elidedText(legible(_quote.sender), Qt::ElideRight, line.width()));
			line.translate(0, line.height());
		}
		p.setFont(ChatUi::font(st::small));
		p.setPen(ink);
		const auto lines = _quote.text.split(u'\n');
		for (auto i = 0; i < std::min(int(lines.size()), 3); ++i) {
			const auto last = i == 2 && lines.size() > 3;
			drawLine(p, line, p.fontMetrics().elidedText(last ? lines[i] + u" …"_q : lines[i],
				Qt::ElideRight, line.width()));
			line.translate(0, line.height());
		}
	}

private:
	Quote _quote;

};

class PictureBox final : public QAbstractButton, public ChatHide::Personal {
public:
	PictureBox(QPixmap picture, QSize size, const QString &name, bool clear, bool sticker,
		Place place = {}, bool play = false, const QString &about = {}, const QString &small = {})
	: _picture(std::move(picture)), _clear(clear), _sticker(sticker), _place(std::move(place)), _play(play), _about(about), _small(small) {
		setObjectName(u"messagePicture"_q);
		setAccessibleName(name);
		setFixedSize(size);
		if (_place.state != Place::State::Here && _place.offer.isEmpty() && _small.isEmpty()) return;
		setCursor(cornerCancel() ? Qt::ArrowCursor : Qt::PointingHandCursor);
		setFocusPolicy(Qt::TabFocus);
		if (cornerCancel()) {
			setMouseTracking(true);
			setAccessibleDescription(str(_place.offer, "label"));
		}
	}

	[[nodiscard]] bool here() const {
		return _place.state == Place::State::Here;
	}

	// The small copy, while the picture itself isn’t here.
	[[nodiscard]] QString small() const {
		return _small;
	}

	// One of several in a frame, which it fills.
	void setTile(QSize size) {
		_tile = true;
		setFixedSize(size);
	}

	void setPicking(bool picked) {
		_picking = true;
		_picked = picked;
		setAccessibleDescription(QString());
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::TabFocus);
		setCheckable(true);
		setChecked(picked);
	}

	QJsonObject take() {
		const auto result = takeOffer(_place);
		update();
		return result;
	}

	QRegion personal() const override {
		return rect();
	}

protected:
	bool hitButton(const QPoint &point) const override {
		return cornerCancel() ? signRect().contains(point) : QAbstractButton::hitButton(point);
	}

	void mouseMoveEvent(QMouseEvent *event) override {
		if (cornerCancel()) {
			setCursor(signRect().contains(event->position()) ? Qt::PointingHandCursor : Qt::ArrowCursor);
		}
		QAbstractButton::mouseMoveEvent(event);
	}

	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		const auto empty = _picture.isNull();
		// Keep the corners of visible sticker artwork while the original is receiving.
		const auto squareArtwork = _sticker && !empty && _place.state == Place::State::Busy;
		auto shape = QPainterPath();
		shape.addRoundedRect(rect(), _tile ? st::unit : st::gap, _tile ? st::unit : st::gap);
		if (!squareArtwork) p.setClipPath(shape);
		// Dark parts of a transparent picture would vanish in the dark theme.
		if (_clear && QColor(window()->property("surface").toString()).lightness() < 128) p.fillRect(rect(), QColor(0xCFD8E0));
		const auto comes = empty && _place.state != Place::State::Here && _place.state != Place::State::Failed;
		if (empty) drawEmpty(p, rect(), comes);
		else if (_tile) p.drawPixmap(rect(), _picture, middle());
		else p.drawPixmap(rect(), _picture);
		if (squareArtwork) p.setClipPath(shape);
		const auto sign = signRect();
		if (cornerSign() && sign.width() < kCornerSide) {
			// Keep the whole symbol within a narrow sticker or album tile.
			p.save();
			p.translate(sign.topLeft());
			const auto scale = sign.width() / kCornerSide;
			p.scale(scale, scale);
			drawSignOf(p, QRectF(0, 0, kCornerSide, kCornerSide), _place, _play);
			p.restore();
		} else {
			drawSignOf(p, sign, _place, _play);
		}
		p.setFont(ChatUi::font(st::small));
		if (_place.state == Place::State::Failed) {
			const auto retry = str(_place.offer, "label");
			const auto wide = retryWidth(retry) + 2 * st::gap;
			if (retry.isEmpty()) {
				drawWords(p, _place.label, Qt::AlignCenter);
			} else if (wide > width() || height() < 80) {
				drawWords(p, _place.label + u'\n' + retry, Qt::AlignCenter);
			} else {
				drawWords(p, _place.label, Qt::AlignCenter, 40);
				const auto pill = QRect((width() - wide) / 2, height() / 2 + 2, wide, 32);
				p.setPen(Qt::NoPen);
				p.setBrush(QColor(0, 0, 0, 150));
				p.drawRoundedRect(pill, 16, 16);
				drawRetry(p, pill.adjusted(st::gap, 0, -st::gap, 0), retry, Qt::white);
			}
		} else if (!_about.isEmpty()) {
			drawWords(p, _about, Qt::AlignLeft | Qt::AlignTop);
		}
		if (_picking) {
			if (_picked) p.fillRect(rect(), QColor(0, 0, 0, 90));
			const auto mark = QRectF(width() - 26, 6, 20, 20);
			p.setPen(QPen(Qt::white, 2));
			p.setBrush(_picked ? palette().color(QPalette::Highlight) : QColor(0, 0, 0, 60));
			p.drawEllipse(mark);
			if (_picked) TelegramUi::icon(u"tick"_q, Qt::white).paint(&p, mark.adjusted(4, 5, -4, -5).toRect());
		}
		if (comes || (_place.state == Place::State::Busy && _place.done < 0)) drawAgain(this);
	}

private:
	static constexpr auto kCornerSide = 38;

	[[nodiscard]] bool cornerSign() const {
		return !_picture.isNull() && _place.state == Place::State::Busy;
	}

	[[nodiscard]] bool cornerCancel() const {
		return !_picking && cornerSign() && str(_place.offer, "action") == u"cancel_transfer";
	}

	[[nodiscard]] QRectF signRect() const {
		const auto shortest = std::min(width(), height());
		if (cornerSign()) {
			// Keep decoded pixels readable while the original is still being received.
			const auto longest = std::max(width(), height());
			const auto side = std::min({ kCornerSide, shortest, std::max(1, (longest - 1) / 2) });
			const auto inset = std::min({ 5, (shortest - side) / 2, std::max(0, (longest - 2 * side) / 2) });
			const auto left = layoutDirection() == Qt::RightToLeft ? inset : width() - side - inset;
			return QRectF(left, height() - side - inset, side, side);
		}
		const auto side = std::min(48, shortest);
		return QRectF(rect().center() + QPointF(1 - side, 1 - side) / 2, QSizeF(side, side));
	}

	// As much of the picture as fits this shape.
	QRect middle() const {
		auto part = QSizeF(size()).scaled(_picture.size(), Qt::KeepAspectRatio).toSize();
		return QRect(QPoint((_picture.width() - part.width()) / 2, (_picture.height() - part.height()) / 2), part);
	}

	// On a dark ground, so that they can be read on every picture.
	void drawWords(QPainter &p, const QString &words, Qt::Alignment where, int above = 0) {
		const auto room = rect().adjusted(st::gap, st::gap, -st::gap, -st::gap - above);
		const auto flags = int(where) | Qt::TextWordWrap;
		const auto text = p.boundingRect(room.adjusted(st::unit, 0, -st::unit, 0), flags, words);
		p.setPen(Qt::NoPen);
		p.setBrush(QColor(0, 0, 0, 120));
		p.drawRoundedRect(text.adjusted(-st::unit - 2, -2, st::unit + 2, 2), 9, 9);
		p.setPen(Qt::white);
		p.drawText(text, flags, words);
	}

	QPixmap _picture;
	bool _clear = false, _sticker = false;
	Place _place;
	bool _play = false;
	QString _about, _small;
	bool _tile = false, _picking = false, _picked = false;

};

// Small, without a bubble, and moving if it can.
class StickerBox final : public QWidget, public ChatHide::Personal {
public:
	StickerBox(QPixmap picture, QSize size, const QString &path) : _picture(std::move(picture)) {
		setObjectName(u"messageSticker"_q);
		setAccessibleName(QObject::tr("Sticker"));
		setFixedSize(size);
		_movie = TelegramUi::motionEnabled() ? ChatPreview::movie(path, size * qApp->devicePixelRatio(), this) : nullptr;
		if (!_movie) return;
		// The next picture waits until this one was painted, so nothing runs while nobody can see it.
		QObject::connect(_movie, &QMovie::frameChanged, this, [this] {
			_movie->setPaused(true);
			update();
		});
		_movie->start();
	}

	QRegion personal() const override {
		return rect();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::SmoothPixmapTransform);
		const auto frame = _movie ? _movie->currentPixmap() : QPixmap();
		const auto &shown = frame.isNull() ? _picture : frame;
		// Dark letters would vanish on the dark page. A light edge keeps them readable.
		if (shown.hasAlphaChannel() && QColor(window()->property("surface").toString()).lightness() < 128) {
			auto edge = shown;
			auto tint = QPainter(&edge);
			tint.setCompositionMode(QPainter::CompositionMode_SourceIn);
			tint.fillRect(edge.rect(), QColor(0xCFD8E0));
			tint.end();
			for (const auto by : { QPoint(-1, -1), QPoint(0, -1), QPoint(1, -1), QPoint(-1, 0),
				QPoint(1, 0), QPoint(-1, 1), QPoint(0, 1), QPoint(1, 1) }) p.drawPixmap(rect().translated(by), edge);
		}
		p.drawPixmap(rect(), shown);
		if (_movie) _movie->setPaused(false);
	}

private:
	QPixmap _picture;
	QMovie *_movie = nullptr;

};

// Each emoji of a message that is nothing else, as a person counts them: a flag, a family or a skin tone is one. Empty if
// there are words, or more than Telegram shows large.
QStringList fewEmoji(const QString &text) {
	constexpr auto kMost = 3;
	constexpr auto kLongest = 64; // Of one, a family with skin tones is about 30.
	if (text.isEmpty() || text.size() > kMost * kLongest) return {};
	static const auto one = QRegularExpression(u"\\G\\s*("
		"[\\x{1F1E6}-\\x{1F1FF}]{2}"
		"|[0-9#*]\\x{FE0F}?\\x{20E3}"
		"|(?![0-9#*\\x{A9}\\x{AE}\\x{2122}\\x{1F1E6}-\\x{1F1FF}])\\p{Emoji}\\x{FE0F}?[\\x{1F3FB}-\\x{1F3FF}]?[\\x{E0020}-\\x{E007F}]*"
			"(?:\\x{200D}\\p{Emoji}\\x{FE0F}?[\\x{1F3FB}-\\x{1F3FF}]?)*"
		")\\s*"_q);
	auto result = QStringList();
	auto at = 0;
	for (auto all = one.globalMatch(text); all.hasNext();) {
		const auto match = all.next();
		if (result.size() == kMost) return {};
		// A plain heart is a drawing in one color in some fonts.
		const auto sign = match.captured(1);
		result.append(sign.size() == 1 ? sign + QChar(0xFE0F) : sign);
		at = match.capturedEnd();
	}
	return at == text.size() ? result : QStringList();
}

bool canChoose(const Bubble &options, const QString &emoji) {
	return !options.reactionChoices.isArray() || options.reactionChoices.toArray().contains(emoji);
}

void reactionMenu(QMenu *menu, const Bubble &options, const QJsonArray &reactions) {
	const auto local = options.localReactions;
	auto mine = QString();
	for (const auto entry : reactions) {
		const auto one = entry.toObject();
		if (flag(one, "mine") && flag(one, "local") == local) mine = str(one, "emoji");
	}
	const auto restricted = options.reactionChoices.isArray();
	auto choices = QStringList();
	if (restricted) {
		for (const auto entry : options.reactionChoices.toArray()) {
			if (!entry.toString().isEmpty()) choices.append(entry.toString());
		}
	} else {
		choices = u"👍 ❤️ 😂 👀 ✅ 🙏 🔥 😍 😮 😢 🎉 👏 😁 🤔 👎 💯 🤗 🥰 🤣 😱 🥳 🫡 😊 😭 🤝 💪 😎 😡 ❤️‍🔥 😅 🤩 💔 🙌 💡 🤯 😇 🫶 👌 🤷 🥹 😴 💜 🥲 🚀 🏆 🤞 💕 🎯"_q.split(u' ');
	}
	const auto choose = [=, action = options.action](const QString &emoji) {
		action(u"react"_q, {{ u"emoji"_q, emoji == mine ? QString() : emoji }, { u"local"_q, local }});
	};
	const auto option = [=](const QString &emoji) {
		const auto pick = ChatHide::personal(button(emoji, u"reactionChoice"_q));
		pick->setFixedSize(st::button, st::button);
		pick->setCheckable(true);
		pick->setChecked(emoji == mine);
		const auto hint = (emoji == mine ? QObject::tr("Remove %1") : QObject::tr("React with %1")).arg(emoji);
		pick->setAccessibleName(hint);
		pick->setToolTip(hint.toHtmlEscaped());
		return pick;
	};
	const auto scope = QObject::tr("Only on this device");
	if (!choices.isEmpty()) {
		const auto strip = new QWidget();
		const auto box = new QVBoxLayout(strip);
		box->setContentsMargins(st::unit, st::unit, st::unit, st::unit);
		box->setSpacing(st::unit);
		if (local) box->addWidget(label(scope, u"meta"_q));
		const auto row = new QHBoxLayout();
		row->setSpacing(st::unit);
		box->addLayout(row);
		for (const auto &emoji : choices.mid(0, 7)) {
			const auto pick = option(emoji);
			row->addWidget(pick);
			QObject::connect(pick, &QPushButton::clicked, menu, [=] {
				menu->close();
				choose(emoji);
			});
		}
		row->addStretch();
		const auto stripAction = new QWidgetAction(menu);
		stripAction->setDefaultWidget(strip);
		menu->addAction(stripAction);
		const auto card = menu->parentWidget();
		menu->addAction(choices.size() > 7 ? QObject::tr("More reactions…") : QObject::tr("React…"), card, [=] {
			const auto popup = new QDialog(card->window());
			popup->setObjectName(u"reactionPicker"_q);
			popup->setAttribute(Qt::WA_DeleteOnClose);
			popup->setWindowTitle(QObject::tr("React"));
			const auto body = new QVBoxLayout(popup);
			if (local) body->addWidget(label(scope, u"meta"_q));
			const auto panel = new QWidget();
			const auto grid = new QGridLayout(panel);
			grid->setContentsMargins(0, 0, 0, 0);
			grid->setSpacing(st::unit);
			const auto submit = [=](const QString &emoji) {
				popup->accept();
				choose(emoji);
			};
			auto i = 0;
			for (const auto &emoji : choices) {
				const auto pick = option(emoji);
				grid->addWidget(pick, i / 8, i % 8);
				++i;
				QObject::connect(pick, &QPushButton::clicked, popup, [=] { submit(emoji); });
			}
			if (choices.size() > 48) {
				const auto scroll = new QScrollArea();
				scroll->setWidget(panel);
				scroll->setFixedSize(grid->sizeHint().width() + st::margin, 6 * (st::button + st::unit));
				body->addWidget(scroll);
			} else {
				body->addWidget(panel);
			}
			if (!restricted) {
				const auto custom = new QHBoxLayout();
				const auto input = ChatHide::personal(new QLineEdit());
				input->setMaxLength(64);
				input->setPlaceholderText(QObject::tr("Type or paste one emoji"));
				input->setAccessibleName(input->placeholderText());
				const auto apply = button(QObject::tr("React"), u"applyReaction"_q, u"primary"_q);
				apply->setEnabled(false);
				custom->addWidget(input, 1);
				custom->addWidget(apply);
				body->addLayout(custom);
				QObject::connect(input, &QLineEdit::textChanged, popup, [=](const QString &text) {
					apply->setEnabled(text.toUcs4().size() <= 32 && fewEmoji(text).size() == 1);
				});
				QObject::connect(input, &QLineEdit::returnPressed, apply, &QPushButton::click);
				QObject::connect(apply, &QPushButton::clicked, popup, [=] { submit(input->text().trimmed()); });
			}
			const auto cancel = button(QObject::tr("Cancel"), u"cancelReaction"_q);
			body->addWidget(cancel, 0, Qt::AlignRight);
			QObject::connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
			popup->open();
		})->setObjectName(u"reactMenu"_q);
	}
	if (!mine.isEmpty()) {
		menu->addAction(QObject::tr("Remove reaction"), menu, [=] { choose(QString()); });
	}
}

// A message of a few emoji: as large as in Telegram, side by side.
class LargeEmoji final : public QWidget, public ChatHide::Personal {
public:
	explicit LargeEmoji(QStringList signs) : _signs(std::move(signs)) {
		setObjectName(u"largeEmoji"_q);
		setAccessibleName(_signs.join(u' '));
		setAttribute(Qt::WA_TransparentForMouseEvents);
		setFixedSize(int(_signs.size()) * (kSide + kSkip) - kSkip, kSide + 2 * st::line);
	}

	QRegion personal() const override {
		return rect();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setPen(palette().windowText().color());
		for (auto i = 0; i < _signs.size(); ++i) {
			// The same width in every font. What this computer has only in parts is smaller.
			const auto wide = QFontMetricsF(ChatUi::font(kSide)).horizontalAdvance(_signs.at(i));
			p.setFont(ChatUi::font(wide > 0 ? std::clamp(int(kSide * kSide / wide), 8, kSide) : kSide));
			const auto area = QRect(isRightToLeft() ? width() - kSide - i * (kSide + kSkip) : i * (kSide + kSkip), 0, kSide, height());
			p.drawText(area, Qt::AlignCenter | Qt::TextDontClip, _signs.at(i));
		}
	}

private:
	static constexpr auto kSide = 36;
	static constexpr auto kSkip = 4;
	const QStringList _signs;

};

// The round mark in front of a message while several are being chosen.
// While choosing, a click anywhere on the line chooses the message.
class MessageLine final : public QWidget {
public:
	MessageLine() {
		ChatHide::plain(this);
	}

	std::function<void()> pick;

protected:
	void mouseReleaseEvent(QMouseEvent *event) override {
		if (pick && event->button() == Qt::LeftButton) pick();
	}

};

class BubbleCard final : public QWidget {
public:
	BubbleCard(QString name, int limit) : _limit(limit) {
		ChatHide::plain(this);
		setObjectName(name);
		setAttribute(Qt::WA_StyledBackground);
		setMaximumWidth(limit);
		// As wide as its content, also where a row inside could stretch.
		auto policy = QSizePolicy(QSizePolicy::Maximum, QSizePolicy::Preferred);
		policy.setHeightForWidth(true);
		setSizePolicy(policy);
	}

	int least = 0;

	QSize sizeHint() const override {
		auto width = std::max(st::button, least);
		for (const auto child : findChildren<QWidget*>()) {
			// A card has the least width it needs. Its longer texts wrap.
			if (child->parentWidget()->objectName() == u"sharedCard") continue;
			const auto text = qobject_cast<const QLabel*>(child);
			if (!text) {
				if (qobject_cast<const QAbstractButton*>(child)) width = std::max(width, child->sizeHint().width());
				if (child->minimumWidth() == child->maximumWidth() || child->objectName() == u"sharedCard") width = std::max(width, child->minimumWidth());
				continue;
			}
			if (text->property("kind") == u"day"_q) {
				width = std::max(width, text->sizeHint().width());
				continue;
			}
			const auto metrics = text->fontMetrics();
			if (const auto words = dynamic_cast<const MessageText*>(text)) {
				if (const auto wide = words->widths()) {
					width = std::max({ width, wide->first, wide->second + text->property("time").toInt() });
					continue;
				}
			}
			const auto lines = text->text().split(u'\n');
			for (const auto &line : lines) {
				width = std::max(width, metrics.horizontalAdvance(line)
					+ (text->property("beside").toBool() ? st::button + st::gap : 0));
			}
			width = std::max(width, metrics.horizontalAdvance(lines.last()) + text->property("time").toInt());
		}
		width = std::min(_limit, width + 2 * st::bubbleSide + st::unit);
		return { width, layout()->heightForWidth(width) };
	}

private:
	int _limit;

};

QString lengthOf(const QJsonObject &item) {
	const auto seconds = (item[u"duration_ms"].toInteger() + 999) / 1000;
	return seconds > 0 ? u"%1:%2"_q.arg(seconds / 60).arg(seconds % 60, 2, 10, QChar(u'0')) : QString();
}

QWidget *picture(const QJsonObject &item, int limit, const Place &place, bool sticker, QSize tile = {}) {
	const auto ratio = qApp->devicePixelRatio();
	const auto kind = str(obj(item, "coming"), "kind");
	const auto video = str(item, "media") == u"video" || kind == u"video";
	// Among others only its middle is shown, so it has to be larger than its place.
	const auto bound = !tile.isEmpty() ? QSize(std::max(tile.width(), 2 * tile.height()), std::max(tile.height(), 2 * tile.width()))
		: sticker ? QSize(160, 160) : QSize(std::min(limit - 2 * st::bubbleSide, st::sideMin), st::sideWidth);
	auto image = ChatPreview::thumbnail(filePath(item), bound * ratio);
	const auto small = obj(item, kind.isEmpty() ? "thumbnail" : "coming");
	const auto full = !image.isNull();
	if (!full) image = ChatPreview::thumbnail(str(small, "path"), bound * ratio);
	const auto clear = image.hasAlphaChannel();
	const auto empty = image.isNull();
	if (empty) {
		// Nothing is here yet. Keep the picture's place, so that the page doesn't move when it comes.
		auto coming = QSize(small[u"width"].toInt(), small[u"height"].toInt());
		if (coming.isEmpty() && !kind.isEmpty()) coming = QSize(320, 320);
		if (coming.isEmpty()) return nullptr;
		image = QPixmap(coming.scaled(bound * ratio, Qt::KeepAspectRatio).expandedTo({ 1, 1 }));
	}
	const auto name = str(obj(item, "file"), "name");
	const auto spoken = sticker ? QObject::tr("Sticker") : video ? QObject::tr("Video") : name.isEmpty() ? QObject::tr("Picture") : QObject::tr("Picture %1").arg(name);
	if (sticker && (empty || place.state != Place::State::Here)) {
		return new PictureBox(empty ? QPixmap() : image, image.size().scaled(bound, Qt::KeepAspectRatio), spoken, false, true, place);
	}
	if (sticker) {
		return new StickerBox(image, image.size().scaled(bound, Qt::KeepAspectRatio).boundedTo(full ? image.size() : bound), filePath(item));
	}
	auto size = image.size() / ratio;
	// Only the small copy is here. Show it as large as the picture will be.
	if (!full) size = size.scaled(bound, Qt::KeepAspectRatio);
	if (size.width() < st::avatar || size.height() < st::avatar) {
		size = size.scaled(QSize(st::avatar, st::avatar), Qt::KeepAspectRatioByExpanding).boundedTo(bound);
	}
	auto about = video ? lengthOf(item) : QString();
	if (const auto bytes = str(obj(item, "file"), "size_label"); place.state == Place::State::Waiting && !bytes.isEmpty()) about += (about.isEmpty() ? QString() : u" · "_q) + bytes;
	if (!tile.isEmpty()) {
		const auto progress = obj(item, "progress");
		if (place.state == Place::State::Here && flag(progress, "determinate")) about = QString::number(qRound(100 * progress[u"fraction"].toDouble())) + u'%';
		for (const auto value : item[u"reactions"].toArray()) about += (about.isEmpty() ? QString() : u" "_q) + str(value.toObject(), "emoji");
	}
	const auto result = new PictureBox(empty ? QPixmap() : image, size, spoken, clear, false, place, video && !flag(item, "too_big"), about,
		full || empty || video ? QString() : str(small, "path"));
	if (!tile.isEmpty()) result->setTile(tile);
	return result;
}

// A line of its own in the chat, such as the day. As wide as its words need, up to `limit`, and narrower with the chat.
class Notice final : public QLabel {
public:
	explicit Notice(int limit) : _limit(limit) {
	}

	// How far the message got, behind the time.
	void setSign(const QString &sign) {
		_sign = sign;
		setAlignment(Qt::AlignLeft | Qt::AlignVCenter);
		setContentsMargins(0, 0, kSign, 0);
		setMinimumWidth(std::min(sizeHint().width(), st::sideMin - 2 * st::bubbleSide));
	}

	void setOpens(std::function<void(QPoint)> open) {
		_mark = new MarkButton(this, std::move(open));
	}

	QSize sizeHint() const override {
		const auto words = QFontMetrics(ChatUi::font(st::small, true)).horizontalAdvance(text());
		const auto beside = _sign.isEmpty() ? 0 : words ? kSign : kSign - st::inset;
		const auto width = std::min(_limit, words + 3 * st::inset + beside);
		return { width, QLabel::heightForWidth(width) };
	}

	// Told the width of the whole chat, which the line doesn't take.
	int heightForWidth(int width) const override {
		return QLabel::heightForWidth(std::min(width, sizeHint().width()));
	}

protected:
	void paintEvent(QPaintEvent *event) override {
		QLabel::paintEvent(event);
		if (_sign.isEmpty()) return;
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		drawSign(p, _sign, rect().adjusted(0, 0, -st::inset, 0), palette().windowText().color());
	}

	void resizeEvent(QResizeEvent *event) override {
		QLabel::resizeEvent(event);
		if (_mark) _mark->setGeometry(width() - st::inset - 18, 0, 22, height());
	}

private:
	MarkButton *_mark = nullptr;
	static constexpr auto kSign = 14;
	const int _limit;
	QString _sign;

};

}

QLabel *notice(const QString &text, int limit) {
	const auto result = new Notice(limit);
	result->setTextFormat(Qt::PlainText);
	result->setProperty("kind", u"day"_q);
	result->setWordWrap(true);
	result->setText(text);
	result->setMinimumWidth(st::gap);
	result->setAlignment(Qt::AlignCenter);
	return result;
}

namespace {

// Below the words: where the translation comes from, or why there is none and what helps.
void addTranslation(QVBoxLayout *column, const QJsonObject &item, const Bubble &options, const QString &beside) {
	const auto data = obj(item, "translation");
	const auto state = str(data, "state");
	const auto from = spokenLanguage(str(data, "from"));
	auto text = QString();
	auto command = QString();
	if (state == u"ready") {
		if (!beside.isEmpty()) {
			// Something of the original is missing in it, so both are there to compare.
			text = QObject::tr("Translated automatically from %1").arg(from);
			column->addWidget(new MessageText(beside));
		} else if (!options.everywhere) {
			text = options.original ? QObject::tr("Show translation")
				: QObject::tr("Translated automatically from %1 · Show original").arg(from);
			command = u"switch_translation"_q;
		}
	} else if (state == u"waiting" && options.slow && !arriving(item)) {
		text = QObject::tr("Translating…");
	} else if (state == u"failed") {
		const auto reason = str(data, "reason");
		if (reason == u"credit") {
			text = QObject::tr("Your OpenRouter credit is used up");
		} else if (reason == u"day") {
			text = QObject::tr("That’s all for today. Free translation works again tomorrow.");
		} else if (reason == u"long") {
			text = QObject::tr("This message is too long to translate.");
		} else if (reason == u"month") {
			text = QObject::tr("No more translations this month");
		} else {
			text = reason == u"key" && options.keyless ? QObject::tr("Add your OpenRouter key to translate · Settings")
				: reason == u"key" ? QObject::tr("OpenRouter doesn’t accept your key · Settings")
				: reason == u"language" && options.quiet ? QString() // The message’s menu still offers it.
				: reason == u"language" ? QObject::tr("Not translated · Download %1").arg(from)
				: reason == u"busy" ? QObject::tr("Too many translations right now. Try again in a minute.")
				: QObject::tr("Couldn’t translate · Try again");
			command = u"translate_again"_q;
		}
	}
	if (text.isEmpty()) return;
	const auto line = label(text, u"meta"_q, true);
	line->setObjectName(u"translationLine"_q);
	column->addWidget(line);
	if (command.isEmpty()) return;
	line->setFocusPolicy(Qt::TabFocus);
	tappable(line, [] { return true; }, [=, action = options.action, guard = QPointer<QWidget>(line)] {
		if (guard) action(command, {});
	});
}

// Below the beginning of a long text, until the rest is here.
void addRest(QVBoxLayout *column, const QJsonObject &item, const Bubble &options) {
	const auto rest = obj(item, "partial");
	auto offer = QJsonObject();
	for (const auto value : item[u"actions"].toArray()) {
		if (value[u"action"].toString() == u"load_item") offer = value.toObject();
	}
	const auto retry = options.picking ? QString() : str(offer, "label");
	const auto line = label(str(rest, "label") + (retry.isEmpty() ? QString() : u" · "_q + retry), u"meta"_q, true);
	line->setObjectName(u"restLine"_q);
	column->addWidget(line);
	if (retry.isEmpty()) return;
	line->setFocusPolicy(Qt::TabFocus);
	tappable(line, [] { return true; }, [=, action = options.action, guard = QPointer<QWidget>(line)] {
		if (guard) action(u"load_item"_q, offer);
	});
}

// Under a voice message: shows its text, or how that is going, and what to know about it.
void addVoiceLine(QVBoxLayout *column, const Bubble &options, bool there) {
	const auto stage = options.hearing;
	auto text = QString();
	auto offers = QList<std::pair<QString, QString>>();
	if (stage == u"writing") {
		text = QObject::tr("Writing the text…");
	} else if (stage == u"getting") {
		text = QObject::tr("Getting the language…");
		offers = { { QObject::tr("Cancel"), u"voice_stop"_q } };
	} else if (stage == u"nothing") {
		text = QObject::tr("No words found");
		offers = { { QObject::tr("Other language"), u"voice_language"_q } };
	} else if (stage == u"failed") {
		text = QObject::tr("Couldn’t write the text");
		offers = { { QObject::tr("Try again"), u"voice_write"_q } };
	} else if (stage == u"language") {
		text = QObject::tr("Language not downloaded");
		offers = { { QObject::tr("Try again"), u"voice_language"_q } };
	} else if (there) {
		text = QObject::tr("Written automatically, may contain mistakes");
		offers = { { QObject::tr("Hide text"), u"voice_hide"_q }, { QObject::tr("Other language"), u"voice_language"_q } };
	} else {
		offers = { { QObject::tr("Show text"), u"voice_write"_q } };
	}
	if (!text.isEmpty()) column->addWidget(label(text, u"meta"_q, true));
	if (offers.isEmpty()) return;
	const auto row = new QHBoxLayout();
	row->setSpacing(st::gap);
	for (const auto &[title, command] : offers) {
		const auto line = label(title, u"tap"_q);
		line->setCursor(Qt::PointingHandCursor);
		line->setObjectName(command);
		line->setFocusPolicy(Qt::TabFocus);
		tappable(line, [] { return true; }, [=, command = command, action = options.action, guard = QPointer<QWidget>(line)] {
			if (guard) action(command, {});
		});
		row->addWidget(line);
	}
	row->addStretch();
	column->addLayout(row);
}

}

QSize albumShape(const QJsonObject &item, bool inPlace) {
	const auto state = str(item, "state");
	if (str(item, "kind") != u"transfer" || flag(item, "sticker") || flag(item, "too_big") || !obj(item, "coming").isEmpty()
		|| !(isPicture(item) || (inPlace && str(item, "media") == u"video"))
		|| signOf(item) == u"failed" || state == u"failed" || state == u"declined" || state == u"cancelled") return {};
	const auto place = placeOf(item, inPlace);
	const auto path = filePath(item);
	// One that has something to say or to ask stands by itself.
	if (place.state == Place::State::Failed || (place.state == Place::State::Here && path.isEmpty())) return {};
	const auto small = obj(item, "thumbnail");
	const auto size = QSize(small[u"width"].toInt(), small[u"height"].toInt());
	return !size.isEmpty() ? size : ChatPreview::thumbnail(path, QSize(st::sideMin, st::sideWidth) * qApp->devicePixelRatio()).size();
}

QStringList searchTerms(const QString &query) {
	auto result = folded(query).text.simplified().split(u' ', Qt::SkipEmptyParts);
	result.removeDuplicates();
	return result;
}

bool hasTerms(const QString &text, const QStringList &terms) {
	const auto here = folded(text).text;
	return !terms.isEmpty() && std::all_of(terms.begin(), terms.end(), [&](const QString &term) { return here.contains(term); });
}

PickedText pickedText() {
	return MessageText::Chosen ? MessageText::Chosen->picked() : PickedText();
}

void pickAgain(QWidget *row, const PickedText &before) {
	if (!row || before.from == before.to) return;
	for (const auto label : row->findChildren<QLabel*>()) {
		const auto words = dynamic_cast<MessageText*>(label);
		if (!words || words->text() != before.text) continue;
		return words->choose(before.from, before.to, before.dragging && (QApplication::mouseButtons() & Qt::LeftButton));
	}
}

bool dropPicked() {
	if (!MessageText::Chosen) return false;
	// One in a chat that was left ends too, but nobody saw it.
	const auto seen = MessageText::Chosen->isVisible();
	MessageText::Chosen->choose(0, 0);
	return seen;
}

bool copyPicked() {
	const auto text = MessageText::Chosen ? MessageText::Chosen->chosen() : QString();
	if (text.isEmpty()) return false;
	QApplication::clipboard()->setText(text);
	return true;
}

void colorTerms(QWidget *list, const QStringList &terms) {
	for (const auto label : list->findChildren<QLabel*>()) {
		if (const auto words = dynamic_cast<MessageText*>(label)) words->setTerms(terms);
	}
}

QWidget *bubble(const QJsonObject &item, const Bubble &options) {
	const auto root = new MessageLine();
	const auto rows = new QVBoxLayout(root);
	rows->setContentsMargins(0, options.joined ? 0 : st::bubbleApart, 0, 0);
	rows->setSpacing(0);
	const auto line = new QHBoxLayout();
	rows->addLayout(line, 1);
	line->setSpacing(0);
	const auto kind = str(item, "kind");
	if (kind != u"message" && kind != u"transfer") {
		auto text = str(item, "label");
		if (!text.isEmpty()) {
			// When it was matters for a call one missed.
			const auto time = str(item, "event") == u"call" ? str(item, "time_label") : QString();
			if (!time.isEmpty()) text += u" · "_q + time;
			line->addWidget(notice(text, options.limit), 0, Qt::AlignCenter);
		}
		return root;
	}
	const auto action = options.action;
	const auto limit = options.limit;
	const auto file = kind == u"transfer";
	const auto mine = str(item, "direction") == u"out";
	auto quote = quoted(item);
	auto answered = quote.text.isEmpty() ? QString() : options.answered;
	if (answered.isEmpty() && !quote.text.isEmpty()) answered = translatedQuote(item);
	if (answered.isEmpty() && !quote.text.isEmpty()) answered = str(item, "quote_translation");
	if (!options.original && !answered.isEmpty()) quote.text = ChatWords::covering(quote.text, answered);
	const auto album = options.album;
	const auto tile = !options.tile.isEmpty();
	const auto path = album ? QString() : filePath(item);
	const auto place = album ? Place() : placeOf(item, options.inPlace);
	const auto coming = str(obj(item, "coming"), "kind");
	const auto small = coming == u"sticker" || flag(item, "sticker");
	const auto image = album ? album : !coming.isEmpty() || (file && (isPicture(item) || (options.inPlace && str(item, "media") == u"video")))
		? picture(item, limit, place, small, options.tile) : nullptr;
	const auto sticker = image && small;
	// Words that belong to it need the bubble to be readable.
	const auto large = file || album || !coming.isEmpty() || !obj(item, "card").isEmpty() || !obj(item, "partial").isEmpty() || arriving(item)
		? QStringList() : fewEmoji(quote.body);
	const auto bare = (sticker || !large.isEmpty()) && quote.text.isEmpty() && quote.sender.isEmpty() && (quote.body.isEmpty() || !large.isEmpty()) && !options.note;
	const auto card = new BubbleCard(bare ? u"sticker"_q : mine ? u"outgoing"_q : u"incoming"_q, limit);
	card->setProperty("joined", options.joined);
	const auto waits = arriving(item);
	card->setAccessibleName(waits ? QObject::tr("New message") : ChatWords::spoken(ChatWords::preview(str(item, "accessibility_label"))));
	const auto column = new QVBoxLayout(card);
	column->setContentsMargins(st::bubbleSide, st::gap, st::bubbleSide, st::gap);
	column->setSpacing(st::unit);
	if (tile) {
		column->setContentsMargins(0, 0, 0, 0);
		card->setFixedSize(options.tile);
		card->setObjectName(u"albumPhoto"_q);
	}
	const auto sender = str(item, "sender");
	if (!mine && !tile && !sender.isEmpty() && !options.joined) {
		const auto who = ChatHide::personal(bare ? notice(legible(sender), limit) : label(legible(sender), u"section"_q, true));
		if (options.person) {
			who->setObjectName(u"sender"_q);
			who->setFocusPolicy(Qt::TabFocus);
			tappable(who, [] { return true; }, [=, guard = QPointer<QWidget>(card)] {
				if (guard) action(u"person"_q, {});
			});
		}
		column->addWidget(who, 0, bare ? Qt::AlignLeft : Qt::Alignment());
	}
	if (!tile && (!quote.text.isEmpty() || !quote.sender.isEmpty())) {
		const auto box = new QuoteBox(quote, action != nullptr);
		QObject::connect(box, &QAbstractButton::clicked, card, [=] {
			action(u"open_quote"_q, {});
		});
		column->addWidget(box);
	}
	if (image) {
		column->addWidget(image, 0, sticker && mine ? Qt::AlignRight : Qt::Alignment());
		const auto box = dynamic_cast<PictureBox*>(image);
		if (box && tile && options.picking) box->setPicking(options.picked);
		if (box) QObject::connect(box, &QAbstractButton::clicked, card, [=] {
			if (tile && options.picking) {
				action(u"pick"_q, {});
			} else if (sticker) {
				if (const auto offer = box->here() ? QJsonObject() : box->take(); !offer.isEmpty()) action(str(offer, "action"), offer);
			} else if (box->here() && (!path.isEmpty() || box->small().isEmpty())) {
				action(u"open_file"_q, {{ u"path"_q, path }});
			} else if (const auto offer = box->here() ? QJsonObject() : box->take(); !offer.isEmpty()) {
				action(str(offer, "action"), offer);
			} else if (!box->small().isEmpty()) {
				action(u"open_small"_q, {{ u"path"_q, box->small() }});
			}
		});
	} else if (file && ChatVoice::available() && (str(item, "media") == u"voice" || voiceName(str(obj(item, "file"), "name")))) {
		column->addWidget(voiceMessage(path, item[u"duration_ms"].toDouble() / 1000, mine, place,
			[=](QJsonObject offer) { action(str(offer, "action"), offer); }));
	} else if (file) {
		const auto info = obj(item, "file");
		const auto media = str(item, "media");
		auto details = QStringList();
		if (!lengthOf(item).isEmpty()) details.append(lengthOf(item));
		if (!str(item, "meta_label").isEmpty()) details.append(str(item, "meta_label"));
		const auto name = media == u"voice" ? QObject::tr("Voice message") : flag(item, "sticker") ? QObject::tr("Sticker") : str(info, "name");
		const auto row = new QHBoxLayout();
		row->setSpacing(st::gap);
		const auto glyph = iconButton(u"openFile"_q, QObject::tr("Open"), isPicture(item) ? u"viewer"_q : u"file"_q);
		glyph->setIcon(TelegramUi::icon(isPicture(item) ? u"viewer"_q : u"file"_q, Qt::white));
		glyph->setProperty("symbol", QVariant());
		glyph->setProperty("plain", true);
		glyph->setProperty("kind", u"file"_q);
		glyph->setFixedSize(st::button, st::button);
		glyph->setAttribute(Qt::WA_TransparentForMouseEvents, path.isEmpty());
		glyph->setFocusPolicy(path.isEmpty() ? Qt::NoFocus : Qt::TabFocus);
		QObject::connect(glyph, &QPushButton::clicked, card, [=] { action(u"open_file"_q, {{ u"path"_q, path }}); });
		row->addWidget(glyph, 0, Qt::AlignTop);
		const auto words = new QVBoxLayout();
		words->setSpacing(st::line);
		for (const auto text : { label(name, u"name"_q, true), label(details.join(u" · "_q), u"meta"_q, true) }) {
			text->setProperty("beside", true);
			words->addWidget(text);
		}
		ChatHide::personal(words->itemAt(0)->widget());
		row->addLayout(words, 1);
		column->addLayout(row);
	}
	const auto voice = file && ChatVoice::available() && (str(item, "media") == u"voice" || voiceName(str(obj(item, "file"), "name")));
	// The place itself says how far it is and does what can be done.
	const auto placed = place.state != Place::State::Here && (image || voice);
	if (file && !placed && !tile) {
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
	}
	const auto shared = obj(item, "card");
	const auto said = voice && quote.body.isEmpty() ? voiceWords(item) : QString();
	const auto words = tile ? QString() : !shared.isEmpty() ? str(shared, "caption") : said.isEmpty() ? quote.body : said;
	const auto meaning = translated(item);
	const auto doubtful = flag(obj(item, "translation"), "uncertain");
	const auto switched = !meaning.isEmpty() && !doubtful && !options.original;
	const auto body = words.isEmpty() || !large.isEmpty() ? nullptr : new MessageText(switched ? meaning : words,
		switched ? obj(item, "translation")[u"places"].toArray() : said.isEmpty() ? item[u"places"].toArray() : QJsonArray());
	if (body) column->addWidget(body);
	if (!large.isEmpty()) column->addWidget(new LargeEmoji(large), 0, bare && mine ? Qt::AlignRight : Qt::AlignLeft);
	if (body && waits) body->setArriving();
	if (body && options.arrived) reveal(body);
	const auto rest = obj(item, "partial");
	if (body && !rest.isEmpty()) addRest(column, item, options);
	if (body && !options.picking && rest.isEmpty()) addTranslation(column, item, options, doubtful ? meaning : QString());
	if (voice && options.hears && !options.picking && !path.isEmpty() && quote.body.isEmpty()) addVoiceLine(column, options, !said.isEmpty());
	if (!shared.isEmpty()) {
		column->addWidget(sharedCard(item, std::min(limit - 2 * st::bubbleSide, st::sideWidth), [=](QString command) { action(command, {}); }));
	}
	const auto reactions = item[u"reactions"].toArray();
	if (!reactions.isEmpty() && !tile) {
		auto row = static_cast<QHBoxLayout*>(nullptr);
		auto used = 0;
		for (const auto value : reactions) {
			const auto reaction = value.toObject();
			const auto emoji = str(reaction, "emoji");
			const auto count = reaction[u"count"].toInt();
			const auto local = flag(reaction, "local");
			const auto myReaction = flag(reaction, "mine");
			// A previous device-only mark stays removable even if the chat now supports shared reactions.
			const auto enabled = options.react && ((local && myReaction)
				|| (local == options.localReactions && (myReaction || canChoose(options, emoji))));
			const auto text = count > 1 ? u"%1 %2"_q.arg(emoji).arg(count) : emoji;
			const auto chip = ChatHide::personal(button(local ? QObject::tr("%1 · Only here").arg(text) : text,
				u"reaction"_q, myReaction ? u"reacted"_q : u"reaction"_q));
			if (local) chip->setToolTip(QObject::tr("Only on this device"));
			if (!enabled) chip->setCursor(Qt::ArrowCursor);
			chip->setAttribute(Qt::WA_TransparentForMouseEvents, !enabled);
			chip->setFocusPolicy(enabled ? Qt::TabFocus : Qt::NoFocus);
			if (enabled) QObject::connect(chip, &QPushButton::clicked, card, [=] {
				action(u"react"_q, {{ u"emoji"_q, myReaction ? QString() : emoji }, { u"local"_q, local }});
			});
			const auto wide = QFontMetrics(ChatUi::font(st::small, true)).horizontalAdvance(chip->text()) + 2 * st::gap + 2 * st::unit;
			if (!row || used + wide > limit - 2 * st::bubbleSide) {
				row = new QHBoxLayout();
				row->setSpacing(st::unit);
				row->addStretch();
				column->addLayout(row);
				used = 0;
			}
			row->insertWidget(row->count() - 1, chip);
			used += wide;
			card->least = std::max(card->least, used);
		}
	}
	if (options.note) column->addWidget(options.note);
	const auto offers = item[u"actions"].toArray();
	const auto text = !quote.body.isEmpty();
	card->setContextMenuPolicy(options.picking ? Qt::NoContextMenu : Qt::CustomContextMenu);
	QObject::connect(card, &QWidget::customContextMenuRequested, card, [=](QPoint pos) {
		const auto menu = new QMenu(card);
		menu->setObjectName(u"messageMenu"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		const auto add = [&](const QString &title, const QString &command) {
			const auto entry = menu->addAction(title, card, [=] { action(command, {{ u"path"_q, path }}); });
			entry->setObjectName(command + u"Action"_q);
		};
		if (options.react) reactionMenu(menu, options, reactions);
		const auto part = MessageText::Chosen && card->isAncestorOf(MessageText::Chosen) ? MessageText::Chosen.data() : nullptr;
		const auto spot = body ? body->addressAt(body->mapFrom(card, pos)) : std::nullopt;
		if (spot) {
			menu->addAction(QObject::tr("Open in maps"), card, [=] { QDesktopServices::openUrl(spot->map); })->setObjectName(u"openMapAction"_q);
			menu->addAction(spot->point ? QObject::tr("Copy coordinates") : QObject::tr("Copy address"), card, [=] {
				QApplication::clipboard()->setText(spot->copy);
			})->setObjectName(u"copyAddressAction"_q);
			menu->addSeparator();
		}
		if (!tile && !album && canGoAgain(item)) add(QObject::tr("Try again"), u"retry_item"_q);
		if (options.reply) add(QObject::tr("Reply"), u"reply"_q);
		if (!options.mark.isEmpty()) {
			add(options.mark == u"mark_open"_q ? QObject::tr("Mark as open") : QObject::tr("Mark as done…"), options.mark);
		}
		const auto address = body ? body->linkAt(body->mapFrom(card, pos)) : QUrl();
		if (!address.isEmpty()) {
			const auto mail = address.scheme() == u"mailto";
			menu->addAction(mail ? QObject::tr("Copy email address") : QObject::tr("Copy link"), card, [=] {
				QApplication::clipboard()->setText(mail ? address.path() : address.toString(QUrl::FullyEncoded));
			})->setObjectName(u"copyLinkAction"_q);
		}
		if (const auto link = str(shared, "url"); !link.isEmpty() && address.isEmpty()) {
			menu->addAction(QObject::tr("Copy link"), card, [=] {
				QApplication::clipboard()->setText(link);
			})->setObjectName(u"copyLinkAction"_q);
		}
		if (part) {
			menu->addAction(QObject::tr("Copy selected text"), part, [] { copyPicked(); })->setObjectName(u"copySelectedAction"_q);
			const auto words = part->chosen().simplified();
			if (!spot && !words.isEmpty() && words.size() <= ChatPlaces::kLongest && !words.contains(ChatWords::kCovered)) {
				menu->addAction(QObject::tr("Open in maps"), part, [=] { QDesktopServices::openUrl(ChatPlaces::map(words)); })->setObjectName(u"openMapAction"_q);
			}
		}
		if (body && !waits && body->covered()) {
			menu->addAction(QObject::tr("Show hidden text"), body, [=] { body->uncover(); })->setObjectName(u"uncoverAction"_q);
		}
		if (text) add(QObject::tr("Copy"), u"copy"_q);
		if (!said.isEmpty()) add(QObject::tr("Copy text"), u"copy_voice_text"_q);
		if (meaning.isEmpty() ? !answered.isEmpty() : options.everywhere && !doubtful) {
			add(options.original ? QObject::tr("Show translation") : QObject::tr("Show original"), u"switch_translation"_q);
		}
		if (!meaning.isEmpty()) add(QObject::tr("Copy translation"), u"copy_translation"_q);
		else if (image && !path.isEmpty()) add(QObject::tr("Copy picture"), u"copy"_q);
		if (const auto state = str(obj(item, "translation"), "state"); options.translate && rest.isEmpty() && text && state != u"ready" && state != u"waiting"
			&& str(obj(item, "translation"), "reason") != u"language"
			&& std::any_of(quote.body.begin(), quote.body.end(), [](QChar c) { return c.isLetter() || c.isSurrogate(); })) {
			add(QObject::tr("Translate"), u"translate_message"_q);
		}
		if (const auto state = obj(item, "translation"); str(state, "reason") == u"language" && str(state, "state") == u"failed") {
			add(QObject::tr("Download %1 to translate…").arg(spokenLanguage(str(state, "from"))), u"translate_again"_q);
		}
		if (options.forward && (text || album || !path.isEmpty())) add(QObject::tr("Forward…"), u"forward"_q);
		if (options.collects && !str(item, "sticker_id").isEmpty() && item[u"my_sticker"].isBool()) {
			if (flag(item, "my_sticker")) add(QObject::tr("Remove from stickers"), u"sticker_remove"_q);
			else add(QObject::tr("Add to stickers"), u"sticker_add"_q);
		} else if (options.makes && canBeSticker(item)) {
			add(QObject::tr("Add to stickers"), u"sticker_make"_q);
		}
		if (!path.isEmpty()) {
			menu->addSeparator();
			add(QObject::tr("Open"), u"open_file"_q);
			add(QObject::tr("Save as…"), u"save_file"_q);
			add(QObject::tr("Share…"), u"share_file"_q);
		}
		menu->addSeparator();
		if (options.select) add(QObject::tr("Select"), u"pick"_q);
		if (options.info) add(QObject::tr("Info"), u"messageInfo"_q);
		for (const auto value : offers) {
			const auto offer = value.toObject();
			const auto command = str(offer, "action");
			const auto declines = placed && command == u"decline_offer";
			if (tile && (command == u"cancel_transfer" || command == u"cancel_message" || command == u"retry_item")) {
				menu->addAction(str(offer, "label"), card, [=] { action(command, offer); })->setObjectName(command + u"Action"_q);
				continue;
			}
			// All of them can’t be taken back at once.
			if (album && command == u"recall_message") continue;
			if (command != u"recall_message" && command != u"edit_message" && !declines) continue;
			menu->addAction(declines ? str(offer, "label") : command == u"edit_message" ? QObject::tr("Edit") : QObject::tr("Delete for everyone…"), card,
				[=] { action(command, offer); })->setObjectName(command + u"Action"_q);
		}
		if (options.remove) add(QObject::tr("Delete…"), u"delete_item"_q);
		if (const auto meaning = statusWords(item); mine && !meaning.isEmpty()) {
			menu->addSeparator();
			// Why it wasn’t sent can be long. Then it stands here in full when pointed at.
			const auto shown = signOf(item) == u"failed" ? menu->fontMetrics().elidedText(meaning, Qt::ElideRight, st::sideMin) : meaning;
			const auto entry = menu->addAction(shown);
			entry->setEnabled(false);
			if (shown != meaning) {
				entry->setToolTip(meaning.toHtmlEscaped());
				menu->setToolTipsVisible(true);
			}
		}
		menu->popup(card->mapToGlobal(pos));
	});
	const auto openMenu = [=](QPoint at) { emit card->customContextMenuRequested(card->mapFromGlobal(at)); };
	const auto sign = signOf(item);
	const auto status = statusWords(item);
	const auto state = str(obj(item, "status"), "state");
	// The sign says it. Only what one can’t see from it stays in words: why not, and when.
	auto meta = ((sign == u"sent" || sign == u"read") && str(item, "state") != u"failed") || (sign == u"waiting" && state != u"queued" && str(item, "kind") != u"transfer") ? QString() : status;
	if (placed || ((image || voice) && (album || !path.isEmpty()) && !mine)) meta.clear();
	// SZ Chat’s own folder: its name tells a person nothing.
	if (!mine && QDir::fromNativeSeparators(path).contains(u"/SZChat/Friends/"_q)) meta.clear();
	// How far one’s own message got stands below it, and only where something can be done or it takes a while.
	const auto waiting = mine && !tile && !album && sign != u"failed" && (state == u"queued" || str(item, "state") == u"queued"
		|| std::any_of(offers.begin(), offers.end(), [](const QJsonValue &offer) { return offer[u"action"].toString().startsWith(u"cancel_"); }));
	const auto failed = mine && !tile && sign == u"failed";
	auto below = failed || waiting ? std::exchange(meta, QString()) : QString();
	if (flag(item, "edited")) meta.prepend(QObject::tr("Edited") + (meta.isEmpty() ? QString() : u" · "_q));
	const auto stamp = timeLabel(item);
	if (!stamp.isEmpty()) meta += (meta.isEmpty() ? QString() : u"   "_q) + stamp;
	if (!tile && (!meta.isEmpty() || !sign.isEmpty())) {
		const auto last = column->count() ? column->itemAt(column->count() - 1)->widget() : nullptr;
		const auto widest = limit - 2 * st::bubbleSide;
		if (body && last == body) {
			const auto time = new TimeText(meta, sign, widest, st::sideMin - 2 * st::bubbleSide);
			if (failed && !options.picking) time->setOpens(openMenu);
			body->setTime(time);
		} else {
			const auto time = bare ? nullptr : new TimeText(meta, sign, widest, widest);
			const auto under = bare ? notice(meta.isEmpty() && sign.isEmpty() ? status : meta, widest) : time;
			if (bare && !sign.isEmpty()) static_cast<Notice*>(under)->setSign(sign);
			if (failed && !options.picking) {
				if (time) time->setOpens(openMenu);
				else static_cast<Notice*>(under)->setOpens(openMenu);
			}
			column->addWidget(under, 0, time && time->isLong() ? Qt::Alignment() : bare && !mine ? Qt::AlignLeft : Qt::AlignRight);
		}
	}
	auto cancels = QList<QPushButton*>();
	for (const auto value : offers) {
		const auto offer = value.toObject();
		const auto command = str(offer, "action");
		if (placed || tile || album || (failed && command == u"retry_item")) continue;
		if (command != u"accept_offer" && command != u"decline_offer"
			&& command != u"retry_item" && command != u"cancel_transfer"
			&& command != u"cancel_message" && command != u"fetch_from_device" && command != u"fetch_from_friend") continue;
		const auto control = button(str(offer, "label"), command);
		QObject::connect(control, &QPushButton::clicked, card,
			[=] { action(command, offer); });
		if (mine && command.startsWith(u"cancel_")) cancels.append(control);
		else column->addWidget(control);
	}
	if (tile) {
		// Only the photo goes into the frame.
		card->setParent(nullptr);
		delete root;
		return card;
	}
	if (options.picking) {
		line->addWidget(new PickMark(options.picked), 0, Qt::AlignVCenter);
		// In an album each photo can be chosen too.
		if (!album) card->setAttribute(Qt::WA_TransparentForMouseEvents);
		else for (const auto part : card->findChildren<QWidget*>(Qt::FindDirectChildrenOnly)) {
			if (part != album) part->setAttribute(Qt::WA_TransparentForMouseEvents);
		}
		root->setCursor(Qt::PointingHandCursor);
		root->pick = [=] { action(u"pick"_q, {}); };
	}
	if (mine) line->addStretch();
	line->addWidget(card);
	if (!mine) line->addStretch();
	if (failed && !options.unsent) below.clear();
	if (failed && options.unsent > 1) below = QObject::tr("%1 messages not sent").arg(options.unsent);
	// A reason needs no “Not sent” before it, as the red mark says that.
	else if (failed && below.startsWith(u"Not sent · ")) below.remove(0, 11);
	if (below.isEmpty() && cancels.isEmpty()) return root;
	const auto about = new QWidget();
	about->setObjectName(u"belowMessage"_q);
	about->setAttribute(Qt::WA_StyledBackground);
	about->setAttribute(Qt::WA_TransparentForMouseEvents, options.picking);
	auto policy = QSizePolicy(QSizePolicy::Maximum, QSizePolicy::Preferred);
	policy.setHeightForWidth(true);
	about->setSizePolicy(policy);
	const auto inside = new QHBoxLayout(about);
	inside->setSpacing(0);
	auto controls = QList<QWidget*>(cancels.begin(), cancels.end());
	if (failed && canGoAgain(item)) {
		const auto again = new RetryButton(QObject::tr("Try again"));
		QObject::connect(again, &QPushButton::clicked, card, [=] { action(u"send_again"_q, {}); });
		controls.append(again);
	}
	inside->setContentsMargins(st::gap, controls.isEmpty() ? st::unit : 0, controls.isEmpty() ? st::gap : 0, controls.isEmpty() ? st::unit : 0);
	auto taken = 2 * st::gap;
	for (const auto control : controls) taken += control->sizeHint().width();
	if (!below.isEmpty()) inside->addWidget(new BelowText(below, std::max(limit - taken, st::button), failed));
	for (const auto control : controls) inside->addWidget(control, 0, Qt::AlignVCenter);
	const auto last = new QHBoxLayout();
	last->setContentsMargins(0, st::unit, 0, 0);
	last->addStretch();
	last->addWidget(about);
	rows->addLayout(last);
	return root;
}

}
