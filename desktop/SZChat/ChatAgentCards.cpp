#include "ChatAgent.h"

#include <QtWidgets/QButtonGroup>
#include <QtWidgets/QScrollBar>

// What the Assistant shows in its conversation besides words: questions to the person, and what it did.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kTallest = 320;
constexpr auto kDeepest = 6;
constexpr auto kFace = 96;

// Beside the bubbles, as wide as it needs but no wider than a dialog.
QWidget *besideBubbles(QWidget *view, int most) {
	const auto line = panel();
	const auto across = new QHBoxLayout(line);
	across->setContentsMargins(0, st::unit, 0, st::unit);
	view->setMaximumWidth(most);
	across->addWidget(view, 100);
	across->addStretch(1);
	return line;
}

// The folders of a plan and who comes into them, all of it.
QWidget *tree(const QList<PlanRow> &rows) {
	const auto inside = new QWidget();
	inside->setObjectName(u"assistantPlan"_q);
	const auto box = new QVBoxLayout(inside);
	box->setContentsMargins(0, 0, st::gap, 0);
	box->setSpacing(0);
	for (const auto &row : rows) {
		const auto one = new QWidget();
		const auto lines = new QVBoxLayout(one);
		lines->setContentsMargins(std::min(row.depth, kDeepest) * st::inset, 0, 0, st::gap);
		lines->setSpacing(0);
		const auto top = new QHBoxLayout();
		top->setSpacing(st::gap);
		const auto name = ChatHide::personal(label(legible(row.name), u"name"_q, true));
		if (row.name.isEmpty()) name->hide();
		top->addWidget(name, 1);
		if (row.made) top->addWidget(label(QObject::tr("New"), u"section"_q), 0, Qt::AlignTop);
		lines->addLayout(top);
		if (!row.chats.isEmpty()) lines->addWidget(ChatHide::personal(label(legible(row.chats.join(u", "_q)), u"meta"_q, true)));
		box->addWidget(one);
	}
	return inside;
}

void scrollDown(QScrollArea *view) {
	QTimer::singleShot(0, view, [view] { view->verticalScrollBar()->setValue(view->verticalScrollBar()->maximum()); });
}

}

QWidget *ChatAgent::howLong(const QString &brief, bool lasting, std::function<void(bool)> change) {
	const auto line = panel();
	const auto across = new QHBoxLayout(line);
	across->setContentsMargins(0, 0, 0, 0);
	across->setSpacing(st::gap);
	const auto both = new QButtonGroup(line);
	for (const auto until : { false, true }) {
		const auto press = button(until ? QObject::tr("Until I turn it off") : brief, until ? u"assistantLasting"_q : u"assistantOnce"_q);
		press->setProperty("choice", true);
		press->setCheckable(true);
		press->setChecked(until == lasting);
		both->addButton(press);
		across->addWidget(press);
		QObject::connect(press, &QPushButton::toggled, line, [=](bool on) { if (on) change(until); });
	}
	across->addStretch();
	return line;
}

void ChatWindow::State::Agent::showPause() {
	if (!pause) return;
	const auto question = pause;
	if (question->view) question->view->deleteLater();
	const auto card = panel(u"card"_q);
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::inset, st::inset, st::inset, st::inset);
	box->setSpacing(st::gap);
	const auto answer = [question](int choice, const QString &text = {}) {
		if (!question->answer) return;
		const auto done = std::exchange(question->answer, nullptr);
		done({ choice, text, question->so.lasting });
	};
	const auto asking = question->kind == Pause::Kind::Asking;
	const auto title = ChatHide::personal(label(legible(question->title), asking ? QString() : u"name"_q, true));
	title->setObjectName(u"assistantQuestion"_q);
	box->addWidget(title);
	if (!question->picture.isNull()) {
		const auto face = new Avatar({}, {}, kFace);
		face->setObjectName(u"assistantPicture"_q);
		face->setAccessibleName(tr("The new picture"));
		face->setPicture(question->picture);
		box->addWidget(face, 0, Qt::AlignLeft);
	}
	if (!question->detail.isEmpty()) {
		const auto quiet = question->kind != Pause::Kind::Card;
		const auto detail = ChatHide::personal(label(question->detail, quiet ? u"meta"_q : QString(), true));
		detail->setObjectName(u"assistantDetail"_q);
		box->addWidget(detail);
	}
	if (!question->rows.isEmpty()) box->addWidget(tree(question->rows));
	const auto bottom = new QHBoxLayout();
	const auto choice = [&](const QString &name, const QString &text, int value, bool primary = false) {
		const auto press = button(text, name, primary ? u"primary"_q : QString());
		connect(press, &QPushButton::clicked, card, [=] { answer(value); });
		bottom->addWidget(press);
	};
	switch (question->kind) {
	case Pause::Kind::Card: {
		const auto note = question->again ? tr("I ask because I read text by other people in this conversation.")
			: question->unsure ? tr("You allowed this, but I’m not sure who you meant.")
			: question->searching ? tr("“Always search without asking” lets me send any words to DuckDuckGo or Bing, also from chats I read. You can take it back in Agent settings.")
			: !question->always.isEmpty() ? tr("“Always allow this” lets me %1 without asking. You can take it back in Agent settings.").arg(question->always)
			: QString();
		if (!note.isEmpty()) box->addWidget(label(note, u"meta"_q, true));
		bottom->addStretch();
		choice(u"assistantNo"_q, tr("Don’t"), Pause::kNo);
		if (question->searching) choice(u"assistantAlways"_q, tr("Always search without asking"), Pause::kAlways);
		else if (!question->always.isEmpty()) choice(u"assistantAlways"_q, tr("Always allow this"), Pause::kAlways);
		choice(u"assistantYes"_q, question->action, Pause::kYes, true);
		break;
	}
	case Pause::Kind::Reading: {
		if (question->keeps) box->addWidget(howLong(tr("Only this time"), question->so.lasting, [question](bool on) { question->so.lasting = on; }));
		bottom->addStretch();
		choice(u"assistantNo"_q, tr("No"), Pause::kNo);
		if (question->all) choice(u"assistantAll"_q, tr("All chats"), Pause::kAlways, !question->one);
		if (question->one) choice(u"assistantYes"_q, tr("This chat"), Pause::kYes, true);
		break;
	}
	case Pause::Kind::Linked:
		bottom->addStretch();
		choice(u"assistantNo"_q, tr("Not these"), Pause::kNo);
		choice(u"assistantYes"_q, tr("Continue"), Pause::kYes, true);
		break;
	case Pause::Kind::Asking: {
		for (auto i = 0; i != question->choices.size(); ++i) {
			const auto &text = question->choices.at(i);
			const auto press = ChatHide::personal(button({}, u"assistantChoice%1"_q.arg(i)));
			const auto room = st::columnWidth - 5 * st::inset;
			press->setText(press->fontMetrics().elidedText(text, Qt::ElideRight, room).replace(u'&', u"&&"_q));
			if (press->fontMetrics().horizontalAdvance(text) > room) press->setToolTip(text.toHtmlEscaped());
			press->setAccessibleName(text);
			connect(press, &QPushButton::clicked, card, [=] { answer(i); });
			box->addWidget(press);
		}
		const auto field = new QLineEdit(question->so.text);
		field->setObjectName(u"assistantAnswer"_q);
		field->setMaxLength(2000);
		field->setPlaceholderText(question->choices.isEmpty() ? tr("Your answer") : tr("Or write your answer"));
		field->setAccessibleName(field->placeholderText());
		box->addWidget(field);
		bottom->addStretch();
		choice(u"assistantSkip"_q, tr("Skip"), Pause::kSkipped);
		const auto send = button(tr("Answer"), u"assistantAnswerSend"_q, u"primary"_q);
		send->setEnabled(!question->so.text.trimmed().isEmpty());
		connect(field, &QLineEdit::textChanged, card, [=](const QString &text) {
			question->so.text = text;
			send->setEnabled(!text.trimmed().isEmpty());
		});
		const auto written = [=] { if (!field->text().trimmed().isEmpty()) answer(Pause::kWritten, field->text().trimmed()); };
		connect(field, &QLineEdit::returnPressed, card, written);
		connect(send, &QPushButton::clicked, card, written);
		bottom->addWidget(send);
		if (s->assistantComposer->hasFocus() && s->assistantComposer->toPlainText().isEmpty()) {
			QTimer::singleShot(0, field, [field] { field->setFocus(Qt::OtherFocusReason); });
		}
		break;
	}
	}
	box->addLayout(bottom);
	question->view = besideBubbles(card, st::columnWidth);
	s->assistantMessages->addWidget(question->view);
	for (const auto &part : { u"assistantPlan"_q, u"assistantDetail"_q }) {
		const auto plan = card->findChild<QWidget*>(part);
		if (!plan) continue;
		// Only here do the texts have the size they are shown with. A long one scrolls by itself.
		plan->ensurePolished();
		for (const auto text : plan->findChildren<QLabel*>()) text->ensurePolished();
		if (plan->layout()) plan->layout()->invalidate();
		if (plan->heightForWidth(st::columnWidth - 2 * st::inset) > kTallest) {
			const auto scroll = new QScrollArea();
			scroll->setFrameShape(QFrame::NoFrame);
			scroll->setWidgetResizable(true);
			scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
			scroll->setFixedHeight(kTallest);
			delete box->replaceWidget(plan, scroll);
			scroll->setWidget(plan);
			scroll->show();
			plan->show();
		}
	}
	s->assistantMessages->activate();
	scrollDown(s->assistantHistoryView);
}

void ChatWindow::State::Agent::dropPause() {
	const auto question = std::exchange(pause, nullptr);
	if (!question || !question->view) return;
	question->view->hide();
	question->view->deleteLater();
}

// One line of what was done, with Undo while it can be taken back.
void ChatWindow::State::Agent::showLine(const std::shared_ptr<Line> &line) {
	const auto card = panel(u"card"_q);
	card->setProperty("done", true);
	const auto across = new QHBoxLayout(card);
	across->setContentsMargins(st::inset, st::gap, st::gap, st::gap);
	across->setSpacing(st::gap);
	if (!line->picture.isNull() && line->state != Line::State::Undone) {
		const auto face = new Avatar({}, {}, st::avatar);
		face->setAccessibleName(tr("The new picture"));
		face->setPicture(line->picture);
		across->addWidget(face, 0, Qt::AlignVCenter);
	}
	const auto words = new QVBoxLayout();
	words->setSpacing(st::line * 2);
	const auto text = ChatHide::personal(label(legible(line->text), {}, true));
	text->setObjectName(u"assistantDone"_q);
	words->addWidget(text);
	const auto state = line->state;
	if (state == Line::State::Undone) words->addWidget(label(tr("Undone"), u"meta"_q));
	if (state == Line::State::Failed) words->addWidget(label(tr("Couldn’t undo this. It may have changed since."), u"warning"_q, true));
	across->addLayout(words, 1);
	if (line->back && state != Line::State::Undone) {
		const auto press = button(tr("Undo"), u"assistantUndo"_q);
		press->setEnabled(state != Line::State::Undoing);
		connect(press, &QPushButton::clicked, card, [=, this] { undo(beside, line); });
		across->addWidget(press, 0, Qt::AlignVCenter);
	}
	const auto view = besideBubbles(card, st::messageLimit);
	if (const auto old = line->view.data()) {
		delete s->assistantMessages->replaceWidget(old, view);
		old->hide();
		old->deleteLater();
		view->show();
	} else {
		s->assistantMessages->addWidget(view);
		scrollDown(s->assistantHistoryView);
	}
	line->view = view;
	s->assistantMessages->activate();
}

void ChatWindow::State::Agent::showState() {
	const auto works = working();
	s->assistantSend->setEnabled(!works);
	s->assistantCancel->setVisible(works);
	s->assistantAgentChooser->setEnabled(!works);
	for (const auto &name : { u"assistantSettings"_q, u"assistantChangeAccess"_q, u"assistantContext"_q, u"assistantChangeContext"_q, u"assistantDropContext"_q }) {
		if (const auto press = s->assistantPage->findChild<QPushButton*>(name)) press->setEnabled(!works);
	}
	if (works) s->assistantProblem(pause ? tr("Waiting for you") : tr("Working…"));
	s->showAccess();
}
