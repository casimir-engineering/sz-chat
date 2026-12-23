#pragma once

#include "ChatWindow.h"
#include "ChatItems.h"
#include "ChatMesh.h"
#include "FriendsClient.h"
#include "TelegramUi.h"

#include <QtCore/QElapsedTimer>
#include <QtCore/QJsonArray>
#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtCore/QTimer>
#include <QtWidgets/QDialog>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QStackedWidget>
#include <QtNetwork/QNetworkAccessManager>

class ChatCallEngine;
class ChatCallPanel;
class QCheckBox;

class ChatWindow::State final : public QObject {
public:
	State(ChatWindow *window, FriendsClient *client);
	void suspendCallVideo();
	void endCall();
	void focusAlerts();
	void handleAlert(QString token, QString action, QString text);

private:
	quint64 nextAlert = 0;
	struct Alert {
		quint64 sequence = 0;
		QString thread;
		QString groupToken;
		QString kind;
		QString call;
		bool reply = false;
		QString through;
	};
	QHash<QString, Alert> alerts;
	QHash<QString, QStringList> pendingPreviews;
	QStringList seenAlerts;
	struct Reply {
		QString thread;
		QString text;
		QString nonce;
	};
	struct ReplyThread {
		QString alert;
		QString thread;
		bool answered = false;
	};
	// Outlives the alerts themselves: a reply can still arrive after its alert was withdrawn.
	QList<ReplyThread> replyThreads;
	QHash<QString, Reply> sendingReplies;
	void replyFromAlert(const QString &handle, const QString &text);
	void keepReply(const Reply &reply);
	QString deferredAlertThread;
	QString focusThread;
	bool supportsFocus = false;
	bool supportsMesh = false;
	QString readThrough;
	void markGroupRead();
	void messageInfo(const QJsonObject &item);
	struct NotificationOptions {
		bool enabled = true;
		bool preview = true;
		bool names = true;
		bool sound = true;
		bool calls = true;
		bool badge = true;
	} notifications;
	int badgeCount = 0;
	QPushButton *notificationsButton = nullptr;
	void notificationSettings();
	void applyNotifications(const QJsonObject &settings);
	void updateBadge();
	void installAlerts();
	void incomingAlert(QJsonObject request);
	void clearAlerts(QString thread = {}, bool includeCalls = false, quint64 through = 0);
	void finishRing(bool missed);
	void readAlert(const Alert &alert);
	bool openAlertThread(const QString &target);
	void openDeferredAlert();
	struct Draft {
		QString text;
		QStringList paths;
		QString nonce;
		bool sending = false;
	};
	using Handler = std::function<void(bool, QJsonObject)>;
	void buildSidebar(QWidget *side);
	void buildMessageSearch();
	void findMessages(bool global = false);
	void showThread(const QString &key, bool groupMode, const QJsonObject &summary);
	void closeSearch(bool animate = false);
	void loadMatches(int offset);
	void showMatches();
	void selectMatch(int step);
	void jumpToMessage(QJsonObject hit = {});
	void replaceHistory(QString key, QJsonObject data);
	void installCalls(QVBoxLayout *layout, QWidget *content);
	void updateCalls(const QJsonObject &state);
	void updateDial();
	void setRinging(bool value);
	void beginCall();
	void showCall(bool full);
	void updateStrip();
	void buildBody(QWidget *body);
	void theme();
	void chooseTheme();
	void changeTab(int index);
	void refreshList();
	void renderNearby();
	void addNearby(const QJsonObject &person, const QJsonObject &contact);
	void addRequest(const QJsonObject &entry);
	void addControl(const QJsonObject &data);
	void renderChats();
	void setupPlugins();
	void refreshApps();
	void resetPluginThread();
	void linkApp(QJsonObject app);
	void chooseFolder();
	void updateFolderChoices();
	QString sourceApp() const;
	bool carrier(const QString &peer, bool linkedOnly = true) const;
	void loadPluginThreads(bool more = false);
	void renderPluginThreads();
	void openPlugin(QJsonObject row);
	void pluginHistory(bool older = false);
	void sendPluginReply();
	void markPluginRead();
	struct PluginState {
		bool enabled = false;
		QJsonArray apps, threads, messages;
		bool more = false, older = false, replyable = false;
		QString app, thread, target, name, filter;
		QString listRequest, historyRequest, appsRequest;
		QTimer refresh, find, inChat;
		QHash<QString, Draft> drafts;
		QWidget *page = nullptr;
		QLabel *title = nullptr;
		QLineEdit *findText = nullptr;
		QScrollArea *history = nullptr;
		QVBoxLayout *rows = nullptr;
		ChatUi::Composer *edit = nullptr;
		QPushButton *send = nullptr;
	} plugin;
	void newGroup();
	void groupInfo();
	void renderGroup(QVBoxLayout *inside);
	void profile(bool adding = false);
	void showProfile();
	void meshSettings();
	void loadFolders();
	void manageFolders();
	void assistant();
	void buildAssistantPage();
	void assistantSettings();
	void assistantContext();
	void loadAssistantAgents(QString select = {});
	void selectAssistantAgent(const QString &id);
	void submitAssistantPrompt();
	void cancelAssistantGeneration();
	void appendAssistantTurn(const QString &role, const QString &content);
	void applyAssistantPlan(const QJsonObject &plan);
	void runAssistantControl(const QJsonObject &control);
	void applyMesh(const QJsonObject &settings);
	void open(const QString &id, bool group, const QJsonObject &summary);
	void closeConversation();
	void refreshThread(bool jumping = false);
	void refreshHeaderRoutes();
	void showDraft(const QString &key);
	void refreshComposer();
	void attachFiles();
	void sendDraft();
	void onMessageAction(
		const QJsonObject &item,
		const QString &command,
		const QJsonObject &offer);
	void onReady(const QJsonObject &welcome);
	void onDisconnect(const QString &reason);
	void onSnapshot(QString key, QString view, QJsonObject data);
	void onReply(QString key, bool ok, QJsonObject result, QJsonObject error);
	void send(QString command, QJsonObject fields, Handler done = {});
	void notify(QString message);
	void clearAccount(bool keepDrafts = false);
	void dropDrafts();
	void stop(QString &subscription);
	QJsonObject contact(QString id) const;
	QJsonObject group(QString id) const;
	QPushButton *control(QString name, QString text,
		std::function<void()> clicked, bool primary = false);
	bool confirm(QString title, QString body, QString action);
	QScrollArea *scroll(QString name, QVBoxLayout **layout);

	ChatWindow *w;
	FriendsClient *host;
	ChatMesh mesh;
	QString settingsToken;
	QJsonObject meshOptions;
	bool relayPausedForCall = false;
	QPushButton *meshButton = nullptr;
	ChatUi::Colors palette;
	ChatCallEngine *engine = nullptr;
	ChatCallPanel *call = nullptr;
	QStackedWidget *layers = nullptr;
	QWidget *strip = nullptr;
	ChatUi::Elided *stripTitle = nullptr;
	QPushButton *stripMute = nullptr;
	QPushButton *dial = nullptr;
	QPointer<QDialog> heldDialog;
	QPointer<QNetworkReply> assistantReply;
	QTimer stripTimer;
	QString currentCall;
	bool ringing = false;
	bool compact = false;
	bool waitingForDial = false;
	bool returningFromSettings = false;
	ChatUi::TabStrip *tabs = nullptr;
	ChatUi::Avatar *self = nullptr;
	ChatUi::Elided *selfName = nullptr;
	ChatUi::Elided *selfId = nullptr;
	QPushButton *themeButton = nullptr;
	QPushButton *createButton = nullptr;
	QPushButton *folderButton = nullptr;
	QPushButton *assistantButton = nullptr;
	QComboBox *assistantAgentChooser = nullptr;
	QComboBox *folderFilter = nullptr;
	QLineEdit *search = nullptr;
	QStackedWidget *sidebar = nullptr;
	QPushButton *findButton = nullptr;
	QPushButton *latest = nullptr;
	bool groupSearch = false;
	struct MessageSearch {
		QLineEdit *field = nullptr;
		ChatUi::Elided *scope = nullptr;
		QVBoxLayout *rows = nullptr;
		QScrollArea *list = nullptr;
		QTimer debounce;
		QString request;
		QJsonArray results;
		bool global = false;
		bool more = false;
		bool selectOnReply = false;
		bool failed = false;
		int offset = 0;
	} finder;
	struct HistoryJump {
		QString token;
		QString message;
		QString chat;
		bool group = false;
	} jump;
	QString highlighted;
	QScrollArea *list = nullptr;
	QVBoxLayout *rows = nullptr;
	QStackedWidget *pages = nullptr;
	ChatUi::Wallpaper *welcomePage = nullptr;
	ChatUi::Wallpaper *wall = nullptr;
	QWidget *thread = nullptr;
	QWidget *profilePage = nullptr;
	QLabel *intro = nullptr;
	ChatUi::Avatar *avatar = nullptr;
	ChatUi::Elided *title = nullptr;
	ChatUi::Elided *subtitle = nullptr;
	QPushButton *members = nullptr;
	QScrollArea *history = nullptr;
	QVBoxLayout *messages = nullptr;
	QWidget *composerBar = nullptr;
	QWidget *attachmentBar = nullptr;
	ChatUi::Elided *attachmentNames = nullptr;
	ChatUi::Composer *composer = nullptr;
	QPushButton *sendButton = nullptr;
	QPushButton *attach = nullptr;
	QLineEdit *name = nullptr;
	QLineEdit *friendsId = nullptr;
	ChatUi::Avatar *profileAvatar = nullptr;
	QLabel *identity = nullptr;
	QLabel *idNote = nullptr;
	QLabel *notice = nullptr;
	QTimer dismiss, sunset, reconnect;
	QElapsedTimer connectedFor;
	QString offlineReason;
	int retries = 0;
	QPointer<QDialog> dialog;
	QHash<QString, Handler> callbacks;
	QHash<QString, Draft> drafts;
	QSet<QString> requested;
	QSet<QString> busy;
	QString listToken, nearbyToken, groupToken, profileToken, chatToken;
	QString id, account, draftKey;
	QString draftAccount;
	QJsonObject inbox, nearby, groupList, profileData, conversation;
	QJsonObject folderState;
	QJsonArray assistantHistory;
	QJsonArray assistantAgents;
	QJsonObject assistantAgentData;
	QJsonObject assistantOnce;
	QNetworkAccessManager *assistantNetwork = nullptr;
	QWidget *assistantPage = nullptr;
	QVBoxLayout *assistantMessages = nullptr;
	QScrollArea *assistantHistoryView = nullptr;
	ChatUi::Composer *assistantComposer = nullptr;
	QPushButton *assistantSend = nullptr;
	QLabel *assistantStatus = nullptr;
	QPushButton *assistantCancel = nullptr;
	QLabel *assistantContextSummary = nullptr;
	QPointer<QWidget> assistantReviewCard;
	QJsonArray pendingAssistantActions;
	QJsonArray pendingAssistantControls;
	QString assistantKey;
	QString assistantModel = u"openai/gpt-4.1-mini"_q;
	QString assistantTicket;
	QString assistantAgentId;
	int assistantAgentVersion = 0;
	bool assistantHistoryOptIn = false;
	quint64 assistantEpoch = 0;
	bool assistantWaitingReview = false;
	bool assistantApplyPending = false;
	int folderRevision = 0;
	QString currentFolder;
	bool online = false;
	bool grouped = false;
	bool groups = false;
	bool ownerGroups = false;
	bool supportsFolders = false;
	bool filling = false;
	int tab = 0;

};
