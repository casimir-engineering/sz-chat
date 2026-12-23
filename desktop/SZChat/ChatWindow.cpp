#include "ChatWindowState.h"
#include "ChatCallPanel.h"
#include "MacUpdate.h"

#include <QtCore/QSettings>
#include <QtCore/QSignalBlocker>
#include <QtNetwork/QNetworkReply>
#include <QtGui/QHideEvent>
#include <QtGui/QShortcut>
#include <QtGui/QStyleHints>
#include <QtWidgets/QApplication>
#include <QtWidgets/QMenu>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QSplitter>

using namespace ChatUi;

ChatWindow::ChatWindow(FriendsClient *client, QWidget *parent)
: QMainWindow(parent)
, _state(std::make_unique<State>(this, client)) {
}

ChatWindow::~ChatWindow() = default;

void ChatWindow::reopen() {
	if (isMinimized()) setWindowState(windowState() & ~Qt::WindowMinimized);
	show();
	raise();
	activateWindow();
}

void ChatWindow::closeEvent(QCloseEvent *event) {
	if (_state) _state->endCall();
	QMainWindow::closeEvent(event);
}

void ChatWindow::hideEvent(QHideEvent *event) {
	if (_state) {
		if (event->spontaneous() || !isHidden()) _state->suspendCallVideo();
		else _state->endCall();
	}
	QMainWindow::hideEvent(event);
	if (_state) _state->focusAlerts();
}

void ChatWindow::changeEvent(QEvent *event) {
	if (event->type() == QEvent::WindowStateChange && isMinimized() && _state) {
		_state->suspendCallVideo();
	}
	QMainWindow::changeEvent(event);
	if (_state && (event->type() == QEvent::ActivationChange || event->type() == QEvent::WindowStateChange))
		_state->focusAlerts();
}

ChatWindow::State::State(ChatWindow *window, FriendsClient *client)
: w(window)
, host(client)
, mesh(client) {
	w->setWindowTitle(tr("SZ Chat"));
	w->resize(st::windowWidth, st::windowHeight);
	w->setMinimumSize(st::minWidth, st::minHeight);
	const auto root = panel();
	w->setCentralWidget(root);
	const auto layout = new QVBoxLayout(root);
	layout->setContentsMargins(0, 0, 0, 0);
	layout->setSpacing(0);
	notice = label({}, u"section"_q, true);
	notice->setAlignment(Qt::AlignCenter);
	notice->setMargin(st::gap);
	notice->hide();
	layout->addWidget(notice);
	dismiss.setSingleShot(true);
	connect(&dismiss, &QTimer::timeout, notice, &QLabel::hide);
	const auto split = new QSplitter(root);
	split->setHandleWidth(st::line);
	split->setChildrenCollapsible(false);
	installCalls(layout, split);
	sidebar = new QStackedWidget();
	const auto side = panel(u"side"_q);
	sidebar->setMinimumWidth(st::sideMin);
	sidebar->setMaximumWidth(st::sideMax);
	sidebar->addWidget(side);
	split->addWidget(sidebar);
	const auto body = panel();
	split->addWidget(body);
	split->setStretchFactor(0, 0);
	split->setStretchFactor(1, 1);
	split->setSizes({ st::sideWidth, st::windowWidth - st::sideWidth });
	buildSidebar(side);
	buildBody(body);
	buildAssistantPage();
	setupPlugins();
	buildMessageSearch();
	installAlerts();
	sunset.setInterval(60000);
	connect(&sunset, &QTimer::timeout, this, [this] {
		if (TelegramUi::sunsetDark() != palette.dark) theme();
	});
	reconnect.setSingleShot(true);
	connect(&reconnect, &QTimer::timeout, host, &FriendsClient::start);
	theme();
	connect(qApp->styleHints(), &QStyleHints::colorSchemeChanged, this,
		[this] { theme(); });
	connect(host, &FriendsClient::ready, this, &State::onReady);
	connect(host, &FriendsClient::disconnected, this, &State::onDisconnect);
	connect(host, &FriendsClient::snapshot, this, &State::onSnapshot);
	connect(host, &FriendsClient::reply, this, &State::onReply);
#ifdef Q_OS_MACOS
	connect(qApp, &QGuiApplication::applicationStateChanged, this,
		[this](Qt::ApplicationState state) {
			if (state != Qt::ApplicationActive || !returningFromSettings) return;
			returningFromSettings = false;
			if (online && tab == 1) send(u"activate"_q, {});
		});
#endif
	for (auto index = 0; index != 3; ++index) {
		const auto sequence = QKeySequence(Qt::CTRL | Qt::Key(Qt::Key_1 + index));
		connect(new QShortcut(sequence, w), &QShortcut::activated, this,
			[=, this] { if (currentCall.isEmpty() || compact) changeTab(index); });
	}
	connect(new QShortcut(QKeySequence::New, w), &QShortcut::activated,
		this, &State::newGroup);
	connect(new QShortcut(QKeySequence::Find, w), &QShortcut::activated,
		this, [this] {
			if (!currentCall.isEmpty() && !compact) return;
			if (thread->isVisible() && findButton->isVisible()) {
				findMessages();
				return;
			}
			search->setFocus();
			search->selectAll();
		});
	connect(new QShortcut(QKeySequence(Qt::Key_Escape), w),
		&QShortcut::activated, this, [this] {
			if (!currentCall.isEmpty() && !compact) {
				call->showControls();
				return;
			}
			if (sidebar->currentIndex()) closeSearch(true);
			else if (!search->text().isEmpty()) search->clear();
			else if (pages->currentWidget() != welcomePage) closeConversation();
			else changeTab(0);
		});
	refreshList();
}

QPushButton *ChatWindow::State::control(
		QString name,
		QString text,
		std::function<void()> clicked,
		bool primary) {
	const auto result = button(text, name, primary ? u"primary"_q : QString());
	connect(result, &QPushButton::clicked, this, std::move(clicked));
	return result;
}

QScrollArea *ChatWindow::State::scroll(QString name, QVBoxLayout **layout) {
	const auto view = new QScrollArea();
	view->setObjectName(name);
	view->setFrameShape(QFrame::NoFrame);
	view->setWidgetResizable(true);
	view->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	const auto content = new QWidget();
	*layout = new QVBoxLayout(content);
	(*layout)->setContentsMargins(0, 0, 0, 0);
	(*layout)->setSizeConstraint(QLayout::SetMinAndMaxSize);
	(*layout)->setSpacing(0);
	view->setWidget(content);
	return view;
}

void ChatWindow::State::buildSidebar(QWidget *side) {
	const auto left = new QVBoxLayout(side);
	left->setContentsMargins(0, 0, 0, 0);
	left->setSpacing(0);
	const auto top = new QHBoxLayout();
	top->setContentsMargins(st::gap, st::inset, st::gap, st::gap);
	const auto menu = iconButton(u"menu"_q, tr("My profile"), u"menu"_q);
	top->addWidget(menu);
	connect(menu, &QPushButton::clicked, this, [this] { profile(); });
	search = new QLineEdit();
	search->setObjectName(u"search"_q);
	search->setPlaceholderText(tr("Search chats"));
	search->setAccessibleName(tr("Search"));
	search->setClearButtonEnabled(true);
	search->setMinimumHeight(st::button);
	search->setMaxLength(200);
	connect(search, &QLineEdit::textChanged, this, &State::refreshList);
	connect(search, &QLineEdit::returnPressed, this, [this] {
		if (tab == 0 && sourceApp().isEmpty() && !search->text().trimmed().isEmpty()) findMessages(true);
	});
	top->addWidget(search, 1);
	createButton = iconButton(u"newGroup"_q, tr("New group"), u"new"_q);
	connect(createButton, &QPushButton::clicked, this, &State::newGroup);
	top->addWidget(createButton);
	left->addLayout(top);
	tabs = new TabStrip();
	tabs->changed = [this](int index) { changeTab(index); };
	left->addWidget(tabs);
	const auto folderRow = new QHBoxLayout();
	folderRow->setContentsMargins(st::gap, st::gap, st::gap, st::gap);
	folderFilter = new QComboBox();
	folderFilter->setObjectName(u"folderFilter"_q);
	folderFilter->setAccessibleName(tr("Chat folder"));
	folderFilter->addItem(tr("All chats"), QString());
	folderFilter->hide();
	connect(folderFilter, &QComboBox::currentIndexChanged, this, [this](int) {
		chooseFolder();
	});
	folderRow->addWidget(folderFilter, 1);
	folderButton = button(tr("Folders"), u"manageFolders"_q);
	folderButton->hide();
	connect(folderButton, &QPushButton::clicked, this, &State::manageFolders);
	folderRow->addWidget(folderButton);
	assistantButton = button(tr("Assistant"), u"assistant"_q);
	assistantButton->hide();
	connect(assistantButton, &QPushButton::clicked, this, &State::assistant);
	folderRow->addWidget(assistantButton);
	left->addLayout(folderRow);
	list = scroll(u"list"_q, &rows);
	left->addWidget(list, 1);
	const auto bar = panel(u"profileBar"_q);
	bar->setFixedHeight(st::header);
	const auto bottom = new QHBoxLayout(bar);
	bottom->setContentsMargins(st::inset, st::gap, st::gap, st::gap);
	const auto user = control(u"profile"_q, {}, [this] { profile(); });
	user->setAccessibleName(tr("Profile and Friends ID"));
	user->setMinimumWidth(st::avatar);
	user->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
	user->setFixedHeight(st::avatar);
	user->setFlat(true);
	user->setContentsMargins(0, 0, 0, 0);
	const auto profileRow = new QHBoxLayout(user);
	profileRow->setContentsMargins(0, 0, 0, 0);
	profileRow->setAlignment(Qt::AlignVCenter);
	self = new Avatar({}, tr("Me"), st::smallAvatar);
	profileRow->addWidget(self);
	const auto info = new QVBoxLayout();
	info->setSpacing(st::line);
	selfName = new Elided(tr("My profile"), u"name"_q);
	selfId = new Elided(tr("Friends ID"), u"meta"_q);
	info->addWidget(selfName);
	info->addWidget(selfId);
	profileRow->addLayout(info, 1);
	for (const auto child : user->findChildren<QWidget*>()) {
		child->setAttribute(Qt::WA_TransparentForMouseEvents);
	}
	bottom->addWidget(user, 1);
	themeButton = iconButton(u"theme"_q, tr("Appearance"), u"moon"_q);
	connect(themeButton, &QPushButton::clicked, this, &State::chooseTheme);
	bottom->addWidget(themeButton);
	left->addWidget(bar);
}

void ChatWindow::State::buildBody(QWidget *body) {
	const auto layout = new QVBoxLayout(body);
	layout->setContentsMargins(0, 0, 0, 0);
	pages = new QStackedWidget();
	layout->addWidget(pages);
	welcomePage = new Wallpaper();
	pages->addWidget(welcomePage);
	const auto start = new QVBoxLayout(welcomePage);
	start->setAlignment(Qt::AlignCenter);
	intro = label(tr("Connecting to Friends…"), u"day"_q);
	intro->setAlignment(Qt::AlignCenter);
	start->addWidget(intro, 0, Qt::AlignCenter);
	thread = panel();
	pages->addWidget(thread);
	const auto chat = new QVBoxLayout(thread);
	chat->setContentsMargins(0, 0, 0, 0);
	chat->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	const auto top = new QHBoxLayout(header);
	top->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	header->setFixedHeight(st::header);
	avatar = new Avatar({}, {}, st::smallAvatar);
	top->addWidget(avatar);
	const auto info = new QVBoxLayout();
	info->setSpacing(st::line);
	title = new Elided({}, u"title"_q);
	title->setObjectName(u"title"_q);
	subtitle = new Elided({}, u"section"_q);
	info->addWidget(title);
	info->addWidget(subtitle);
	top->addLayout(info, 1);
	findButton = iconButton(u"findMessages"_q, tr("Search this chat"), u"search"_q);
	connect(findButton, &QPushButton::clicked, this, [this] { findMessages(); });
	top->addWidget(findButton);
	dial = iconButton(u"call"_q, tr("Start a direct voice call"), u"call"_q);
	dial->hide();
	connect(dial, &QPushButton::clicked, this, &State::beginCall);
	top->addWidget(dial);
	members = iconButton(u"members"_q, tr("Group details"), u"group"_q);
	connect(members, &QPushButton::clicked, this, &State::groupInfo);
	top->addWidget(members);
	const auto close = iconButton(u"close"_q, tr("Close chat"), u"close"_q);
	connect(close, &QPushButton::clicked, this, &State::closeConversation);
	top->addWidget(close);
	chat->addWidget(header);
	wall = new Wallpaper();
	const auto backdrop = new QVBoxLayout(wall);
	backdrop->setContentsMargins(0, 0, 0, 0);
	history = scroll(u"history"_q, &messages);
	const auto bar = history->verticalScrollBar();
	connect(bar, &QScrollBar::rangeChanged, this, [bar, last = 0](int, int next) mutable {
		const auto follow = bar->value() >= last && !bar->isSliderDown();
		last = next;
		if (follow) bar->setValue(next);
	});
	messages->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	messages->setSpacing(st::unit);
	backdrop->addWidget(history);
	chat->addWidget(wall, 1);
	latest = control(u"latest"_q, tr("Return to latest"), [this] {
		jumpToMessage({});
	});
	latest->hide();
	chat->addWidget(latest, 0, Qt::AlignHCenter);
	attachmentBar = panel();
	const auto files = new QHBoxLayout(attachmentBar);
	attachmentNames = new Elided({}, u"section"_q);
	files->addWidget(attachmentNames, 1);
	const auto clearFiles = iconButton(u"clearFiles"_q, tr("Remove files"), u"close"_q);
	connect(clearFiles, &QPushButton::clicked, this, [this] {
		auto &draft = drafts[draftKey];
		draft.paths.clear();
		draft.nonce.clear();
		refreshComposer();
	});
	files->addWidget(clearFiles);
	chat->addWidget(attachmentBar);
	composerBar = panel(u"composerBar"_q);
	const auto inputs = new QHBoxLayout(composerBar);
	inputs->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	attach = iconButton(u"attach"_q, tr("Attach files"), u"attach"_q);
	connect(attach, &QPushButton::clicked, this, &State::attachFiles);
	inputs->addWidget(attach);
	composer = new Composer();
	composer->submit = [this] { sendDraft(); };
	inputs->addWidget(composer, 1);
	sendButton = iconButton(u"send"_q, tr("Send message"), u"send"_q);
	connect(sendButton, &QPushButton::clicked, this, &State::sendDraft);
	inputs->addWidget(sendButton);
	connect(composer, &QPlainTextEdit::textChanged, this, [this] {
		if (filling || draftKey.isEmpty()) return;
		auto &draft = drafts[draftKey];
		draft.text = composer->toPlainText();
		draft.nonce.clear();
		refreshComposer();
	});
	chat->addWidget(composerBar);
	showProfile();
}

void ChatWindow::State::chooseTheme() {
	const auto menu = new QMenu(w);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	const auto choices = QStringList{ tr("System"), tr("Light"), tr("Dark"),
		tr("Sunset · %1").arg(TelegramUi::sunsetCity()) };
	const auto selected = QSettings().value(u"appearance"_q, 0).toInt();
	for (auto i = 0; i < choices.size(); ++i) {
		const auto action = menu->addAction(choices[i], this, [=, this] {
			QSettings().setValue(u"appearance"_q, i);
			theme();
		});
		action->setCheckable(true);
		action->setChecked(i == selected);
	}
	menu->popup(themeButton->mapToGlobal(QPoint(0, -menu->sizeHint().height())));
}

void ChatWindow::State::theme() {
	const auto mode = QSettings().value(u"appearance"_q, 0).toInt();
	if (mode == 3) sunset.start();
	else sunset.stop();
	const auto dark = mode == 3 ? TelegramUi::sunsetDark()
		: mode == 2 || (mode == 0
		&& qApp->styleHints()->colorScheme() == Qt::ColorScheme::Dark);
	palette = colors(dark);
	setIcon(themeButton, dark ? u"sun"_q : u"moon"_q, palette);
	applyTheme(w, palette);
	welcomePage->setTheme(palette);
	wall->setTheme(palette);
	if (sidebar->currentIndex()) showMatches();
	tabs->setTheme(palette);
	refreshList();
}

void ChatWindow::State::notify(QString message) {
	notice->setText(message);
	notice->show();
	dismiss.start(4600);
}

bool ChatWindow::State::confirm(QString title, QString body, QString action) {
	auto box = QMessageBox(w);
	box.setTextFormat(Qt::PlainText);
	box.setText(title);
	box.setInformativeText(body);
	const auto ok = box.addButton(action, QMessageBox::AcceptRole);
	box.setDefaultButton(box.addButton(QMessageBox::Cancel));
	box.exec();
	return box.clickedButton() == ok;
}

void ChatWindow::State::stop(QString &subscription) {
	if (subscription.isEmpty()) return;
	const auto old = std::exchange(subscription, {});
	if (online) host->unsubscribe(old);
}

void ChatWindow::State::dropDrafts() {
	drafts.clear();
	plugin.drafts.clear();
	replyThreads.clear();
	sendingReplies.clear();
	if (assistantComposer) assistantComposer->clear();
}

void ChatWindow::State::clearAccount(bool keepDrafts) {
	clearAlerts({}, true);
	seenAlerts.clear();
	deferredAlertThread.clear();
	endCall();
	if (dialog) dialog->reject();
	callbacks.clear();
	requested.clear();
	busy.clear();
	applyMesh({});
	++assistantEpoch;
	if (assistantReply) assistantReply->abort();
	assistantReply.clear();
	assistantKey.clear();
	assistantReviewCard.clear();
	if (assistantAgentChooser) {
		const QSignalBlocker block(assistantAgentChooser);
		assistantAgentChooser->clear();
		assistantAgentChooser->setEnabled(true);
	}
	if (assistantSend) assistantSend->setEnabled(true);
	if (assistantCancel) assistantCancel->hide();
	if (assistantContextSummary) {
		assistantContextSummary->clear();
		assistantContextSummary->hide();
	}
	if (assistantStatus) {
		assistantStatus->clear();
		assistantStatus->hide();
	}
	assistantModel = u"openai/gpt-4.1-mini"_q;
	assistantHistory = {};
	assistantOnce = {};
	assistantAgents = {};
	assistantAgentData = {};
	assistantAgentId.clear();
	assistantAgentVersion = 0;
	assistantTicket.clear();
	assistantHistoryOptIn = false;
	assistantWaitingReview = false;
	assistantApplyPending = false;
	pendingAssistantActions = {};
	pendingAssistantControls = {};
	if (assistantMessages) clear(assistantMessages);
	plugin.refresh.stop();
	plugin.find.stop();
	plugin.appsRequest.clear();
	plugin.listRequest.clear();
	plugin.apps = {};
	plugin.threads = {};
	resetPluginThread();
	folderState = {};
	folderRevision = 0;
	currentFolder.clear();
	if (folderFilter) {
		folderFilter->blockSignals(true);
		folderFilter->clear();
		folderFilter->addItem(tr("All chats"), QString());
		folderFilter->blockSignals(false);
		folderFilter->hide();
	}
	if (keepDrafts) {
		// No answer will come for these. Their tokens stay, so sending again cannot post twice.
		for (auto &draft : drafts) draft.sending = false;
		for (auto &draft : plugin.drafts) draft.sending = false;
	} else {
		dropDrafts();
	}
	nearby = inbox = profileData = groupList = {};
	applyNotifications({});
	updateBadge();
	account.clear();
	name->clear();
	friendsId->clear();
	identity->clear();
	idNote->clear();
	search->clear();
	closeConversation();
}

void ChatWindow::State::onReady(const QJsonObject &welcome) {
	const auto capabilities = welcome[u"capabilities"].toArray();
	supportsFocus = capabilities.contains(u"notifications"_q);
	supportsMesh = capabilities.contains(u"mesh.relay"_q);
	groups = capabilities.contains(u"groups"_q);
	plugin.enabled = capabilities.contains(u"chat.plugins"_q);
	supportsFolders = capabilities.contains(u"chat.folders"_q);
	groupSearch = capabilities.contains(u"groups.search"_q);
	ownerGroups = capabilities.contains(u"groups.owner"_q);
	online = true;
	reconnect.stop();
	connectedFor.start();
	// Go back to the chat that was open, unless the user has moved on.
	if (pages->currentWidget() != welcomePage) deferredAlertThread.clear();
	intro->setText(tr("Select a chat to start messaging"));
	listToken = host->subscribe(u"list"_q);
	if (groups) groupToken = host->subscribe(u"groups"_q);
	if (supportsFocus || supportsMesh) {
		settingsToken = host->subscribe(u"settings"_q);
	}
	if (supportsFolders) {
		loadFolders();
		loadAssistantAgents();
	}
	if (tab == 1) {
		host->send(u"activate"_q);
		nearbyToken = host->subscribe(u"nearby"_q);
	}
	refreshList();
}

void ChatWindow::State::onDisconnect(const QString &reason) {
	// A service that keeps stopping right after it starts must not be restarted in a tight loop.
	if (online && connectedFor.elapsed() >= 60000) retries = 0;
	constexpr int waits[] = { 1, 2, 5, 15, 30 };
	reconnect.start(waits[std::min(retries, 4)] * 1000);
	++retries;
	offlineReason = reason;
	if (!online) {
		// Another failed attempt. Leave whatever the user is doing alone.
		refreshList();
		return;
	}
	const auto opened = id.isEmpty() ? deferredAlertThread : (grouped ? u"group:"_q : QString()) + id;
	const auto unsent = std::exchange(sendingReplies, {});
	online = false;
	focusThread.clear();
	readThrough.clear();
	listToken.clear();
	groupToken.clear();
	nearbyToken.clear();
	profileToken.clear();
	settingsToken.clear();
	chatToken.clear();
	clearAccount(true);
	deferredAlertThread = opened;
	intro->setText(tr("Reconnecting…"));
	for (const auto &reply : unsent) keepReply(reply);
}

void ChatWindow::State::onSnapshot(QString key, QString view, QJsonObject data) {
	if (!online || key.isEmpty()) return;
	if (key == listToken && view == u"list") {
#ifdef SZCHAT_MAC_UPDATES
		const auto build = obj(data, "szchat_update").value(u"macos"_q).toInt();
		if (build > 0) MacUpdateHint(build);
#endif
		const auto next = str(obj(data, "footer"), "friends_id");
		if (!account.isEmpty() && account != next) {
			clearAccount();
			stop(groupToken);
			if (!settingsToken.isEmpty()) {
				stop(settingsToken);
				settingsToken = host->subscribe(u"settings"_q);
			}
			stop(nearbyToken);
			if (groups) groupToken = host->subscribe(u"groups"_q);
			if (tab == 1) nearbyToken = host->subscribe(u"nearby"_q);
		}
		if (draftAccount != next) {
			// A different profile came back. These drafts belong to the previous one.
			if (!draftAccount.isEmpty()) dropDrafts();
			draftAccount = next;
		}
		account = next;
		inbox = data;
		if (plugin.enabled && !plugin.refresh.isActive()) plugin.refresh.start(100);
		updateBadge();
		openDeferredAlert();
		refreshHeaderRoutes();
		updateDial();
		refreshList();
	} else if (key == settingsToken && view == u"settings") {
		applyMesh(obj(data, "mesh"));
		applyNotifications(obj(data, "notifications"));
	} else if (key == groupToken && view == u"groups") {
		groupList = data;
		updateBadge();
		openDeferredAlert();
		refreshList();
	} else if (key == nearbyToken && view == u"nearby") {
		nearby = data;
		refreshList();
	} else if (key == profileToken && view == u"profile") {
		profileData = data;
		const auto field = obj(data, "name");
		if (!name->isModified()) name->setText(str(field, "value"));
		const auto info = obj(data, "id");
		identity->setText(tr("Friends ID · %1").arg(str(info, "friends_id")));
		idNote->setText(str(info, "note"));
		profileAvatar->setPerson(obj(obj(data, "picture"), "avatar"), name->text());
	} else if (key == chatToken || key == jump.token) {
		const auto room = key == jump.token ? jump.group : grouped;
		const auto chat = key == jump.token ? jump.chat : id;
		if (room
				? view == u"group_conversation" && str(data, "group_id") == chat
				: view == u"conversation" && str(data, "conversation_id") == chat) {
			replaceHistory(key, data);
		}
	}
}

void ChatWindow::State::send(QString command, QJsonObject fields, Handler done) {
	if (!online) return;
	const auto key = host->send(command, fields);
	callbacks.insert(key, std::move(done));
}

void ChatWindow::State::onReply(
		QString key,
		bool ok,
		QJsonObject result,
		QJsonObject error) {
	if (!online || key.isEmpty()) return;
	if (key == jump.token && !ok) {
		jump = {};
		notify(tr("Couldn’t open that message."));
		return;
	}
	if (!callbacks.contains(key) && key != listToken && key != nearbyToken
		&& key != groupToken && key != profileToken && key != settingsToken && key != chatToken) return;
	auto done = callbacks.take(key);
	if (!ok) {
		auto message = str(error, "message");
		if (str(error, "code") == u"group_single_device") {
			message = tr("Each member must use their original device only.");
		}
		notify(message.isEmpty() ? tr("Couldn’t complete that action. Try again.") : message);
	}
	if (done) done(ok, ok ? result : error);
}
