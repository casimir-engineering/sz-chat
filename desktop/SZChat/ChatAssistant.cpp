#include "ChatAgent.h"
#include "ChatSecret.h"
#include "ChatWords.h"

#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>

#include <QtWidgets/QMenu>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

namespace {
QJsonObject messageItem(const QString &role, const QString &content) {
	return {
		{ u"kind"_q, u"message"_q },
		{ u"direction"_q, role == u"user"_q ? u"out"_q : u"in"_q },
		{ u"text"_q, content },
	};
}

void plain(QLabel *label) {
	label->setTextFormat(Qt::PlainText);
	label->setOpenExternalLinks(false);
}
}

void ChatWindow::State::buildAssistantPage() {
	assistantPage = panel();
	assistantPage->setObjectName(u"assistantPage"_q);
	pages->addWidget(assistantPage);
	const auto layout = new QVBoxLayout(assistantPage);
	layout->setContentsMargins(0, 0, 0, 0);
	layout->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	const auto top = new QHBoxLayout(header);
	top->setContentsMargins(st::gap, 0, st::inset, 0);
	header->setFixedHeight(st::header);
	const auto back = iconButton(u"assistantBack"_q, tr("Back to chats"), u"back"_q);
	connect(back, &QPushButton::clicked, this, [this] {
		pages->setCurrentWidget(welcomePage);
		refreshList();
	});
	top->addWidget(back);

	assistantAgentChooser = new LongCombo();
	assistantAgentChooser->setObjectName(u"assistantAgentChooser"_q);
	assistantAgentChooser->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
	assistantAgentChooser->setMinimumContentsLength(10);
	assistantAgentChooser->setAccessibleName(tr("Assistant agent"));
	connect(assistantAgentChooser, &QComboBox::currentIndexChanged, this, [this](int index) {
		if (index < 0) return;
		const auto id = assistantAgentChooser->itemData(index).toString();
		if (id == u"__new__"_q) {
			leaveTalk();
			assistantAgentId.clear();
			assistantAgentVersion = 0;
			assistantAgentData = {};
			assistantModel = u"openai/gpt-4.1-mini"_q;
			showTalk();
			assistantSettings();
		} else if (!id.isEmpty() && id != assistantAgentId) {
			// What the next message may read was the person’s choice, not the agent’s.
			const auto once = agent->once;
			selectAssistantAgent(id);
			rememberAgent();
			agent->once = once;
			showAccess();
		}
	});
	assistantAgentChooser->setFrame(false);
	top->addWidget(assistantAgentChooser);
	top->addStretch();
	assistantButton->setCheckable(true);
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		assistantButton->setChecked(pages->currentWidget() == assistantPage);
	});
	const auto settings = control(u"assistantSettings"_q, tr("Agent settings"), [this] { assistantSettings(); });
	top->addWidget(settings);
	layout->addWidget(header);
	assistantStatus = label({}, u"section"_q, true);
	assistantStatus->setObjectName(u"assistantStatus"_q);
	assistantStatus->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	assistantStatus->hide();
	const auto statusLine = new QHBoxLayout();
	statusLine->setContentsMargins(0, 0, st::gap, 0);
	statusLine->addWidget(assistantStatus, 1);
	talk.fixButton = control(u"assistantFix"_q, {}, [this] {
		const auto fix = talk.fix;
		if (fix) fix();
	});
	talk.fixButton->hide();
	statusLine->addWidget(talk.fixButton);
	assistantCancel = control(u"assistantCancelGeneration"_q, tr("Stop"), [this] { agent->stop(); });
	assistantCancel->hide();
	statusLine->addWidget(assistantCancel);
	layout->addLayout(statusLine);
	assistantHistoryView = scroll(u"assistantHistory"_q, &assistantMessages);
	assistantMessages->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	assistantMessages->setSpacing(st::unit);
	assistantMessages->setAlignment(Qt::AlignTop);
	layout->addWidget(assistantHistoryView, 1);
	// Who is at the end stays there, also when the conversation is drawn before anyone sees the page.
	const auto down = assistantHistoryView->verticalScrollBar();
	connect(down, &QScrollBar::rangeChanged, this, [down, last = 0](int, int next) mutable {
		const auto follow = down->value() >= last && !down->isSliderDown();
		last = next;
		if (follow) down->setValue(next);
	});
	const auto above = [=](QWidget *&line, QLabel *&words, const QString &name) {
		line = panel(u"assistantLine"_q);
		const auto across = new QHBoxLayout(line);
		across->setContentsMargins(st::inset, st::unit, st::inset, st::unit);
		words = label({}, u"meta"_q, true);
		words->setObjectName(name);
		plain(words);
		across->addWidget(words, 1);
		layout->addWidget(line);
		return across;
	};
	above(talk.readsLine, talk.reads, u"assistantReads"_q)
		->addWidget(control(u"assistantChangeAccess"_q, tr("Change…"), [this] { agent->access(true); }));
	const auto drop = iconButton(u"assistantDropContext"_q, tr("Don’t let it read these"), u"close"_q);
	const auto next = above(talk.onceLine, assistantContextSummary, u"assistantContextSummary"_q);
	ChatHide::personal(assistantContextSummary); // It can name a chat.
	next->addWidget(control(u"assistantChangeContext"_q, tr("Change…"), [this] { agent->access(false); }));
	next->addWidget(drop);
	connect(drop, &QPushButton::clicked, this, [this] {
		agent->once = {};
		showAccess();
	});
	talk.addedLine = panel(u"assistantLine"_q);
	talk.added = new QVBoxLayout(talk.addedLine);
	talk.added->setContentsMargins(st::inset, st::gap, st::inset, st::unit);
	talk.added->setSpacing(st::unit);
	talk.addedLine->hide();
	layout->addWidget(talk.addedLine);
	const auto bar = panel(u"composerBar"_q);
	const auto inputs = new QHBoxLayout(bar);
	inputs->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto attach = iconButton(u"assistantContext"_q, tr("Attach files or chats"), u"attach"_q);
	connect(attach, &QPushButton::clicked, this, [=, this] {
		if (assistantAgentId.isEmpty()) return;
		const auto menu = new QMenu(w);
		menu->setObjectName(u"assistantAttach"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		menu->addAction(tr("Choose files…"), this, &State::attachToTalk);
		menu->addAction(tr("Let it read chats for your next message…"), this, &State::assistantContext);
		menu->popup(attach->mapToGlobal(QPoint(0, -menu->sizeHint().height())));
	});
	inputs->addWidget(attach);
	assistantComposer = new Composer();
	assistantComposer->setObjectName(u"assistantComposer"_q);
	assistantComposer->setAccessibleName(tr("Message the assistant"));
	assistantComposer->setPlaceholderText(tr("Ask the assistant"));
	assistantComposer->setMaximumHeight(st::composerHeight * 2);
	assistantComposer->submit = [this] { submitAssistantPrompt(); };
	assistantComposer->files = [this](const QMimeData *data, bool commit) { return takeAdded(data, commit); };
	assistantHistoryView->setAcceptDrops(true);
	assistantHistoryView->installEventFilter(this);
	inputs->addWidget(assistantComposer, 1);
	assistantSend = iconButton(u"assistantSend"_q, tr("Send to assistant"), u"send"_q);
	connect(assistantSend, &QPushButton::clicked, this, &State::submitAssistantPrompt);
	inputs->addWidget(assistantSend);
	layout->addWidget(bar);
	assistantNetwork = new QNetworkAccessManager(this);
	agent = new Agent(this);
	talk.timer.setSingleShot(true);
	talk.timer.setInterval(500);
	connect(&talk.timer, &QTimer::timeout, this, &State::keepTalk);
	connect(assistantComposer, &QPlainTextEdit::textChanged, this, [this] { talk.timer.start(); });
	connect(QCoreApplication::instance(), &QCoreApplication::aboutToQuit, this, [this] {
		agent->leave();
		keepTalk();
		// The store may be open by now.
		if (translation.passing && !translation.key.isEmpty()) (void)ChatSecret::write(translation.owner, translation.key);
	});
	showTalk();
}

void ChatWindow::State::assistant() {
	if (!online || !supportsFolders || (!currentCall.isEmpty() && !compact)) return;
	if (pages->currentWidget() != assistantPage) {
		closeConversation();
		pages->setCurrentWidget(assistantPage);
	}
	assistantButton->setChecked(true);
	assistantComposer->setFocus();
}

// About the open chat: the next message may read all of it.
void ChatWindow::State::assistantHere() {
	const auto chat = grouped ? u"group:"_q + id : id;
	assistant();
	if (pages->currentWidget() == assistantPage) agent->readOnce(chat);
}

void ChatWindow::State::appendAssistantTurn(const QString &role, const QString &content, int turn) {
	if (content.isEmpty()) return;
	const auto width = std::clamp(assistantHistoryView->viewport()->width() * 3 / 4,
		st::sideMin, st::messageLimit);
	auto options = Bubble();
	options.limit = width;
	options.action = [=](QString command, QJsonObject) {
		if (command == u"copy") QApplication::clipboard()->setText(ChatWords::plain(content));
	};
	const auto row = bubble(messageItem(role, content), options);
	row->setObjectName(role == u"user"_q ? u"assistantUserBubble"_q : u"assistantReplyBubble"_q);
	// So that a chosen part of it is found again.
	if (turn < 0) turn = int(talk.turns.size()) - 1;
	row->setProperty("item", u"turn-"_q + QString::number(turn));
	assistantMessages->addWidget(row);
	assistantMessages->activate();
	QTimer::singleShot(0, this, [this] {
		assistantHistoryView->verticalScrollBar()->setValue(assistantHistoryView->verticalScrollBar()->maximum());
	});
}

void ChatWindow::State::loadAssistantAgents(QString select) {
	if (!online || !supportsFolders) return;
	const auto request = host->send(u"assistant_agents"_q);
	callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
		if (!ok) return;
		assistantAgents = result[u"agents"_q].toArray();
		assistantAgentChooser->blockSignals(true);
		assistantAgentChooser->clear();
		for (const auto &value : assistantAgents) {
			const auto agent = value.toObject();
			assistantAgentChooser->addItem(str(agent, "name"), str(agent, "id"));
		}
		assistantAgentChooser->addItem(tr("New assistant…"), u"__new__"_q);
		assistantAgentChooser->blockSignals(false);
		if (!select.isEmpty()) {
			for (const auto &value : assistantAgents) {
				if (str(value.toObject(), "id") == select) {
					selectAssistantAgent(select);
					return;
				}
			}
		}
		if (assistantAgentId.isEmpty() && !assistantAgents.isEmpty()) {
			selectAssistantAgent(lastAgent());
		} else if (!assistantAgentId.isEmpty()) {
			selectAssistantAgent(assistantAgentId);
		}
	});
}

void ChatWindow::State::selectAssistantAgent(const QString &id) {
	QJsonObject next;
	for (const auto &value : assistantAgents) {
		if (str(value.toObject(), "id") == id) { next = value.toObject(); break; }
	}
	if (next.isEmpty()) return;
	const auto other = assistantAgentId != id;
	if (other && !assistantAgentId.isEmpty()) leaveTalk();
	assistantAgentData = next;
	assistantAgentId = id;
	assistantAgentVersion = next[u"version"_q].toInt();
	assistantModel = str(next, "model");
	if (other) openTalk();
	if (other) assistantProblem(talk.ready ? QString() : tr("Your earlier conversation can’t be opened right now. What you write now isn’t saved."));
	// Another model can take other files.
	if (other || !talk.albums.value(talkFile()).isEmpty() || !talk.pending.value(talkFile()).empty()) showTalk();
	else showAccess();
	const auto index = assistantAgentChooser->findData(id);
	if (index >= 0) {
		assistantAgentChooser->blockSignals(true);
		assistantAgentChooser->setCurrentIndex(index);
		assistantAgentChooser->blockSignals(false);
	}
}

void ChatWindow::State::assistantSettings() {
	agent->settings();
}

void ChatWindow::State::assistantContext() {
	agent->access(false);
}
