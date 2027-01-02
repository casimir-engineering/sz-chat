#pragma once

#include "ChatFolderTree.h"
#include "ChatVoiceViews.h"
#include "ChatWindow.h"
#include "ChatFind.h"
#include "ChatImageScan.h"
#include "ChatItems.h"
#include "ChatListener.h"
#include "ChatPictures.h"
#include "ChatPreview.h"
#include "ChatSettingsSearch.h"
#include "ChatBitchat.h"
#include "ChatMesh.h"
#include "FriendsClient.h"
#include "TelegramUi.h"

#include <QtCore/QElapsedTimer>
#include <QtCore/QJsonArray>
#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtCore/QTemporaryDir>
#include <QtCore/QTimer>
#include <QtWidgets/QDialog>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QStackedWidget>
#include <QtNetwork/QNetworkAccessManager>

class QTabBar;
class ChatCallEngine;
class ChatCallPanel;
class QCheckBox;
class QHBoxLayout;
class QMenu;
class QPlainTextEdit;

class ChatWindow::State final : public QObject {
public:
	State(ChatWindow *window, FriendsClient *client);
	~State() override { saveDrafts(); }
	void suspendCallVideo();
	void useCode(const QString &text);
	void leaveCompare();
	void endCall();
	void focusAlerts();
	void showListAnew();
	void watchChannels();
	void handleAlert(QString token, QString action, QString text);

protected:
	bool eventFilter(QObject *object, QEvent *event) override;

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
		// What each notification of the helper in this alert says, by its key.
		QList<std::pair<QString, QString>> lines = {};
		QJsonObject content = {};
		QString photoKey = {}; // The one of `lines` whose photo it shows.
	};
	// Whether a new notification is about a photo, which its chat knows. By the token of the look into the chat.
	struct AlertLook {
		QString handle;
		QString thread;
	};
	QHash<QString, AlertLook> alertLooks;
	void lookForPhoto(const QString &handle);
	void foundInAlert(const QString &token, const QJsonObject &chat);
	void endAlertLook(const QString &handle);
	void showAlert(const QString &handle);
	QHash<QString, Alert> alerts;
	QSet<QString> pendingAlerts;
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
	QString alertText(const QJsonObject &request) const;
	QString alertBody(const Alert &alert) const;
	void withdrawAlerts(const QJsonObject &what);
	void clearAlerts(QString thread = {}, bool includeCalls = false, quint64 through = 0);
	void finishRing(bool missed);
	void readAlert(const Alert &alert);
	bool openAlertThread(const QString &target);
	void openDeferredAlert();
	struct Draft {
		QString text;
		QStringList paths;
		QString nonce;
		QJsonObject quote; // The message this answers.
		QString editing; // The message whose text this replaces.
		QJsonObject question; // What is asked before the new text goes out.
		QJsonArray mentions; // Chosen after an @.
		bool sending = false;
		bool original = false; // Photos for a linked chat go out as they are.
		// While the text is a translation: what the person wrote, the language it is in now, and whether a number or link got lost.
		QString own, ownTo;
		bool doubtful = false;
		void forgetOwn() {
			own.clear();
			ownTo.clear();
			doubtful = false;
		}
	};
	using Handler = std::function<void(bool, QJsonObject)>;
	void buildSidebar(QWidget *side);
	void buildMenu(QWidget *over);
	void buildMessageSearch();
	void findMessages(bool global = false);
	void showThread(const QString &key, bool groupMode, const QJsonObject &summary);
	void closeSearch(bool animate = false);
	void loadMatches(int offset);
	void showMatches();
	void selectMatch(int step);
	void jumpToMessage(QJsonObject hit = {});
	void openQuoted(const QJsonObject &item);
	int quoteTurn = 0; // The last click on an answered message counts.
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
	[[nodiscard]] QStringList appearances() const;
	void refreshList();
	void buildAddPage();
	void buildContacts();
	void contacts();
	void shareMuted();
	[[nodiscard]] bool deletable(const QString &ref) const;
	bool deletes = false; // A deleted chat leaves the list, also a group’s.
	bool sharedMute = false; // A muted group is muted on all of the person’s devices.
	bool timedMute = false; // Chats with friends are too, and a mute can end by itself.
	bool folderMute = false; // Folders can be muted, with chats in them that still notify.
	bool alwaysAhead = false; // Those can be chosen before the folder is muted.
	QSet<QString> sharing; // Chats whose mute is on its way from this app alone to the person’s devices.
	[[nodiscard]] bool sharesMute(const QString &ref) const;
	void loadContacts();
	void loadPeople(const QString &app, int offset, QList<ChatUi::Contact> found);
	void renderContacts();
	bool renderRequests(const QString &query);
	QPixmap contactFace(const QString &ref);
	void askFaces();
	void openContact(const QString &ref);
	void forgetContacts();
	struct {
		QWidget *page = nullptr, *actions = nullptr;
		QPushButton *add = nullptr; // Somebody new in the linked app of this tab.
		QLineEdit *search = nullptr;
		QTabBar *tabs = nullptr;
		QLabel *note = nullptr;
		QListWidget *list = nullptr;
		QHBoxLayout *strip = nullptr;
		QVBoxLayout *requests = nullptr;
		QString tab; // The linked app, or empty for one’s own friends.
		QHash<QString, QList<ChatUi::Contact>> people; // A linked app that has not answered yet is missing.
		QSet<QString> failed;
		QSet<QString> whole; // Apps that gave their own contacts. The others show whom one has a chat with.
		bool listed = false; // The library knows of such lists.
		QHash<QString, QJsonObject> avatars;
		QHash<QString, qint64> asked;
		QHash<QString, std::pair<QJsonObject, QPixmap>> pictures;
		QHash<QString, int> places;
		QStringList drawn;
		QTimer again, faces;
		qint64 revision = -2;
	} book;
	void addFriends(const QString &person = {});
	void showOwnId(const QJsonObject &info);
	void renderPeople();
	void addNearby(const QJsonObject &person, const QJsonObject &contact, QVBoxLayout *place);
	void addRequest(const QJsonObject &entry);
	void addControl(const QJsonObject &data);
	struct {
		QWidget *page = nullptr;
		QScrollArea *scroll = nullptr;
		QVBoxLayout *requests = nullptr, *controls = nullptr, *found = nullptr;
		QLineEdit *filter = nullptr;
		QLabel *id = nullptr, *note = nullptr;
		QPushButton *copy = nullptr;
		QString token;
		QJsonObject drawn;
		bool open = false;
	} adding;
	void renderChats();
	void setupPlugins();
	void buildBitchat();
	bool bitchatForeground() const;
	void refreshBitchatContext();
	void renderBitchat();
	void discardBitchatDraft(bool accountChanged = false);
	void openMarketplace(QWidget *parent);
	void setBitchatInstalled(bool installed);
	static constexpr auto kBitchatTab = QLatin1StringView("plugin:bitchat");
	QWidget *bitchatPage = nullptr;
	QWidget *chatTools = nullptr;
	QWidget *chatActions = nullptr;
	bool bitchatInstalled = false;
	bool bitchatWasInstalled = false;
	bool bitchatCapability = false;
	QLineEdit *bitchatNickname = nullptr;
	QPlainTextEdit *bitchatDraft = nullptr;
	QListWidget *bitchatHistory = nullptr;
	QLabel *bitchatStatus = nullptr;
	QPushButton *bitchatJoin = nullptr;
	QPushButton *bitchatLeave = nullptr;
	QPushButton *bitchatSend = nullptr;
	QString lastBitchatLine;
	std::unique_ptr<ChatBitchat> bitchat;
	void refreshApps();
	void linkApp(QJsonObject app);
	[[nodiscard]] QString parentOf(const QString &folder) const;
	[[nodiscard]] bool inside(QString folder, const QString &outer) const; // Also true for the folder itself.
	[[nodiscard]] QString chatsFrom(const QString &folder) const;
	[[nodiscard]] QJsonArray staying(const QJsonArray &actions, const QSet<QString> &fresh = {}) const;
	[[nodiscard]] QString tabOf(QString folder) const;
	[[nodiscard]] QString tabApp() const;
	[[nodiscard]] QString tabHere() const;
	static constexpr auto kChats = QLatin1StringView("chats"); // The library’s word for the main list as the place of a folder.
	[[nodiscard]] QString outOf(const QString &folder) const;
	[[nodiscard]] QString folderPath(const QString &folder) const;
	void moveFolder(const QString &key);
	void chooseFolder(const QString &folder = {}); // A folder’s id, a tab key or nothing for the main list.
	void updateTabs();
	void renderFolders(const QString &query, const std::function<void(QWidget*, qint64, int, bool)> &place);
	QJsonObject folder(const QString &id) const;
	static constexpr auto kArchive = QLatin1StringView("archived:"); // Stands for a folder’s ID, which never has a colon.
	bool inArchive() const;
	void setArchived(const QString &ref, bool on);
	QString sourceApp() const;
	bool carrier(const QString &peer, bool linkedOnly = true) const;
	QJsonObject linkedApp(const QString &app) const;
	// What the person keeps for a chat on this Mac, whatever chat it is.
	struct {
		QStringList pins;
		QSet<QString> muted;
		QSet<QString> archived;
		bool unreadFirst = false;
	} kept;
	// What stands among the unread chats. One that was just read stays there until the list is shown anew.
	QSet<QString> amongUnread;
	int askedOlder = 0, olderFrom = -1; // Fetching an app’s older chats, as unread ones may be among them.
	void sortUnreadFirst(bool on);
	QPushButton *sortButton = nullptr;
	QString keptKey(const char *name) const;
	void loadKept();
	void saveKept();
	bool muted(const QString &ref) const;
	void setMuted(const QString &ref, bool on, qint64 until = 0);
	// A chat that goes on notifying while its folder is muted. Off, it does what the folder does.
	void setAlways(const QString &ref, bool on, std::function<void(bool)> done = {});
	[[nodiscard]] bool canAlways(const QString &ref) const;
	[[nodiscard]] QString alwaysFolder(const QString &ref) const;
	[[nodiscard]] QStringList alwaysRefs(const QString &folder) const;
	void alwaysMenu(QMenu *menu, const QString &ref);
	void addAlways(QVBoxLayout *box, const QString &ref);
	void alwaysChats(const QString &folder, QPoint position);
	void folderTimes(QMenu *menu, const QString &folder, QPoint position);
	void setFolderMuted(const QString &folder, bool on, qint64 until = 0);
	void folderMuteMenu(QMenu *menu, const QString &folder, QPoint position);
	[[nodiscard]] int loudChats(const QString &folder) const; // How many would still notify if it were muted.
	[[nodiscard]] QString folderMuteWords(const QJsonObject &folder) const;
	// For how long. The answer is the end, or 0 for always.
	void muteTimes(QMenu *menu, std::function<void(qint64)> done);
	void muteAt(QWidget *button, const QStringList &refs, std::function<void()> then = {});
	[[nodiscard]] QString muteWords(const QString &ref) const;
	QJsonObject row(const QString &ref) const;
	void chatMenu(const QString &ref, QPoint position);
	void deleteChat(const QString &ref);
	void forgetChat(const QString &ref);
	void dropChat(const QString &ref);
	// What is asked before that, and what to know about it.
	[[nodiscard]] std::pair<QString, QString> deleteQuestion(const QString &name, const QString &ref, bool together) const;
	// Several chats or folders of the list, chosen to do one thing with all of them. A folder is folder:<id>.
	struct {
		QStringList refs;
		QWidget *bar = nullptr;
		QLabel *count = nullptr;
		QPushButton *folder = nullptr, *pin = nullptr, *mute = nullptr, *read = nullptr, *archive = nullptr, *remove = nullptr;
	} chosen;
	void buildChosen(QVBoxLayout *left);
	void choose(const QString &ref);
	void stopChoosing();
	[[nodiscard]] bool chooses(const QString &ref); // A click on this row chose it instead of opening it.
	void refreshChosen();
	void chosenMenu(QPoint position);
	void pinChosen();
	void muteChosen();
	void readChosen();
	void archiveChosen();
	void deleteChosen();
	[[nodiscard]] bool canPin(const QString &ref) const;
	[[nodiscard]] bool unreadChat(const QString &ref) const;
	// Dragging one of the rows that stand in the person’s order. The list isn’t drawn anew meanwhile.
	QPointer<QObject> dragged;
	bool listWaits = false;
	// While the mouse is pressed there or a menu of it is open, the list and the messages aren’t drawn anew either.
	QTimer handsOff;
	QElapsedTimer handsSince;
	bool threadWaits = false, handsLost = false;
	[[nodiscard]] bool handsOn(const QWidget *area);
	void waitForHands();
	void letDrag(QAbstractButton *tile, const QString &ref, const QString &among);
	void reorder(const QString &moved, const QStringList &order, const QString &among);
	// What can be done in the open chat.
	bool can(const char *feature) const;
	bool linkedChat() const { return linkedRef(id); }
	QString openRef() const { return (grouped ? u"group:"_q : QString()) + id; }
	QString itemKey(const QJsonObject &item) const;
	QJsonObject itemWith(const QString &key) const;
	QJsonArray shownItems() const;
	void buildComposer(QVBoxLayout *chat);
	bool takeFiles(const QMimeData *data, bool commit);
	bool addFiles(const QStringList &files);
	void refreshExtras();
	[[nodiscard]] QString answered(const ChatUi::Quote &quote) const;
	void startReply(const QJsonObject &item);
	void startEdit(const QJsonObject &item);
	bool tooLate(const QString &key, const QString &command) const;
	void endLateEdit();
	bool readyToEdit();
	void stopExtras();
	void pick(const QString &key);
	void pickAll(const QStringList &keys);
	void stopPicking();
	void copyItems(const QStringList &keys);
	void forward(const QStringList &keys);
	void removeItems(const QStringList &keys);
	void recall(const QJsonObject &item, const QJsonObject &offer);
	void react(const QJsonObject &item, const QString &emoji, bool local);
	void openFile(const QString &path);
	void saveFile(const QJsonObject &item, QWidget *over = nullptr);
	void chatMembers(QVBoxLayout *box, const QString &chat, QLabel *count);
	// The member who wrote this, as the library names them.
	QString senderKey(const QJsonObject &item) const;
	// Without a member: the other person in a chat of two.
	// `place` is what the group’s list says about them.
	// `begin`: go on to the chat with them, without another click.
	void showPerson(const QString &member = {}, const QString &chat = {}, const QJsonObject &place = {}, bool begin = false, const QString &expectedTagRef = {});
	void removeMember(const QString &group, const QJsonObject &member);
	void loadMembers(const QString &chat, int offset, QJsonArray before,
		std::function<void(QJsonArray, bool)> done);
	[[nodiscard]] QJsonArray mentionPeople() const;
	void suggestMembers();
	void takeSuggestion();
	struct {
		QStringList keys;
		QWidget *bar = nullptr;
		QLabel *count = nullptr;
		QPushButton *copy = nullptr, *translate = nullptr, *forward = nullptr, *remove = nullptr;
	} picked;
	struct {
		QWidget *bar = nullptr, *kept = nullptr;
		QLabel *time = nullptr;
		QPushButton *start = nullptr;
		ChatUi::VoiceMeter *meter = nullptr;
		ChatUi::VoiceStrip *strip = nullptr;
		QTimer tick;
		QString path;
		QString chat; // The draft it goes to.
		ChatVoice::Piece before; // What this recording continues.
		double length = 0; // How long that is.
	} voice;
	void buildVoice(QVBoxLayout *chat);
	void startVoice();
	void recordVoice();
	// The person’s own stickers, the same on all their devices, in their order. “recent” names some of them.
	struct {
		bool supported = false, known = false, failed = false;
		bool makes = false; // From any picture, not only from what a chat shows as a sticker.
		std::function<void(bool otherAccount)> stop; // While some are made: the library is gone.
		QHash<QString, QString> same; // Pictures of messages that became stickers just as they are, with their ID.
		qint64 revision = -1;
		int connection = 0; // Counts them.
		QJsonArray list, recent;
		QPushButton *button = nullptr;
		std::function<void()> redraw; // While they are open.
	} stickers;
	[[nodiscard]] bool canSticker() const;
	void loadStickers();
	void takeStickers(const QJsonObject &answer);
	void changeStickers(const QString &command, const QJsonObject &fields, const QString &failed, std::function<void()> then = {});
	void addSticker(const QString &sticker, QDialog *over = nullptr);
	// Of these files. `over`: the photo on the whole screen, if it is one of a message. `chosen`: the person picked them.
	void makeStickers(const QStringList &files, QDialog *over = nullptr, bool chosen = false);
	void chooseStickers();
	void forgetMade(); // The copies that were made on the way.
	[[nodiscard]] QString ownSticker(const QJsonObject &item) const; // The one that this picture is already.
	void removeSticker(const QString &sticker, QDialog *over = nullptr);
	void sendSticker(const QString &sticker);
	void stickerOptions(const QJsonObject &sticker, bool own, QWidget *over, QPoint point);
	void showStickers();
	void stopVoice(bool keep);
	void continueVoice();
	void deleteVoice();
	void sendVoice();
	bool readyToSend(QStringList &paths);
	[[nodiscard]] bool showVoice();
	struct {
		QString chat;
		QJsonArray list;
		bool known = false;
		QListWidget *box = nullptr;
	} mentions;
	QWidget *extraBar = nullptr;
	QLabel *extraNote = nullptr;
	QPushButton *extraChat = nullptr;
	ChatUi::Elided *extraTitle = nullptr;
	ChatUi::Elided *extraText = nullptr;
	QHBoxLayout *attachmentPictures = nullptr;
	void folderMenu(QMenu *menu, const QString &chat);
	[[nodiscard]] QString folderNamed(const QString &name) const;
	void applyFolders(const QJsonArray &actions, std::function<void()> then = nullptr);
	void takeFolders(QJsonObject state);
	void addToFolder(const QStringList &chats);
	void folderOptions(const QString &folder, QPoint position);
	void renameFolder(const QString &folder);
	void changeFolderPicture(const QString &folder, QWidget *over = nullptr, std::function<void()> then = nullptr);
	void deleteFolder(const QString &folder);
	void finishFolder();
	void changeFolder(const QString &folder, const QString &chat, bool add);
	QPushButton *feedbackButton();
	void showFeedbackButtons();
	void addFeedbackButton(QDialog *popup);
	void setupFeedback();
	// Without the models that make pictures: those that write.
	void chooseModel(QWidget *over, const QString &now, std::function<void(QString)> done, ChatUi::PictureModels *pictures = nullptr);
	void changePicture(QWidget *over, ChatUi::PictureChange change);
	void pickPicture(QWidget *over, const QString &name, std::shared_ptr<ChatUi::NextPicture> next, bool group = false);
	void askKey(QWidget *over, std::function<void(QString)> done);
	bool keepKey(const QString &key);
	ChatUi::PictureModels *pictureModels = nullptr;
	void giveFeedback(const QString &words = {});
	void feedbackSettings(QVBoxLayout *box, QDialog *popup);
	QString screenName() const;
	struct {
		bool supported = true; // Until the helper says otherwise, so that the first screen has the button.
		QPointer<QDialog> sheet;
		QList<QPointer<QPushButton>> buttons;
		bool held = false; // Out of the way of a call.
	} feedback;
	// To the library a channel is a chat like those of a linked app.
	static bool linkedRef(const QString &ref) { return ref.startsWith(u"app:"_q) || ref.startsWith(u"channel:"_q); }
	bool channelChat() const { return id.startsWith(u"channel:"_q); }
	QJsonObject channelRow() const;
	static QString answerTitle(const QJsonObject &person);
	void channelAnswer(const QJsonObject &person);
	[[nodiscard]] QString channelMark(const QJsonObject &item) const;
	QWidget *channelNote(const QJsonObject &item);
	void markInChannel(const QJsonObject &item);
	void sendMark(const QString &item, bool done, const QString &text);
	void showOpenOnly(bool on);
	using PictureFolder = std::shared_ptr<QTemporaryDir>;
	// To a linked chat. Photos are made smaller beside the window, one message after the other.
	void sendLinked(const QString &command, QJsonObject args, const QString &slot, bool original, std::function<void(bool)> done);
	void channelPictures(const QStringList &paths, std::function<void(QJsonArray, PictureFolder)> done,
		QJsonArray ready = {}, PictureFolder folder = {});
	void cardAction(const QJsonObject &item, const QString &command);
	static bool storePicture(const QImage &image, const QString &path);
	void addChannel(const QString &link, const QString &name);
	void removeChannel(const QString &ref);
	struct {
		bool watched = false;
		bool open = false; // Shows only what isn’t done.
		QPushButton *filter = nullptr;
	} channel;
	QWidget *writer = nullptr; // The message field with all that belongs to it.
	QPushButton *scanButton();
	// `person`: a friend whose code it should be.
	void scanCode(QByteArray picture = {}, const QString &person = {});
	void useCodes(const QList<ChatImageScan::Code> &codes, bool camera, const QString &person);
	// A picture of a code, a link or an ID from the clipboard. False if it is none of these.
	bool pasteCode();
	// Lets a search field take what `pasteCode` does.
	void takesCodes(QLineEdit *field);
	void useLater(const QString &text);
	void lookForCode(const QStringList &paths);
	struct {
		QString text; // Clicked, and waiting until it can be asked about.
		QElapsedTimer since;
		QTimer again;
		QStringList paths; // The pictures about to be sent, and the code in them.
		QList<ChatImageScan::Code> found;
		QPushButton *use = nullptr;
	} codeSeen;
	// Whether a friend is really who they say.
	void scannedPerson(const ChatImageScan::Code &code, bool camera, const QString &ref);
	QWidget *scanQuestion(const QJsonObject &question);
	QPushButton *checkButton(const QJsonObject &action, const QString &ref, const QString &round = {});
	void comparePage(const QString &ref);
	QWidget *buildCompareLine();
	void refreshCompareLine();
	// The library's word that an update is needed, on this device or the other one.
	QWidget *buildNoticeLine();
	void refreshNoticeLine();
	QWidget *updateCard();
	void updateNow();
	struct {
		bool supported = false;
		QString token, codeToken;
		std::function<void(const QJsonObject &)> page, code; // While they are open.
		QWidget *line = nullptr;
		QLabel *words = nullptr;
		QPushButton *start = nullptr;
	} checks;
	// Adding somebody in a linked app. Only the page itself may search or ask.
	[[nodiscard]] bool canReach(const QString &app) const;
	void newContact(const QString &app);
	struct {
		bool supported = false;
		QString token, app;
		std::function<void(const QJsonObject &)> page; // While it is open.
		std::function<void()> again;
	} reach;
	void showLink(const QString &address);
	void connectApp(const QJsonObject &code);
	void refreshConnections();
	[[nodiscard]] QJsonObject needOf(const QString &app) const;
	void renderNeeds();
	// Whether a linked app’s messages come in, as the library knows it: “ok”, “starting”, “down” or “needs_you”.
	[[nodiscard]] QJsonObject linkOf(const QString &app) const;
	[[nodiscard]] QString linkWords(const QString &state) const;
	[[nodiscard]] bool onLinkDot(QPoint point) const;
	void buildLink();
	void aboutLink(const QString &app);
	void tellTabCode(int index);
	void showTabCode(const QString &app);
	QPointer<QLabel> tabNote; // Under a tab, for a moment.
	std::function<void()> tabCode; // While the code of a linked app is open.
	void refreshLink();
	// The line under the open chat’s name. While its app has no connection, that stands there instead.
	void sayUnderName(const QString &text);
	void showUnderName();
	QString underName;
	void answerNeed(const QString &app);
	void renderConnections();
	void openConnectedApp();
	struct {
		bool enabled = false;
		bool extended = false; // chat.plugins2
		QJsonArray apps;
		QJsonArray rows; // The chats of linked apps, apart from people so that only what means to use them does.
		QJsonArray connections;
		QSet<QString> connecting;
		QSet<QString> carriers; // Contacts that belong to a connection.
		qint64 revision = -1;
		bool more = false;
		bool known = false; // Which apps are linked. Until then nobody can say whose tab a folder is in.
		struct {
			QString source;
			QString app;
			QSet<QString> known;
			bool ready = false;
		} awaited;
		QString appsRequest, connectionsRequest;
		QString answering; // The app whose request is being answered.
		QTimer refresh, poll, look;
	} plugin;
	void newGroup();
	void addPeople(const QJsonObject &group);
	void leaveGroup(const QJsonObject &group);
	// What others wrote, in the person’s language.
	struct Translation {
		bool supported = false;
		QString key, owner; // For OpenRouter, and whose profile it belongs to.
		bool passing = false; // It couldn’t be saved, so it is gone when the app quits.
		QString chat; // Whose messages the library knows to be on screen, and which.
		QStringList seen;
		QSet<QString> arriving; // Messages that wait for their translation before they show any words.
		int work = -1; // How many messages the library has had for this app to translate.
		QSet<QString> original; // Messages that were switched back to what was written.
		QSet<QString> quiet;
		bool single = false; // One message at a time, and the bar above a chat.
		bool ahead = false; // The library gets ready while somebody writes.
		QJsonObject state; // What was chosen for all chats.
		QWidget *bar = nullptr;
		QPushButton *turn = nullptr;
		QPushButton *back = nullptr; // Beside it, where a linked app translated only some messages.
		QPointer<QDialog> question; // All chats of a linked app, or one.
		QPointer<QWidget> menu; // An open menu or list about translating, with its chat.
		int closed = 0; // How often a linked app began to want none of it.
		bool asking = false; // A yes to who gets the words of the open chat is being asked for.
		QSet<QString> notNow; // Languages the person didn’t want to download.
		QTimer timer;
		QTimer again; // Until what was chosen could be read.
		QNetworkAccessManager *network = nullptr;
	} translation;
	// What voice messages say. How it is going, by message; a finished text comes with the message.
	struct {
		bool supported = false;
		QHash<QString, QString> stages; // “writing”, “getting”, “nothing”, “failed” or “language”.
		QHash<QString, QString> fetching;
	} voiceText;
	struct VoicePlace {
		QString chat, key, path;
	};
	void voiceTextAction(const QJsonObject &item, const QString &command);
	void chooseVoiceLanguage(const VoicePlace &place, const ChatListener::Languages &known);
	bool wantsVoiceLanguage(const QString &language, bool costly);
	void fetchVoiceLanguage(const VoicePlace &place, const QString &language);
	void writeVoiceText(const VoicePlace &place, const QString &language);
	void keepVoiceText(const VoicePlace &place, const QString &text, const QString &language);
	void showVoiceStage(const QString &key, const QString &stage);
	// Translating what is being written: for which draft, and the text that was asked for.
	struct {
		QPushButton *button = nullptr, *language = nullptr;
		QWidget *bar = nullptr;
		ChatUi::Elided *own = nullptr;
		QLabel *doubt = nullptr;
		QPointer<QObject> turning;
		QString key, asked;
		quint64 turn = 0;
		QString readied, before; // The chat the library got ready for, and what stood in the field then.
		QElapsedTimer since;
	} writing;
	[[nodiscard]] bool canWriteTranslated() const;
	void prepareWriting(const QString &text);
	[[nodiscard]] bool writingButton() const;
	QPushButton *buildWritingButton();
	QWidget *buildWritingBar();
	void refreshWriting();
	void turnWriting(bool on);
	void chooseWriting(QWidget *from);
	void writeTranslated(const QString &to = {}, bool agreed = false);
	void stopWriting();
	void putInField(const QString &key, const QString &text);
	void writingRefused(const QString &chat, const QString &code, const QString &to, const QString &from);
	QPushButton *translateButton = nullptr;
	QPushButton *translationSettingsButton = nullptr;
	QPushButton *languagesButton = nullptr;
	void languagesPage();
	void noticesPage();
	void loadTranslation(std::function<void(bool)> then = {});
	QString readingLanguage() const;
	void buildTranslateBar(QVBoxLayout *chat);
	void changeTranslation(const QJsonObject &fields);
	[[nodiscard]] bool translatedHere() const;
	void addTranslationChoices(QMenu *menu);
	[[nodiscard]] QJsonObject appOf(const QString &chat) const;
	// Whether a linked app wants its chats neither translated nor listened to.
	[[nodiscard]] static bool withoutAi(const QJsonObject &app);
	[[nodiscard]] bool withoutAi(const QString &chat) const;
	void closeTranslating();
	[[nodiscard]] QString appTitle(const QJsonObject &app) const;
	void translateChat(const QString &chat, bool on, bool next = false, std::function<void()> then = {});
	[[nodiscard]] bool agreedTo(const QString &what) const;
	void rememberAgreed(const QStringList &what);
	void startTranslation(const QString &chat, bool every = false, bool rest = false);
	[[nodiscard]] bool canTranslate() const;
	[[nodiscard]] bool restHere() const;
	void askTranslation(const QJsonObject &app, const QString &chat);
	void settleTranslation(const QJsonObject &app, const QString &chat, const QString &engine, bool every);
	void glance(const QString &view, const QJsonObject &params, std::function<void(QJsonObject)> done);
	[[nodiscard]] bool translatesApp(const QString &app) const;
	void translateApp(const QJsonObject &app, bool on);
	void firstTranslation(std::function<void()> then);
	void translateMessages(const QStringList &keys);
	void getTranslationLanguage(const QString &from, const QString &to, std::function<void(bool)> done);
	void showVoiceLanguages(QWidget *list, std::function<void()> fit);
	[[nodiscard]] QString translationKey();
	void forgetTranslationKey(const QString &owner);
	void askQuietly(const QString &command, const QJsonObject &fields, Handler done);
	void showTranslation();
	void translationMenu();
	void watchVisible();
	void reportVisible();
	void translateNext(const QJsonObject &answer);
	void translateOnline(const QJsonObject &job, std::function<void(QJsonObject)> done);
	void translateAgain(const QJsonObject &item);
	void translationSettings();
	void editTranslation(const QJsonObject &now);
	void saveTranslation(const QJsonObject &fields);
	[[nodiscard]] static QString groupHeadline(const QJsonObject &group);
	void buildInfo();
	void openInfo(const QString &ref);
	void closeInfo();
	void openChat(const QString &ref);
	void groupInfo(QVBoxLayout *box, const QString &ref);
	void addMute(QHBoxLayout *choices);
	void addMuteWords(QVBoxLayout *box);
	void addDelete(QHBoxLayout *choices);
	void addTranslate(QVBoxLayout *box, const QString &ref);
	void friendInfo(QVBoxLayout *box, const QString &ref);
	void friendFacts(QVBoxLayout *doubts, QVBoxLayout *box, const QString &ref, const QJsonObject &data);
	void friendAction(const QString &ref, const QJsonObject &action, const QString &digits);
	void channelInfo(QVBoxLayout *box, const QString &ref);
	std::function<void(QJsonObject)> groupMembers(QVBoxLayout *box, const QString &key);
	struct {
		QWidget *page = nullptr;
		QLabel *title = nullptr;
		QVBoxLayout *box = nullptr;
		QPointer<QWidget> from;
		QPointer<QPushButton> mute;
		QPointer<QLabel> quiet; // Until when it is muted.
		QString ref, token, preview;
		QJsonObject data;
		std::function<void(const QJsonObject &)> update, translate;
		std::function<void()> always;
	} info;
	void renderGroup(QVBoxLayout *inside);
	void profile();
	void showProfile();
	void meshSettings();
	// The search in there: see ChatSettingsTable.cpp for what it finds.
	[[nodiscard]] QList<SettingsEntry> settingsTable();
	void searchSettings(QDialog *popup, QVBoxLayout *box, QWidget *form);
	void openSetting(const SettingsEntry &entry);
	void markSetting(QWidget *in, const SettingsEntry &entry, int left = 50);
	void settingsAgain();
	bool backToSettings();
	void leaveSettings();
	void countStoredChats(std::function<void(int)> done);
	struct {
		QPointer<QDialog> home; // The settings, out of sight while a page that was found is open.
		bool page = false; // That page is the profile, in the window itself.
		bool opening = false;
		int chats = -1; // With photos or files that can be deleted. Not known yet: -1.
		std::function<void()> refresh, form;
	} sought;
	bool canTag(const QString &ref, bool linkedContact = false) const;
	bool tagMatches(const QString &ref, const QString &query) const;
	void queueChatTags(const QString &query);
	void acceptChatTags(const QJsonObject &data);
	QPushButton *chatTagsButton(const QString &ref, QDialog *parent = nullptr, bool linkedContact = false);
	void editChatTags(const QString &ref, QDialog *parent = nullptr, bool linkedContact = false);
	QHash<QString, QStringList> tagsByChat;
	QTimer tagsRefresh;
	qint64 tagsRevision = -1;
	bool supportsChatTags = false;
	bool joining() const;
	QPushButton *existingButton();
	void startOver(bool join);
	void linkingFailed(const QJsonObject &error);
	void linkingSend(const QString &command, const QJsonObject &fields, std::function<void()> done = {});
	void devicesPage();
	void renderDevices();
	QWidget *requestCard(const QJsonObject &request);
	QWidget *deviceCard(const QJsonObject &device);
	QWidget *removedCard();
	void joinPage();
	void renderJoin();
	struct {
		QString token;
		QJsonObject join, offer;
		QPointer<QDialog> page, sheet;
		QVBoxLayout *rows = nullptr, *steps = nullptr;
		QJsonObject drawnPage, drawnJoin;
		QString armed, name, error;
		bool renaming = false, busy = false, named = false;
		int copying = 0; // How many devices there were when files were last seen on their way here.
		bool copied = false;
		bool resume = false; // Go on to joining once the new, empty profile is there.
	} linking;
	void loadFolders(std::function<void()> then = {});
	// With a folder: its own settings, without the others.
	// `outer` is the folder a new one goes into.
	void manageFolders(const QStringList &chats = {}, const QString &only = {}, QString outer = {}, bool making = false);
	// All folders as one list, to sort and nest them.
	void folderPage();
	void showFolderPage(); // What changed, if it is open.
	void dropFolder(const QString &folder, const ChatUi::TreePlace &to);
	std::pair<QJsonObject, QJsonObject> shiftFolder(const QString &folder, const ChatUi::TreePlace &to);
	bool canPlace(const QString &folder, const ChatUi::TreePlace &to) const;
	void sendPlace(const QString &folder, const ChatUi::TreePlace &to, bool again);
	void linkedApps();
	void undoAssistantFolders(std::function<void()> then);
	// The page with all folders stays open below one that is opened from it.
	bool dialogOpen() const { return dialog && dialog != folderDialog; }
	QWidget *below() const { return folderDialog ? static_cast<QWidget*>(folderDialog) : w; }
	void opened(QDialog *popup);
	void foldersFailed(const QJsonObject &error, const QString &otherwise);
	[[nodiscard]] QString deletedNote(const QString &key) const;
	void listFolders(QListWidget *list, const std::function<bool(const QString&)> &fits);
	ChatUi::Avatar *folderPicture(const QString &folder, int size) const;
	void assistant();
	void assistantHere();
	void rememberAgent() const;
	[[nodiscard]] QString lastAgent() const;
	void buildAssistantPage();
	void assistantSettings();
	void assistantContext();
	// The Assistant at work, see ChatAgent.h.
	struct Agent;
	Agent *agent = nullptr;
	void openTalk();
	void keepTalk();
	void leaveTalk();
	void forgetTalks(const QString &owner);
	void showTalk();
	void showAccess();
	void assistantProblem(const QString &text, const QString &action = {}, std::function<void()> fix = {});
	void tellAssistant(const QString &words);
	void withRoom(const QString &model, qint64 used, const QList<ChatUi::AssistantTurn> &turns,
		std::function<void(QList<ChatUi::AssistantTurn>)> done);
	void sendToModel(const QString &key, const QByteArray &body, std::function<void(int, QByteArray)> done);
	void loadModels(std::function<void(bool)> done);
	void withKey(QWidget *over, std::function<void(QString)> done);
	[[nodiscard]] QString talkFile() const;
	// The conversation with one agent.
	struct {
		QList<ChatUi::AssistantTurn> turns;
		QHash<QString, QByteArray> kept; // As last saved, by file.
		bool ready = false; // What was saved before is here.
		bool warned = false;
		QTimer timer;
		QLabel *reads = nullptr;
		QWidget *readsLine = nullptr, *onceLine = nullptr;
		QPushButton *fixButton = nullptr;
		std::function<void()> fix;
		// Pictures and files by conversation: those of the next message, and those of messages that were sent.
		QHash<QString, ChatUi::AssistantAdded> pending;
		QHash<QString, QHash<QString, ChatUi::AssistantAdded>> albums;
		QVBoxLayout *added = nullptr;
		QWidget *addedLine = nullptr;
		bool listless = false; // The list of models can’t be loaded, so nobody knows what they take.
		int reading = 0; // Pictures and files that are being made ready.
		bool after = false; // Sent meanwhile. It goes out once they are.
		bool seen = false; // The model can take them.
		bool sightless = false; // It says that the model can’t.
	} talk;
	bool takeAdded(const QMimeData *data, bool commit);
	void addToTalk(const QStringList &files, const QImage &image = {});
	void attachToTalk();
	void showPending();
	void modelTakes(std::function<void(ChatUi::ModelTakes)> done);
	[[nodiscard]] std::optional<ChatUi::ModelTakes> takesNow() const;
	void saySightless();
	void appendAdded(const ChatUi::AssistantTurn &turn);
	void lookAt(const QByteArray &picture);
	void loadAssistantAgents(QString select = {});
	void selectAssistantAgent(const QString &id);
	void submitAssistantPrompt();
	void appendAssistantTurn(const QString &role, const QString &content, int turn = -1);
	void applyMesh(const QJsonObject &settings);
	void open(const QString &id, bool group, const QJsonObject &summary);
	void closeConversation();
	void takeOut(qsizetype length);
	void refreshThread(bool jumping = false);
	void refreshHeaderRoutes();
	void showDraft(const QString &key);
	void refreshComposer();
	void attachFiles();
	QString noFiles() const;
	void sendDraft();
	// What was just asked for, until the library shows it on its way. A click must be seen at once.
	struct Getting {
		QElapsedTimer since;
		bool failing = false; // It says failed, but that is still about the try before this one.
	};
	QHash<QString, Getting> getting;
	QJsonObject asGetting(QJsonObject item, const QString &key);
	struct Photos {
		QStringList paths;
		std::shared_ptr<QHash<QString, QJsonObject>> items = std::make_shared<QHash<QString, QJsonObject>>();
		QList<ChatPreview::Choice> choices;
	};
	Photos photosHere(const QString &key = {}, const QString &little = {});
	struct ComingPhoto {
		ChatPreview::Coming window;
		std::shared_ptr<QHash<QString, QJsonObject>> items;
	};
	QHash<QString, ComingPhoto> comingPhotos; // Open as a small copy while the picture itself is on its way.
	void openComing(const QJsonObject &item);
	void bringPhoto(const QString &key, const QJsonObject &item);
	// Messages that weren’t sent, in their order. None goes out twice.
	void sendAgain(const QList<QJsonObject> &items);
	void nextAgain();
	QStringList goingAgain;
	QSet<QString> wentAgain;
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
	// With a button beside it. `over` runs once it can no longer be clicked.
	void offer(const QString &message, const QString &action, std::function<void()> run, std::function<void()> over = nullptr);
	void clearAccount(bool keepDrafts = false);
	void dropDrafts();
	void loadDrafts();
	void saveDrafts();
	void stop(QString &subscription);
	QJsonObject contact(QString id) const;
	QJsonObject group(QString id) const;
	QPushButton *control(QString name, QString text,
		std::function<void()> clicked, bool primary = false);
	bool confirm(QString title, QString body, QString action);
	// With a third way out. True if that one was chosen.
	bool confirm(QString title, QString body, QString action, const QString &other, bool *instead, const QString &no = {});
	bool confirm(QString title, QString body, QString action, const QString &option, bool &also);
	QScrollArea *scroll(QString name, QVBoxLayout **layout);

	ChatWindow *w;
	FriendsClient *host;
	ChatMesh mesh;
	QString settingsToken;
	QJsonObject meshOptions;
	bool relayPausedForCall = false;
	QPushButton *meshButton = nullptr;
	bool storage = false; // Whether the library knows what each chat takes.
	QJsonObject autoFiles;
	QPushButton *filesButton = nullptr;
	void applyFiles(const QJsonObject &settings);
	void filesPage();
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
	ChatUi::Avatar *self = nullptr;
	ChatUi::Elided *selfName = nullptr;
	ChatUi::Elided *selfId = nullptr;
	QWidget *mainMenu = nullptr;
	QAbstractButton *menuApps = nullptr;
	QAbstractButton *nightLine = nullptr;
	std::function<void()> openMenu, closeMenu;
	QPushButton *menuButton = nullptr;
	QAbstractButton *createButton = nullptr;
	QPushButton *addButton = nullptr;
	QLabel *addCount = nullptr;
	QPushButton *folderButton = nullptr;
	QPushButton *assistantButton = nullptr;
	ChatUi::LongCombo *assistantAgentChooser = nullptr;
	QTabBar *appTabs = nullptr;
	QLabel *linkLine = nullptr;
	struct {
		std::function<void()> update; // While the window about a linked app’s connection is open.
	} linkSheet;
	QJsonObject drawnList; // What the list shows, to leave it alone when nothing changed.
	QLineEdit *search = nullptr;
	QStackedWidget *sidebar = nullptr;
	QPushButton *findButton = nullptr;
	QPushButton *askButton = nullptr;
	QAbstractButton *latest = nullptr;
	// Where the new messages of the open chat begin.
	struct {
		int unread = 0; // When the chat was opened, until the first of them is found.
		int pages = 0;
		qsizetype loaded = -1;
		QString line; // “New messages” stands above this one.
		QString from; // The first one that is not read yet.
		QString last;
		bool placed = false;
		bool opening = false; // Until everything has its height.
	} fresh;
	// Which messages were on the screen: a friend sees “Read” up to the newest of them.
	struct {
		bool supported = false;
		QTimer timer;
		QString chat, newest;
		QSet<QString> told; // The friend’s messages that were in view at the last call.
	} seen;
	// What friends learn of the person, and what was told last.
	struct {
		bool supported = false;
		QPushButton *button = nullptr;
		QJsonObject settings;
		bool answering = false; // An answer is on its way, so the question is gone.
		bool here = false;
		QString chat, doing; // Where the person types or records.
		QElapsedTimer since;
	} presence;
	// Where the person reads, while the messages are drawn anew.
	struct {
		QString key; // The first message in view.
		int below = 0; // How far it is below the top.
		bool end = true;
		bool waiting = false;
		QString asked; // The first message there was when earlier ones were last asked for.
	} place;
	void loadAbove();
	[[nodiscard]] QWidget *lineOf(const QString &key) const;
	void buildDown();
	bool findNew();
	void noteNew(bool atEnd);
	void showDown();
	void watchSeen();
	void applyPrivacy(const QJsonObject &settings);
	QWidget *privacyCard(const QJsonObject &question);
	void savePrivacy(const QJsonObject &choice);
	void privacySettings();
	void tellActive();
	void tellTyping(const QString &what);
	void reportSeen();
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
		QString turned; // The message that shows what was written, because only that has the words.
	} finder;
	void colorFound();
	bool turnFound(const QString &key);
	struct HistoryJump {
		QString token;
		QString message;
		QString chat;
		bool group = false;
	} jump;
	QString highlighted;
	QElapsedTimer marked; // Since the jump to it. Its mark goes away by itself.
	QString listenTo; // The voice message that was clicked before it was here.
	QElapsedTimer listenSince;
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
	QWidget *noticeLine = nullptr;
	QLabel *noticeWords = nullptr;
	QPushButton *noticeUpdate = nullptr;
	QCheckBox *attachmentOriginal = nullptr;
	ChatUi::Elided *attachmentNames = nullptr;
	QLabel *attachmentNote = nullptr;
	QLabel *closedNote = nullptr;
	ChatUi::Composer *composer = nullptr;
	QPushButton *sendButton = nullptr;
	QPushButton *attach = nullptr;
	QLineEdit *name = nullptr;
	QLineEdit *friendsId = nullptr;
	ChatUi::Avatar *profileAvatar = nullptr;
	QString ownPhoto;
	// The person’s own picture, name and QR code, on the Profile page.
	struct {
		ChatUi::PictureButton *change = nullptr;
		QLabel *heading = nullptr;
		QPushButton *rename = nullptr;
		QList<QPushButton*> row;
		QWidget *naming = nullptr;
		std::function<void()> code; // While it is open.
	} own;
	void buildOwnRow(QVBoxLayout *box);
	void refreshOwn();
	void changeOwnPicture();
	void showOwnCode();
	QLabel *identity = nullptr;
	QLabel *idNote = nullptr;
	QLabel *notice = nullptr;
	QPushButton *noticeAction = nullptr;
	std::function<void()> noticeRun, noticeOver;
	QTimer dismiss, sunset, reconnect;
	QElapsedTimer connectedFor;
	QString offlineReason;
	int retries = 0;
	QPointer<QDialog> dialog;
	QPointer<QDialog> folderDialog; // All folders. `dialog` can be one above it.
	ChatUi::FolderTree *folderTree = nullptr; // In there.
	std::function<void()> noticeShown;
	std::function<void()> folderPageChanged;
	std::function<void()> folderBack; // Undoes the last move.
	bool placing = false; // A move is on its way,
	QList<std::pair<QString, ChatUi::TreePlace>> nextPlaces; // and these wait for it. They show already.
	QHash<QString, Handler> callbacks;
	QHash<QString, Draft> drafts;
	QSet<QString> requested;
	QSet<QString> busy;
	QString listToken, nearbyToken, groupToken, profileToken, chatToken;
	QString id, account, draftKey;
	// The account can be known before its ID may be shown to anyone.
	[[nodiscard]] bool idReady() const { return ChatUi::obj(inbox, "footer")[u"id_ready"].toBool(true); }
	QString draftAccount;
	QTimer draftTimer;
	QByteArray savedDrafts; // As they are on disk.
	QJsonObject inbox, nearby, groupList, profileData, conversation;
	QJsonObject folderState;
	QString leavingFolder; // Deleted, and can still come back.
	QJsonArray assistantAgents;
	QJsonObject assistantAgentData;
	QNetworkAccessManager *assistantNetwork = nullptr;
	QJsonArray assistantModels; // Kept until the app closes.
	QWidget *assistantPage = nullptr;
	QVBoxLayout *assistantMessages = nullptr;
	QScrollArea *assistantHistoryView = nullptr;
	ChatUi::Composer *assistantComposer = nullptr;
	QPushButton *assistantSend = nullptr;
	QLabel *assistantStatus = nullptr;
	QPushButton *assistantCancel = nullptr;
	QLabel *assistantContextSummary = nullptr;
	QString assistantModel = u"openai/gpt-4.1-mini"_q;
	QString assistantAgentId;
	int assistantAgentVersion = 0;
	int folderRevision = 0;
	QString currentFolder;
	bool online = false;
	bool grouped = false;
	bool groups = false;
	bool ownerGroups = false;
	bool changesGroups = false;
	bool supportsFolders = false;
	bool nestedFolders = false;
	bool tabFolders = false; // The person says in which tab a folder is.
	qint64 foldersSeen = -1;
	bool foldersKnown = false;
	bool filling = false;

};
