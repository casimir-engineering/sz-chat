#include "ChatWindowState.h"
#include "TelegramUi.h"

#include <QtCore/QSettings>
#include <QtCore/QVariantAnimation>
#include <QtGui/QKeyEvent>
#include <QtGui/QPainter>
#include <QtGui/QStyleHints>
#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>

using namespace ChatUi;

namespace {

constexpr auto kLine = 44;
constexpr auto kIconLeft = 23;
constexpr auto kTextLeft = 62;
constexpr auto kSlide = 160;

// One line of the menu: an icon and its words, and a switch where it turns something on.
class MenuLine final : public QAbstractButton {
public:
	MenuLine(const QString &key, const QString &title, const QString &icon, const Colors *colors)
	: _icon(icon), _colors(colors) {
		setObjectName(key);
		setText(title);
		setAccessibleName(title);
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::StrongFocus);
		setFixedHeight(kLine);
		setAttribute(Qt::WA_Hover);
		ChatHide::plain(this);
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		if (underMouse() || hasFocus()) p.fillRect(rect(), _colors->hover);
		TelegramUi::icon(_icon, _colors->muted).paint(&p, QRect(kIconLeft, (height() - st::icon) / 2, st::icon, st::icon));
		p.setFont(ChatUi::font(14, true));
		p.setPen(_colors->text);
		const auto right = isCheckable() ? st::margin + 34 : st::inset;
		p.drawText(QRect(kTextLeft, 0, width() - kTextLeft - right, height()), Qt::AlignVCenter | Qt::TextSingleLine,
			p.fontMetrics().elidedText(text(), Qt::ElideRight, width() - kTextLeft - right));
		if (!isCheckable()) return;
		const auto track = QRectF(width() - st::margin - 26, height() / 2. - 6, 26, 12);
		const auto fill = isChecked() ? _colors->accent : _colors->muted;
		p.setPen(Qt::NoPen);
		p.setBrush(fill);
		p.drawRoundedRect(track, 6, 6);
		p.setPen(QPen(fill, 2));
		p.setBrush(_colors->surface);
		p.drawEllipse(QPointF(isChecked() ? track.right() - 6 : track.left() + 6, track.center().y()), 8, 8);
	}

private:
	QString _icon;
	const Colors *_colors;

};

// Over the whole window, with the menu at the left. A click beside it closes it.
class Drawer final : public QWidget {
public:
	Drawer(QWidget *over, QWidget *panel) : QWidget(over), _panel(panel) {
		setObjectName(u"mainMenu"_q);
		setFocusPolicy(Qt::StrongFocus);
		ChatHide::plain(this);
		panel->setParent(this);
		over->installEventFilter(this);
		_slide.setDuration(kSlide);
		_slide.setEasingCurve(QEasingCurve::OutCubic);
		connect(&_slide, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
			_open = value.toDouble();
			place();
		});
		connect(&_slide, &QVariantAnimation::finished, this, [this] {
			if (_closing) hide();
		});
		hide();
	}

	void open() {
		_closing = false;
		_before = QApplication::focusWidget();
		_open = 0;
		place();
		show();
		raise();
		setFocus(Qt::OtherFocusReason);
		run(1);
	}
	void close() {
		if (_closing || isHidden()) return;
		_closing = true;
		if (_before) _before->setFocus(Qt::OtherFocusReason);
		run(0);
	}

protected:
	bool event(QEvent *event) override {
		// The window has uses of its own for Escape.
		if (event->type() == QEvent::ShortcutOverride && static_cast<QKeyEvent*>(event)->key() == Qt::Key_Escape) {
			event->accept();
			return true;
		}
		return QWidget::event(event);
	}
	bool eventFilter(QObject *object, QEvent *event) override {
		if (object == parent() && event->type() == QEvent::Resize) place();
		return QWidget::eventFilter(object, event);
	}
	bool focusNextPrevChild(bool next) override {
		auto lines = QList<QWidget*>();
		for (const auto line : _panel->findChildren<QAbstractButton*>()) {
			if (line->isVisible() && line->isEnabled()) lines.append(line);
		}
		if (lines.isEmpty()) return false;
		const auto at = lines.indexOf(QApplication::focusWidget());
		const auto count = int(lines.size());
		lines[at < 0 ? (next ? 0 : count - 1) : (at + (next ? 1 : count - 1)) % count]
			->setFocus(next ? Qt::TabFocusReason : Qt::BacktabFocusReason);
		return true;
	}
	void keyPressEvent(QKeyEvent *event) override {
		if (event->key() == Qt::Key_Escape) close();
		else if (event->key() == Qt::Key_Down) focusNextPrevChild(true);
		else if (event->key() == Qt::Key_Up) focusNextPrevChild(false);
		else QWidget::keyPressEvent(event);
	}
	void mousePressEvent(QMouseEvent *event) override {
		if (!_panel->geometry().contains(event->position().toPoint())) close();
	}
	void paintEvent(QPaintEvent *) override {
		QPainter(this).fillRect(rect(), QColor(0, 0, 0, int(127 * _open)));
	}

private:
	void run(double to) {
		_slide.stop();
		if (!TelegramUi::motionEnabled()) {
			_open = to;
			place();
			if (_closing) hide();
			return;
		}
		_slide.setStartValue(_open);
		_slide.setEndValue(to);
		_slide.start();
	}
	void place() {
		setGeometry(parentWidget()->rect());
		_panel->setGeometry(int((_open - 1) * st::menuWidth), 0, st::menuWidth, height());
		update();
	}

	QWidget *_panel;
	QPointer<QWidget> _before;
	QVariantAnimation _slide;
	double _open = 0;
	bool _closing = false;

};

}

void ChatWindow::State::buildMenu(QWidget *over) {
	const auto side = panel(u"menuPanel"_q);
	const auto drawer = new Drawer(over, side);
	mainMenu = drawer;
	closeMenu = [=] { drawer->close(); };
	openMenu = [=] { drawer->open(); };
	const auto box = new QVBoxLayout(side);
	box->setContentsMargins(0, 0, 0, st::gap);
	box->setSpacing(0);
	const auto user = control(u"profile"_q, {}, [this] {
		closeMenu();
		profile();
	});
	user->setAccessibleName(tr("Profile and Friends ID"));
	user->setFlat(true);
	user->setFixedHeight(126);
	const auto cover = new QVBoxLayout(user);
	cover->setContentsMargins(kIconLeft, st::inset, st::inset, st::gap);
	cover->setSpacing(st::line);
	self = new Avatar({}, tr("Me"), st::avatar + st::line * 2);
	cover->addWidget(self);
	cover->addSpacing(st::gap);
	selfName = new Elided(tr("My profile"), u"name"_q);
	selfId = new Elided(tr("Friends ID"), u"meta"_q);
	cover->addWidget(selfName);
	cover->addWidget(selfId);
	cover->addStretch();
	for (const auto child : user->findChildren<QWidget*>()) child->setAttribute(Qt::WA_TransparentForMouseEvents);
	box->addWidget(user);
	const auto edge = panel(u"menuEdge"_q);
	edge->setFixedHeight(st::line);
	box->addWidget(edge);
	box->addSpacing(st::gap);
	const auto line = [&](const QString &key, const QString &title, const QString &icon, std::function<void()> chosen) {
		const auto result = new MenuLine(key, title, icon, &palette);
		connect(result, &QAbstractButton::clicked, this, [=, this] {
			closeMenu();
			chosen();
		});
		box->addWidget(result);
		return result;
	};
	line(u"menuProfile"_q, tr("My profile"), u"me"_q, [this] { profile(); });
	createButton = line(u"newGroup"_q, tr("New group"), u"group"_q, [this] { newGroup(); });
	line(u"menuContacts"_q, tr("Contacts"), u"user"_q, [this] { contacts(); });
	line(u"menuDevices"_q, tr("Devices"), u"devices"_q, [this] { devicesPage(); });
	menuApps = line(u"menuApps"_q, tr("Linked apps"), u"scan"_q, [this] { linkedApps(); });
	menuSettings = line(u"menuSettings"_q, tr("Settings"), u"settings"_q, [this] { meshSettings(); });
	nightLine = new MenuLine(u"night"_q, tr("Night mode"), u"night"_q, &palette);
	nightLine->setCheckable(true);
	// Back to what the computer uses, where that is the same.
	connect(nightLine, &QAbstractButton::clicked, this, [this](bool dark) {
		const auto system = qApp->styleHints()->colorScheme() == Qt::ColorScheme::Dark;
		QSettings().setValue(u"appearance"_q, dark == system ? 0 : dark ? 2 : 1);
		theme();
	});
	box->addWidget(nightLine);
	box->addStretch();
}
