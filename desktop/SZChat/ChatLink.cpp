#include "ChatHide.h"
#include "ChatWindowState.h"

#include <QtCore/QDateTime>
#include <QtCore/QLocale>
#include <QtGui/QMouseEvent>
#include <QtGui/QPainter>
#include <QtWidgets/QStyle>
#include <QtWidgets/QTabBar>

using namespace ChatUi;

namespace {

constexpr auto kDot = 14;
constexpr auto kDay = qint64(24) * 60 * 60 * 1000;

qint64 momentOf(const QJsonObject &link, const char *field) {
	return qint64(link[QLatin1String(field)].toDouble());
}

QString clock(qint64 moment) {
	if (!moment) return {};
	const auto when = QDateTime::fromMSecsSinceEpoch(moment);
	const auto time = QLocale().toString(when.time(), QLocale::ShortFormat);
	return when.date() == QDate::currentDate() ? time : QLocale().toString(when.date(), u"d MMM"_q) + u" "_q + time;
}

QString nothingNew(const QJsonObject &link) {
	const auto since = clock(momentOf(link, "since_ms"));
	return since.isEmpty() ? QObject::tr("No new messages right now. They will arrive when the connection is back.")
		: QObject::tr("No new messages since %1. They will arrive when the connection is back.").arg(since);
}

// Opens something when the dot on a tab is clicked. The tab itself does what it always does.
class DotClicks final : public QObject {
public:
	DotClicks(QWidget *tabs, std::function<QString(QPoint)> at, std::function<void(QString)> open)
	: QObject(tabs), _at(std::move(at)), _open(std::move(open)) {
		tabs->installEventFilter(this);
	}

protected:
	bool eventFilter(QObject *object, QEvent *event) override {
		const auto type = event->type();
		if (type == QEvent::MouseButtonPress || type == QEvent::MouseButtonRelease) {
			const auto mouse = static_cast<QMouseEvent*>(event);
			// The press already changes the tab.
			if (type == QEvent::MouseButtonPress) {
				_app = mouse->button() == Qt::LeftButton ? _at(mouse->position().toPoint()) : QString();
			} else if (!_app.isEmpty()) {
				QMetaObject::invokeMethod(this, [this, app = std::exchange(_app, {})] { _open(app); }, Qt::QueuedConnection);
			}
		}
		return QObject::eventFilter(object, event);
	}

private:
	std::function<QString(QPoint)> _at;
	std::function<void(QString)> _open;
	QString _app;

};

}

void ChatWindow::State::buildLink() {
	new DotClicks(appTabs, [this](QPoint point) {
		return onLinkDot(point) ? appTabs->tabData(appTabs->tabAt(point)).toString().mid(4) : QString();
	}, [this](QString app) { aboutLink(app); });
	linkLine->setFocusPolicy(Qt::TabFocus);
	tappable(linkLine, [] { return true; }, [this] { aboutLink(tabApp()); });
}

QString ChatWindow::State::linkWords(const QString &state) const {
	return state == u"ok" ? tr("Connected") : state == u"starting" ? tr("Checking the connection")
		: state == u"down" ? tr("Not connected") : state == u"needs_you" ? tr("Needs you") : QString();
}

QJsonObject ChatWindow::State::linkOf(const QString &app) const {
	if (!online) return {};
	for (const auto value : inbox[u"link_state"_q].toArray()) {
		const auto row = value.toObject();
		if (str(row, "app_id") == app) return row;
	}
	return {};
}

// The line above the open app’s chats. A card that asks for something takes its place.
void ChatWindow::State::refreshLink() {
	const auto app = tabApp();
	const auto link = app.isEmpty() ? QJsonObject() : linkOf(app);
	const auto state = str(link, "state");
	const auto checked = clock(momentOf(link, "checked_ms"));
	linkLine->setText(state == u"ok" ? (checked.isEmpty() ? tr("Connected") : tr("Connected · checked %1").arg(checked))
		: state == u"starting" ? tr("Checking the connection. Messages can come a little late.")
		: state == u"down" ? nothingNew(link) : QString());
	const auto kind = state == u"down" ? u"warning"_q : u"meta"_q;
	if (linkLine->property("kind").toString() != kind) {
		linkLine->setProperty("kind", kind);
		linkLine->style()->unpolish(linkLine);
		linkLine->style()->polish(linkLine);
	}
	linkLine->setVisible(!linkLine->text().isEmpty() && needOf(app).isEmpty());
	if (linkSheet.update) linkSheet.update();
	showUnderName();
}

void ChatWindow::State::sayUnderName(const QString &text) {
	underName = text;
	showUnderName();
}

void ChatWindow::State::showUnderName() {
	if (id.isEmpty()) return;
	const auto link = id.startsWith(u"app:"_q) ? str(linkOf(id.section(u':', 1, 1)), "state") : QString();
	const auto waiting = link == u"starting" || link == u"down";
	subtitle->setText(waiting ? tr("Waiting for connection…") : underName);
	subtitle->setVisible(!subtitle->text().isEmpty());
}

// The dot on an app’s tab. On another tab a green one has nothing to explain.
bool ChatWindow::State::onLinkDot(QPoint point) const {
	const auto index = appTabs->tabAt(point);
	if (index <= 0) return false;
	const auto state = str(linkOf(appTabs->tabData(index).toString().mid(4)), "state");
	if (state.isEmpty() || state == u"needs_you" || (state == u"ok" && index != appTabs->currentIndex())) return false;
	// The picture with the dot in its corner stands at the start of the tab.
	const auto tab = appTabs->tabRect(index);
	return point.x() - tab.left() < st::title + 2 * st::gap;
}

// Answers whether messages come in from a linked app. It follows the state while it is open.
void ChatWindow::State::aboutLink(const QString &app) {
	const auto about = linkedApp(app);
	if (dialog || about.isEmpty() || str(linkOf(app), "state").isEmpty() || !needOf(app).isEmpty()) return;
	const auto name = str(about, "name");
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"linkDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(name);
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::sideWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto top = new QHBoxLayout();
	top->setSpacing(st::inset);
	const auto picture = new QLabel();
	picture->setFixedSize(st::avatar, st::avatar);
	picture->setPixmap(appIcon(str(about, "source"), name).pixmap(QSize(st::avatar, st::avatar), 3.));
	picture->setScaledContents(true);
	top->addWidget(picture);
	const auto names = new QVBoxLayout();
	names->setSpacing(0);
	const auto title = label(name, u"title"_q);
	ChatHide::plain(title);
	names->addWidget(title);
	const auto state = label({}, u"meta"_q);
	state->setObjectName(u"linkStateWords"_q);
	const auto line = new QHBoxLayout();
	line->setSpacing(st::unit);
	const auto dot = new QLabel();
	dot->setFixedSize(kDot, kDot);
	line->addWidget(dot);
	line->addWidget(state, 1);
	names->addLayout(line);
	top->addLayout(names, 1);
	box->addLayout(top);
	const auto text = label({}, {}, true);
	text->setObjectName(u"linkText"_q);
	box->addWidget(text);
	const auto more = label({}, u"meta"_q, true);
	more->setObjectName(u"linkMore"_q);
	box->addWidget(more);
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto done = button(tr("Done"), u"linkDone"_q, u"primary"_q);
	done->setDefault(true);
	connect(done, &QPushButton::clicked, popup, &QDialog::accept);
	actions->addWidget(done);
	box->addLayout(actions);
	const auto guard = QPointer<QDialog>(popup);
	linkSheet.update = [=, this] {
		if (!guard) return;
		const auto link = linkOf(app);
		const auto now = str(link, "state");
		if (now.isEmpty() || now == u"needs_you" || !needOf(app).isEmpty()) return guard->reject();
		auto mark = QPixmap(QSize(kDot, kDot) * 3);
		mark.fill(Qt::transparent);
		{
			auto p = QPainter(&mark);
			p.setRenderHint(QPainter::Antialiasing);
			drawLinkDot(p, mark.rect().adjusted(1, 1, -1, -1), now);
		}
		mark.setDevicePixelRatio(3.);
		dot->setPixmap(mark);
		state->setText(linkWords(now));
		const auto since = momentOf(link, "since_ms");
		const auto sending = tr("Messages you send now go out by themselves once the connection is back.");
		auto rest = QStringList();
		if (now == u"ok") {
			text->setText(tr("New messages arrive right away."));
			if (const auto checked = clock(momentOf(link, "checked_ms")); !checked.isEmpty()) rest.append(tr("Last checked at %1.").arg(checked));
		} else if (now == u"starting") {
			text->setText(tr("Messages can come a little late. You don’t need to do anything."));
			rest.append(sending);
			if (since) rest.append(tr("Since %1.").arg(clock(since)));
		} else {
			text->setText(nothingNew(link));
			// What waits longer than a day counts as not sent.
			if (since && QDateTime::currentMSecsSinceEpoch() - since < kDay) rest.append(sending);
			rest.append(str(link, "cause") == u"app"
				? tr("The computer you connected %1 on can be reached. Check there that %1 is open and signed in.").arg(name)
				: tr("If this takes long, check that the computer you connected %1 on is switched on, awake and has internet.").arg(name));
		}
		more->setText(rest.join(u"\n\n"_q));
		more->setVisible(!rest.isEmpty());
		// Lines that wrap get no height by themselves.
		box->activate();
		guard->setFixedHeight(box->totalHeightForWidth(st::sideWidth));
	};
	linkSheet.update();
	connect(popup, &QDialog::finished, this, [this] { linkSheet.update = nullptr; });
	popup->show();
}
