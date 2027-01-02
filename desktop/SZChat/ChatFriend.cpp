#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtCore/QFileInfo>
#include <QtCore/QTimer>
#include <QtGui/QClipboard>
#include <QtGui/QDesktopServices>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QStyle>

using namespace ChatUi;

namespace {

constexpr auto kPicture = 132;

QVBoxLayout *part(QVBoxLayout *box, const QString &name) {
	const auto view = new QWidget();
	view->setAccessibleName(name);
	const auto result = new QVBoxLayout(view);
	result->setContentsMargins(0, 0, 0, 0);
	result->setSpacing(st::line);
	box->addWidget(view);
	return result;
}

void words(QVBoxLayout *box, const QString &text, const QString &kind) {
	if (!text.isEmpty()) box->addWidget(ChatHide::personal(label(text, kind, true)));
}

// Two people read it to each other or hold two screens side by side: the same rows, with digits of equal width.
void code(QVBoxLayout *box, const QString &digits, const QString &spoken) {
	if (digits.isEmpty()) return;
	const auto groups = digits.split(u' ', Qt::SkipEmptyParts);
	const auto rows = groups.size() > 4;
	const auto text = label(rows ? groups.mid(0, groups.size() / 2).join(u' ') + u'\n'
		+ groups.mid(groups.size() / 2).join(u' ') : digits, rows ? u"code"_q : u"heading"_q);
	text->setObjectName(u"comparisonCode"_q);
	text->setContentsMargins(0, st::line, 0, st::inset);
	text->setAccessibleName(spoken.isEmpty() ? digits : spoken);
	box->addWidget(ChatHide::personal(text));
}

}

// The page behind the picture of a friend: who they are, how safe the chat is, and what can be done about it. The
// library says which of that there is, and in which words.
void ChatWindow::State::friendInfo(QVBoxLayout *box, const QString &ref) {
	const auto scroll = new QScrollArea();
	scroll->setObjectName(u"friendInfo"_q);
	scroll->setWidgetResizable(true);
	scroll->setFrameShape(QFrame::NoFrame);
	scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	const auto content = panel();
	const auto page = new QVBoxLayout(content);
	page->setContentsMargins(0, 0, st::gap, 0);
	page->setSpacing(st::margin);
	scroll->setWidget(content);
	box->addWidget(scroll, 1);
	const auto doubts = new QVBoxLayout();
	doubts->setSpacing(st::margin);
	page->addLayout(doubts);

	const auto known = row(ref);
	const auto name = [this] { return str(info.data, "title"); };
	const auto picture = new Avatar(obj(known, "avatar"), str(known, "title"), kPicture);
	picture->setObjectName(u"friendPicture"_q);
	const auto photo = [this] {
		const auto now = obj(info.data, "avatar");
		return str(now, "kind") == u"image" ? str(now, "path") : QString();
	};
	tappable(picture, [=] { return !photo().isEmpty(); }, [=, this] {
		if (!ChatPreview::show(w, photo(), name())) notify(tr("Couldn’t open this picture."));
	});
	page->addWidget(picture, 0, Qt::AlignCenter);
	const auto heading = ChatHide::personal(label(legible(str(known, "title")), u"heading"_q, true));
	heading->setAlignment(Qt::AlignCenter);
	page->addWidget(heading);
	if (const auto tags = chatTagsButton(ref)) page->addWidget(tags, 0, Qt::AlignCenter);
	const auto way = label(route(known), u"meta"_q, true);
	way->setAlignment(Qt::AlignCenter);
	// It can come later, and what is below it must not move under the pointer then.
	way->ensurePolished();
	way->setMinimumHeight(way->fontMetrics().height());
	page->addWidget(way);
	const auto choices = new QHBoxLayout();
	choices->setSpacing(st::gap);
	choices->setAlignment(Qt::AlignCenter);
	const auto message = control(u"infoMessage"_q, tr("Message"), [=, this] { openChat(ref); }, true);
	choices->addWidget(message);
	addMute(choices);
	page->addLayout(choices);
	addMuteWords(page);
	addTranslate(page, ref);
	const auto facts = new QVBoxLayout();
	facts->setSpacing(st::margin);
	page->addLayout(facts);
	page->addStretch();

	info.data = known;
	info.update = [=, this, shown = std::make_shared<QJsonObject>()](const QJsonObject &data) {
		if (str(data, "conversation_id") != ref) return;
		info.data = data;
		picture->setPerson(obj(data, "avatar"), name());
		heading->setText(legible(name()));
		way->setText(route(data));
		// As long as nothing settles whether it is them, no way on stands out.
		const auto open = !obj(data, "key_change").isEmpty() && str(obj(data, "verification"), "comparison_code").isEmpty()
			&& !flag(obj(data, "verification"), "scan");
		if (const auto kind = open ? QString() : u"primary"_q; message->property("kind").toString() != kind) {
			message->setProperty("kind", kind);
			message->style()->unpolish(message);
			message->style()->polish(message);
		}
		auto told = data;
		told.remove(u"route"_q);
		// Their connection comes and goes. The rest stays in place meanwhile, with what was reached by keyboard.
		if (*shown == told) return;
		const auto doubted = !obj(*shown, "key_change").isEmpty();
		*shown = told;
		clear(doubts);
		clear(facts);
		friendFacts(doubts, facts, ref, data);
		if (!doubted && !obj(data, "key_change").isEmpty()) scroll->verticalScrollBar()->setValue(0);
	};
	info.token = host->subscribe(u"details"_q, {{ u"conversation_id"_q, ref }});
}

// Whether it is really them comes first on the page, with the code that settles it.
void ChatWindow::State::friendFacts(
		QVBoxLayout *doubts, QVBoxLayout *box, const QString &ref, const QJsonObject &data) {
	const auto checked = obj(data, "verification");
	const auto digits = str(checked, "comparison_code");
	const auto offer = [=, this](QVBoxLayout *under, const QJsonObject &action) {
		static const auto known = QStringList{ u"mark_verified"_q, u"accept_key_change"_q, u"delete_history"_q,
			u"remove_friend"_q, u"block"_q, u"unblock"_q };
		const auto command = str(action, "action");
		if (!known.contains(command)) return;
		const auto choice = control(command, str(action, "label"), [=, this] { friendAction(ref, action, digits); },
			str(action, "style") == u"primary");
		under->addWidget(choice, 0, Qt::AlignLeft);
		const auto note = str(action, "note");
		if (note.isEmpty()) return;
		const auto text = ChatHide::personal(label(note, u"meta"_q, true));
		// In line with the words of the button above, which has room around them.
		text->setContentsMargins(st::gap, 0, 0, st::inset);
		under->addWidget(text);
	};
	const auto change = obj(data, "key_change");
	if (!change.isEmpty()) {
		const auto alert = part(doubts, str(change, "title"));
		words(alert, str(change, "title"), u"warning"_q);
		words(alert, str(change, "body"), u"meta"_q);
	}
	const auto verify = [=](QVBoxLayout *place) {
		if (checked.isEmpty()) return;
		const auto line = part(place, str(checked, "label"));
		words(line, str(checked, "label"), u"name"_q);
		words(line, str(checked, "body"), flag(checked, "warning") ? u"warning"_q : u"meta"_q);
		if (const auto question = obj(checked, "question"); !question.isEmpty()) line->addWidget(scanQuestion(question));
		code(line, digits, str(checked, "comparison_code_accessibility_label"));
		offer(line, obj(checked, "action"));
#ifdef Q_OS_MACOS
		const auto scans = flag(checked, "scan");
#else
		const auto scans = false; // A picture of a code checks nobody, and there is no camera here.
#endif
		if (!scans && !flag(checked, "compare")) return;
		const auto ways = new QHBoxLayout();
		ways->setSpacing(st::gap);
		if (scans) ways->addWidget(control(u"checkScan"_q, tr("Scan QR code"), [=, this] { scanCode({}, ref); }));
		if (flag(checked, "compare")) ways->addWidget(control(u"checkCompare"_q, tr("Compare"), [=, this] { comparePage(ref); }, flag(checked, "waiting")));
		ways->addStretch();
		line->addLayout(ways);
	};
	if (!change.isEmpty()) {
		// Comparing comes before going on without it.
		verify(doubts);
		const auto line = part(doubts, str(change, "title"));
		for (const auto value : change[u"actions"_q].toArray()) {
			auto action = value.toObject();
			action.remove(u"style"_q);
			offer(line, action);
		}
	}
	const auto friendsId = str(data, "friends_id");
	if (!friendsId.isEmpty()) {
		const auto line = part(box, tr("Friends ID"));
		const auto confirmed = str(data, "id_confirmed_label");
		words(line, confirmed.isEmpty() ? tr("Friends ID") : tr("Friends ID · %1").arg(confirmed), u"meta"_q);
		const auto across = new QHBoxLayout();
		const auto text = ChatHide::personal(label(friendsId, u"name"_q, true));
		text->setTextInteractionFlags(Qt::TextSelectableByMouse);
		across->addWidget(text, 1);
		const auto copy = button(tr("Copy"), u"copyFriendsId"_q);
		copy->setAccessibleName(tr("Copy Friends ID"));
		connect(copy, &QPushButton::clicked, copy, [=] {
			QApplication::clipboard()->setText(friendsId);
			copy->setText(tr("Copied"));
			QTimer::singleShot(2000, copy, [=] { copy->setText(tr("Copy")); });
		});
		across->addWidget(copy);
		line->addLayout(across);
	}
	if (change.isEmpty()) verify(box);
	const auto files = obj(data, "auto_accept");
	if (flag(files, "available")) {
		const auto line = part(box, str(files, "title"));
		const auto on = flag(files, "enabled");
		const auto check = settingCheck(line, u"autoAccept"_q, str(files, "title"), on);
		words(line, str(files, "body"), u"meta"_q);
		connect(check, &QCheckBox::toggled, check, [=, this](bool now) {
			send(u"set_auto_accept"_q, { { u"conversation_id"_q, ref }, { u"enabled"_q, now } },
				[=, guard = QPointer<QCheckBox>(check)](bool ok, QJsonObject) {
					if (ok || !guard) return;
					const QSignalBlocker quiet(guard);
					guard->setChecked(on);
				});
		});
	}
	const auto received = obj(data, "received");
	if (!received.isEmpty()) {
		const auto line = part(box, str(received, "label"));
		words(line, str(received, "label"), u"name"_q);
		const auto path = str(obj(received, "action"), "path");
		if (!path.isEmpty()) {
			line->addWidget(control(u"showReceived"_q, str(obj(received, "action"), "label"), [=, this] {
				if (!QFileInfo::exists(path) || !QDesktopServices::openUrl(QUrl::fromLocalFile(QFileInfo(path).absolutePath()))) notify(tr("This file is no longer available."));
			}), 0, Qt::AlignLeft);
		}
	}
	const auto last = part(box, tr("Chat and friend"));
	for (const auto value : data[u"actions"_q].toArray()) {
		const auto action = value.toObject();
		// It stands with the changed key already.
		if (!change.isEmpty() && str(action, "action") == u"block") continue;
		offer(last, action);
	}
}

void ChatWindow::State::friendAction(const QString &ref, const QJsonObject &action, const QString &digits) {
	const auto command = str(action, "action");
	if (command == u"delete_history" && deletes) return deleteChat(ref);
	const auto ask = obj(action, "confirm");
	const auto option = obj(ask, "option");
	auto fields = QJsonObject{ { u"conversation_id"_q, ref } };
	if (!ask.isEmpty()) {
		auto also = false;
		if (!confirm(str(ask, "title"), str(ask, "body"), str(ask, "confirm_label"), str(option, "label"), also)) return;
		if (also && str(option, "field") == u"delete_history") fields.insert(u"delete_history"_q, true);
	} else if (command == u"block") {
		auto note = str(action, "note");
		if (note.isEmpty()) note = tr("They can’t reach you or send requests until you unblock them.");
		if (!confirm(tr("Block %1?").arg(str(info.data, "title")), note, tr("Block"))) return;
	}
	// What the person saw, so that nothing else can be trusted in its place.
	if (!digits.isEmpty() && (command == u"mark_verified" || command == u"accept_key_change")) {
		fields.insert(u"comparison_code"_q, digits);
	}
	// The question may have stood there for a while.
	if (!online || info.ref != ref) return;
	send(command, fields, [=, this](bool ok, QJsonObject) {
		if (!ok) return;
		if (command == u"remove_friend" || command == u"block") clearAlerts(ref);
		if (command != u"remove_friend") return;
		if (info.ref == ref) closeInfo();
		if (openRef() == ref) closeConversation();
	});
}

// Whether the messages of a chat are translated, for a page that doesn’t show the chat itself.
void ChatWindow::State::addTranslate(QVBoxLayout *box, const QString &ref) {
	if (!translation.supported) return;
	const auto own = ref.startsWith(u"group:"_q);
	const auto key = own ? ref.mid(6) : ref;
	const auto view = new QWidget();
	const auto line = new QVBoxLayout(view);
	line->setContentsMargins(0, 0, 0, 0);
	line->setSpacing(st::line);
	const auto check = settingCheck(line, u"infoTranslate"_q, tr("Translate this chat"), false);
	const auto where = label({}, u"meta"_q, true);
	where->setObjectName(u"infoTranslateNote"_q);
	line->addWidget(where);
	view->hide();
	box->addWidget(view);
	const auto show = [=, this](bool on, QString engine) {
		// There it is only about what the linked app itself translated.
		const auto without = withoutAi(key);
		check->setText(without ? tr("Show translated messages") : tr("Translate this chat"));
		if (without) engine.clear();
		const QSignalBlocker quiet(check);
		check->setChecked(on);
		where->setText(engine == u"openrouter"
			? (on ? tr("Messages others write here go to OpenRouter and the company behind the model.")
				: tr("Messages others write here will go to OpenRouter and the company behind the model."))
			: engine == u"relay" ? (on ? tr("Messages others write here are sent to our server, which translates them and doesn’t keep them.")
				: tr("Messages others write here will be sent to our server, which translates them and doesn’t keep them.")) : QString());
		where->setVisible(!where->text().isEmpty());
	};
	info.translate = [=, this, now = std::make_shared<QJsonObject>(), guard = QPointer<QWidget>(view)](const QJsonObject &data) {
		const auto without = withoutAi(key);
		if (!guard || (*now == data && check->property("without").toBool() == without)) return;
		*now = data;
		check->setProperty("without", without);
		view->setVisible(!data.isEmpty());
		const auto on = flag(data, "on") || flag(data, "given");
		show(on, str(data, "engine"));
		check->setProperty("known", on);
		check->setProperty("nobody", str(data, "engine").isEmpty());
	};
	connect(check, &QCheckBox::toggled, check, [=, this](bool on) {
		if (on && translation.single && check->property("nobody").toBool()) {
			// Who translates is asked first. The tick comes when it is on.
			const QSignalBlocker quiet(check);
			check->setChecked(false);
			return startTranslation(key);
		}
		check->setEnabled(false);
		send(u"translate_chat"_q, { { u"conversation_id"_q, key }, { u"on"_q, on } },
			[=, this, guard = QPointer<QCheckBox>(check)](bool ok, QJsonObject) {
				if (ok && id == key) {
					translation.seen.clear();
					watchVisible();
				}
				if (!guard) return;
				guard->setEnabled(true);
				if (ok) return;
				const QSignalBlocker quiet(guard);
				guard->setChecked(guard->property("known").toBool());
			});
	});
	if (!own) info.preview = host->subscribe(u"conversation_preview"_q, {{ u"conversation_id"_q, key }});
}
