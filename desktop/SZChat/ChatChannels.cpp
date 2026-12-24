#include "ChatWindowState.h"
#include "ChatPreview.h"

#include <QtCore/QDateTime>
#include <QtCore/QFileInfo>
#include <QtGui/QClipboard>
#include <QtGui/QPainter>
#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>
#include <QtWidgets/QMenu>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

namespace {

constexpr auto kPage = 30;
constexpr auto kPictureSide = 4096;
constexpr auto kMarkText = 200;

QString moment(qint64 ms) {
	if (ms <= 0) return {};
	const auto when = QDateTime::fromMSecsSinceEpoch(ms);
	return when.toString(when.date() == QDate::currentDate() ? u"HH:mm"_q : u"MMM d HH:mm"_q);
}

QString joined(QStringList parts) {
	parts.removeAll(QString());
	return parts.join(u" · "_q);
}

QString writerName(const QJsonObject &author) {
	if (flag(author, "mine")) return QObject::tr("You");
	const auto name = str(author, "name").simplified();
	if (!name.isEmpty()) return name;
	const auto id = str(author, "friends_id");
	return id.isEmpty() ? QObject::tr("No name") : id;
}

// Says that an item is done. Pressing it says who marked it, and when.
QWidget *doneNote(const QJsonObject &item) {
	const auto done = obj(item, "done");
	if (done.isEmpty()) return nullptr;
	const auto root = panel();
	root->setObjectName(u"doneNote"_q);
	const auto box = new QVBoxLayout(root);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::line);
	const auto words = str(done, "text").simplified();
	const auto line = label(u"✅ "_q + (words.isEmpty() ? QObject::tr("Done") : words), u"name"_q, true);
	if (!words.isEmpty()) ChatHide::personal(line);
	box->addWidget(line);
	const auto who = ChatHide::personal(label(joined({ writerName(obj(done, "author")),
		flag(done, "sending") ? QObject::tr("Sending") : moment(done[u"timestamp_ms"].toInteger()) }), u"meta"_q, true));
	who->setObjectName(u"doneBy"_q);
	who->hide();
	box->addWidget(who);
	line->setFocusPolicy(Qt::TabFocus);
	tappable(line, [] { return true; }, [=] { who->setVisible(who->isHidden()); });
	return root;
}

QJsonArray ordered(const QJsonArray &items) {
	auto known = QMap<qint64, QJsonValue>();
	auto waiting = QJsonArray();
	for (const auto item : items) {
		if (const auto n = item[u"n"].toInteger()) known.insert(n, item);
		else waiting.append(item); // Written here and not sent yet. Always last.
	}
	auto result = QJsonArray();
	for (const auto &item : known) result.append(item);
	for (const auto item : waiting) result.append(item);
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
	c.layout = box;
	c.page->setAcceptDrops(true);
	c.page->installEventFilter(this);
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
	c.filter = button(tr("Open"), u"channelOpen"_q);
	c.filter->setCheckable(true);
	c.filter->setToolTip(tr("Show only what isn’t done yet"));
	c.filter->hide();
	connect(c.filter, &QPushButton::clicked, this, &State::showOpenOnly);
	top->addWidget(c.filter);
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
		if (pages->currentWidget() != channel.page) leaveChannel();
	});
}

void ChatWindow::State::leaveChannel() {
	if (channel.id.isEmpty()) return;
	channel.id.clear();
	channel.items = {};
	channel.request.clear();
	channel.open = false;
	channel.filter->setChecked(false);
	clear(channel.rows);
	draftKey.clear();
	composer->clear();
	attachmentNames->clear();
	refreshComposer();
	writerHome->insertWidget(writerHome->indexOf(voice.bar), writer);
}

QJsonObject ChatWindow::State::channelRow() const {
	for (const auto row : channel.list) {
		if (row[u"id"].toString() == channel.id) return row.toObject();
	}
	return {};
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
			if (!channel.id.isEmpty()) refreshComposer();
		}
		if (channel.id.isEmpty()) return;
		if (channelRow().isEmpty()) closeConversation();
		else channelPage(false);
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
		const auto author = obj(latest, "author");
		if (view.detail.isEmpty() && !latest.isEmpty()) view.detail = author.isEmpty() ? tr("Screenshot") : tr("Picture");
		if (!author.isEmpty()) view.detail = tr("%1: %2").arg(writerName(author), view.detail);
		const auto draft = drafts.value(u"c/"_q + key);
		if (!draft.text.isEmpty()) view.detail = tr("Draft · %1").arg(draft.text);
		else if (!draft.paths.isEmpty()) view.detail = tr("Draft · %1").arg(QFileInfo(draft.paths.first()).fileName());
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
	if (!confirm(tr("Join %1?").arg(name), tr("You can read everything in this channel and write in it too."), tr("Join"))) return;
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
	channel.follow = false;
	channel.title->setText(name);
	draftKey = u"c/"_q + key;
	channel.layout->addWidget(writer);
	showDraft(draftKey);
	pages->setCurrentWidget(channel.page);
	refreshList();
	channelPage(false);
	if (composerBar->isVisible()) composer->setFocus();
}

void ChatWindow::State::channelPage(bool older) {
	const auto key = channel.id;
	const auto before = older && !channel.items.isEmpty() ? channel.items.first()[u"n"].toInteger() : 0;
	auto fields = QJsonObject{ { u"channel_id"_q, key }, { u"limit"_q,
		older ? kPage : qBound(kPage, int(channel.items.size()) + (channel.deeper ? kPage : 5), 100) } };
	if (before) fields.insert(u"before"_q, before);
	if (channel.open) fields.insert(u"open"_q, true);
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
				const auto n = item[u"n"].toInteger();
				if (!older && (!n || n >= first)) continue;
				items.append(item);
				kept = true;
			}
			if (!older && kept) more = channel.more;
			items = ordered(items);
		}
		const auto loading = flag(result, "loading");
		// What lies further back may still be on its way. It comes with the next refresh.
		channel.deeper = loading && (older || channel.deeper);
		if (items == channel.items && more == channel.more && loading == channel.loading && !items.isEmpty()
			&& channel.writable == flag(channelRow(), "can_post")) return;
		channel.loading = loading;
		showChannel(items, more);
	});
}

QString ChatWindow::State::answerTitle(const QJsonObject &person) {
	const auto name = str(person, "name").isEmpty() ? str(person, "friends_id") : str(person, "name");
	return (str(person, "conversation_id").isEmpty() ? tr("Add %1 to answer") : tr("Message %1")).arg(name);
}

// The person who sent feedback, where they said they can be answered.
void ChatWindow::State::channelAnswer(const QJsonObject &person) {
	const auto chat = str(person, "conversation_id");
	if (!chat.isEmpty()) return open(chat, false, contact(chat));
	if (const auto id = str(person, "friends_id"); !id.isEmpty()) addFriends(id);
}

void ChatWindow::State::deleteFromChannel(const QString &item, const QString &title) {
	const auto key = channel.id;
	if (!confirm(title, tr("It disappears for everyone in this channel."), tr("Delete"))) return;
	send(u"channel_delete"_q, {{ u"channel_id"_q, key }, { u"item"_q, item }}, [=, this](bool ok, QJsonObject) {
		if (!ok || channel.id != key) return;
		auto left = QJsonArray();
		for (const auto other : std::as_const(channel.items)) {
			if (other[u"id"_q].toString() != item) left.append(other);
		}
		showChannel(left, channel.more);
		refreshChannels();
	});
}

// What can be chosen for an item: done, open again, or nothing.
QString ChatWindow::State::channelMark(const QJsonObject &item) const {
	if (!flag(channelRow(), "can_mark") || flag(item, "mark") || item[u"n"].toInteger() <= 0) return {};
	return obj(item, "done").isEmpty() ? u"mark_done"_q : u"mark_open"_q;
}

void ChatWindow::State::showOpenOnly(bool on) {
	if (channel.id.isEmpty() || channel.open == on) return;
	channel.open = on;
	channel.filter->setChecked(on);
	channel.deeper = false;
	channel.loading = true;
	showChannel({}, false);
	channelPage(false);
}

void ChatWindow::State::sendMark(const QString &item, bool done, const QString &text) {
	const auto key = channel.id;
	auto fields = QJsonObject{ { u"channel_id"_q, key }, { u"item"_q, item }, { u"done"_q, done } };
	if (!text.isEmpty()) fields.insert(u"text"_q, text);
	send(u"channel_done"_q, fields, [=, this](bool ok, QJsonObject) {
		if (!ok || channel.id != key) return;
		if (channel.open && done) {
			auto left = QJsonArray();
			for (const auto other : std::as_const(channel.items)) {
				if (other[u"id"_q].toString() != item) left.append(other);
			}
			showChannel(left, channel.more);
		}
		refreshChannels();
	});
}

void ChatWindow::State::markInChannel(const QJsonObject &item) {
	const auto entry = str(item, "id");
	const auto key = channel.id;
	if (channelMark(item) == u"mark_open") return sendMark(entry, false, {});
	if (channelMark(item).isEmpty() || dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"doneDialog"_q);
	popup->setWindowTitle(tr("Mark as done"));
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto text = new QLineEdit();
	text->setObjectName(u"doneText"_q);
	text->setPlaceholderText(tr("In which version? (optional)"));
	text->setAccessibleName(tr("In which version? (optional)"));
	box->addWidget(text);
	box->addWidget(label(tr("Everyone in this channel sees this."), u"meta"_q, true));
	const auto row = new QHBoxLayout();
	row->addStretch();
	row->addWidget(control(u"cancelDone"_q, tr("Cancel"), [popup] { popup->reject(); }));
	const auto go = button(tr("Mark as done"), u"confirmDone"_q, u"primary"_q);
	row->addWidget(go);
	box->addLayout(row);
	const auto words = [=] { return text->text().simplified(); };
	connect(text, &QLineEdit::textChanged, popup, [=] {
		// As long as the text is too long, it can’t be sent.
		go->setEnabled(words().toUcs4().size() <= kMarkText);
	});
	const auto finish = [=, this] {
		if (!go->isEnabled()) return;
		const auto said = words();
		popup->accept();
		if (channel.id == key) sendMark(entry, true, said);
	};
	connect(go, &QPushButton::clicked, popup, finish);
	connect(text, &QLineEdit::returnPressed, popup, finish);
	popup->show();
	text->setFocus();
}

// What a member wrote, drawn as a message of an ordinary chat.
QWidget *ChatWindow::State::channelPost(const QJsonObject &item, int limit) {
	const auto key = channel.id;
	const auto entry = str(item, "id");
	const auto author = obj(item, "author");
	const auto mine = flag(author, "mine");
	const auto state = str(item, "state");
	const auto image = obj(item, "image");
	const auto received = item[u"received_at_ms"].toInteger();
	auto shown = QJsonObject{
		{ u"item_id"_q, entry },
		{ u"kind"_q, image.isEmpty() ? u"message"_q : u"transfer"_q },
		{ u"direction"_q, mine ? u"out"_q : u"in"_q },
		{ image.isEmpty() ? u"text"_q : u"caption"_q, str(item, "text") },
		{ u"sent_at"_q, (received ? received : item[u"sent_at_ms"].toInteger()) / 1000 },
	};
	if (!mine) shown.insert(u"sender"_q, writerName(author));
	if (!image.isEmpty()) {
		shown.insert(u"media"_q, u"photo"_q);
		shown.insert(u"file"_q, QJsonObject{ { u"path"_q, str(item, "image_path") }, { u"name"_q, tr("Picture") } });
		shown.insert(u"thumbnail"_q, QJsonObject{ { u"width"_q, image[u"width"] }, { u"height"_q, image[u"height"] } });
	}
	if (const auto quote = obj(item, "quote"); !quote.isEmpty()) {
		const auto from = str(quote, "id");
		const auto here = std::any_of(channel.items.begin(), channel.items.end(), [&](const auto &other) {
			return other[u"id"_q].toString() == from;
		});
		const auto name = str(quote, "name");
		shown.insert(u"quote"_q, QJsonObject{ { u"sender"_q, name.isEmpty() ? tr("Feedback") : name },
			{ u"text"_q, str(quote, "text") }, { u"item_id"_q, here ? from : QString() } });
	}
	auto offers = QJsonArray();
	if (mine) {
		shown.insert(u"status_label"_q, state == u"failed" ? tr("Not sent") : state == u"sending" ? tr("Sending") : tr("Sent"));
		if (state == u"failed") {
			offers.append(QJsonObject{ { u"action"_q, u"retry_item"_q }, { u"label"_q, tr("Try again") } });
			offers.append(QJsonObject{ { u"action"_q, u"cancel_message"_q }, { u"label"_q, tr("Remove") } });
		} else {
			offers.append(QJsonObject{ { u"action"_q, u"recall_message"_q } });
		}
	}
	shown.insert(u"actions"_q, offers);
	auto options = Bubble();
	options.limit = limit;
	// One that isn’t sent yet has nothing the others could see quoted.
	options.reply = channel.writable && item[u"n"].toInteger() > 0;
	options.mark = channelMark(item);
	options.note = doneNote(item);
	options.action = [=, this](QString command, QJsonObject offer) {
		if (channel.id != key) return;
		if (command == u"reply") return startReply(shown);
		if (command == u"mark_done" || command == u"mark_open") return markInChannel(item);
		if (command == u"copy") {
			const auto words = str(item, "text");
			if (!words.isEmpty()) return QApplication::clipboard()->setText(words);
			const auto picture = ChatPreview::picture(filePath(shown));
			if (!picture.isNull()) QApplication::clipboard()->setImage(picture);
			return;
		}
		if (command == u"open_file") return openFile(str(offer, "path"));
		if (command == u"save_file") return saveFile(shown);
		if (command == u"share_file") {
			if (!ChatPreview::share(channel.history, str(offer, "path"))) notify(tr("This file is no longer on this Mac."));
			return;
		}
		if (command == u"recall_message" && state != u"sending") return deleteFromChannel(entry, tr("Delete for everyone?"));
		if (command == u"open_quote") {
			if (const auto row = channel.history->findChild<QWidget*>(u"item-"_q + str(offer, "item_id"))) {
				channel.history->ensureWidgetVisible(row);
			}
			return;
		}
		if (command == u"recall_message" && !confirm(tr("Delete this message?"),
			tr("It hasn’t been sent yet."), tr("Delete"))) return;
		if (command != u"retry_item" && command != u"cancel_message" && command != u"recall_message") return;
		send(command == u"retry_item" ? u"channel_retry"_q : u"channel_discard"_q,
			{{ u"channel_id"_q, key }, { u"item"_q, entry }}, [this](bool, QJsonObject) { refreshChannels(); });
	};
	const auto row = bubble(shown, options);
	row->setObjectName(u"item-"_q + entry);
	return row;
}

void ChatWindow::State::sendPost() {
	const auto key = draftKey;
	const auto target = channel.id;
	auto &draft = drafts[key];
	const auto text = draft.text.trimmed();
	if (text.toUcs4().size() > 8000) {
		notify(tr("This message is too long. Shorten it or send it in parts."));
		return;
	}
	auto fields = QJsonObject{{ u"channel_id"_q, target }, { u"text"_q, text }};
	auto path = QString();
	if (!draft.paths.isEmpty()) {
		auto image = ChatPreview::chosen(draft.paths.first(), kPictureSide);
		if (!image.isNull() && image.hasAlphaChannel()) {
			// JPEG has no transparency. Without this it becomes black.
			auto flat = QImage(image.size(), QImage::Format_RGB32);
			flat.fill(Qt::white);
			QPainter(&flat).drawImage(QRect(QPoint(), image.size()), image);
			image = flat;
		}
		if (!image.isNull()) path = storedPicture(image);
		if (path.isEmpty()) {
			notify(tr("SZ Chat can’t send %1. Remove it and choose another picture.").arg(QFileInfo(draft.paths.first()).fileName()));
			return;
		}
		fields.insert(u"image_path"_q, path);
	}
	if (const auto quote = str(draft.quote, "item_id"); !quote.isEmpty()) fields.insert(u"quote_item"_q, quote);
	draft.sending = true;
	refreshComposer();
	send(u"channel_post"_q, fields, [=, this](bool ok, QJsonObject) {
		if (!ok && !path.isEmpty()) QFile::remove(path);
		if (!drafts.contains(key)) return;
		if (ok) drafts.remove(key);
		else drafts[key].sending = false;
		if (ok && channel.id == target) {
			channel.follow = true;
			showOpenOnly(false); // An answer isn’t in there.
		}
		showDraft(key);
		refreshList();
		if (ok) refreshChannels();
		if (draftKey == key) composer->setFocus();
	});
}

QWidget *ChatWindow::State::channelFeedback(const QJsonObject &item, int width) {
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
	if (const auto note = doneNote(item)) column->addWidget(note);
	const auto actions = new QHBoxLayout();
	if (channel.writable) {
		actions->addWidget(control(u"replyFeedback"_q, tr("Reply"), [=, this] {
			auto answered = item;
			answered.insert(u"item_id"_q, item[u"id"_q]);
			answered.insert(u"channel_kind"_q, u"feedback"_q);
			answered.insert(u"sender"_q, tr("Feedback"));
			startReply(answered);
		}));
	}
	if (const auto mark = channelMark(item); !mark.isEmpty()) {
		actions->addWidget(control(u"markFeedback"_q, mark == u"mark_open" ? tr("Mark as open") : tr("Mark as done…"),
			[=, this] { markInChannel(item); }));
	}
	const auto person = obj(item, "reply_to");
	if (!str(person, "friends_id").isEmpty()) {
		actions->addWidget(control(u"answerFeedback"_q, answerTitle(person), [=, this] { channelAnswer(person); }));
	}
	actions->addStretch();
	const auto entry = str(item, "id");
	actions->addWidget(control(u"deleteFeedback"_q, tr("Delete"), [=, this] {
		deleteFromChannel(entry, tr("Delete this feedback?"));
	}));
	column->addLayout(actions);
	return card;
}

void ChatWindow::State::showChannel(const QJsonArray &items, bool more) {
	auto &c = channel;
	const auto key = c.id;
	const auto scroll = c.history->verticalScrollBar();
	const auto atEnd = c.items.isEmpty() || std::exchange(c.follow, false) || scroll->maximum() - scroll->value() < st::row;
	const auto below = scroll->maximum() - scroll->value();
	c.items = items;
	c.more = more;
	c.writable = flag(channelRow(), "can_post");
	c.filter->setVisible(flag(channelRow(), "can_mark"));
	clear(c.rows);
	if (more) {
		c.rows->addWidget(control(u"channelOlder"_q, tr("Earlier messages"), [this] { channelPage(true); }));
	}
	if (items.isEmpty()) c.rows->addWidget(label(c.loading ? tr("Loading…") : c.open ? tr("Everything is done") : tr("Nothing here yet"), u"day"_q), 0, Qt::AlignCenter);
	const auto view = c.history->viewport()->width() * 3 / 4;
	for (const auto value : items) {
		const auto item = value.toObject();
		if (str(item, "kind") == u"post") {
			c.rows->addWidget(channelPost(item, std::clamp(view, st::sideMin, st::messageLimit)));
		} else {
			c.rows->addWidget(channelFeedback(item, std::clamp(view, st::sideMin, st::columnWidth)), 0, Qt::AlignLeft);
		}
	}
	showAll(c.rows);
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
	auto newest = qint64();
	for (const auto item : c.items) newest = std::max(newest, item[u"n"].toInteger());
	const auto scroll = c.history->verticalScrollBar();
	if (!online || !w->isActiveWindow() || !c.page->isVisible() || c.items.isEmpty() || c.open
		|| scroll->value() != scroll->maximum()) return;
	for (const auto row : c.list) {
		if (row[u"id"].toString() != c.id || row[u"unread"].toInt() <= 0) continue;
		send(u"channel_read"_q, {{ u"channel_id"_q, c.id }, { u"n"_q, newest }},
			[this](bool ok, QJsonObject) { if (ok) refreshChannels(); });
		return;
	}
}
