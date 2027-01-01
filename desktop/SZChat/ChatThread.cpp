#include "ChatWindowState.h"
#include "ChatPreview.h"
#include "ChatWords.h"

#include <QtCore/QVariantAnimation>
#include <QtGui/QClipboard>
#include <QtGui/QPainter>
#include <QtGui/QResizeEvent>
#include <QtGui/QShortcut>
#include <QtGui/QTextCursor>
#include <QtWidgets/QApplication>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QStyle>
#include <QtWidgets/QStyleOption>

using namespace ChatUi;

namespace {

constexpr auto kGoneAgain = 1500;
constexpr auto kGetting = 30000; // Longer than that nobody believes that it still starts.
constexpr auto kMarked = 2000;
constexpr auto kFading = 400;

// Behind the message somebody jumped to, for a moment. A list that is drawn again goes on with it where it was.
class JumpMark final : public QWidget {
public:
	JumpMark(QWidget *row, int shown) : QWidget(row) {
		setObjectName(u"highlightedMessage"_q);
		setAttribute(Qt::WA_TransparentForMouseEvents);
		row->installEventFilter(this);
		resize(row->size());
		lower();
		show();
		const auto fade = new QVariantAnimation(this);
		fade->setDuration(TelegramUi::motionEnabled() ? kFading : 0);
		fade->setStartValue(1.);
		fade->setEndValue(0.);
		connect(fade, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
			_strength = value.toDouble();
			update();
		});
		connect(fade, &QVariantAnimation::finished, this, &QWidget::hide);
		QTimer::singleShot(std::max(0, kMarked - shown), this, [=] {
			fade->start();
			if (shown > kMarked) fade->setCurrentTime(shown - kMarked);
		});
	}

protected:
	bool eventFilter(QObject *object, QEvent *event) override {
		if (event->type() == QEvent::Resize) resize(static_cast<QResizeEvent*>(event)->size());
		return QWidget::eventFilter(object, event);
	}

	void paintEvent(QPaintEvent *) override {
		auto option = QStyleOption();
		option.initFrom(this);
		auto p = QPainter(this);
		p.setOpacity(_strength);
		style()->drawPrimitive(QStyle::PE_Widget, &option, &p, this);
	}

private:
	double _strength = 1.;

};

}

// Still on its way, or it didn’t get there.
static bool unsent(const QJsonObject &item) {
	const auto offers = item[u"actions"].toArray();
	return std::any_of(offers.begin(), offers.end(), [](const QJsonValue &offer) {
		const auto action = offer[u"action"].toString();
		return action == u"retry_item" || action == u"cancel_message" || action == u"cancel_transfer";
	});
}

void ChatWindow::State::closeConversation() {
	stopVoice(true);
	tellTyping(u"none"_q);
	VoicePlayer::get().stop();
	closeSearch();
	stop(jump.token);
	jump = {};
	highlighted.clear();
	stop(chatToken);
	stop(profileToken);
	id.clear();
	draftKey.clear();
	conversation = {};
	grouped = false;
	picked.keys.clear();
	translation.original.clear();
	finder.turned.clear();
	watchVisible();
	clear(messages);
	composer->clear();
	attachmentNames->clear();
	pages->setCurrentWidget(welcomePage);
	refreshList();
}

void ChatWindow::State::open(
		const QString &key,
		bool groupMode,
		const QJsonObject &summary) {
	if (!online || key.isEmpty()) return;
	if (key == id && groupMode == grouped && !conversation.isEmpty()) {
		pages->setCurrentWidget(thread);
		composer->setFocus();
		return;
	}
	closeSearch();
	stop(jump.token);
	jump = {};
	const auto known = row((groupMode ? u"group:"_q : QString()) + key);
	showThread(key, groupMode, summary);
	fresh.unread = std::max(known[u"unread_count"].toInt(), int(flag(known, "unread")));
	chatToken = grouped
		? host->subscribe(u"group_conversation"_q, {{ u"group_id"_q, id }})
		: host->subscribe(u"conversation"_q, {{ u"conversation_id"_q, id }});
}

void ChatWindow::State::showThread(
		const QString &key,
		bool groupMode,
		const QJsonObject &summary) {
	stopVoice(true);
	VoicePlayer::get().stop();
	channel.open = false;
	channel.filter->setChecked(false);
	channel.filter->hide();
	highlighted.clear();
	latest->hide();
	fresh = {};
	findButton->hide();
	askButton->hide();
	stop(profileToken);
	stop(chatToken);
	grouped = groupMode;
	id = key;
	draftKey = (grouped ? u"g/"_q : u"p/"_q) + key;
	conversation = {};
	picked.keys.clear();
	translation.original.clear();
	finder.turned.clear();
	translateButton->hide();
	mentions.chat.clear();
	mentions.box->hide();
	clear(messages);
	title->setText(str(summary, "title"));
	subtitle->setObjectName(u"headerRoutes"_q);
	subtitle->setRoutes(grouped ? RouteStatus{} : routeStatus(obj(summary, "route"), obj(summary, "found")));
	sayUnderName(channelChat() ? QString() : grouped || flag(summary, "group") ? tr("Group") : linkedChat() ? QString() : route(summary));
	avatar->setPerson(obj(summary, "avatar"), title->text());
	const auto from = obj(summary, "app");
	if (channelChat()) avatar->setApp(u"!channel"_q, title->text(), true);
	else avatar->setApp(str(from, "source"), str(from, "name"));
	avatar->setToolTip(str(from, "name").toHtmlEscaped());
	members->setVisible(grouped);
	filling = true;
	composer->setPlainText(drafts.value(draftKey).text);
	composer->moveCursor(QTextCursor::End);
	filling = false;
	refreshComposer();
	pages->setCurrentWidget(thread);
	focusAlerts();
	refreshList();
	updateDial();
}

void ChatWindow::State::refreshHeaderRoutes() {
	if (id.isEmpty() || grouped || linkedChat()) return;
	// Friends publishes sightings on the list, independently of the conversation.
	// A scan can change without a single message or session changing.
	const auto row = contact(id);
	const auto header = conversation.isEmpty() ? row : obj(conversation, "header");
	const auto found = flag(row, "blocked") ? QJsonObject{} : obj(row, "found");
	subtitle->setRoutes(routeStatus(obj(header, "route"), found));
}

void ChatWindow::State::refreshThread(bool jumping) {
	if (!jumping && messages->count() && handsOn(history)) {
		threadWaits = true;
		return waitForHands();
	}
	threadWaits = false;
	const auto accepted = str(conversation, "open_conversation_id");
	if (!accepted.isEmpty() && accepted != id) {
		open(accepted, false, contact(accepted));
		return;
	}
	focusAlerts();
	findButton->setVisible(grouped
		? groupSearch && (str(conversation, "state") == u"active"
			|| str(conversation, "state") == u"unavailable")
		: obj(conversation, "request").isEmpty());
	if (findButton->isHidden() && !finder.global) closeSearch();
	const auto row = grouped ? QJsonObject() : contact(id);
	askButton->setVisible(supportsFolders && assistantPage && !withoutAi(id) && id != u"you" && !channelChat() && !flag(row, "blocked")
		&& (grouped ? str(conversation, "state") == u"active" || str(conversation, "state") == u"unavailable" : obj(conversation, "request").isEmpty()));
	updateDial();
	const auto header = grouped ? conversation : obj(conversation, "header");
	if (!str(header, "title").isEmpty()) title->setText(str(header, "title"));
	avatar->setPerson(obj(header, "avatar"), title->text());
	const auto from = obj(conversation, "app");
	if (!from.isEmpty()) {
		avatar->setApp(str(from, "source"), str(from, "name"));
		avatar->setToolTip(str(from, "name").toHtmlEscaped());
	}
	if (channelChat()) avatar->setApp(u"!channel"_q, title->text(), true);
	channel.filter->setVisible(flag(channelRow(), "can_mark"));
	members->setVisible(can("members") && (grouped || flag(conversation, "group")));
	const auto about = grouped ? tr("Group details") : tr("Members");
	members->setToolTip(about);
	members->setAccessibleName(about);
	showTranslation();
	const auto first = messages->count() == 0;
	const auto bar = history->verticalScrollBar();
	const auto position = bar->value();
	if (first) {
		place = {};
		fresh.opening = !jumping;
	} else if (!place.waiting) {
		place.end = bar->maximum() - position < st::row;
		place.key.clear();
		for (auto i = 0; i < messages->count() && !place.end; ++i) {
			const auto line = messages->itemAt(i)->widget();
			const auto key = line ? line->property("item").toString() : QString();
			if (key.isEmpty() || line->y() + line->height() <= position) continue;
			place.key = key;
			place.below = line->y() - position;
			break;
		}
	}
	place.waiting = true;
	const auto atEnd = place.end;
	const auto previous = bar->maximum();
	const auto complete = findNew();
	if (!first) noteNew(atEnd);
	else noteNew(true);
	const auto part = pickedText();
	clear(messages);
	QWidget *requestCard = nullptr;
	messages->addStretch(1);
	const auto active = chatToken;
	if (complete && flag(conversation, "has_earlier")) {
		messages->addWidget(control(u"earlier"_q, tr("Earlier messages"), [=, this] {
			if (chatToken == active) send(u"load_earlier"_q, {{ u"subscription"_q, active }});
		}), 0, Qt::AlignCenter);
	}
	if (grouped) {
		renderGroup(messages);
	} else {
		refreshHeaderRoutes();
		const auto status = str(header, "subtitle");
		// The way to a friend stays in the signs next to it. Anything else that is said there is more important.
		const auto way = status.isEmpty() || status == str(obj(header, "route"), "label");
		const auto friendly = obj(conversation, "presence");
		const auto now = str(friendly, "label");
		sayUnderName(!now.isEmpty() && (way || !str(friendly, "typing").isEmpty()) ? now
			: !status.isEmpty() || linkedChat() ? status : route(header));
		const auto request = obj(conversation, "request");
		if (!request.isEmpty()) {
			const auto card = panel(u"card"_q);
			card->setFixedWidth(std::min(st::columnWidth, history->viewport()->width() - 2 * st::margin));
			const auto box = new QVBoxLayout(card);
			box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
			box->setSpacing(st::gap);
			box->addWidget(label(str(request, "title"), u"title"_q, true));
			for (const auto key : { "subtitle", "text", "comparison_code", "code_prompt", "footnote", "error" }) {
				const auto text = str(request, key);
				if (!text.isEmpty()) {
					const auto spec = qstrcmp(key, "comparison_code") == 0 ? u"heading"_q
						: qstrcmp(key, "text") == 0 ? QString() : qstrcmp(key, "error") == 0 ? u"warning"_q : u"meta"_q;
					box->addWidget(ChatHide::personal(label(text, spec, true)));
				}
			}
			const auto controls = new QHBoxLayout();
			box->addLayout(controls);
			for (const auto value : request[u"actions"].toArray()) {
				const auto offer = value.toObject();
				const auto command = str(offer, "action");
				if (command != u"accept_request" && command != u"decline_request"
					&& command != u"cancel_request" && command != u"dismiss_request") continue;
				controls->addWidget(control(command, str(offer, "label"), [=, this] {
					if (chatToken != active || obj(conversation, "request") != request) return;
					send(command, {{ u"conversation_id"_q, id }}, [=, this, was = id](bool ok, QJsonObject) {
						if (ok && command == u"dismiss_request" && !grouped && id == was) closeConversation();
					});
				}, command == u"accept_request"));
				if (const auto note = str(offer, "note"); command == u"dismiss_request" && !note.isEmpty()) {
					box->addWidget(ChatHide::personal(label(note, u"meta"_q, true)));
				}
			}
			messages->addWidget(card, 0, Qt::AlignCenter);
			requestCard = card;
		}
	}
	if (linkedChat() && underName.isEmpty() && conversation[u"member_count"].toInt() > 0) {
		sayUnderName(tr("%1 members").arg(conversation[u"member_count"].toInt()));
	}
	auto present = QSet<QString>();
	for (const auto value : shownItems()) present.insert(itemKey(value.toObject()));
	picked.keys.removeIf([&](const QString &key) { return !present.contains(key); });
	refreshComposer();
	const auto choosing = !picked.keys.isEmpty();
	picked.bar->setVisible(choosing);
	if (const auto keys = thread->findChild<QShortcut*>(u"copyPicked"_q)) keys->setEnabled(choosing);
	if (choosing) {
		picked.count->setText(tr("%1 selected").arg(picked.keys.size()));
		auto words = true;
		auto passes = true;
		for (const auto &key : std::as_const(picked.keys)) {
			const auto item = itemWith(key);
			const auto written = !quoted(item).body.isEmpty();
			words &= written;
			passes &= written || !filePath(item).isEmpty();
		}
		picked.copy->setVisible(words);
		picked.translate->setVisible(translation.single && !withoutAi(id) && words && picked.keys.size() <= 40);
		picked.forward->setVisible(passes);
		picked.remove->setVisible(linkedChat());
	}
	const auto key = grouped ? u"messages"_q : u"items"_q;
	const auto data = conversation[key].toArray();
	auto match = QPointer<QWidget>(), begin = QPointer<QWidget>();
	auto writer = QString(); // Who wrote the message above.
	const auto limit = std::clamp(history->viewport()->width() * 3 / 4,
		st::sideMin, st::messageLimit);
	if (!complete) {
		messages->addWidget(label(tr("Loading…"), u"day"_q), 0, Qt::AlignCenter);
	} else if ((grouped && (str(conversation, "state") == u"active"
			|| str(conversation, "state") == u"unavailable"))
		|| (!grouped && obj(conversation, "request").isEmpty())) {
		auto items = QList<QJsonObject>();
		auto handles = QStringList();
		auto writers = QStringList();
		auto shapes = QList<QSize>();
		const auto inPlace = [&](const QJsonObject &item) { return grouped || linkedChat() || comesOnClick(item); };
		for (const auto value : data) {
			const auto handle = itemKey(value.toObject());
			auto item = asGetting(grouped ? groupItem(value.toObject()) : value.toObject(), handle);
			if (const auto call = linkedChat() ? callWords(str(item, "text")) : QString(); !call.isEmpty()) {
				// Messages of the same minute come without a time. A call has one always.
				const auto at = item[u"sent_ms"].toInteger();
				const auto time = at ? QDateTime::fromMSecsSinceEpoch(at).toString(u"HH:mm"_q) : timeLabel(item);
				item = { { u"kind"_q, u"event"_q }, { u"event"_q, u"call"_q }, { u"label"_q, call }, { u"time_label"_q, time } };
			}
			const auto kind = str(item, "kind");
			const auto written = kind == u"message" || kind == u"transfer";
			items.append(item);
			handles.append(handle);
			bringPhoto(handle, item);
			writers.append(!written ? QString() : str(item, "direction") + u'/' + senderKey(item) + u'/' + str(item, "sender"));
			// A reaction belongs to one photo. Keep that photo and its buttons together.
			shapes.append(channelChat() || handle.isEmpty() || !item[u"reactions"].toArray().isEmpty()
				? QSize() : albumShape(item, inPlace(item)));
		}
		// Of several in a row that weren’t sent, the line about it stands below the last.
		auto failures = QList<int>(items.size(), 1);
		for (auto i = 1; i < items.size(); ++i) {
			if (!canGoAgain(items[i]) || !canGoAgain(items[i - 1])) continue;
			failures[i] = failures[i - 1] + 1;
			failures[i - 1] = 0;
		}
		const auto without = withoutAi(id);
		const auto optionsFor = [&](const QJsonObject &item, const QString &handle) {
			auto options = Bubble();
			options.limit = limit;
			options.reply = composerBar->isVisible() && can("quote") && !(channelChat() && unsent(item));
			options.forward = options.select = !handle.isEmpty();
			options.info = supportsMesh && !linkedChat() && !handle.isEmpty();
			options.remove = linkedChat();
			options.react = !choosing && !handle.isEmpty() && can("react")
				&& !(channelChat() && (unsent(item) || flag(item, "mark")));
			options.localReactions = flag(conversation, "reactions_local");
			options.reactionChoices = conversation[u"reaction_choices"];
			options.collects = stickers.supported;
			options.makes = stickers.makes;
			options.person = !choosing && !channelChat() && !senderKey(item).isEmpty();
			if (channelChat()) {
				if (!unsent(item)) options.mark = channelMark(item);
				options.note = channelNote(item);
			}
			options.picking = choosing;
			options.original = translation.original.contains(handle);
			options.everywhere = translatedHere();
			if (arriving(item)) translation.arriving.insert(handle);
			else options.arrived = translation.arriving.remove(handle);
			options.answered = answered(quoted(item));
			options.keyless = str(obj(conversation, "translate"), "engine") == u"openrouter" && translationKey().isEmpty();
			options.slow = str(obj(conversation, "translate"), "engine") == u"relay";
			options.translate = translation.single && !without && !handle.isEmpty();
			options.quiet = translation.notNow.contains(str(obj(item, "translation"), "from"));
			options.picked = picked.keys.contains(handle);
			options.inPlace = inPlace(item);
			options.hears = voiceText.supported && !grouped && !linkedChat() && !without;
			options.hearing = voiceText.stages.value(handle);
			options.action = [=, this](QString command, QJsonObject offer) {
				if (chatToken == active) onMessageAction(item, command, offer);
			};
			return options;
		};
		// One photo, or several in one frame with their words below.
		const auto albumRow = [&](const QList<int> &members, bool joined) {
			auto photos = QList<QJsonObject>();
			auto sizes = QList<QSize>();
			auto keys = QStringList();
			auto all = true;
			for (const auto at : members) {
				photos.append(items[at]);
				sizes.append(shapes[at]);
				keys.append(handles[at]);
				all &= picked.keys.contains(handles[at]);
			}
			const auto main = photos[albumWords(photos)];
			const auto handle = keys[albumWords(photos)];
			const auto lead = albumLead(photos);
			auto options = optionsFor(lead, handle);
			const auto places = mosaic(sizes, std::min(limit - 2 * st::bubbleSide, st::sideMin));
			const auto frame = ChatHide::plain(new QWidget());
			frame->setObjectName(u"album"_q);
			auto area = QRect();
			for (auto i = 0; i < photos.size(); ++i) {
				auto own = optionsFor(photos[i], keys[i]);
				own.tile = places[i].size();
				const auto tile = bubble(photos[i], own);
				tile->setParent(frame);
				tile->move(places[i].topLeft());
				area |= places[i];
			}
			frame->setFixedSize(area.size());
			options.album = frame;
			options.joined = joined;
			options.picked = all;
			options.forward = std::any_of(photos.begin(), photos.end(), [](const QJsonObject &photo) { return !filePath(photo).isEmpty(); });
			options.action = [=, this](QString command, QJsonObject offer) {
				if (chatToken != active) return;
				if (command == u"forward") forward(keys);
				else if (command == u"delete_item") removeItems(keys);
				else if (command == u"pick") pickAll(keys);
				else onMessageAction(main, command, offer);
			};
			const auto row = bubble(lead, options);
			row->setProperty("items", keys);
			return row;
		};
		for (const auto &members : albums(items, shapes, writers)) {
			const auto item = items[members.front()];
			// The newest of them, wherever it stands in the frame.
			const auto handle = handles[*std::max_element(members.begin(), members.end())];
			const auto has = [&](const QString &key) {
				return !key.isEmpty() && std::any_of(members.begin(), members.end(), [&](int at) { return handles[at] == key; });
			};
			const auto who = writers[members.front()];
			const auto joined = !who.isEmpty() && who == writer && !has(fresh.line);
			writer = who;
			auto options = members.size() == 1 ? optionsFor(item, handle) : Bubble();
			options.joined = joined;
			if (members.size() == 1 && failures[members.front()] != 1) {
				const auto count = options.unsent = failures[members.front()];
				const auto all = items.mid(members.front() + 1 - std::max(count, 1), std::max(count, 1));
				options.action = [=, this, one = options.action](QString command, QJsonObject offer) {
					if (command != u"send_again") one(command, offer);
					else if (chatToken == active) sendAgain(all);
				};
			}
			const auto row = members.size() == 1 ? bubble(item, options) : albumRow(members, joined);
			if (handle == listenTo && !handle.isEmpty() && !filePath(item).isEmpty()) {
				listenTo.clear();
				// One that took long would start when nobody expects it any more.
				if (listenSince.elapsed() < 15000) QTimer::singleShot(0, this, [path = filePath(item)] { VoicePlayer::get().toggle(path); });
			}
			// The line with the day keeps its key wherever it goes, so nothing is found by it.
			if (str(item, "kind") != u"day") row->setProperty("item", handle);
			row->setProperty("incoming", str(item, "direction") == u"in");
			if (has(fresh.line)) {
				begin = label(tr("New messages"), u"day"_q);
				begin->setObjectName(u"newMessages"_q);
				messages->addWidget(begin, 0, Qt::AlignCenter);
			}
			if (has(highlighted)) {
				row->setObjectName(u"foundMessage"_q);
				if (marked.isValid() && marked.elapsed() < kMarked + kFading) new JumpMark(row, int(marked.elapsed()));
				match = row;
			}
			messages->addWidget(row);
		}
		if (linkedChat() && !channelChat() && data.isEmpty() && !flag(conversation, "has_earlier")) {
			// There can be years of messages in the other app.
			const auto name = str(obj(conversation, "app"), "name");
			messages->addWidget(ChatUi::notice(tr("No messages here yet") + u"\n"_q + (name.isEmpty()
				? tr("New messages appear here. Older ones may not be here yet.")
				: tr("New messages appear here. Older ones may not be here yet: look for them in %1.").arg(name)), limit), 0, Qt::AlignCenter);
		} else if (!grouped && data.isEmpty()) {
			messages->addWidget(label(!channelChat() ? tr("Start the conversation") : flag(channelRow(), "loading") ? tr("Loading…")
				: channel.open ? tr("Everything is done") : tr("No messages yet"), u"day"_q),
				0, Qt::AlignCenter);
		}
	}
	if (data.isEmpty()) messages->addStretch(1);
	const auto note = str(obj(conversation, "composer"), "note");
	if (!note.isEmpty()) {
		messages->addWidget(ChatUi::notice(note, limit), 0, Qt::AlignCenter);
	}
	showAll(messages);
	colorFound();
	if (!choosing) pickAgain(lineOf(part.item), part);
	// A centred widget gets no height for the lines that wrap.
	if (requestCard) requestCard->setFixedHeight(requestCard->layout()->totalHeightForWidth(requestCard->width()));
	messages->activate();
	const auto openAt = [=, this] {
		const auto line = lineOf(fresh.line);
		bar->setValue(line ? line->y() - st::row : bar->maximum());
		// Until now nothing had a height, which looked like the end.
		if (line) fresh.from = fresh.line;
	};
	QTimer::singleShot(0, this, [=, this] {
		if (chatToken != active) return;
		place.waiting = false;
		if (jumping && match) {
			const auto height = history->viewport()->height();
			bar->setValue(match->y() - std::max(0, (height - match->height()) / 2));
		} else if (fresh.opening || (begin && !std::exchange(fresh.placed, true))) {
			openAt();
		} else if (const auto line = jumping || atEnd ? nullptr : lineOf(place.key)) {
			bar->setValue(line->y() - place.below);
		} else {
			bar->setValue(jumping || atEnd ? bar->maximum() : position + bar->maximum() - previous);
		}
		showDown();
		markGroupRead();
		watchSeen();
		watchVisible();
	});
	if (first && !sidebar->currentIndex() && composerBar->isVisible()) composer->setFocus();
	if (first && !jumping) {
		QTimer::singleShot(48, this, [=, this] {
			if (chatToken != active) return;
			openAt();
			fresh.placed = lineOf(fresh.line);
			fresh.opening = false;
			showDown();
		});
	}
}

void ChatWindow::State::onMessageAction(
		const QJsonObject &item,
		const QString &command,
		const QJsonObject &offer) {
	const auto handle = itemKey(item);
	if (command == u"messageInfo") return messageInfo(item);
	if (command == u"send_again" || command == u"retry_item") return sendAgain({ item });
	if (command == u"mark_done" || command == u"mark_open") return markInChannel(item);
	if (command == u"person") return showPerson(senderKey(item));
	if (command == u"reply") return startReply(item);
	if (command == u"sticker_add") return addSticker(str(item, "sticker_id"));
	if (command == u"sticker_make") return makeStickers({ filePath(item) });
	if (command == u"sticker_remove") return removeSticker(str(item, "sticker_id"));
	if (command == u"copy") return copyItems({ handle });
	if (command == u"copy_translation") {
		QApplication::clipboard()->setText(ChatWords::plain(translated(item)));
		return;
	}
	if (command == u"copy_voice_text") {
		QApplication::clipboard()->setText(voiceWords(item));
		return;
	}
	if (command.startsWith(u"voice_")) return voiceTextAction(item, command);
	if (command == u"switch_translation") {
		if (finder.turned == handle) finder.turned.clear();
		if (!translation.original.remove(handle)) translation.original.insert(handle);
		return refreshThread();
	}
	if (command == u"translate_message") return translateMessages({ handle });
	if (command == u"translate_again") return translateAgain(item);
	if (command == u"forward") return forward({ handle });
	if (command == u"pick") return pick(handle);
	if (command == u"open_file") return openFile(str(offer, "path"));
	if (command == u"open_small") {
		// Where the picture itself can still be had, it comes too.
		for (const auto value : item[u"actions"].toArray()) {
			const auto fetch = value[u"action"].toString();
			if (fetch == u"fetch_from_device" || fetch == u"fetch_from_friend") return onMessageAction(item, fetch, value.toObject());
		}
		const auto name = str(obj(item, "file"), "name");
		const auto path = str(offer, "path");
		if (!ChatPreview::show(w, path, name.isEmpty() ? tr("Picture") : name, { path })) openFile({});
		return;
	}
	if (command == u"save_file") return saveFile(item);
	if (command == u"share_file") {
		if (!ChatPreview::share(history, str(offer, "path"))) notify(tr("This file is no longer on this Mac."));
		return;
	}
	if (command == u"delete_item") return removeItems({ handle });
	if (command == u"edit_message") {
		if (tooLate(handle, command)) return notify(tr("It’s too late to change this message."));
		return startEdit(item);
	}
	if (command == u"recall_message") return recall(item, offer);
	if (command == u"open_card" || command == u"open_card_app" || command == u"resolve_card") return cardAction(item, command);
	if (command == u"react") return react(item, str(offer, "emoji"), flag(offer, "local"));
	if (command == u"open_quote") return openQuoted(item);
	const auto active = chatToken;
	if (command == u"load_item") {
		return send(command, {{ u"conversation_id"_q, id }, { u"item_id"_q, str(item, "item_id") }}, [=, this](bool ok, QJsonObject) {
			if (!ok && active == chatToken) refreshThread();
		});
	}
	const auto confirmData = obj(offer, "confirm");
	const auto action = str(offer, "label");
	const auto title = confirmData.isEmpty() ? action : str(confirmData, "title");
	const auto body = confirmData.isEmpty() ? str(obj(item, "file"), "name")
		: str(confirmData, "body");
	// Getting a picture or file that was sent to you needs no second question in a linked chat,
	// and one that is on another of your own devices, or that you had before, needs none anywhere. Nor does a click on a friend’s photo.
	const auto direct = confirmData.isEmpty() && (grouped || linkedChat() || command == u"fetch_from_device" || command == u"fetch_from_friend"
		|| (command == u"accept_offer" && comesOnClick(item)));
	if (!direct && (!confirm(title, body, action) || active != chatToken)) return;
	const auto available = [&] {
		for (const auto value : shownItems()) {
			const auto current = value.toObject();
			if (itemKey(current) == itemKey(item)
				&& str(current, "transfer_id") == str(item, "transfer_id")
				&& current[u"actions"].toArray().contains(offer)) {
				return true;
			}
		}
		return false;
	};
	if (!available()) {
		notify(tr("This action is no longer available."));
		return;
	}
	const auto field = command == u"cancel_message" ? u"message_id"_q : u"transfer_id"_q;
	const auto target = str(item, field == u"transfer_id" ? "transfer_id" : "item_id");
	if (target.isEmpty()) return;
	// Somebody who clicked a voice message wants to hear it.
	if (command == u"accept_offer" && str(item, "media") == u"voice") {
		listenTo = handle;
		listenSince.start();
	}
	const auto fetches = command == u"accept_offer" || command == u"fetch_from_device" || command == u"fetch_from_friend";
	if (command == u"cancel_transfer") {
		getting.remove(handle);
		if (const auto photo = comingPhotos.take(handle); photo.window.note) photo.window.note({});
	}
	if (fetches) {
		auto &asked = getting[handle];
		asked.since.start();
		asked.failing = str(item, "state") == u"failed";
		openComing(item);
		refreshThread();
		QTimer::singleShot(kGetting + 100, Qt::PreciseTimer, this, [=, this] {
			if (active == chatToken && getting.contains(handle)) refreshThread();
		});
	}
	send(command, {{ field, target }}, [=, this](bool ok, QJsonObject) {
		if (ok) return;
		getting.remove(handle);
		if (active == chatToken) refreshThread();
	});
}

void ChatWindow::State::sendAgain(const QList<QJsonObject> &items) {
	const auto busy = !goingAgain.isEmpty();
	for (const auto &item : items) {
		const auto key = str(item, "item_id");
		if (!key.isEmpty() && !goingAgain.contains(key) && !wentAgain.contains(key)) goingAgain.append(key);
	}
	if (!busy) nextAgain();
}

// One after the other, so that they keep their order.
void ChatWindow::State::nextAgain() {
	if (goingAgain.isEmpty()) return;
	send(u"retry_item"_q, { { u"item_id"_q, goingAgain.front() } }, [this](bool, QJsonObject) {
		if (!goingAgain.isEmpty()) {
			// It can still be on the screen for a moment.
			const auto key = goingAgain.takeFirst();
			wentAgain.insert(key);
			QTimer::singleShot(kGoneAgain, this, [=, this] { wentAgain.remove(key); });
		}
		nextAgain();
	});
}

QJsonObject ChatWindow::State::asGetting(QJsonObject item, const QString &key) {
	const auto asked = getting.find(key);
	if (asked == getting.end()) return item;
	const auto failed = str(item, "state") == u"failed";
	if (!failed) asked->failing = false;
	if (failed && !asked->failing) {
		getting.erase(asked);
		return item;
	}
	auto rest = QJsonArray();
	auto offered = false;
	for (const auto value : item[u"actions"].toArray()) {
		const auto command = value[u"action"].toString();
		if (command == u"accept_offer" || command == u"fetch_from_device" || command == u"fetch_from_friend") offered = true;
		else if (command != u"decline_offer") rest.append(value);
	}
	if (asked->since.hasExpired(kGetting) || !filePath(item).isEmpty()) {
		getting.remove(key);
		if (offered) notify(tr("The download didn’t start. Try again."));
		return item;
	}
	if (!offered) return item; // On its way. Should it stop right away, it still counts as asked for.
	item.insert(u"actions"_q, rest);
	item.insert(u"state"_q, u"receiving"_q);
	item.insert(u"status_label"_q, tr("Starting…"));
	item.insert(u"progress"_q, QJsonObject{ { u"determinate"_q, false } });
	return item;
}
