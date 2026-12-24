#include "ChatWindowState.h"
#include "ChatPreview.h"

#include <QtCore/QDateTime>
#include <QtWidgets/QHBoxLayout>
#include <QtWidgets/QMenu>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

namespace {

constexpr auto kPage = 30;

QString moment(qint64 ms) {
	if (ms <= 0) return {};
	const auto when = QDateTime::fromMSecsSinceEpoch(ms);
	return when.toString(when.date() == QDate::currentDate() ? u"HH:mm"_q : u"MMM d HH:mm"_q);
}

QString joined(QStringList parts) {
	parts.removeAll(QString());
	return parts.join(u" · "_q);
}

QJsonArray ordered(const QJsonArray &items) {
	auto known = QMap<qint64, QJsonValue>();
	for (const auto item : items) known.insert(item[u"n"].toInteger(), item);
	auto result = QJsonArray();
	for (const auto &item : known) result.append(item);
	return result;
}

}

void ChatWindow::State::setupChannels() {
	auto &c = channel;
	c.refresh.setSingleShot(true);
	connect(&c.refresh, &QTimer::timeout, this, &State::refreshChannels);
	c.page = panel();
	c.page->setObjectName(u"channelPage"_q);
	pages->addWidget(c.page);
	const auto box = new QVBoxLayout(c.page);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	header->setFixedHeight(st::header);
	const auto top = new QHBoxLayout(header);
	const auto back = iconButton(u"channelBack"_q, tr("Back to conversations"), u"back"_q);
	connect(back, &QPushButton::clicked, this, &State::closeConversation);
	top->addWidget(back);
	const auto icon = ChatHide::plain(new QLabel());
	icon->setPixmap(appIcon(u"!channel"_q, {}).pixmap(st::margin, st::margin));
	top->addWidget(icon);
	c.title = ChatHide::personal(label({}, u"title"_q));
	top->addWidget(c.title, 1);
	box->addWidget(header);
	c.wall = new Wallpaper();
	const auto backdrop = new QVBoxLayout(c.wall);
	backdrop->setContentsMargins(0, 0, 0, 0);
	c.history = scroll(u"channelHistory"_q, &c.rows);
	c.rows->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	c.rows->setSpacing(st::gap);
	c.rows->setAlignment(Qt::AlignBottom);
	backdrop->addWidget(c.history);
	box->addWidget(c.wall, 1);
	connect(c.history->verticalScrollBar(), &QScrollBar::valueChanged, this, &State::markChannelRead);
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		if (channel.id.isEmpty() || pages->currentWidget() == channel.page) return;
		channel.id.clear();
		channel.items = {};
		channel.request.clear();
		clear(channel.rows);
	});
}

// New feedback is only fetched while the window is open.
void ChatWindow::State::watchChannels() {
	const auto watched = online && feedback.supported && w->isVisible() && !w->isMinimized();
	if (watched == channel.watched || !obj(inbox, "removed").isEmpty()) return;
	channel.watched = watched;
	if (online && feedback.supported) send(u"channels_watch"_q, {{ u"on"_q, watched }});
}

void ChatWindow::State::refreshChannels() {
	if (!online || !feedback.supported || !obj(inbox, "removed").isEmpty()) return;
	send(u"channels"_q, {}, [this](bool ok, QJsonObject result) {
		if (!ok) return;
		const auto next = result[u"channels"].toArray();
		if (next != channel.list) {
			channel.list = next;
			refreshList();
		}
		if (channel.id.isEmpty()) return;
		for (const auto row : std::as_const(channel.list)) {
			if (row[u"id"].toString() != channel.id) continue;
			channelPage(false);
			return;
		}
		closeConversation();
	});
}

void ChatWindow::State::renderChannels(const QString &query) {
	for (const auto value : std::as_const(channel.list)) {
		const auto row = value.toObject();
		const auto name = str(row, "name");
		if (!name.contains(query, Qt::CaseInsensitive)) continue;
		const auto key = str(row, "id");
		const auto latest = obj(row, "latest");
		auto view = ChatRow{ u"channel-"_q + key, name, str(latest, "text"),
			moment(latest[u"timestamp_ms"].toInteger()) };
		if (view.detail.isEmpty() && !latest.isEmpty()) view.detail = tr("Screenshot");
		view.selected = channel.id == key;
		view.count = row[u"unread"].toInt();
		view.source = u"!channel"_q;
		view.app = name;
		view.appOnly = true;
		const auto tile = rowButton(view, palette);
		connect(tile, &QAbstractButton::clicked, this, [=, this] { openChannel(key, name); });
		tile->setContextMenuPolicy(Qt::CustomContextMenu);
		connect(tile, &QWidget::customContextMenuRequested, this, [=, this](QPoint position) {
			const auto menu = new QMenu(w);
			menu->setAttribute(Qt::WA_DeleteOnClose);
			menu->addAction(tr("Remove from this Mac…"), this, [=, this] {
				if (!confirm(tr("Remove %1?").arg(name),
					tr("You can add it again with its code."), tr("Remove"))) return;
				send(u"channel_remove"_q, {{ u"channel_id"_q, key }}, [this](bool, QJsonObject) { refreshChannels(); });
			});
			menu->popup(tile->mapToGlobal(position));
		});
		rows->addWidget(tile);
	}
}

void ChatWindow::State::addChannel(const QString &link, const QString &name) {
	if (!confirm(tr("Read %1?").arg(name), tr("It will appear in your chat list."), tr("Read"))) return;
	send(u"channel_add"_q, {{ u"link"_q, link }}, [=, this](bool ok, QJsonObject) {
		if (!ok) return;
		search->clear();
		chooseFolder();
		channel.refresh.start(0);
	});
}

void ChatWindow::State::openChannel(const QString &key, const QString &name) {
	if (!online || key.isEmpty() || (!currentCall.isEmpty() && !compact)) return;
	closeConversation();
	channel.id = key;
	channel.items = {};
	channel.deeper = false;
	channel.title->setText(name);
	pages->setCurrentWidget(channel.page);
	refreshList();
	channelPage(false);
}

void ChatWindow::State::channelPage(bool older) {
	const auto key = channel.id;
	const auto before = older && !channel.items.isEmpty() ? channel.items.first()[u"n"].toInteger() : 0;
	auto fields = QJsonObject{ { u"channel_id"_q, key }, { u"limit"_q,
		older ? kPage : qBound(kPage, int(channel.items.size()) + (channel.deeper ? kPage : 5), 100) } };
	if (before) fields.insert(u"before"_q, before);
	const auto request = host->send(u"channel_items"_q, fields);
	channel.request = request;
	callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
		if (!ok || channel.request != request || channel.id != key) return;
		auto items = ordered(result[u"items"].toArray());
		// Asked for the newest: what is older than those is still on screen.
		const auto first = items.isEmpty() ? 0 : items.first()[u"n"].toInteger();
		auto more = flag(result, "more");
		if (older || more) {
			auto kept = false;
			for (const auto item : std::as_const(channel.items)) {
				if (!older && item[u"n"].toInteger() >= first) continue;
				items.append(item);
				kept = true;
			}
			if (!older && kept) more = channel.more;
			items = ordered(items);
		}
		const auto loading = flag(result, "loading");
		// What lies further back may still be on its way. It comes with the next refresh.
		channel.deeper = loading && (older || channel.deeper);
		if (items == channel.items && more == channel.more && loading == channel.loading && !items.isEmpty()) return;
		channel.loading = loading;
		showChannel(items, more);
	});
}

void ChatWindow::State::showChannel(const QJsonArray &items, bool more) {
	auto &c = channel;
	const auto key = c.id;
	const auto scroll = c.history->verticalScrollBar();
	const auto atEnd = c.items.isEmpty() || scroll->maximum() - scroll->value() < st::row;
	const auto below = scroll->maximum() - scroll->value();
	c.items = items;
	c.more = more;
	clear(c.rows);
	if (more) {
		c.rows->addWidget(control(u"channelOlder"_q, tr("Earlier feedback"), [this] { channelPage(true); }));
	}
	if (items.isEmpty()) c.rows->addWidget(label(c.loading ? tr("Loading…") : tr("No feedback yet"), u"day"_q), 0, Qt::AlignCenter);
	const auto width = std::clamp(c.history->viewport()->width() * 3 / 4, st::sideMin, st::columnWidth);
	for (const auto value : items) {
		const auto item = value.toObject();
		const auto card = panel(u"incoming"_q);
		card->setProperty("panel", false);
		card->setFixedWidth(width);
		const auto column = new QVBoxLayout(card);
		column->setContentsMargins(st::radius, st::radius, st::radius, st::gap);
		column->setSpacing(st::gap);
		const auto path = str(item, "image_path");
		const auto image = path.isEmpty() ? QImage() : ChatPreview::picture(path);
		if (!image.isNull()) {
			const auto size = image.size().scaled({ width - 2 * st::radius, st::sideWidth }, Qt::KeepAspectRatio);
			const auto ratio = w->devicePixelRatioF();
			auto shown = QPixmap::fromImage(image.scaled(size * ratio, Qt::IgnoreAspectRatio, Qt::SmoothTransformation));
			shown.setDevicePixelRatio(ratio);
			const auto open = ChatHide::personal(control(u"openFeedback"_q, {}, [=, this] {
				if (!ChatPreview::show(w, path)) notify(tr("Couldn’t open this picture."));
			}));
			open->setAccessibleName(tr("Open screenshot"));
			open->setIcon(shown);
			open->setIconSize(size);
			open->setFixedSize(size);
			open->setStyleSheet(u"padding:0;border-radius:0;"_q);
			column->addWidget(open);
		}
		const auto text = str(item, "text");
		if (!text.isEmpty()) {
			const auto body = ChatHide::personal(label(text, {}, true));
			body->setTextInteractionFlags(Qt::TextSelectableByMouse);
			column->addWidget(body);
		}
		const auto app = item[u"app"].toObject();
		const auto version = app.isEmpty() ? str(item, "app")
			: (u"SZ Chat "_q + str(app, "version")).trimmed();
		const auto system = str(item, "system");
		column->addWidget(label(joined({ version, system.isEmpty() ? str(app, "platform") : system, str(item, "device"),
			str(item, "screen"), moment(item[u"received_at_ms"].toInteger()) }), u"meta"_q, true));
		const auto actions = new QHBoxLayout();
		const auto person = obj(item, "reply_to");
		const auto id = str(person, "friends_id");
		if (!id.isEmpty()) {
			const auto name = str(person, "name").isEmpty() ? id : str(person, "name");
			const auto chat = str(person, "conversation_id");
			actions->addWidget(control(u"answerFeedback"_q,
				(chat.isEmpty() ? tr("Add %1 to answer") : tr("Message %1")).arg(name), [=, this] {
				if (!chat.isEmpty()) return open(chat, false, contact(chat));
				addFriends(id);
			}));
		}
		actions->addStretch();
		const auto entry = item[u"id"_q];
		actions->addWidget(control(u"deleteFeedback"_q, tr("Delete"), [=, this] {
			if (!confirm(tr("Delete this feedback?"), tr("It disappears for everyone who reads this channel."),
				tr("Delete"))) return;
			send(u"channel_delete"_q, {{ u"channel_id"_q, key }, { u"item"_q, entry }}, [=, this](bool ok, QJsonObject) {
				if (!ok || channel.id != key) return;
				auto left = QJsonArray();
				for (const auto other : std::as_const(channel.items)) {
					if (other[u"id"_q] != entry) left.append(other);
				}
				showChannel(left, channel.more);
				refreshChannels();
			});
		}));
		column->addLayout(actions);
		c.rows->addWidget(card, 0, Qt::AlignLeft);
	}
	c.rows->activate();
	c.history->widget()->adjustSize();
	const auto settle = [=, this] {
		if (channel.id == key) scroll->setValue(atEnd ? scroll->maximum() : scroll->maximum() - below);
	};
	settle();
	QTimer::singleShot(0, this, [=, this] {
		settle();
		markChannelRead();
	});
}

void ChatWindow::State::markChannelRead() {
	const auto &c = channel;
	const auto scroll = c.history->verticalScrollBar();
	if (!online || !w->isActiveWindow() || !c.page->isVisible() || c.items.isEmpty()
		|| scroll->value() != scroll->maximum()) return;
	for (const auto row : c.list) {
		if (row[u"id"].toString() != c.id || row[u"unread"].toInt() <= 0) continue;
		send(u"channel_read"_q, {{ u"channel_id"_q, c.id }, { u"n"_q, c.items.last()[u"n"].toInteger() }},
			[this](bool ok, QJsonObject) { if (ok) refreshChannels(); });
		return;
	}
}
