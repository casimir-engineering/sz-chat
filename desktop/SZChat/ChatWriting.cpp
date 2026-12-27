// What the person is writing, in the language of whoever reads it: into the field, and sent by nobody but them.
#include "ChatFind.h"
#include "ChatWindowState.h"
#include "ChatTranslator.h"

#include <QtCore/QSettings>
#include <QtCore/QVariantAnimation>
#include <QtGui/QPainter>

using namespace ChatUi;

namespace {

constexpr auto kTurn = 1200;
constexpr auto kReady = 15000; // The library stays ready longer than this.

bool hasLetters(const QString &text) {
	const auto all = text.toUcs4();
	return std::any_of(all.begin(), all.end(), [](uint c) { return QChar::isLetter(c); });
}

}

// Whether the library can translate what is written, and leave messages without Chinese characters as they are.
bool ChatWindow::State::canWriteTranslated() const {
	return translation.single && translation.state.contains(u"chinese"_q);
}

bool ChatWindow::State::writingButton() const {
	return QSettings().value(keptKey("translateWriting"), true).toBool();
}

QPushButton *ChatWindow::State::buildWritingButton() {
	writing.button = iconButton(u"translateWriting"_q, tr("Translate"), u"translate"_q);
	writing.button->hide();
	connect(writing.button, &QPushButton::clicked, this, [this] {
		if (writing.key == draftKey) return;
		if (str(obj(conversation, "translate"), "write").isEmpty()) chooseWriting(writing.button);
		else writeTranslated();
	});
	writing.button->setContextMenuPolicy(Qt::CustomContextMenu);
	connect(writing.button, &QWidget::customContextMenuRequested, this, [this] { chooseWriting(writing.button); });
	return writing.button;
}

// Above the field, once its text is a translation: what the person wrote, and the way back to it.
QWidget *ChatWindow::State::buildWritingBar() {
	writing.bar = panel();
	writing.bar->setObjectName(u"writingBar"_q);
	const auto across = new QHBoxLayout(writing.bar);
	across->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto lines = new QVBoxLayout();
	lines->setSpacing(st::line);
	writing.language = control(u"writingLanguage"_q, {}, [this] { chooseWriting(writing.language); });
	writing.language->setToolTip(tr("Choose another language"));
	lines->addWidget(writing.language, 0, Qt::AlignLeft);
	writing.own = ChatHide::personal(new Elided({}, u"meta"_q));
	lines->addWidget(writing.own);
	writing.doubt = label(tr("Check the numbers and links before you send it."), u"meta"_q, true);
	writing.doubt->setObjectName(u"writingDoubt"_q);
	lines->addWidget(writing.doubt);
	across->addLayout(lines, 1);
	across->addWidget(control(u"writingUndo"_q, tr("Undo"), [this] {
		stopWriting();
		auto &draft = drafts[draftKey];
		if (draft.own.isEmpty() || draft.sending) return;
		const auto own = draft.own;
		draft.forgetOwn();
		putInField(draftKey, own);
	}));
	writing.bar->hide();
	return writing.bar;
}

void ChatWindow::State::refreshWriting() {
	if (!writing.button || !writing.bar) return;
	const auto draft = drafts.value(draftKey);
	const auto here = obj(conversation, "translate");
	const auto off = !str(translation.state, "engine").isEmpty() && !flag(translation.state, "on");
	const auto busy = !writing.key.isEmpty() && writing.key == draftKey;
	const auto to = str(here, "write");
	const auto without = withoutAi(id);
	const auto offered = !here.isEmpty() && !without && !off && canWriteTranslated() && canTranslate() && writingButton()
		&& draft.own.isEmpty() && hasLetters(draft.text);
	writing.button->setVisible(offered);
	if (offered && !draft.sending) prepareWriting(draft.text);
	writing.button->setEnabled(online && !draft.sending);
	const auto name = busy ? tr("Translating…") : to.isEmpty() ? tr("Translate") : tr("Translate to %1").arg(fullLanguage(to));
	writing.button->setToolTip(name);
	writing.button->setAccessibleName(name);
	turnWriting(busy && draft.own.isEmpty());

	writing.bar->setVisible(composerBar->isVisibleTo(writer) && !draft.own.isEmpty());
	writing.bar->setEnabled(!draft.sending);
	if (draft.own.isEmpty()) return;
	writing.language->setText(busy ? tr("Translating…") : tr("Translated to %1").arg(fullLanguage(draft.ownTo)));
	writing.language->setEnabled(online && !busy && !without);
	writing.own->setText(ChatWords::preview(draft.own));
	writing.own->setAccessibleName(ChatWords::spoken(writing.own->text()));
	writing.doubt->setVisible(draft.doubtful);
}

// Whoever writes may want it translated next. Told in time, the library is ready by then, and they wait less. It gets none
// of the words before the click.
void ChatWindow::State::prepareWriting(const QString &text) {
	if (!online || !translation.ahead || id.isEmpty()) return;
	if (writing.readied == draftKey && (writing.before == text || writing.since.elapsed() < kReady)) return;
	writing.readied = draftKey;
	writing.before = text;
	writing.since.start();
	askQuietly(u"translate_draft_near"_q, { { u"conversation_id"_q, id } }, [](bool, QJsonObject) {});
}

// The icon goes round while the words are on their way.
void ChatWindow::State::turnWriting(bool on) {
	if (on == bool(writing.turning)) return;
	if (!on) {
		delete writing.turning;
		return setIcon(writing.button, u"translate"_q, palette);
	}
	const auto still = TelegramUi::icon(u"translate"_q, palette.accent);
	const auto turning = new QVariantAnimation(writing.button);
	writing.turning = turning;
	turning->setStartValue(0.);
	turning->setEndValue(360.);
	turning->setDuration(kTurn);
	turning->setLoopCount(-1);
	connect(turning, &QVariantAnimation::valueChanged, writing.button, [=, this](const QVariant &angle) {
		const auto scale = w->devicePixelRatioF();
		auto picture = QPixmap(QSize(st::icon, st::icon) * scale);
		picture.setDevicePixelRatio(scale);
		picture.fill(Qt::transparent);
		auto p = QPainter(&picture);
		p.setRenderHint(QPainter::SmoothPixmapTransform);
		p.translate(st::icon / 2., st::icon / 2.);
		p.rotate(angle.toDouble());
		p.translate(-st::icon / 2., -st::icon / 2.);
		still.paint(&p, QRect(0, 0, st::icon, st::icon));
		p.end();
		writing.button->setIcon(picture);
	});
	turning->start();
}

void ChatWindow::State::chooseWriting(QWidget *from) {
	if (!online || draftKey.isEmpty() || !from->isVisible() || withoutAi(id)) return;
	const auto draft = drafts.value(draftKey);
	const auto now = draft.own.isEmpty() ? str(obj(conversation, "translate"), "write") : draft.ownTo;
	auto choices = QList<Choice>();
	for (const auto value : translation.state[u"languages"].toArray()) {
		const auto code = value.toString();
		choices.append({ code, fullLanguage(code), true, code == now });
	}
	if (choices.isEmpty()) return;
	const auto place = from->mapToGlobal(QPoint());
	const auto list = pickFrom(w, place, st::sideMin, choices, [=, this, key = draftKey](QString code) {
		if (key == draftKey) writeTranslated(code);
	}, tr("Write in"));
	list->setProperty("chat", id);
	translation.menu = list;
	// The field is at the bottom, so the list opens upwards.
	const auto top = w->screen()->availableGeometry().top();
	list->move(list->x(), std::max(top, place.y() - list->height() - st::unit));
}

// Puts what the draft says into another language. Another one is made from the person’s own words, not from a translation.
void ChatWindow::State::writeTranslated(const QString &to, bool agreed) {
	const auto key = draftKey;
	const auto draft = drafts.value(key);
	const auto said = draft.own.isEmpty() ? draft.text : draft.own;
	if (!online || withoutAi(id) || key.isEmpty() || draft.sending || said.trimmed().isEmpty()) return;
	const auto turn = ++writing.turn;
	const auto chat = id;
	writing.key = key;
	writing.asked = draft.text;
	refreshWriting();
	composer->setFocus(); // The click took the keys to the button, and whoever types on means the field.
	auto fields = QJsonObject{ { u"conversation_id"_q, id }, { u"text"_q, said } };
	if (!to.isEmpty()) fields.insert(u"to"_q, to);
	if (agreed) fields.insert(u"agreed"_q, true);
	const auto guard = QPointer<State>(this);
	const auto finish = [=, this](bool ok, const QJsonObject &answer, const QString &from) {
		if (!guard || writing.turn != turn) return;
		stopWriting();
		const auto text = str(answer, "text");
		if (!ok || text.trimmed().isEmpty()) return writingRefused(key, ok ? u"failed"_q : str(answer, "code"), to, from);
		// Whoever typed on keeps what they typed.
		if (!drafts.contains(key) || drafts[key].text != draft.text || drafts[key].sending) return;
		auto &now = drafts[key];
		now.own = said;
		now.ownTo = str(answer, "to");
		now.doubtful = flag(answer, "uncertain");
		putInField(key, text);
	};
	askQuietly(u"translate_draft"_q, fields, [=, this](bool ok, QJsonObject answer) {
		const auto job = obj(answer, "job");
		if (!ok || job.isEmpty()) return finish(ok, answer, {});
		const auto done = [=, this](QJsonObject result) {
			if (!guard) return;
			askQuietly(u"translate_result"_q, result, [=](bool ok, QJsonObject answer) { finish(ok, answer, str(job, "from")); });
		};
		// Stopped meanwhile: the words stay here.
		const auto over = !guard || writing.turn != turn || withoutAi(chat);
		if (!over && str(job, "engine") == u"device") ChatTranslator::answer(job, done);
		else if (!over && str(job, "engine") == u"openrouter") translateOnline(job, done);
		else done({ { u"job"_q, job[u"job"] }, { u"error"_q, u"failed"_q } });
	});
}

void ChatWindow::State::stopWriting() {
	if (writing.key.isEmpty()) return;
	++writing.turn;
	writing.key.clear();
	writing.asked.clear();
	refreshWriting();
}

// In one step to undo, where the field shows this draft.
void ChatWindow::State::putInField(const QString &key, const QString &text) {
	auto &draft = drafts[key];
	draft.text = text;
	draft.nonce.clear();
	draftTimer.start();
	if (key != draftKey) return refreshList();
	filling = true;
	auto cursor = QTextCursor(composer->document());
	cursor.select(QTextCursor::Document);
	cursor.insertText(text);
	composer->moveCursor(QTextCursor::End);
	filling = false;
	refreshComposer();
	composer->setFocus();
}

void ChatWindow::State::writingRefused(const QString &chat, const QString &code, const QString &to, const QString &from) {
	// Another chat is open meanwhile: what is asked and said here is only about the words in that one.
	if (chat != draftKey || code == u"cancelled" || withoutAi(id)) return;
	const auto engine = str(translation.state, "engine");
	if (code == u"no_language") return chooseWriting(drafts.value(chat).own.isEmpty() ? writing.button : writing.language);
	if (code == u"not_allowed") {
		const auto body = engine == u"relay"
			? tr("What you write goes to our server when you click the button, encrypted on the way. It translates it for free and doesn’t keep it.")
			: tr("What you write goes to OpenRouter and the company behind the model when you click the button. Your key pays for it.");
		translation.asking = true;
		const auto agreed = confirm(tr("Translate what you write?"), body, tr("Translate"));
		translation.asking = false;
		if (agreed && chat == draftKey) writeTranslated(to, true);
		return;
	}
	if (code == u"no_engine") {
		if (!engine.isEmpty()) return translationSettings();
		// The question there names the person’s own messages too.
		return firstTranslation([=, this] { if (chat == draftKey) writeTranslated(to, true); });
	}
	if (code == u"language" && !from.isEmpty()) {
		const auto into = !to.isEmpty() ? to : str(obj(conversation, "translate"), "write");
		return getTranslationLanguage(from, into, [=, this](bool here) { if (here && chat == draftKey) writeTranslated(to); });
	}
	if (code == u"same") {
		const auto into = !to.isEmpty() ? to : str(obj(conversation, "translate"), "write");
		return notify(into.isEmpty() ? tr("This is already in that language.") : tr("This is already in %1.").arg(fullLanguage(into)));
	}
	notify(code == u"nothing" ? tr("There’s nothing to translate.")
		: code == u"hidden" ? tr("Not translated: hidden words couldn’t be kept hidden.")
		: code == u"long" ? tr("This is too long to translate.")
		: code == u"busy" ? tr("Too many translations right now. Try again in a minute.")
		: code == u"day" ? tr("That’s all for today. Free translation works again tomorrow.")
		: code == u"credit" ? tr("Your OpenRouter credit is used up.")
		: code == u"key" ? (translationKey().isEmpty() ? tr("Add your OpenRouter key in the translation settings.") : tr("OpenRouter doesn’t accept your key."))
		: tr("Couldn’t translate this. Try again."));
}
