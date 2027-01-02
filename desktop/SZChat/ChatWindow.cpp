#include "ChatListener.h"
#include "ChatSpokenNames.h"
#include "ChatWindowState.h"
#include "ChatTranslator.h"
#include "ChatCallPanel.h"
#include "MacUpdate.h"

#include <QtCore/QSettings>
#include <QtCore/QSignalBlocker>
#include <QtNetwork/QNetworkReply>
#include <QtGui/QDesktopServices>
#include <QtGui/QFileOpenEvent>
#include <QtGui/QHideEvent>
#include <QtGui/QShortcut>
#include <QtGui/QStyleHints>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QApplication>
#include <QtWidgets/QMenu>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QSplitter>
#include <QtWidgets/QTabBar>

using namespace ChatUi;

namespace {

// macOS hands over a link clicked in another app this way.
class LinkEvents final : public QObject {
public:
	explicit LinkEvents(ChatWindow *window) : QObject(window), _window(window) {
	}

private:
	bool eventFilter(QObject *, QEvent *event) override {
		if (event->type() != QEvent::FileOpen) return false;
		const auto link = static_cast<QFileOpenEvent*>(event)->url();
		if (link.scheme() != u"szchat") return false;
		_window->openLink(link);
		return true;
	}

	ChatWindow *_window;

};

}

ChatWindow::ChatWindow(FriendsClient *client, QWidget *parent)
: QMainWindow(parent)
, _state((ChatHide::install(), std::make_unique<State>(this, client))) {
	ChatHide::plain(this);
}

ChatWindow::~ChatWindow() = default;

// The size and place the window had last time. Qt brings it back into view if that screen is gone.
void ChatWindow::restorePlace() {
	const auto split = findChild<QSplitter*>(u"mainSplit"_q);
	const auto saved = QSettings();
	if (restoreGeometry(saved.value(u"window/place"_q).toByteArray())) {
		split->restoreState(saved.value(u"window/sides"_q).toByteArray());
		if (isFullScreen()) setWindowState(windowState() & ~Qt::WindowFullScreen);
	}
	connect(qApp, &QCoreApplication::aboutToQuit, this, [=, this] {
		auto prefs = QSettings();
		prefs.setValue(u"window/place"_q, saveGeometry());
		prefs.setValue(u"window/sides"_q, split->saveState());
	});
}

void ChatWindow::reopen() {
	if (isMinimized()) setWindowState(windowState() & ~Qt::WindowMinimized);
	show();
	raise();
	activateWindow();
}

void ChatWindow::openLink(const QUrl &link) {
	useCode(link.toString(QUrl::FullyEncoded));
}

void ChatWindow::closeEvent(QCloseEvent *event) {
	if (_state) _state->endCall();
	QMainWindow::closeEvent(event);
}

void ChatWindow::hideEvent(QHideEvent *event) {
	if (_state) {
		if (event->spontaneous() || !isHidden()) _state->suspendCallVideo();
		else _state->endCall();
		_state->leaveCompare();
	}
	QMainWindow::hideEvent(event);
	if (_state) _state->focusAlerts();
}

void ChatWindow::changeEvent(QEvent *event) {
	if (event->type() == QEvent::WindowStateChange && isMinimized() && _state) {
		_state->leaveCompare();
		_state->suspendCallVideo();
	}
	QMainWindow::changeEvent(event);
	if (_state && (event->type() == QEvent::ActivationChange || event->type() == QEvent::WindowStateChange)) {
		_state->focusAlerts();
		_state->watchChannels();
		// While nobody works in it, so that no row moves under a click.
		if (!isActiveWindow()) QTimer::singleShot(0, _state.get(), [this] {
			if (!QApplication::activeWindow()) _state->showListAnew();
		});
	}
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
	const auto told = panel(u"told"_q);
	const auto telling = new QHBoxLayout(told);
	telling->setContentsMargins(st::gap, 0, st::gap, 0);
	telling->addStretch();
	telling->addWidget(notice);
	noticeAction = control(u"noticeAction"_q, {}, [this] {
		noticeOver = nullptr;
		dismiss.stop();
		notice->parentWidget()->hide();
		if (noticeShown) noticeShown();
		if (const auto run = std::exchange(noticeRun, nullptr)) run();
	});
	telling->addWidget(noticeAction);
	telling->addStretch();
	told->hide();
	layout->addWidget(told);
	dismiss.setSingleShot(true);
	connect(&dismiss, &QTimer::timeout, this, [this] {
		notice->parentWidget()->hide();
		if (noticeShown) noticeShown();
		noticeRun = nullptr;
		if (const auto over = std::exchange(noticeOver, nullptr)) over();
	});
	const auto split = new QSplitter(root);
	split->setObjectName(u"mainSplit"_q);
	split->setHandleWidth(st::line);
	split->setChildrenCollapsible(false);
	installCalls(layout, split);
	sidebar = new QStackedWidget();
	const auto side = panel(u"side"_q);
	sidebar->setMinimumWidth(st::sideLeast);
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
	buildBitchat();
	buildMenu(root);
	buildAssistantPage();
	buildAddPage();
	buildContacts();
	setupPlugins();
	buildInfo();
	buildMessageSearch();
	const auto callFeedback = feedbackButton();
	callFeedback->setProperty("onCall", true);
	setIcon(callFeedback, u"feedback"_q, palette);
	call->addTool(callFeedback);
	setupFeedback();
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
			if (online && adding.open) send(u"activate"_q, {});
		});
#endif
	for (auto index = 0; index != 9; ++index) {
		const auto sequence = QKeySequence(Qt::CTRL | Qt::Key(Qt::Key_1 + index));
		connect(new QShortcut(sequence, w), &QShortcut::activated, this, [=, this] {
			if ((!currentCall.isEmpty() && !compact) || index >= appTabs->count()) return;
			closeSearch();
			chooseFolder(appTabs->tabData(index).toString());
		});
	}
	QDesktopServices::setUrlHandler(u"szchat"_q, w, "openLink");
	qApp->installEventFilter(new LinkEvents(w));
	codeSeen.again.setSingleShot(true);
	connect(&codeSeen.again, &QTimer::timeout, this, [this] { useLater(codeSeen.text); });
	// The fields take it themselves. This is for a click on a chat or beside it.
	connect(new QShortcut(QKeySequence::Paste, w), &QShortcut::activated, this, [this] {
		if (pages->currentWidget() == bitchatPage) return;
		const auto focus = QApplication::focusWidget();
		if (composerBar->isVisible() && composer->isEnabled() && !(focus && sidebar->isAncestorOf(focus))) {
			composer->setFocus();
			composer->paste();
		} else pasteCode();
	});
	connect(new QShortcut(QKeySequence::New, w), &QShortcut::activated,
		this, &State::newGroup);
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		if (sought.page && pages->currentWidget() != profilePage) leaveSettings();
		const auto nearby = pages->currentWidget() == bitchatPage;
		if (nearby == chatTools->isHidden()) return;
		chatTools->setVisible(!nearby);
		chatActions->setVisible(!nearby);
		list->setVisible(!nearby);
		updateTabs();
	});
	connect(new QShortcut(QKeySequence::Find, w), &QShortcut::activated,
		this, [this] {
			if (!currentCall.isEmpty() && !compact) return;
			if (pages->currentWidget() == bitchatPage) return;
			if (thread->isVisible() && findButton->isVisible()) {
				findMessages();
				return;
			}
			search->setFocus();
			search->selectAll();
		});
	const auto copying = new QShortcut(QKeySequence::Copy, thread);
	copying->setContext(Qt::WidgetWithChildrenShortcut);
	copying->setEnabled(false);
	copying->setObjectName(u"copyPicked"_q);
	connect(copying, &QShortcut::activated, this, [this] { copyItems(picked.keys); });
	connect(new QShortcut(QKeySequence(Qt::Key_Escape), w),
		&QShortcut::activated, this, [this] {
			if (!currentCall.isEmpty() && !compact) {
				call->showControls();
				return;
			}
			if (dropPicked()) return;
			if (!chosen.refs.isEmpty()) stopChoosing();
			else if (pages->currentWidget() == info.page) closeInfo();
			else if (mentions.box->isVisible()) mentions.box->hide();
			else if (!picked.keys.isEmpty()) stopPicking();
			else if (sidebar->currentIndex()) closeSearch(true);
			else if (extraBar->isVisible()) stopExtras();
			else if (!search->text().isEmpty()) search->clear();
			else if (backToSettings()) return;
			else if (pages->currentWidget() != welcomePage) closeConversation();
			else closeSearch();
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
	menuButton = iconButton(u"menu"_q, tr("Menu"), u"menu"_q);
	top->addWidget(menuButton);
	connect(menuButton, &QPushButton::clicked, this, [this] { openMenu(); });
	chatTools = new QWidget();
	const auto tools = new QHBoxLayout(chatTools);
	tools->setContentsMargins(0, 0, 0, 0);
	top->addWidget(chatTools, 1);
	top->addStretch();
	search = new QLineEdit();
	search->setObjectName(u"search"_q);
	search->setPlaceholderText(tr("Search chats"));
	search->setAccessibleName(tr("Search"));
	search->setClearButtonEnabled(true);
	search->setMinimumHeight(st::button);
	search->setMaxLength(200);
	connect(search, &QLineEdit::textChanged, this, &State::refreshList);
	connect(search, &QLineEdit::textChanged, this, &State::queueChatTags);
	tagsRefresh.setSingleShot(true);
	connect(&tagsRefresh, &QTimer::timeout, this, [this] {
		if (online && supportsChatTags) {
			askQuietly(u"chat_tags"_q, {}, [this](bool ok, QJsonObject data) {
				if (ok) acceptChatTags(data);
			});
		}
	});
	connect(search, &QLineEdit::returnPressed, this, [this] {
		if (!search->text().trimmed().isEmpty()) findMessages(true);
	});
	takesCodes(search);
	tools->addWidget(search, 1);
	sortButton = iconButton(u"sortChats"_q, {}, u"unread"_q);
	connect(sortButton, &QPushButton::clicked, this, [this] {
		sortUnreadFirst(!kept.unreadFirst);
		saveKept();
		refreshList();
		list->verticalScrollBar()->setValue(0);
		notify(kept.unreadFirst ? tr("Unread first") : tr("Newest first"));
	});
	tools->addWidget(sortButton);
	addButton = iconButton(u"addFriends"_q, tr("Add friends"), u"addFriends"_q);
	connect(addButton, &QPushButton::clicked, this, [this] { addFriends(); });
	addCount = ChatHide::plain(new QLabel(addButton));
	addCount->setObjectName(u"addCount"_q);
	addCount->setAlignment(Qt::AlignCenter);
	addCount->setAttribute(Qt::WA_TransparentForMouseEvents);
	addCount->setFixedHeight(st::inset);
	addCount->hide();
	tools->addWidget(addButton);
	if (const auto scan = scanButton()) tools->addWidget(scan);
	left->addLayout(top);
	appTabs = new QTabBar();
	appTabs->setObjectName(u"appTabs"_q);
	appTabs->setAccessibleName(tr("Chats and apps"));
	appTabs->setDrawBase(false);
	appTabs->setExpanding(false);
	appTabs->setElideMode(Qt::ElideNone);
	appTabs->setIconSize({ st::title, st::title });
	appTabs->hide();
	connect(appTabs, &QTabBar::currentChanged, this, [this](int index) {
		if (index >= 0) chooseFolder(appTabs->tabData(index).toString());
	});
	// The open tab leads back out of its folders.
	connect(appTabs, &QTabBar::tabBarClicked, this, [this](int index) {
		const auto key = appTabs->tabData(index).toString();
		tellTabCode(key.startsWith(u"app:") ? index : -1);
		if (index < 0 || index != appTabs->currentIndex()) return;
		if (key != kBitchatTab && key != currentFolder) chooseFolder(key);
	});
	appTabs->setContextMenuPolicy(Qt::CustomContextMenu);
	connect(appTabs, &QWidget::customContextMenuRequested, this, [this](QPoint pos) {
		const auto index = appTabs->tabAt(pos);
		if (index <= 0) return;
		const auto key = appTabs->tabData(index).toString();
		if (!key.startsWith(u"app:")) return;
		const auto app = linkedApp(key.mid(4));
		if (app.isEmpty()) return;
		const auto menu = new QMenu(appTabs);
		menu->setObjectName(u"appMenu"_q);
		menu->setAttribute(Qt::WA_DeleteOnClose);
		if (translation.state.contains(u"apps"_q) && !withoutAi(app)) {
			menu->setProperty("chat", u"app:%1:"_q.arg(str(app, "app_id")));
			translation.menu = menu;
			const auto all = menu->addAction(tr("Translate all chats"), this, [=, this](bool on) { translateApp(app, on); });
			all->setObjectName(u"translateAppAction"_q);
			all->setCheckable(true);
			all->setChecked(translatesApp(str(app, "app_id")));
			menu->addSeparator();
		}
		const auto source = str(app, "app_id");
		if (!str(app, "contact_code").isEmpty()) {
			menu->addAction(tr("Show your QR code"), this, [=, this] { showTabCode(source); })->setObjectName(u"tabCodeAction"_q);
		}
		if (const auto state = str(linkOf(source), "state"); !state.isEmpty() && state != u"needs_you") {
			menu->addAction(tr("About the connection"), this, [=, this] { aboutLink(source); })->setObjectName(u"aboutLinkAction"_q);
		}
		menu->addAction(tr("Unlink %1…").arg(str(app, "name")), this, [=, this] { linkApp(app); })
			->setObjectName(u"unlinkAction"_q);
		menu->popup(appTabs->mapToGlobal(pos));
	});
	left->addWidget(appTabs);
	linkLine = label({}, u"meta"_q, true);
	linkLine->setObjectName(u"linkLine"_q);
	linkLine->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	linkLine->hide();
	left->addWidget(linkLine);
	buildLink();
	chatActions = new QWidget();
	const auto folderRow = new QHBoxLayout(chatActions);
	folderRow->setContentsMargins(st::gap, st::gap, st::gap, st::gap);
	folderRow->addWidget(control(u"contacts"_q, tr("Contacts"), [this] { contacts(); }));
	folderButton = button(tr("Folders"), u"manageFolders"_q);
	folderButton->hide();
	connect(folderButton, &QPushButton::clicked, this, [this] {
		manageFolders({}, {}, tabApp().isEmpty() || !sourceApp().isEmpty() ? QString() : currentFolder);
	});
	folderRow->addWidget(folderButton);
	assistantButton = button(tr("Assistant"), u"assistant"_q);
	assistantButton->hide();
	connect(assistantButton, &QPushButton::clicked, this, &State::assistant);
	folderRow->addWidget(assistantButton);
	folderRow->addStretch();
	folderRow->addWidget(feedbackButton());
	left->addWidget(chatActions);
	list = scroll(u"list"_q, &rows);
	left->addWidget(list, 1);
	buildChosen(left);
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
	intro = label(tr("Starting…"), u"day"_q);
	intro->setAlignment(Qt::AlignCenter);
	start->addWidget(intro, 0, Qt::AlignCenter);
	thread = panel();
	pages->addWidget(thread);
	const auto chat = new QVBoxLayout(thread);
	chat->setContentsMargins(0, 0, 0, 0);
	chat->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	const auto top = new QHBoxLayout(header);
	top->setContentsMargins(st::inset, 0, st::inset, 0);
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
	const auto known = [this] {
		return !conversation.isEmpty() && (grouped ? can("members") : obj(conversation, "request").isEmpty());
	};
	for (const auto view : std::initializer_list<QWidget*>{ avatar, title }) {
		tappable(view, known, [this] { openInfo(openRef()); });
	}
	channel.filter = button(tr("Open"), u"channelOpen"_q);
	channel.filter->setCheckable(true);
	channel.filter->setToolTip(tr("Show only what isn’t done yet"));
	channel.filter->hide();
	connect(channel.filter, &QPushButton::clicked, this, &State::showOpenOnly);
	top->addWidget(channel.filter);
	findButton = iconButton(u"findMessages"_q, tr("Search this chat"), u"search"_q);
	connect(findButton, &QPushButton::clicked, this, [this] { findMessages(); });
	top->addWidget(findButton);
	askButton = iconButton(u"assistantHere"_q, tr("Ask the assistant about this chat"), u"bot"_q);
	askButton->hide();
	connect(askButton, &QPushButton::clicked, this, &State::assistantHere);
	top->addWidget(askButton);
	dial = iconButton(u"call"_q, tr("Call"), u"call"_q);
	dial->hide();
	connect(dial, &QPushButton::clicked, this, &State::beginCall);
	top->addWidget(dial);
	translateButton = iconButton(u"translate"_q, tr("Translation"), u"translate"_q);
	translateButton->hide();
	connect(translateButton, &QPushButton::clicked, this, &State::translationMenu);
	top->addWidget(translateButton);
	members = iconButton(u"members"_q, tr("Group details"), u"group"_q);
	connect(members, &QPushButton::clicked, this, [this] { openInfo(openRef()); });
	top->addWidget(members);
	const auto close = iconButton(u"close"_q, tr("Close chat"), u"close"_q);
	connect(close, &QPushButton::clicked, this, &State::closeConversation);
	top->addWidget(close);
	chat->addWidget(header);
	buildTranslateBar(chat);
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
	connect(bar, &QScrollBar::valueChanged, this, &State::watchVisible);
	connect(qApp, &QGuiApplication::applicationStateChanged, this, &State::watchVisible);
	translation.timer.setSingleShot(true);
	connect(&translation.timer, &QTimer::timeout, this, &State::reportVisible);
	translation.again.setSingleShot(true);
	translation.again.setInterval(5000);
	connect(&translation.again, &QTimer::timeout, this, [this] {
		translation.again.setInterval(std::min(translation.again.interval() * 2, 60000));
		if (translation.state.isEmpty()) loadTranslation();
	});
	messages->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	messages->setSpacing(st::bubbleGap);
	backdrop->addWidget(history);
	chat->addWidget(wall, 1);
	buildDown();
	buildComposer(chat);
	showProfile();
}

QStringList ChatWindow::State::appearances() const {
	return { tr("System"), tr("Light"), tr("Dark"), tr("Sunset · %1").arg(TelegramUi::sunsetCity()) };
}

void ChatWindow::State::chooseTheme() {
	const auto menu = new QMenu(w);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	const auto choices = appearances();
	const auto selected = QSettings().value(u"appearance"_q, 0).toInt();
	for (auto i = 0; i < choices.size(); ++i) {
		const auto action = menu->addAction(choices[i], this, [=, this] {
			QSettings().setValue(u"appearance"_q, i);
			theme();
		});
		action->setCheckable(true);
		action->setChecked(i == selected);
	}
	menu->popup(menuButton->mapToGlobal(QPoint(0, menuButton->height())));
}

void ChatWindow::State::theme() {
	const auto mode = QSettings().value(u"appearance"_q, 0).toInt();
	if (mode == 3) sunset.start();
	else sunset.stop();
	const auto dark = mode == 3 ? TelegramUi::sunsetDark()
		: mode == 2 || (mode == 0
		&& qApp->styleHints()->colorScheme() == Qt::ColorScheme::Dark);
	palette = colors(dark);
	nightLine->setChecked(dark);
	mainMenu->update();
	applyTheme(w, palette);
	welcomePage->setTheme(palette);
	wall->setTheme(palette);
	if (sidebar->currentIndex()) showMatches();
	refreshList();
}

void ChatWindow::State::notify(QString message) {
	offer(message, {}, nullptr);
}

void ChatWindow::State::offer(const QString &message, const QString &action, std::function<void()> run, std::function<void()> over) {
	if (const auto before = std::exchange(noticeOver, nullptr)) before();
	// Beside a button it is one line in the middle, otherwise it can use the whole width.
	const auto beside = !action.isEmpty();
	notice->setWordWrap(!beside);
	static_cast<QHBoxLayout*>(notice->parentWidget()->layout())->setStretchFactor(notice, beside ? 0 : 1);
	const auto shown = legible(message);
	notice->setText(beside ? notice->fontMetrics().elidedText(shown, Qt::ElideMiddle, st::messageLimit) : shown);
	noticeAction->setText(action);
	noticeAction->setAccessibleName(action);
	noticeAction->setVisible(!action.isEmpty());
	noticeRun = std::move(run);
	noticeOver = std::move(over);
	notice->parentWidget()->show();
	if (noticeShown) noticeShown();
	dismiss.start(action.isEmpty() ? 4600 : 5000);
}

bool ChatWindow::State::confirm(QString title, QString body, QString action) {
	return confirm(title, body, action, {}, nullptr);
}

bool ChatWindow::State::confirm(QString title, QString body, QString action, const QString &other, bool *instead, const QString &no) {
	auto box = QMessageBox(w);
	box.setOption(QMessageBox::Option::DontUseNativeDialog); // It couldn’t have the feedback button.
	box.setTextFormat(Qt::PlainText);
	box.setText(legible(title));
	box.setInformativeText(legible(body));
	const auto ok = box.addButton(action, QMessageBox::AcceptRole);
	const auto third = other.isEmpty() ? nullptr : box.addButton(other, QMessageBox::ActionRole);
	box.setDefaultButton(no.isEmpty() ? box.addButton(QMessageBox::Cancel) : box.addButton(no, QMessageBox::RejectRole));
	box.exec();
	if (instead) *instead = third && box.clickedButton() == third;
	return box.clickedButton() == ok;
}

// With something more to choose in the same question.
bool ChatWindow::State::confirm(QString title, QString body, QString action, const QString &option, bool &also) {
	auto box = QMessageBox(w);
	box.setOption(QMessageBox::Option::DontUseNativeDialog);
	box.setTextFormat(Qt::PlainText);
	box.setText(legible(title));
	box.setInformativeText(legible(body));
	const auto choice = option.isEmpty() ? nullptr : new QCheckBox(option);
	if (choice) box.setCheckBox(choice);
	const auto ok = box.addButton(action, QMessageBox::AcceptRole);
	box.setDefaultButton(box.addButton(QMessageBox::Cancel));
	box.exec();
	also = choice && choice->isChecked();
	return box.clickedButton() == ok;
}

void ChatWindow::State::stop(QString &subscription) {
	if (subscription.isEmpty()) return;
	const auto old = std::exchange(subscription, {});
	if (online) host->unsubscribe(old);
}

void ChatWindow::State::dropDrafts() {
	discardBitchatDraft(true);
	saveDrafts();
	draftAccount.clear();
	drafts.clear();
	stopWriting();
	replyThreads.clear();
	sendingReplies.clear();
	if (assistantComposer) assistantComposer->clear();
}

void ChatWindow::State::clearAccount(bool keepDrafts) {
	clearAlerts({}, true);
	seenAlerts.clear();
	deferredAlertThread.clear();
	endCall();
	if (translation.question) translation.question->reject();
	leaveSettings();
	// Joining gives this Mac another account. Its page stays to say so.
	if (dialog && (keepDrafts || dialog != linking.sheet)) dialog->done(QDialog::Rejected);
	if (folderDialog) folderDialog->done(QDialog::Rejected);
	linking.busy = false;
	callbacks.clear();
	tagsRefresh.stop();
	tagsByChat.clear();
	tagsRevision = -1;
	goingAgain.clear();
	if (stickers.stop) stickers.stop(!keepDrafts);
	placing = false; // Nobody answers any more.
	nextPlaces.clear();
	translation.quiet.clear();
	translation.state = {};
	translation.again.stop();
	writing.readied.clear();
	translation.again.setInterval(5000);
	translation.arriving.clear();
	translation.work = -1;
	forgetContacts();
	voiceText.stages.clear();
	voiceText.fetching.clear();
	translation.chat.clear();
	translation.seen.clear();
	requested.clear();
	busy.clear();
	applyMesh({});
	applyFiles({});
	leaveTalk();
	if (assistantAgentChooser) {
		const QSignalBlocker block(assistantAgentChooser);
		assistantAgentChooser->clear();
		assistantAgentChooser->setEnabled(true);
	}
	assistantModel = u"openai/gpt-4.1-mini"_q;
	assistantAgents = {};
	assistantAgentData = {};
	assistantAgentId.clear();
	assistantAgentVersion = 0;
	plugin.refresh.stop();
	plugin.appsRequest.clear();
	plugin.connectionsRequest.clear();
	plugin.answering.clear();
	plugin.poll.stop();
	plugin.apps = {};
	plugin.known = false;
	plugin.rows = {};
	plugin.more = false;
	drawnList = {};
	kept = {};
	plugin.connections = {};
	plugin.carriers.clear();
	plugin.revision = -1;
	if (!keepDrafts) {
		plugin.connecting.clear();
		plugin.awaited = {};
	}
	folderState = {};
	foldersKnown = false;
	foldersSeen = -1;
	folderRevision = 0;
	currentFolder.clear();
	if (appTabs) updateTabs();
	if (keepDrafts) {
		// No answer will come for these. Their tokens stay, so sending again cannot post twice.
		for (auto &draft : drafts) draft.sending = false;
		stopWriting();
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
	for (const auto one : own.row) one->setEnabled(false);
	own.heading->clear();
	own.heading->hide();
	ownPhoto.clear();
	own.change->setChange(false, palette);
	idNote->clear();
	search->clear();
	closeConversation();
}

void ChatWindow::State::onReady(const QJsonObject &welcome) {
	const auto capabilities = welcome[u"capabilities"].toArray();
	bitchatCapability = capabilities.contains(QString(ChatBitchat::kCapability));
	supportsFocus = capabilities.contains(u"notifications"_q);
	supportsMesh = capabilities.contains(u"mesh.relay"_q);
	storage = capabilities.contains(u"storage.chats"_q);
	groups = capabilities.contains(u"groups"_q);
	plugin.enabled = capabilities.contains(u"chat.plugins"_q);
	feedback.supported = capabilities.contains(u"feedback.v1"_q);
	showFeedbackButtons();
	channel.watched = false;
	plugin.extended = plugin.enabled && capabilities.contains(u"chat.plugins2"_q);
	supportsFolders = capabilities.contains(u"chat.folders"_q);
	supportsChatTags = capabilities.contains(u"chat.tags"_q);
	tabFolders = capabilities.contains(u"chat.folders.tabs"_q);
	nestedFolders = capabilities.contains(u"chat.folders.nested"_q);
	groupSearch = capabilities.contains(u"groups.search"_q);
	quoteOriginal = capabilities.contains(u"chats.quote_original"_q);
	ownerGroups = capabilities.contains(u"groups.owner"_q);
	changesGroups = capabilities.contains(u"groups.change"_q);
	translation.supported = capabilities.contains(u"translate.v1"_q);
	sharedMute = capabilities.contains(u"groups.mute"_q);
	folderMute = capabilities.contains(u"chat.folders.mute"_q);
	alwaysAhead = folderMute && capabilities.contains(u"chat.notify.always"_q);
	timedMute = sharedMute && capabilities.contains(u"chats.mute_until"_q);
	book.listed = plugin.enabled && capabilities.contains(u"contacts.linked"_q);
	stickers.supported = capabilities.contains(u"stickers"_q);
	stickers.makes = stickers.supported && capabilities.contains(u"stickers.file"_q);
	if (!stickers.stop) forgetMade();
	checks.supported = capabilities.contains(u"compare"_q);
	reach.supported = plugin.enabled && capabilities.contains(u"contacts.add"_q);
	stickers.known = false;
	stickers.revision = -1;
	++stickers.connection;
	deletes = capabilities.contains(u"chats.delete"_q);
	seen.supported = kSharesPresence && capabilities.contains(u"chats.seen"_q);
	presence.supported = kSharesPresence && capabilities.contains(u"chats.presence"_q);
	presence.here = presence.answering = false;
	presence.chat.clear();
	translation.single = translation.supported && capabilities.contains(u"translate.v2"_q);
	translation.ahead = translation.single && capabilities.contains(u"translate.near"_q);
	translationSettingsButton->setVisible(translation.supported);
	voiceText.supported = capabilities.contains(u"voice.text.v1"_q) && ChatListener::offered();
	languagesButton->setVisible(voiceText.supported || (translation.supported && ChatTranslator::offered()));
	online = true;
	reconnect.stop();
	connectedFor.start();
	// Go back to the chat that was open, unless the user has moved on.
	if (pages->currentWidget() != welcomePage) deferredAlertThread.clear();
	intro->setText(tr("Select a chat to start messaging"));
	listToken = host->subscribe(u"list"_q);
	if (groups) groupToken = host->subscribe(u"groups"_q);
	if (reach.again) reach.again();
	if (!SpokenNames::taken()) askQuietly(u"name_readings"_q, {}, [](bool ok, QJsonObject result) {
		if (ok) SpokenNames::take(str(result, "readings"));
	});
	settingsToken = host->subscribe(u"settings"_q);
	linking.token = host->subscribe(u"join"_q);
	refreshList();
	tellActive();
	refreshBitchatContext();
}

void ChatWindow::State::onDisconnect(const QString &reason) {
	bitchatCapability = false;
	refreshBitchatContext();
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
	supportsChatTags = false;
	focusThread.clear();
	readThrough.clear();
	listToken.clear();
	groupToken.clear();
	nearbyToken.clear();
	adding.token.clear();
	profileToken.clear();
	checks.token.clear();
	checks.codeToken.clear();
	reach.token.clear();
	if (reach.again) reach.again();
	info.token.clear();
	info.preview.clear();
	settingsToken.clear();
	linking.token.clear();
	linking.join = linking.offer = {};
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
			if (groups) groupToken = host->subscribe(u"groups"_q);
		}
		if (draftAccount != next) {
			// A different profile came back. These drafts belong to the previous one.
			if (!draftAccount.isEmpty()) dropDrafts();
			draftAccount = next;
			loadDrafts();
		}
		if (account != next) {
			account = next;
			loadKept();
			if (obj(data, "removed").isEmpty()) {
				if (supportsFolders) {
					loadFolders();
					loadAssistantAgents();
				}
				loadTranslation();
				watchChannels();
			}
		}
		const auto listed = [this](const QString &ref) { return ref.startsWith(u"channel:"_q) && !contact(ref).isEmpty(); };
		const auto shown = listed(id);
		const auto described = listed(info.ref);
		auto people = QJsonArray();
		plugin.rows = {};
		for (const auto value : data[u"rows"].toArray()) {
			(linkedRef(value[u"conversation_id"].toString()) ? plugin.rows : people).append(value);
		}
		data[u"rows"_q] = people;
		plugin.more = flag(data, "more_linked");
		const auto asked = inbox.value(u"needs_you"_q) != data.value(u"needs_you"_q);
		inbox = data;
		refreshBitchatContext();
		shareMuted();
		if (asked) refreshComposer();
		// The person left the channel, here or on another device.
		if (described && !listed(info.ref)) closeInfo();
		if (shown && !listed(id)) closeConversation();
		// Another device can have changed them.
		const auto folders = data.value(u"folders_revision"_q).toInteger(-1);
		if (std::exchange(foldersSeen, folders) != folders && foldersKnown) loadFolders();
		const auto revision = data.value(u"plugins_revision"_q).toInteger(-1);
		// A Mac removed from the profile may only read the chats it has.
		if (plugin.enabled && obj(data, "removed").isEmpty() && !plugin.refresh.isActive()
			&& (revision < 0 || revision != plugin.revision)) plugin.refresh.start(plugin.known ? 100 : 0);
		plugin.revision = revision;
		if (stickers.supported) {
			const auto now = data.value(u"stickers_revision"_q).toInteger(-1);
			if (std::exchange(stickers.revision, now) != now || !stickers.known) loadStickers();
		}
		// Messages that have come wait to be translated, also while no chat is open.
		if (const auto work = data.value(u"translate_work"_q).toInt(-1); work > std::exchange(translation.work, work)) {
			askQuietly(u"translate_next"_q, {}, [this](bool ok, QJsonObject answer) { if (ok) translateNext(answer); });
		}
		// Pictures and counts of a linked app arrive in many small steps. Draw only what changed.
		auto drawn = data;
		drawn.remove(u"plugins_revision"_q);
		drawn.remove(u"feedback_revision"_q);
		drawn.remove(u"link_state"_q);
		drawn.remove(u"stickers_revision"_q);
		drawn.remove(u"translate_work"_q);
		drawn.insert(u"linked"_q, plugin.rows);
		if (pages->currentWidget() == book.page && !book.again.isActive()) loadContacts();
		updateTabs();
		if (drawn == drawnList) return;
		drawnList = drawn;
		renderDevices();
		if (linking.resume && str(obj(obj(data, "join"), "action"), "action") == u"open_join") {
			linking.resume = false;
			joinPage();
		}
		for (const auto value : plugin.rows) {
			const auto app = value[u"app"].toObject();
			setAppPicture(str(app, "source"), str(app, "icon"));
		}
		updateBadge();
		openDeferredAlert();
		refreshHeaderRoutes();
		updateDial();
		refreshList();
	} else if (key == settingsToken && view == u"settings") {
		applyMesh(obj(data, "mesh"));
		applyFiles(obj(data, "auto_files"));
		applyNotifications(obj(data, "notifications"));
		applyPrivacy(obj(data, "privacy"));
		linking.offer = obj(obj(data, "join"), "action").isEmpty() ? QJsonObject() : obj(data, "join");
		renderDevices();
	} else if (key == linking.token && view == u"join") {
		const auto before = joining();
		linking.join = data;
		renderJoin();
		renderDevices();
		if (joining() != before) refreshList();
	} else if (key == groupToken && view == u"groups") {
		groupList = data;
		shareMuted();
		updateBadge();
		openDeferredAlert();
		refreshList();
	} else if (key == nearbyToken && view == u"nearby") {
		nearby = data;
		renderPeople();
	} else if (key == checks.token && view == u"compare") {
		if (checks.page) checks.page(data);
	} else if (key == checks.codeToken && view == u"my_code") {
		if (checks.code) checks.code(data);
	} else if (key == reach.token && view == u"add_contact") {
		if (reach.page) reach.page(data);
	} else if (key == adding.token && view == u"profile") {
		showOwnId(obj(data, "id"));
	} else if (key == profileToken && view == u"profile") {
		profileData = data;
		const auto field = obj(data, "name");
		if (!name->isModified()) name->setText(str(field, "value"));
		const auto info = obj(data, "id");
		identity->setText(str(info, "state") == u"setting_up" ? str(obj(inbox, "footer"), "id_label")
			: tr("Friends ID · %1").arg(str(info, "friends_id")));
		idNote->setText(str(info, "note"));
		const auto mine = obj(obj(data, "picture"), "avatar");
		profileAvatar->setPerson(mine, name->text());
		ownPhoto = str(mine, "kind") == u"image" ? str(mine, "path") : QString();
		refreshOwn();
		renderDevices();
	} else if (key == info.token && (view == u"group_conversation" || view == u"details")) {
		if (info.update) info.update(data);
	} else if (key == info.preview && view == u"conversation_preview") {
		if (info.translate) info.translate(obj(data, "translate"));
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
		&& key != groupToken && key != adding.token && key != profileToken && key != settingsToken && key != linking.token && key != chatToken) return;
	auto done = callbacks.take(key);
	const auto quiet = translation.quiet.remove(key);
	if (!ok && !quiet) {
		auto message = str(error, "message");
		if (message.isEmpty() && str(error, "code") == u"group_needs_update") {
			message = tr("Someone in this group needs to update SZ Chat first.");
		} else if (str(error, "code") == u"stale" && str(obj(error, "details"), "field") == u"comparison_code") {
			message = tr("The code has changed. Compare the new one.");
		} else if (message.isEmpty() && str(error, "code") == u"not_allowed" && !obj(inbox, "removed").isEmpty()) {
			message = tr("This Mac was removed from your profile.");
		}
		// The devices pages show their own.
		if (!dialog || (dialog != linking.page && dialog != linking.sheet)) {
			notify(message.isEmpty() ? tr("Couldn’t complete that action. Try again.") : message);
		}
	}
	if (done) done(ok, ok ? result : error);
}
