#include "ChatWindowState.h"
#include "ChatWords.h"

#include <QtGui/QShortcut>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

void ChatWindow::State::buildMessageSearch() {
	const auto page = panel(u"side"_q);
	sidebar->addWidget(page);
	const auto layout = new QVBoxLayout(page);
	layout->setContentsMargins(0, 0, 0, 0);
	layout->setSpacing(0);
	const auto top = new QHBoxLayout();
	top->setContentsMargins(st::gap, st::inset, st::inset, st::gap);
	const auto back = iconButton(u"exitSearch"_q, tr("Close search"), u"back"_q);
	connect(back, &QPushButton::clicked, this, [this] { closeSearch(true); });
	top->addWidget(back);
	finder.field = new QLineEdit();
	finder.field->setObjectName(u"messageQuery"_q);
	finder.field->setAccessibleName(tr("Search this chat"));
	finder.field->setClearButtonEnabled(true);
	finder.field->setMinimumHeight(st::button);
	finder.field->setMaxLength(200);
	takesCodes(finder.field);
	top->addWidget(finder.field, 1);
	if (const auto scan = scanButton()) top->addWidget(scan);
	top->addWidget(feedbackButton());
	layout->addLayout(top);
	const auto scope = new QHBoxLayout();
	scope->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	finder.scope = new Elided({}, u"section"_q);
	scope->addWidget(finder.scope);
	layout->addLayout(scope);
	finder.list = scroll(u"matches"_q, &finder.rows);
	layout->addWidget(finder.list, 1);
	finder.debounce.setSingleShot(true);
	connect(&finder.debounce, &QTimer::timeout, this, [this] { loadMatches(0); });
	connect(finder.field, &QLineEdit::textChanged, this, [this] {
		finder.debounce.stop();
		callbacks.remove(std::exchange(finder.request, {}));
		finder.results = {};
		finder.failed = finder.more = false;
		finder.offset = 0;
		finder.selectOnReply = false;
		colorFound();
		if (!jump.message.isEmpty()) {
			stop(jump.token);
			jump = {};
		}
		if (!finder.field->text().trimmed().isEmpty()) finder.debounce.start(220);
		showMatches();
	});
	connect(finder.field, &QLineEdit::returnPressed, this, [this] { selectMatch(1); });
	for (const auto step : { -1, 1 }) {
		const auto key = step < 0 ? Qt::Key_Up : Qt::Key_Down;
		const auto shortcut = new QShortcut(QKeySequence(key), finder.field);
		shortcut->setContext(Qt::WidgetShortcut);
		connect(shortcut, &QShortcut::activated, this, [=, this] { selectMatch(step); });
	}
	connect(new QShortcut(QKeySequence(Qt::CTRL | Qt::Key_K), w),
		&QShortcut::activated, this, [this] {
			if (!currentCall.isEmpty() && !compact) return;
			closeSearch();
			search->setFocus();
			search->selectAll();
		});
}

void ChatWindow::State::findMessages(bool global) {
	if (!online || (!global && !findButton->isVisible())) return;
	if (!sidebar->currentIndex() || finder.global != global) {
		const auto before = TelegramUi::motionEnabled() ? sidebar->grab() : QPixmap();
		finder.global = global;
		finder.field->clear();
		finder.field->setPlaceholderText(grouped && !global ? tr("Messages") : tr("Messages and files"));
		finder.scope->setText(global ? tr("All chats") : tr("Search in %1").arg(title->text()));
		finder.field->setAccessibleName(finder.scope->text());
		sidebar->setCurrentIndex(1);
		if (global) finder.field->setText(search->text());
		TelegramUi::slide(sidebar, before, false);
	}
	finder.field->setFocus();
	finder.field->selectAll();
}

void ChatWindow::State::closeSearch(bool animate) {
	if (!sidebar->currentIndex()) return;
	const auto before = animate && TelegramUi::motionEnabled() ? sidebar->grab() : QPixmap();
	sidebar->setCurrentIndex(0);
	finder.field->clear();
	finder.scope->clear();
	finder.global = false;
	colorFound();
	if (turnFound({})) refreshThread();
	TelegramUi::slide(sidebar, before, true);
	if (composerBar->isVisible()) composer->setFocus();
}

void ChatWindow::State::selectMatch(int step) {
	if (finder.field->text().trimmed().isEmpty()) return;
	if (finder.debounce.isActive() || !finder.request.isEmpty()) {
		finder.selectOnReply = true;
		if (finder.debounce.isActive()) {
			finder.debounce.stop();
			loadMatches(0);
		}
		return;
	}
	const auto chat = grouped ? u"group:"_q + id : id;
	const auto size = finder.results.size();
	if (!size) return;
	auto next = qsizetype(0);
	for (auto i = qsizetype(0); i < size; ++i) {
		const auto hit = finder.results.at(i).toObject();
		if (str(hit, "conversation_id") == chat && str(hit, "message_id") == highlighted) {
			next = i + step;
			break;
		}
	}
	if (next == size && finder.more && groupSearch) {
		finder.selectOnReply = true;
		loadMatches(finder.offset);
		return;
	}
	jumpToMessage(finder.results.at((next + size) % size).toObject());
}

void ChatWindow::State::loadMatches(int offset) {
	const auto query = finder.field->text().trimmed();
	if (!online || query.isEmpty() || !sidebar->currentIndex() || !finder.request.isEmpty()) return;
	auto params = QJsonObject{
		{ u"query"_q, query },
		{ u"limit"_q, 50 },
	};
	if (finder.global) {
		if (groupSearch) params.insert(u"include_groups"_q, true);
	} else {
		params.insert(grouped ? u"group_id"_q : u"conversation_id"_q, id);
	}
	if (offset) params.insert(u"offset"_q, offset);
	finder.failed = false;
	const auto request = host->send(u"search_messages"_q, params);
	finder.request = request;
	callbacks.insert(request, [=, this](bool ok, QJsonObject data) {
		if (finder.request != request) return;
		finder.request.clear();
		finder.failed = !ok;
		const auto initial = finder.results.size();
		if (ok) {
			const auto results = data[u"results"].toArray();
			for (const auto result : results) {
				const auto hit = result.toObject();
				const auto room = str(hit, "group_id");
				const auto chat = str(hit, "conversation_id");
				if (chat.isEmpty() || carrier(chat) || str(hit, "message_id").isEmpty()) continue;
				if (!room.isEmpty() && (!groupSearch || chat != u"group:"_q + room)) continue;
				if (!finder.global && chat != (grouped ? u"group:"_q + id : id)) continue;
				finder.results.push_back(hit);
			}
			finder.offset = data[u"next_offset"].toInt(offset + int(results.size()));
			finder.more = flag(data, "more") && finder.offset > offset;
		}
		showMatches();
		if (std::exchange(finder.selectOnReply, false) && finder.results.size() > initial) {
			jumpToMessage(finder.results.at(initial).toObject());
		}
	});
	showMatches();
}

void ChatWindow::State::showMatches() {
	const auto bar = finder.list->verticalScrollBar();
	const auto position = finder.offset ? bar->value() : 0;
	clear(finder.rows);
	auto selected = QPointer<QWidget>();
	for (const auto result : finder.results) {
		const auto hit = result.toObject();
		const auto target = str(hit, "message_id");
		auto excerpt = QString();
		auto found = QList<std::pair<int, int>>();
		const auto room = !str(hit, "group_id").isEmpty();
		const auto sender = str(hit, "sender_label");
		const auto chat = str(hit, "conversation_id");
		const auto chosen = chat == (grouped ? u"group:"_q + id : id) && highlighted == target;
		if (finder.global && room) excerpt = sender.simplified() + u" · "_q;
		auto pieces = QList<ChatWords::Piece>();
		for (const auto value : hit[u"excerpt"].toArray()) pieces.append({ str(value.toObject(), "text"), flag(value.toObject(), "match") });
		for (const auto &segment : ChatWords::excerpt(pieces)) {
			const auto from = int(excerpt.size());
			// The row has one line: every gap is one space, as simplified() makes it.
			for (const auto letter : segment.text) {
				if (!letter.isSpace()) excerpt += letter;
				else if (!excerpt.isEmpty() && !excerpt.back().isSpace()) excerpt += u' ';
			}
			if (segment.match && excerpt.size() > from) found.append({ from, int(excerpt.size()) - from });
		}
		if (!excerpt.isEmpty() && excerpt.back().isSpace()) excerpt.chop(1);
		auto view = ChatRow{
			u"match-"_q + target,
			finder.global ? str(hit, "conversation_title") : sender,
			excerpt, str(hit, "time_label"),
			obj(hit, "avatar"), {}, false, chosen, finder.global && room,
		};
		if (finder.global) {
			view.about = room ? tr("group info") : tr("contact info");
			view.face = [=, this] { openInfo(chat); };
		}
		view.found = found;
		const auto tile = rowButton(view, palette);
		connect(tile, &QAbstractButton::clicked, this, [=, this] {
			if (tile->isVisible()) jumpToMessage(hit);
		});
		finder.rows->addWidget(tile);
		if (chosen) selected = tile;
	}
	auto status = QString();
	if (!finder.request.isEmpty()) {
		status = tr("Searching…");
	} else if (finder.failed || (finder.more && groupSearch)) {
		finder.rows->addWidget(control(u"moreMatches"_q,
			finder.failed ? tr("Try again") : tr("More results"),
			[this] { loadMatches(finder.offset); }), 0, Qt::AlignCenter);
	} else if (finder.more) {
		status = tr("Refine your search for more results.");
	} else if (finder.results.isEmpty() && !finder.debounce.isActive()
			&& !finder.field->text().trimmed().isEmpty()) {
		status = tr("No results");
	}
	if (!status.isEmpty()) {
		const auto hint = label(status, u"meta"_q, true);
		hint->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
		// Centred as a widget it gets no height for lines that wrap.
		hint->setAlignment(Qt::AlignCenter);
		finder.rows->addWidget(hint);
	}
	finder.rows->addStretch();
	finder.rows->activate();
	bar->setValue(position);
	if (selected && finder.field->hasFocus()) {
		QTimer::singleShot(0, this, [=, this] {
			if (selected && selected->isVisible()) finder.list->ensureWidgetVisible(selected);
		});
	}
}

// The words somebody searches for, in the messages of the open chat.
void ChatWindow::State::colorFound() {
	const auto searching = sidebar->currentIndex() && (!finder.global || !highlighted.isEmpty());
	colorTerms(history, searching ? searchTerms(finder.field->text()) : QStringList());
}

// A message that has the words only as it was written shows that for as long as the search is at it.
bool ChatWindow::State::turnFound(const QString &key) {
	const auto before = std::exchange(finder.turned, {});
	const auto back = !before.isEmpty() && translation.original.remove(before);
	if (key.isEmpty() || !sidebar->currentIndex() || translation.original.contains(key)) return back;
	const auto item = itemWith(key);
	const auto meaning = translated(item);
	const auto terms = searchTerms(finder.field->text());
	if (meaning.isEmpty() || flag(obj(item, "translation"), "uncertain")
		|| hasTerms(meaning, terms) || !hasTerms(quoted(item).body, terms)) return back;
	translation.original.insert(key);
	finder.turned = key;
	return true;
}

void ChatWindow::State::jumpToMessage(QJsonObject hit) {
	if (!online) return;
	const auto message = str(hit, "message_id");
	const auto room = hit.isEmpty() ? grouped : !str(hit, "group_id").isEmpty();
	const auto chat = hit.isEmpty() ? id : str(hit, room ? "group_id" : "conversation_id");
	if (chat.isEmpty() || (!hit.isEmpty() && message.isEmpty())) return;
	stop(jump.token);
	auto params = QJsonObject{{ room ? u"group_id"_q : u"conversation_id"_q, chat }};
	if (!message.isEmpty()) params.insert(u"message_id"_q, message);
	jump = { host->subscribe(room ? u"group_conversation"_q : u"conversation"_q, params),
		message, chat, room };
}

void ChatWindow::State::replaceHistory(QString key, QJsonObject data) {
	const auto jumping = key == jump.token;
	if (jumping) {
		if (!jump.message.isEmpty() && str(data, "highlight_item_id") != jump.message) {
			stop(jump.token);
			jump = {};
			notify(tr("Message no longer available."));
			return;
		}
		if (jump.group != grouped || jump.chat != id) {
			showThread(jump.chat, jump.group, row((jump.group ? u"group:"_q : QString()) + jump.chat));
		} else {
			stop(chatToken);
		}
		chatToken = jump.token;
		highlighted = jump.message;
		marked.start();
		channel.open = false;
		channel.filter->setChecked(false);
		jump = {};
		if (sidebar->currentIndex()) showMatches();
	}
	if (!jumping && data == conversation) return;
	conversation = data;
	if (jumping) turnFound(highlighted);
	refreshThread(jumping);
}
