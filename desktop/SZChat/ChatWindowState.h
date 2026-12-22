#pragma once

#include "ChatWindow.h"
#include "ChatItems.h"
#include "FriendsClient.h"
#include "TelegramUi.h"

#include <QtCore/QJsonArray>
#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtCore/QTimer>
#include <QtWidgets/QDialog>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QStackedWidget>

class ChatCallEngine;
class ChatCallPanel;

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
	};
	QHash<QString, Alert> alerts;
	QHash<QString, QStringList> pendingPreviews;
	QStringList seenAlerts;
	QString deferredAlertThread;
	QString focusThread;
	bool supportsFocus = false;
	void installAlerts();
	void incomingAlert(QJsonObject request);
	void clearAlerts(QString thread = {}, bool includeCalls = false);
	void finishRing(bool missed);
	void readAlert(QString target);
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
	void newGroup();
	void groupInfo();
	void renderGroup(QVBoxLayout *inside);
	void profile(bool adding = false);
	void showProfile();
	void open(const QString &id, bool group, const QJsonObject &summary);
	void closeConversation();
	void refreshThread();
	void refreshHeaderRoutes();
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
	void clearAccount();
	void stop(QString &subscription);
	QJsonObject contact(QString id) const;
	QJsonObject group(QString id) const;
	QPushButton *control(QString name, QString text,
		std::function<void()> clicked, bool primary = false);
	bool confirm(QString title, QString body, QString action);
	QScrollArea *scroll(QString name, QVBoxLayout **layout);

	ChatWindow *w;
	FriendsClient *host;
	ChatUi::Colors palette;
	ChatCallEngine *engine = nullptr;
	ChatCallPanel *call = nullptr;
	QStackedWidget *layers = nullptr;
	QWidget *strip = nullptr;
	ChatUi::Elided *stripTitle = nullptr;
	QPushButton *stripMute = nullptr;
	QPushButton *dial = nullptr;
	QPointer<QDialog> heldDialog;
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
	QLineEdit *search = nullptr;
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
	QTimer dismiss, sunset;
	QPointer<QDialog> dialog;
	QHash<QString, Handler> callbacks;
	QHash<QString, Draft> drafts;
	QSet<QString> requested;
	QSet<QString> busy;
	QString listToken, nearbyToken, groupToken, profileToken, chatToken;
	QString id, account, draftKey;
	QJsonObject inbox, nearby, groupList, profileData, conversation;
	bool online = false;
	bool grouped = false;
	bool groups = false;
	bool ownerGroups = false;
	bool filling = false;
	int tab = 0;

};
