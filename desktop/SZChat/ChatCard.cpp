#include "ChatCard.h"
#include "ChatLink.h"
#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtCore/QSettings>
#include <QtGui/QDesktopServices>
#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>

using namespace ChatUi;

namespace {

constexpr auto kLines = 3;

QString symbol(const QString &kind) {
	return kind == u"app" ? u"app"_q : kind == u"place" ? u"nearby"_q : kind == u"contact" ? u"user"_q
		: kind == u"record" ? u"record"_q : u"link"_q;
}

QString shortened(const QString &text, const QFont &font, int width, int lines) {
	return QFontMetrics(font).elidedText(text.simplified(), Qt::ElideRight, width * lines - st::avatar);
}

QJsonObject offered(const QJsonObject &item, const QString &command) {
	for (const auto value : item[u"actions"].toArray()) {
		if (str(value.toObject(), "action") == command) return value.toObject();
	}
	return {};
}

}

QWidget *ChatUi::sharedCard(const QJsonObject &item, int width, std::function<void(QString)> action) {
	const auto card = obj(item, "card");
	const auto url = str(card, "url");
	const auto app = obj(card, "open");
#ifdef Q_OS_MACOS
	const auto direct = !str(app, "url").isEmpty();
#else
	// Nothing here opens a link in another app, so nothing offers it.
	const auto direct = false;
#endif
	const auto state = str(card, "state");
	const auto ask = url.isEmpty() && !direct && state != u"asking" ? offered(item, u"resolve_card"_q) : QJsonObject();
	const auto root = panel(u"sharedCard"_q);
	root->setAttribute(Qt::WA_StyledBackground);
	root->setStyleSheet(u"QWidget#sharedCard{background:rgba(127,140,155,40);border-radius:%1px;}"_q.arg(st::gap));
	root->setMinimumWidth(width);
	const auto column = new QVBoxLayout(root);
	column->setContentsMargins(st::gap, st::gap, st::gap, st::gap);
	column->setSpacing(st::unit);
	const auto top = new QHBoxLayout();
	top->setSpacing(st::gap);
	column->addLayout(top);
	const auto view = new QLabel();
	const auto side = st::avatar;
	view->setFixedSize(side, side);
	view->setAlignment(Qt::AlignCenter);
	const auto picture = obj(card, "picture");
	auto image = ChatPreview::thumbnail(str(picture, "path"), QSize(side, side) * qApp->devicePixelRatio(), true);
	if (image.isNull()) {
		// A symbol of ours, also while the picture is on its way.
		ChatHide::plain(view);
		image = TelegramUi::icon(symbol(str(card, "kind")), QColor(0x7F8C9B)).pixmap(st::icon, st::icon);
	} else {
		image.setDevicePixelRatio(qApp->devicePixelRatio());
	}
	view->setPixmap(image);
	top->addWidget(view, 0, Qt::AlignTop);
	const auto words = new QVBoxLayout();
	words->setSpacing(st::line);
	top->addLayout(words, 1);
	const auto room = width - 3 * st::gap - side;
	const auto add = [&](QVBoxLayout *to, const QString &text, const QString &kind) {
		const auto line = label(text, kind, true);
		line->setAlignment(Qt::AlignLeft | Qt::AlignTop);
		to->addWidget(ChatHide::personal(line));
		return line;
	};
	add(words, shortened(str(card, "title"), font(st::text, true), room, kLines), u"name"_q);
	if (const auto text = str(card, "description"); !text.isEmpty()) {
		add(words, shortened(text, font(st::small), room, kLines), u"meta"_q);
	}
	if (const auto site = str(card, "site"); !site.isEmpty()) {
		add(words, shortened(site, font(st::small), room, 1), u"meta"_q);
	}
	if (!url.isEmpty()) {
		// Where it leads, on a line and with a mark that nothing else in the card has. Its end says whose server it is.
		const auto line = new QHBoxLayout();
		line->setSpacing(st::unit);
		const auto mark = ChatHide::plain(new QLabel());
		mark->setPixmap(TelegramUi::icon(u"link"_q, QColor(0x3D8AC4)).pixmap(st::inset, st::inset));
		line->addWidget(mark);
		const auto face = font(st::small, true);
		const auto host = ChatHide::personal(label(QFontMetrics(face).elidedText(str(card, "host"), Qt::ElideLeft,
			width - 3 * st::gap - st::inset - st::unit), u"section"_q));
		host->setObjectName(u"cardHost"_q);
		host->setLayoutDirection(Qt::LeftToRight);
		line->addWidget(host, 1);
		column->addLayout(line);
	}
	if (const auto note = str(card, "note"); !note.isEmpty()) add(column, note.simplified(), u"meta"_q);
	const auto offer = [&](const QString &text, const QString &command) {
		if (text.isEmpty()) return;
		const auto choice = ChatHide::personal(button(shortened(text, font(st::small, true), width - 4 * st::gap, 1), command));
		QObject::connect(choice, &QPushButton::clicked, root, [=] { action(command); });
		column->addWidget(choice, 0, Qt::AlignLeft);
	};
	if (direct) offer(str(app, "label"), u"open_card_app"_q);
	else if (!ask.isEmpty()) offer(str(ask, "label"), u"resolve_card"_q);
	const auto press = !url.isEmpty() ? u"open_card"_q : direct ? u"open_card_app"_q : !ask.isEmpty() ? u"resolve_card"_q : QString();
	if (!press.isEmpty()) {
		root->setFocusPolicy(Qt::TabFocus);
		root->setAccessibleName(str(card, "title"));
		tappable(root, [] { return true; }, [=, guard = QPointer<QWidget>(root)] {
			if (guard) action(press);
		});
	}
	return root;
}

// Only what the person just pressed is opened, and only the address in the card.
void ChatWindow::State::cardAction(const QJsonObject &item, const QString &command) {
	const auto card = obj(item, "card");
	if (command == u"resolve_card") {
		if (offered(item, command).isEmpty()) return;
		return send(command, { { u"conversation_id"_q, id }, { u"item_id"_q, str(item, "item_id") } }, [](bool, QJsonObject) {});
	}
	if (command == u"open_card") {
		if (!ChatLink::browse(str(card, "url"))) notify(tr("Couldn’t open this link."));
		return;
	}
	const auto app = obj(card, "open");
	const auto url = str(app, "url");
	const auto failed = str(app, "failed").isEmpty() ? tr("Couldn’t open this link.") : str(app, "failed");
	const auto program = ChatLink::program(url);
	if (program.path.isEmpty()) return notify(failed);
	const auto source = str(obj(conversation, "app"), "id");
	const auto known = u"cards/open/"_q + QString::fromLatin1(source.toUtf8().toHex());
	auto settings = QSettings();
	// The Mac doesn’t ask before another program opens. Another program is asked for again.
	if (source.isEmpty() || settings.value(known).toString() != program.id) {
		const auto active = chatToken;
		if (!confirm(tr("Open %1?").arg(program.name), tr("This link opens in another app."), tr("Open")) || active != chatToken) return;
		if (!source.isEmpty()) settings.setValue(known, program.id);
	}
	ChatLink::open(url, program, [=, guard = QPointer<ChatWindow>(w), this] {
		if (guard) notify(failed);
	});
}

#ifndef Q_OS_MACOS
bool ChatLink::browse(const QString &url) {
	const auto target = QUrl(url, QUrl::StrictMode);
	return target.isValid() && target.scheme() == u"https" && !target.host().isEmpty() && QDesktopServices::openUrl(target);
}

// There the system can’t say which program would open.
ChatLink::Program ChatLink::program(const QString &) {
	return {};
}

void ChatLink::open(const QString &, const Program &, std::function<void()> failed) {
	failed();
}
#endif
