#include "ChatStyle.h"
#include "ChatWords.h"
#include "ChatPreview.h"
#include "TelegramUi.h"

#include <QtCore/QDateTime>
#include <QtCore/QJsonArray>
#include <QtCore/QPropertyAnimation>
#include <QtCore/QRegularExpression>
#include <QtCore/QUuid>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtGui/QTextLayout>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QStyleOptionButton>
#include <QtWidgets/QVBoxLayout>
#include <QtWidgets/QGraphicsOpacityEffect>
#include <QtWidgets/QLayout>

#include <algorithm>

namespace ChatUi {

QString str(const QJsonObject &data, const char *key) {
	return data.value(QLatin1StringView(key)).toString();
}

QJsonObject obj(const QJsonObject &data, const char *key) {
	return data.value(QLatin1StringView(key)).toObject();
}

bool flag(const QJsonObject &data, const char *key) {
	return data.value(QLatin1StringView(key)).toBool();
}

QString token() {
	return QUuid::createUuid().toString(QUuid::WithoutBraces);
}

QString timeLabel(const QJsonObject &item) {
	const auto seconds = qint64(item[u"sent_at"].toDouble());
	if (!seconds) return str(item, "time_label");
	const auto when = QDateTime::fromSecsSinceEpoch(seconds);
	return when.toString(when.date() == QDate::currentDate()
		? u"HH:mm"_q : u"MMM d · HH:mm"_q);
}

QString route(const QJsonObject &data) {
	const auto route = obj(data, "route");
	const auto moving = str(route, "moving_label");
	const auto label = str(route, "label");
	const auto found = str(obj(data, "found"), "label");
	if (!moving.isEmpty()) return moving;
	if (!label.isEmpty()) return label;
	// Nothing is known until the first try to reach them has ended.
	return found;
}

Colors colors(bool dark) {
	const auto get = [=](const QString &key, QRgb day, QRgb night) {
		return TelegramUi::color(dark, key, QColor::fromRgb(dark ? night : day));
	};
	auto c = Colors();
	c.dark = dark;
	c.surface = get(u"windowBg"_q, 0xFFFFFF, 0x17212B);
	c.text = get(u"windowFg"_q, 0x17212B, 0xF5F5F5);
	c.muted = get(u"windowSubTextFg"_q, 0x667887, 0x91A3B6);
	c.accent = get(u"activeButtonBg"_q, 0x2481CC, 0x5288C1);
	c.ink = get(u"windowActiveTextFg"_q, 0x168ACD, 0x6AB3F3);
	c.wash = get(u"dialogsBgOver"_q, 0xF0F3F5, 0x202D3C);
	c.edge = get(u"shadowFg"_q, 0xE2E9ED, 0x354353);
	c.hover = get(u"windowBgOver"_q, 0xF1F5F8, 0x243443);
	c.selected = get(u"dialogsBgActive"_q, 0x459BD4, 0x2B5278);
	if (!dark) {
		c.selected = QColor(0x226FA6);
		c.accent = QColor(0x196EA7);
		c.muted = QColor(0x65727F);
		c.ink = QColor(0x156BA4);
	} else {
		c.muted = QColor(0x9AACC0);
	}
	c.incoming = get(u"msgInBg"_q, 0xFFFFFF, 0x182533);
	c.outgoing = get(u"msgOutBg"_q, 0xEEFFDE, 0x2B5278);
	c.incomingText = get(u"historyTextInFg"_q, 0x161A1E, 0xF5F5F5);
	c.outgoingText = get(u"historyTextOutFg"_q, 0x161A1E, 0xF5F5F5);
	c.overlay = QColor(37, 62, 73, 130);
	return c;
}

QFont font(int pixels, bool bold) {
	auto result = QApplication::font();
	result.setPixelSize(pixels);
	result.setWeight(bold ? QFont::DemiBold : QFont::Normal);
	return result;
}

void applyTheme(QWidget *window, const Colors &c) {
	const auto size = [](int value) { return QString::number(value) + u"px"_q; };
	auto css = uR"(
		QMainWindow, QDialog, QWidget[panel="true"], QMenu {
			background: $surface; color: $text;
		}
		QLabel, QCheckBox, QPushButton, QLineEdit, QListWidget, QPlainTextEdit, QSpinBox {
			color: $text; font-size: $body; background: transparent; border: none;
		}
		QRadioButton { color: $text; font-size: $body; spacing: 8px; }
		QRadioButton::indicator { width: 14px; height: 14px; border: 1px solid $muted; border-radius: 8px; background: $surface; }
		QRadioButton::indicator:checked { width: 6px; height: 6px; border: 5px solid $accent; background: $contrast; }
		QLabel[kind="title"] { font-size: $title; font-weight: 600; }
		QLabel[kind="alarm"] { font-size: $title; font-weight: 600; color: $danger; }
		QLabel[kind="heading"] { font-size: $heading; font-weight: 650; }
		QLabel[kind="name"] { font-weight: 600; }
		QLabel[kind="code"] { font-family: "Menlo", "Consolas"; font-size: $title; font-weight: 500; }
		QLabel[kind="meta"] { font-size: $small; color: $muted; }
		QLabel[kind="section"] { font-size: $small; color: $ink; font-weight: 600; }
		QPushButton { color: $ink; font-weight: 550; padding: $pad $gap;
			font-size: $small; border-radius: $curve; min-height: $icon; }
		QPushButton:hover { background: $hover; }
		QPushButton[kind="primary"], QPushButton[kind="send"] {
			color: $contrast; background: $accent;
		}
		QPushButton[kind="primary"] { padding: $pad $inset; }
		QPushButton[kind="primary"]:hover, QPushButton[kind="send"]:hover { background: $pressed; }
		QPushButton[kind="send"], QPushButton[kind="icon"] { padding: 0; border-radius: $round; }
		QPushButton#assistant:checked, QPushButton#channelOpen:checked { color: $contrast; background: $accent; }
		QPushButton[choice="true"]:checked { background: $wash; }
		QPushButton[choice="true"]:!checked { color: $muted; }
		QComboBox#assistantAgentChooser { color: $text; font-weight: 600; border: none; background: $surface; padding: $gap; }
		QComboBox#reachLand { color: $text; font-size: $small; border: none; border-radius: $curve;
			background: $wash; padding: $gap; }
		QComboBox#reachLand::drop-down { border: none; width: 24px; }
		QComboBox#reachLand::down-arrow { image: url(:/szchat/down.png); width: 12px; height: 12px; }
		QTabBar { background: transparent; }
		QTabBar::tab { color: $muted; font-size: $small; font-weight: 600; background: transparent; border: none;
			border-radius: $curve; padding: $pad $gap; margin: $pad 0 0 $gap; min-height: $icon; }
		QLabel#tabNote { background: $accent; color: $contrast; font-size: $small; padding: $pad $gap; border-radius: 8px; }
		QTabBar::tab:selected { color: $ink; background: $wash; }
		QTabBar::tab:hover:!selected { background: $hover; }
		QTabBar::tab:focus { border: $line solid $ink; }
		QTabBar::scroller { width: 44px; }
		QTabBar QToolButton { background: $surface; border: none; }
		QPushButton#profile { padding: 0; margin: 0; min-height: 126px; border-radius: 0; }
		QPushButton:disabled { color: $muted; background: $wash; }
		QPushButton[kind="file"] { background: $accent; padding: 0; border-radius: $round; min-height: $side; }
		QPushButton[kind="file"]:disabled { background: $accent; }
		QPushButton[kind="reaction"], QPushButton[kind="reacted"] { padding: 0 $gap; min-height: $margin; border-radius: $roundChip; background: $chip; color: $incomingText; }
		QPushButton[kind="reacted"] { background: $accent; color: $contrast; }
		QPushButton#reactionChoice { min-height: $side; font-size: $title; padding: 0; border-radius: $round; }
		QPushButton#reactionChoice:checked { background: $accent; }
		QListWidget#mentions { background: $surface; border-top: $line solid $edge; }
		QPushButton[kind="send"]:disabled { background: $disabledSend; }
		QPushButton:focus { border: $line solid $ink; }
		QLineEdit { padding: $gap $curve; background: $wash; border-radius: $round; }
		QSpinBox { padding: $gap $curve; background: $wash; border-radius: $curve; }
		QLineEdit:focus, QSpinBox:focus { border: $line solid $ink; }
		QPlainTextEdit { padding: $pad; selection-background-color: $accent; }
		QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget {
			background: transparent; border: none;
		}
		QWidget#side, QWidget#chatHeader, QWidget#composerBar, QWidget#compareLine, QWidget#noticeLine { background: $surface; }
		QWidget#side { border-right: $line solid $edge; }
		QWidget#menuPanel { background: $surface; }
		QWidget#menuEdge { background: $edge; }
		QWidget#composerBar, QWidget#compareLine, QWidget#noticeLine { border-top: $line solid $edge; }
		QWidget#chatHeader { border-bottom: $line solid $edge; }
		QWidget#highlightedMessage { background: $match; border-radius: $curve; }
		QWidget#selected { background: $selected; }
		QWidget#selected QLabel { color: $selectedInk; }
		QWidget#tile:hover { background: $hover; }
		QWidget#incoming { background: $incoming; border-radius: $bubble; border-bottom-left-radius: $near; }
		QWidget#incoming[joined="true"] { border-top-left-radius: $near; }
		QWidget#outgoing { background: $outgoing; border-radius: $bubble; border-bottom-right-radius: $near; }
		QWidget#outgoing[joined="true"] { border-top-right-radius: $near; }
		QWidget#incoming QLabel, QWidget#incoming QAbstractButton#quote { color: $incomingText; }
		QWidget#outgoing QLabel, QWidget#outgoing QAbstractButton#quote { color: $outgoingText; }
		QWidget#incoming QLabel[kind="meta"] { color: $inMeta; font-size: $tiny; }
		QWidget#outgoing QLabel[kind="meta"] { color: $outMeta; font-size: $tiny; }
		QWidget#incoming QLabel[kind="time"] { color: $inMeta; font-size: $small; }
		QWidget#outgoing QLabel[kind="time"] { color: $outMeta; font-size: $small; }
		QWidget#incoming QLabel[kind="section"] { color: $ink; }
		QWidget#incoming QLabel[kind="tap"] { color: $ink; font-size: $tiny; font-weight: 600; }
		QWidget#outgoing QLabel[kind="tap"] { color: $outgoingText; font-size: $tiny; font-weight: 600; }
		QLabel#addCount { font-size: $tiny; font-weight: 600; color: $contrast; background: $accent; border-radius: 8px; }
		QWidget#card { background: $surface; border-radius: $curve; }
		QWidget[need="true"] { background: $wash; border-left: 4px solid $accent; }
		QWidget#notice { background: $wash; border-radius: $curve; }
		QLabel[kind="day"] { color: white; font-size: $small; font-weight: 600;
			background: rgba(36, 62, 75, 174); border-radius: 11px; padding: 3px 12px 4px 12px; }
		QLabel[kind="dropArea"] { color: $muted; background: $wash; border: $line dashed $muted; border-radius: $curve; }
		QWidget#belowMessage { background: $surface; border-radius: $curve; }
		QLabel[kind="warning"] { color: $danger; font-size: $small; }
		QMenu { border: $line solid $edge; padding: $pad; }
		QMenu::item { color: $text; padding: $gap $inset; }
		QMenu::item:selected { background: $hover; }
		QMenu[noted="true"]::item:disabled { color: $muted; padding: 0 $inset $gap $inset; }
		QScrollBar:vertical { background: transparent; width: $gap; }
		QScrollBar::handle:vertical { background: rgba(118,137,150,115); border-radius: $pad; min-height: $inset; }
		QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height: 0; }
		QScrollBar::add-page:vertical, QScrollBar::sub-page:vertical { background: transparent; }
		QProgressBar { border: none; background: $wash; }
		QProgressBar::chunk { background: $accent; }
		QListWidget::indicator, QCheckBox::indicator {
			width: $curve; height: $curve; background: $surface;
			border: $line solid $muted; border-radius: $pad;
		}
		QListWidget::indicator:checked, QCheckBox::indicator:checked {
			border-color: $accent; background: $accent; image: url(:/szchat/checked.png);
		}
		QListWidget::indicator:indeterminate {
			border-color: $accent; background: $accent; image: url(:/szchat/partly.png);
		}
		QListWidget::item { padding: $gap; }
		QListWidget#mentions::item { padding: $gap $inset; border: none; }
		QListWidget::item:selected { background: $wash; color: $text; }
		QSplitter::handle { background: $edge; }
	)"_q;
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
	// Room at the sides moves the check box over the text there.
	css.replace(u"QListWidget::item { padding: $gap; }"_q, u"QListWidget::item { padding: $gap 0; }"_q);
	// Otherwise the arrow gets the raised edge of old Windows versions.
	css += u"QComboBox#assistantAgentChooser::drop-down { border: none; width: 24px; }"
		"QComboBox#assistantAgentChooser::down-arrow { image: url(:/szchat/down.png); width: 12px; height: 12px; }"_q;
#endif
	const auto edge = c.dark ? QColor(0x2B3947) : QColor(0xE4E8EC);
	css.replace(u"$chip"_q, c.dark ? u"rgba(255,255,255,30)"_q : u"rgba(0,0,0,18)"_q)
		.replace(u"$roundChip"_q, size(st::margin / 2)).replace(u"$margin"_q, size(st::margin))
		.replace(u"$side"_q, size(st::button));
	css.replace(u"$bubble"_q, size(st::bubble)).replace(u"$near"_q, size(st::bubbleApart));
	css.replace(u"$surface"_q, c.surface.name())
		.replace(u"$text"_q, c.text.name())
		.replace(u"$muted"_q, c.muted.name())
		.replace(u"$accent"_q, c.accent.name())
		.replace(u"$disabledSend"_q, c.dark ? u"#38546c"_q : u"#7c9db5"_q)
		.replace(u"$contrast"_q, TelegramUi::contrastText(c.accent).name())
		.replace(u"$pressed"_q, c.accent.darker(107).name())
		.replace(u"$ink"_q, c.ink.name())
		.replace(u"$wash"_q, c.wash.name())
		.replace(u"$hover"_q, c.hover.name())
		.replace(u"$edge"_q, edge.name())
		.replace(u"$selectedInk"_q, QColor(Qt::white).name())
		.replace(u"$selected"_q, c.selected.name())
		.replace(u"$match"_q, QColor(c.accent.red(), c.accent.green(), c.accent.blue(), 105).name(QColor::HexArgb))
		.replace(u"$incomingText"_q, c.incomingText.name())
		.replace(u"$outgoingText"_q, c.outgoingText.name())
		.replace(u"$incoming"_q, c.incoming.name())
		.replace(u"$outgoing"_q, c.outgoing.name())
		.replace(u"$inMeta"_q, c.dark ? u"#9bb1c4"_q : u"#647384"_q)
		.replace(u"$outMeta"_q, c.dark ? u"#c1def5"_q : u"#477b47"_q)
		.replace(u"$danger"_q, c.dark ? u"#ff9f9f"_q : u"#ba3d41"_q)
		.replace(u"$body"_q, size(st::text))
		.replace(u"$title"_q, size(st::title))
		.replace(u"$heading"_q, size(st::heading))
		.replace(u"$small"_q, size(st::small))
		.replace(u"$tiny"_q, size(st::meta))
		.replace(u"$gap"_q, size(st::gap))
		.replace(u"$inset"_q, size(st::inset))
		.replace(u"$curve"_q, size(st::radius))
		.replace(u"$round"_q, size(st::button / 2))
		.replace(u"$icon"_q, size(st::icon))
		.replace(u"$pad"_q, size(st::unit))
		.replace(u"$line"_q, size(st::line));
	window->setProperty("surface", c.surface.name());
	window->setStyleSheet(css);
	refreshIcons(window, c);
}

QWidget *panel(QString name) {
	const auto result = new QWidget();
	result->setAttribute(Qt::WA_StyledBackground);
	result->setProperty("panel", true);
	result->setObjectName(name);
	return result;
}

QLabel *label(QString value, QString kind, bool wrap) {
	const auto result = new QLabel();
	result->setTextFormat(Qt::PlainText);
	result->setProperty("kind", kind);
	result->setWordWrap(wrap);
	result->setText(value);
	if (wrap) result->setMinimumWidth(st::gap);
	return result;
}

QPushButton *button(QString text, QString name, QString kind) {
	const auto result = new QPushButton(text);
	result->setAutoDefault(false);
	result->setCursor(Qt::PointingHandCursor);
	result->setAccessibleName(text);
	result->setObjectName(name);
	result->setProperty("kind", kind);
	return result;
}

QPushButton *iconButton(QString name, QString text, QString icon) {
	const auto result = button({}, name, name == u"send" ? u"send"_q : u"icon"_q);
	result->setAccessibleName(text);
	result->setToolTip(text.toHtmlEscaped());
	result->setFixedSize(st::button, st::button);
	result->setIconSize({ st::icon, st::icon });
	result->setProperty("symbol", icon);
	return result;
}

QTextCharFormat wordsFormat(ChatWords::Mark mark) {
	auto result = QTextCharFormat();
	switch (mark) {
	case ChatWords::Mark::Bold: result.setFontWeight(font(st::text, true).weight()); break;
	case ChatWords::Mark::Italic: result.setFontItalic(true); break;
	case ChatWords::Mark::Strike: result.setFontStrikeOut(true); break;
	case ChatWords::Mark::Code:
	case ChatWords::Mark::Block:
#ifdef Q_OS_MACOS
		result.setFontFamilies(QStringList{ u"Menlo"_q } + font(st::text).families());
#else
		result.setFontFamilies(QStringList{ u"Consolas"_q } + font(st::text).families());
#endif
		break;
	case ChatWords::Mark::Hidden: break;
	}
	return result;
}

void drawCovered(QPainter &p, const QTextLayout &area, QColor ink) {
	const auto text = area.text();
	ink.setAlpha(70);
	p.save();
	p.setRenderHint(QPainter::Antialiasing);
	p.setPen(Qt::NoPen);
	p.setBrush(ink);
	for (auto i = 0; i < area.lineCount(); ++i) {
		const auto line = area.lineAt(i);
		const auto end = line.textStart() + line.textLength();
		for (auto from = line.textStart(); from < end; ++from) {
			if (text.at(from) != ChatWords::kCovered) continue;
			auto to = from;
			while (to < end && text.at(to) == ChatWords::kCovered) ++to;
			const auto a = line.cursorToX(from), b = line.cursorToX(to);
			const auto high = line.height() * .6;
			p.drawRoundedRect(QRectF(std::min(a, b) + 1, line.y() + (line.height() - high) / 2, std::abs(b - a) - 2, high), 4, 4);
			from = to;
		}
	}
	p.restore();
}

void drawLine(QPainter &p, const QRect &box, const QString &text) {
	if (!text.contains(ChatWords::kCovered)) {
		p.drawText(box, Qt::AlignVCenter, text);
		return;
	}
	auto area = QTextLayout(text, p.font());
	auto formats = QList<QTextLayout::FormatRange>();
	for (auto i = 0; i < text.size(); ++i) {
		if (text.at(i) != ChatWords::kCovered) continue;
		auto format = QTextCharFormat();
		format.setForeground(Qt::transparent);
		formats.append({ i, 1, format });
	}
	area.setFormats(formats);
	auto option = QTextOption(Qt::AlignLeft | Qt::AlignAbsolute);
	option.setWrapMode(QTextOption::NoWrap);
	area.setTextOption(option);
	area.beginLayout();
	auto line = area.createLine();
	line.setLineWidth(std::max(box.width(), 1));
	area.endLayout();
	p.save();
	p.translate(box.left(), box.top() + (box.height() - line.height()) / 2);
	area.draw(&p, {});
	drawCovered(p, area, p.pen().color());
	p.restore();
}

QCheckBox *settingCheck(QVBoxLayout *box, QString key, QString title, bool checked) {
	const auto check = ChatHide::plain(new QCheckBox(title));
	check->setObjectName(key);
	check->setCursor(Qt::PointingHandCursor);
	check->setChecked(checked);
	box->addWidget(check);
	return check;
}

static QIcon feedbackIcon(QColor ink) {
	auto glyph = QPixmap(72, 72);
	glyph.fill(Qt::transparent);
	glyph.setDevicePixelRatio(3.);
	auto p = QPainter(&glyph);
	p.setRenderHint(QPainter::Antialiasing);
	p.setPen(Qt::NoPen);
	p.setBrush(ink);
	auto bubble = QPainterPath();
	bubble.addRoundedRect(QRectF(2, 2, 20, 16), 5, 5);
	p.drawPath(bubble);
	p.drawPolygon(QPolygonF{ {6, 16}, {6, 22}, {13, 17} });
	p.setCompositionMode(QPainter::CompositionMode_Clear);
	p.drawRoundedRect(QRectF(10.9, 4.8, 2.2, 6.4), 1.1, 1.1);
	p.drawEllipse(QPointF(12, 14), 1.25, 1.25);
	p.end();
	return QIcon(glyph);
}

void setIcon(QPushButton *button, QString name, const Colors &c) {
	button->setProperty("symbol", name);
	const auto ink = button->property("kind").toString() == u"send" || button->property("kind").toString() == u"primary"
		? TelegramUi::contrastText(c.accent)
		: button->property("onCall").toBool() ? QColor(Qt::white) : c.muted;
	button->setIcon(name == u"feedback" ? feedbackIcon(ink) : TelegramUi::icon(name, ink));
}

void refreshIcons(QWidget *root, const Colors &c) {
	for (const auto button : root->findChildren<QPushButton*>()) {
		const auto icon = button->property("symbol").toString();
		if (!icon.isEmpty()) setIcon(button, icon, c);
	}
}

void clear(QLayout *layout) {
	while (const auto item = layout->takeAt(0)) {
		if (const auto widget = item->widget()) {
			widget->hide();
			widget->deleteLater();
		}
		delete item;
	}
}

namespace {

QHash<QString, QImage> &appPictures() {
	static auto result = QHash<QString, QImage>();
	return result;
}

}

void showAll(QLayout *layout) {
	for (auto i = 0; i < layout->count(); ++i) {
		if (const auto view = layout->itemAt(i)->widget()) view->show();
	}
}

void setAppPicture(const QString &source, const QString &path) {
	static auto known = QHash<QString, QString>();
	if (known.value(source) == path) return;
	const auto picture = path.isEmpty() ? QImage() : ChatPreview::picture(path);
	if (path.isEmpty() || !picture.isNull()) known.insert(source, path);
	if (picture.isNull()) appPictures().remove(source);
	else appPictures().insert(source, picture);
}

void drawApp(QPainter &p, QRectF box, const QString &source, const QString &name) {
	p.save();
	p.setRenderHint(QPainter::Antialiasing);
	p.translate(box.topLeft());
	p.scale(box.width() / 24., box.height() / 24.);
	const auto disc = QRectF(0, 0, 24, 24);
	p.setPen(Qt::NoPen);
	if (source == u"!channel") {
		p.setBrush(QColor(0x3D7EBB));
		p.drawEllipse(disc);
		p.setRenderHint(QPainter::SmoothPixmapTransform);
		p.drawPixmap(QRect(5, 5, 14, 14), TelegramUi::icon(u"feedback"_q, Qt::white).pixmap({ 72, 72 }, 1.));
	} else if (const auto picture = appPictures().value(source); !picture.isNull()) {
		auto shape = QPainterPath();
		shape.addEllipse(disc);
		p.setClipPath(shape, Qt::IntersectClip);
		p.setRenderHint(QPainter::SmoothPixmapTransform);
		p.drawImage(disc, picture);
	} else {
		static const auto palette = QList<QColor>{
			QColor(0x3D7EBB), QColor(0x3F8F75), QColor(0xB2613F),
			QColor(0x7860B8), QColor(0xAE527F), QColor(0x3F7F98),
		};
		// qHash differs between launches. The icon must not.
		auto sum = 0u;
		for (const auto c : source) sum = sum * 31 + c.unicode();
		p.setBrush(palette.at(sum % palette.size()));
		p.drawEllipse(disc);
		p.setPen(Qt::white);
		p.setFont(ChatUi::font(14, true));
		const auto title = name.trimmed();
		p.drawText(disc, Qt::AlignCenter,
			title.left(!title.isEmpty() && title.front().isHighSurrogate() ? 2 : 1).toUpper());
	}
	p.restore();
}

// Not by its color alone: what is wrong carries a “!”.
void drawLinkDot(QPainter &p, const QRect &dot, const QString &link) {
	const auto wrong = link == u"down" || link == u"needs_you";
	p.setPen(Qt::NoPen);
	p.setBrush(wrong ? QColor(0xD94A4F) : link == u"ok" ? QColor(0x3FAE5A) : QColor(0xE8962E));
	p.drawEllipse(dot);
	if (!wrong) return;
	p.setPen(Qt::white);
	p.setFont(font(dot.height() * 4 / 5, true));
	p.drawText(dot, Qt::AlignCenter, u"!"_q);
}

QIcon appIcon(const QString &source, const QString &name, const QString &link) {
	auto result = QPixmap(72, 72);
	result.fill(Qt::transparent);
	auto p = QPainter(&result);
	drawApp(p, result.rect(), source, name);
	if (!link.isEmpty()) {
		const auto wrong = link == u"down" || link == u"needs_you";
		const auto side = wrong ? 40 : 28;
		const auto dot = QRect(72 - side, 72 - side, side, side);
		p.setRenderHint(QPainter::Antialiasing);
		p.setCompositionMode(QPainter::CompositionMode_Clear);
		p.setPen(Qt::NoPen);
		p.setBrush(Qt::black);
		p.drawEllipse(dot.adjusted(-5, -5, 5, 5));
		p.setCompositionMode(QPainter::CompositionMode_SourceOver);
		drawLinkDot(p, dot, link);
	}
	p.end();
	result.setDevicePixelRatio(3.);
	return QIcon(result);
}

void reveal(QWidget *view) {
	if (!TelegramUi::motionEnabled()) return;
	const auto effect = new QGraphicsOpacityEffect(view);
	view->setGraphicsEffect(effect);
	const auto animation = new QPropertyAnimation(effect, "opacity", effect);
	animation->setDuration(155);
	animation->setStartValue(.55);
	animation->setEndValue(1.);
	animation->setEasingCurve(QEasingCurve::OutCubic);
	QObject::connect(animation, &QPropertyAnimation::finished, view, [=] {
		if (view->graphicsEffect() == effect) view->setGraphicsEffect(nullptr);
	}, Qt::QueuedConnection);
	animation->start();
}

namespace {

class Tap final : public QObject {
public:
	Tap(QWidget *view, std::function<bool()> can, std::function<void()> open)
	: QObject(view), _view(view), _can(std::move(can)), _open(std::move(open)) {
		view->installEventFilter(this);
	}

protected:
	bool eventFilter(QObject *object, QEvent *event) override {
		const auto type = event->type();
		if (type == QEvent::Enter) {
			if (_can()) _view->setCursor(Qt::PointingHandCursor);
			else _view->unsetCursor();
		} else if (type == QEvent::MouseButtonPress || type == QEvent::MouseButtonRelease) {
			const auto mouse = static_cast<QMouseEvent*>(event);
			if (mouse->button() != Qt::LeftButton || !_can()) return false;
			if (type == QEvent::MouseButtonRelease && _view->rect().contains(mouse->position().toPoint())) later();
			return true;
		} else if (type == QEvent::KeyPress) {
			const auto key = static_cast<QKeyEvent*>(event)->key();
			if ((key != Qt::Key_Return && key != Qt::Key_Enter && key != Qt::Key_Space) || !_can()) return false;
			later();
			return true;
		}
		return QObject::eventFilter(object, event);
	}

private:
	// What opens may replace the very widget that was clicked.
	void later() {
		QMetaObject::invokeMethod(qApp, _open, Qt::QueuedConnection);
	}

	QWidget *_view = nullptr;
	std::function<bool()> _can;
	std::function<void()> _open;

};

}

void tappable(QWidget *view, std::function<bool()> can, std::function<void()> open) {
	new Tap(view, std::move(can), std::move(open));
}

QRectF folderMark(QRectF picture) {
	const auto side = picture.width() * 20 / 52;
	const auto middle = picture.width() * 43 / 52;
	return { picture.x() + middle - side / 2, picture.y() + middle - side / 2, side, side };
}

void drawFolderMark(QPainter &p, QRectF picture, bool dark) {
	const auto disc = folderMark(picture);
	p.save();
	p.setRenderHint(QPainter::Antialiasing);
	p.setPen(Qt::NoPen);
	p.setBrush(dark ? QColor(0x55585D) : QColor(0x7F878E));
	p.drawEllipse(disc);
	auto folder = QPainterPath();
	const auto corner = [&](qreal x, qreal y, int from) { folder.arcTo(QRectF(x, y, 3.8, 3.8), from, -90); };
	folder.moveTo(1.9, 0);
	folder.lineTo(5.5, 0);
	folder.cubicTo(6, 0, 6.5, .2, 6.9, .6);
	folder.lineTo(8.1, 1.8);
	corner(12.2, 1.8, 90);
	corner(12.2, 9.2, 0);
	corner(0, 9.2, 270);
	corner(0, 0, 180);
	folder.closeSubpath();
	p.translate(disc.center());
	const auto scale = picture.width() * 11 / 52 / 16;
	p.scale(scale, scale);
	p.translate(-8, -6.5);
	p.fillPath(folder, Qt::white);
	p.restore();
}

Avatar::Avatar(const QJsonObject &data, const QString &name, int size) {
	setFixedSize(size, size);
	setPerson(data, name);
}

void Avatar::setPerson(const QJsonObject &data, const QString &name) {
	static const auto palette = QList<QColor>{
		QColor(0x488DCB), QColor(0x51A28B), QColor(0xBE7153),
		QColor(0x8770C2), QColor(0xBA628E), QColor(0x508FA8),
	};
	_color = QColor(str(data, "color"));
	if (!_color.isValid()) _color = palette.at(qHash(name) % palette.size());
	_initials = str(data, "initials");
	const auto shown = legible(name);
	if (_initials.isEmpty() || shown != name) {
		const auto words = shown.simplified().split(u' ', Qt::SkipEmptyParts);
		if (!words.isEmpty()) {
			// A whole sign, also where it takes two characters.
			const auto start = [](const QString &word) { return word.left(word.at(0).isHighSurrogate() ? 2 : 1).toUpper(); };
			_initials = start(words.first());
			if (words.size() > 1) _initials += start(words.last());
		}
	}
	const auto path = str(data, "path");
	_picture = path.isEmpty() ? animalPicture(data, qRound(width() * qApp->devicePixelRatio()))
		: ChatPreview::thumbnail(path, QSize(width(), height()) * qApp->devicePixelRatio(), true).toImage();
	setAccessibleName(name);
	update();
}

void Avatar::setApp(const QString &source, const QString &name, bool alone) {
	_source = source;
	_app = name;
	_alone = alone;
	update();
}

void Avatar::setIcon(const QString &icon, QColor color, QColor ink) {
	_icon = icon;
	_color = color;
	_ink = ink;
	update();
}

void Avatar::setPicture(const QImage &picture) {
	_picture = picture;
	update();
}

void Avatar::setFolder() {
	_folder = true;
	update();
}

bool Avatar::marked() const {
	return _folder && !_picture.isNull();
}

QRegion Avatar::personal() const {
	return _alone || (_picture.isNull() && !_icon.isEmpty()) ? QRegion() : QRegion(rect(), QRegion::Ellipse);
}

void Avatar::paintEvent(QPaintEvent *) {
	auto p = QPainter(this);
	p.setRenderHint(QPainter::Antialiasing);
	if (_alone) {
		drawApp(p, rect(), _source, _app);
		return;
	}
	const auto side = width() * .42;
	const auto badge = QRectF(width() - side, height() - side, side, side);
	auto disc = QPainterPath();
	disc.addEllipse(rect());
	if (!_source.isEmpty()) {
		auto gap = QPainterPath();
		gap.addEllipse(badge.adjusted(-2, -2, 2, 2));
		disc = disc.subtracted(gap);
	} else if (marked()) {
		auto gap = QPainterPath();
		gap.addEllipse(folderMark(rect()).adjusted(-2, -2, 2, 2));
		disc = disc.subtracted(gap);
	}
	if (_picture.isNull()) {
		p.fillPath(disc, _color);
		if (!_icon.isEmpty()) {
			p.setRenderHint(QPainter::SmoothPixmapTransform);
			const auto side = width() / 2;
			p.drawPixmap(QRect((width() - side) / 2, (height() - side) / 2, side, side),
				TelegramUi::icon(_icon, _ink).pixmap({ 96, 96 }, 1.));
		} else {
			p.setPen(Qt::white);
			p.setFont(ChatUi::font(width() * 2 / 5, true));
			p.drawText(rect(), Qt::AlignCenter, _initials.left(4));
		}
	} else {
		auto brush = QBrush(_picture);
		brush.setTransform(QTransform::fromScale(width() / double(_picture.width()), height() / double(_picture.height())));
		p.setPen(Qt::NoPen);
		p.fillPath(disc, brush);
	}
	if (!_source.isEmpty()) drawApp(p, badge, _source, _app);
}

namespace {

class Over final : public QWidget {
public:
	explicit Over(QWidget *parent) : QWidget(parent) {
		setAttribute(Qt::WA_TransparentForMouseEvents);
	}
	std::function<void(QPainter &)> draw;

private:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		if (draw) draw(p);
	}

};

}

PictureButton::PictureButton(Avatar *picture, const QString &label) {
	setFixedSize(picture->size());
	setCursor(Qt::PointingHandCursor);
	setFocusPolicy(Qt::TabFocus);
	setAccessibleName(label);
	picture->setParent(this);
	picture->move(0, 0);
	picture->setAttribute(Qt::WA_TransparentForMouseEvents);
	const auto over = new Over(this);
	over->resize(size());
	over->draw = [this](QPainter &p) {
		if (hasFocus()) {
			p.setPen(QPen(palette().color(QPalette::Highlight), 2));
			p.drawEllipse(QRectF(rect()).adjusted(1, 1, -1, -1));
		}
		if (!_change) return;
		const auto place = sign();
		const auto side = place.width();
		p.setPen(QPen(_c.surface, 2));
		p.setBrush(_c.accent);
		p.drawEllipse(QRectF(place).adjusted(1, 1, -1, -1));
		TelegramUi::icon(u"picture-camera"_q, TelegramUi::contrastText(_c.accent)).paint(&p,
			place.adjusted(side / 4, side / 4, -side / 4, -side / 4));
	};
	_over = over;
}

QRect PictureButton::sign() const {
	const auto side = std::clamp(width() * 27 / 100, int(st::margin), int(st::button));
	return { width() - side, height() - side, side, side };
}

bool PictureButton::onSign() const {
	return _change && sign().contains(_at);
}

void PictureButton::mousePressEvent(QMouseEvent *event) {
	_at = event->position().toPoint();
	QAbstractButton::mousePressEvent(event);
}

void PictureButton::setChange(bool can, const Colors &c, bool opens) {
	_change = can;
	_c = c;
	setEnabled(can || opens);
	if (can || opens) setCursor(Qt::PointingHandCursor);
	else unsetCursor();
	setToolTip(can ? accessibleName().toHtmlEscaped() : QString());
	_over->update();
}

void PictureButton::focusInEvent(QFocusEvent *event) {
	QAbstractButton::focusInEvent(event);
	_over->update();
}

void PictureButton::focusOutEvent(QFocusEvent *event) {
	QAbstractButton::focusOutEvent(event);
	_over->update();
}

QIcon iconOf(Avatar &view, qreal ratio) {
	auto picture = QPixmap(view.size() * ratio);
	picture.setDevicePixelRatio(ratio);
	picture.fill(Qt::transparent);
	view.render(&picture, {}, {}, QWidget::DrawChildren);
	return QIcon(picture);
}

}
