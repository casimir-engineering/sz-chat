#pragma once

#include "ChatAgentFolders.h"
#include "ChatAgentWeb.h"
#include "ChatWindowState.h"

#include <QtCore/QPair>
#include <QtCore/QVariantMap>

#include <optional>

// The Assistant at work: it asks the model, does what the model calls for with the app’s own means, and asks the person
// where that is due. The library knows nothing of this and refuses agents the chats of linked apps; what the Assistant
// here may read of those is kept on this computer.
namespace ChatAgent {

struct Access {
	static Access read(const QJsonObject &grant);

	[[nodiscard]] QJsonObject encode() const;
	[[nodiscard]] bool some() const { return all || !chats.isEmpty() || !folders.isEmpty(); }
	[[nodiscard]] bool granted() const { return some() && (titles || excerpts); }
	[[nodiscard]] QString summary() const; // “3 chats and the chats in 1 folder”
	[[nodiscard]] Access beyond(const Access &lasting) const; // What is left of it next to that.

	bool all = false, titles = false, excerpts = false, shares = false;
	QSet<QString> chats, folders;
};

// What an agent may read until that is changed, as it was when it answered.
struct Lasting {
	static Lasting read(const QJsonObject &data);

	[[nodiscard]] QJsonObject encode() const;
	[[nodiscard]] bool nothing() const { return !all && chats.isEmpty(); }
	[[nodiscard]] bool covers(const QString &chat) const;

	bool all = false, tabs = false; // Every chat, but those with a tab only with `tabs`.
	QSet<QString> folders; // Those that were chosen,
	QSet<QString> chats; // and each chat that is open. Next to `all` only those with a tab.
};

// Whether “All chats”, or a folder, also means the chats of linked apps. An access from before there was this question
// didn’t.
enum class Linked {
	Unasked,
	Yes,
	No,
};

// What the library doesn’t keep for an agent.
class Rights final {
public:
	Rights() = default;
	Rights(const QString &account, const QString &agent);
	static void forget(const QString &account, const QString &agent = {});
	// The agent used last. It is there again after a restart.
	static void setLast(const QString &account, const QString &agent);
	[[nodiscard]] static bool isLast(const QString &account, const QString &agent);

	// The access was given for names and whole conversations. Earlier it was less.
	[[nodiscard]] bool reads() const;
	void setReads(bool on);
	[[nodiscard]] Linked linked() const;
	void setLinked(Linked value);
	// Those that were chosen one by one.
	[[nodiscard]] QSet<QString> linkedChats() const;
	void setLinkedChats(const QSet<QString> &refs);
	// The tools whose card the person doesn’t want to see again.
	[[nodiscard]] QStringList allowed() const;
	void allow(const QString &tool);
	void askAgain();
	// What the person turned off for it. Nothing is noted for what is on, so an agent from before can do all it could.
	[[nodiscard]] QStringList off() const;
	void setOff(const QStringList &abilities);
	[[nodiscard]] bool can(const QString &ability) const;

private:
	QString _key;

};

struct Chat {
	QString ref, title;
	QString tab, source; // The name of the linked app’s tab, and its icon.
	bool together = false, invited = false, blocked = false, muted = false, unread = false;
	int count = 0;
	qint64 at = 0;
};

// Short names for chats and messages. The model never sees a real one.
class Refs final {
public:
	QString chat(const QString &id);
	QString message(const QString &chat, const QString &item);
	[[nodiscard]] QString chatOf(const QString &ref) const;
	[[nodiscard]] QPair<QString, QString> messageOf(const QString &ref) const;
	[[nodiscard]] bool any(const std::function<bool(const QString&)> &fits) const; // Of the chats that have a number.
	bool forget(const std::function<bool(const QString&)> &gone); // Their numbers lead nowhere from then on.
	// Puts names in place of references, for the person’s eyes only.
	[[nodiscard]] QString shown(const QString &text, const std::function<QString(const QString&)> &title) const;
	[[nodiscard]] QJsonObject save() const;
	void load(const QJsonObject &data);
	// Words that spoke of the chats by the numbers they had before.
	[[nodiscard]] QString renumbered(const QString &text, const Refs &before) const;

	// The conversation holds names or words out of the person’s chats, which an address could carry away.
	bool personal = false;
	// It holds something others wrote. What the model says from then on may be their idea.
	bool foreign = false;
	// What the agent could read until that is changed when it last answered. Nothing: it hasn’t yet, or before this was kept.
	std::optional<Lasting> lasting;

private:
	QStringList _chats; // c1 is the first.
	QList<QPair<QString, QString>> _messages;

};

using Back = std::function<Task<>(RunPtr)>;

// One line of what was done, in the conversation.
struct Line {
	enum class State {
		Done,
		Undoing,
		Undone,
		Failed,
	};
	QString text, tool;
	QImage picture;
	int after = 0; // How many turns stand above it.
	Back back; // Takes it back.
	State state = State::Done;
	QPointer<QWidget> view;
};

// Something the person decides before the work goes on.
struct Pause {
	enum class Kind {
		Card, // Exactly this is about to be done.
		Reading, // May it read a chat, or all?
		Linked, // An access from before linked apps were part of it.
		Asking, // A question the model has.
	};
	struct Reply {
		int choice = 0;
		QString text;
		bool lasting = false;
	};
	static constexpr auto kNo = 0;
	static constexpr auto kYes = 1;
	static constexpr auto kAlways = 2; // Also “All chats”.
	static constexpr auto kWritten = -1; // Otherwise the place of an answer that was clicked.
	static constexpr auto kSkipped = -2;

	Kind kind = Kind::Card;
	QString title, detail, action;
	QString always; // What “Always allow this” would allow, if it can be offered.
	bool searching = false; // The words of a search are about to go out.
	bool again = false; // It was allowed, but this work read what others wrote.
	bool unsure = false; // It was allowed, but the person didn’t name this chat, or could mean another one too.
	QList<PlanRow> rows; // With names in place of references.
	QImage picture;
	bool one = false; // It is about one chat, and
	bool all = true; // all of them can be the answer as well.
	bool keeps = true; // A yes can hold for later messages too.
	QStringList choices;
	Reply so; // What was chosen and written so far.
	std::function<void(Reply)> answer;
	QPointer<QWidget> view;
};

// What can be done with a message besides its words, by the library’s names for it.
[[nodiscard]] QJsonArray messageActions(const QJsonObject &item);

// For how long it can read: this once, or until the person turns it off.
[[nodiscard]] QWidget *howLong(const QString &brief, bool lasting, std::function<void(bool)> change);

// Where a picture comes from on the web, if it does.
struct PictureSource {
	QString text;
	bool searched = false; // Words of a search. Else an address.
};
[[nodiscard]] PictureSource pictureSource(const QVariantMap &given);

// A picture that is about to be used.
struct FoundImage {
	QJsonObject field; // As the library takes it.
	QImage image;
	QString from, cost; // Its website, or what it cost to generate.
};

struct Outcome {
	QJsonObject told; // For the model.
	QString line; // For the person.
	Back back;
	std::function<void()> open; // Once everything is done.
	QImage picture = {}; // Shown beside the line.
};

// Looked at and ready to be done.
struct Prepared {
	QString title, detail, button;
	bool always = true;
	QStringList to; // The chats it reaches. Without a question only if the person named them.
	bool opens = false; // Lets others in. Asked for once the work read what others wrote.
	bool must = false; // Asked for each time.
	QList<PlanRow> rows;
	QImage picture; // What it is about.
	std::function<Task<Outcome>()> run;
};

}

struct ChatWindow::State::Agent final : public QObject {
	using Run = ChatAgent::RunPtr;
	template <typename T = void>
	using Task = ChatAgent::Task<T>;

	explicit Agent(State *state);
	~Agent() override;

	[[nodiscard]] bool working() const { return run != nullptr; }
	[[nodiscard]] bool asksLess() const; // Something is allowed for good.
	// The question is the last turn already.
	void ask(const QString &prompt, const QString &key);
	void stop();
	// Ends everything at once: another account, another agent, or the end. The numbers of the chats belong to the
	// conversation, and stay until that is saved or gone.
	void leave();

	// What it may read.
	[[nodiscard]] ChatAgent::Rights rights() const;
	[[nodiscard]] ChatAgent::Access grant() const;
	// With the linked chats that were chosen one by one.
	[[nodiscard]] ChatAgent::Access whole() const;
	// What it can read until that is turned off, in words. Empty: nothing.
	[[nodiscard]] QString reading();
	// And for the next message, or for the one that is worked on.
	[[nodiscard]] QString readingOnce() const;
	[[nodiscard]] bool hasLinked() const;
	[[nodiscard]] bool shutOut(const QString &chat) const;
	void dropShut();
	[[nodiscard]] bool toldOfShut(); // The model has something of a chat that is closed to it by now.
	void settings();
	// Which chats, and for how long. `lasting`: what the person came for. They can change it there.
	void access(bool lasting, QWidget *over = nullptr, std::function<void()> done = nullptr);
	void readOnce(const QString &chat);
	// `wider`: the person chose all chats or a folder, knowing that this includes linked apps.
	void save(const QString &name, const QString &model, const ChatAgent::Access &next, bool wider, std::function<void(bool)> done);

	// What it shows.
	void showLine(const std::shared_ptr<ChatAgent::Line> &line);
	void showPause();
	void showState();

	ChatAgent::Refs refs;
	ChatAgent::Access once; // For the next message only.
	QList<std::shared_ptr<ChatAgent::Line>> lines;

private:
	ChatAgent::Detached work(Run run, QString prompt, QString key);
	ChatAgent::Detached undo(Run run, std::shared_ptr<ChatAgent::Line> line);
	void putBack();
	void dropPause();
	[[nodiscard]] QSet<QString> scope(const ChatAgent::Access &access) const;
	Task<QString> steps(Run run, QJsonArray messages, QString key, bool pdfs);
	Task<QJsonObject> askModel(Run run, QJsonObject body, QString key);
	Task<QJsonObject> perform(Run run, QString name, QString arguments);
	Task<QJsonObject> act(Run run, const ChatAgent::Tool *tool, QVariantMap given);
	Task<QJsonObject> askPerson(Run run, QVariantMap given);
	Task<ChatAgent::Pause::Reply> hold(Run run, std::shared_ptr<ChatAgent::Pause> question);
	Task<> askToRead(Run run, QString chat);
	Task<> askLinked(Run run);
	void addLine(const QString &tool, const QString &text, ChatAgent::Back back = nullptr, const QImage &picture = {});
	[[nodiscard]] QString situation();
	[[nodiscard]] QString lastingWords(); // Its lasting access, and what changed in it since the last answer.
	// The tool as this agent has it, if it has it.
	[[nodiscard]] std::optional<ChatAgent::Tool> fit(const ChatAgent::Tool &tool) const;

	// The library.
	Task<QJsonObject> call(Run run, QString command, QJsonObject fields);
	Task<QJsonObject> look(Run run, QString view, QJsonObject params); // Changes nothing, not even what is unread.
	Task<ChatAgent::Folders> apply(Run run, std::function<QJsonArray(const ChatAgent::Folders&)> make, std::optional<QSet<QString>> known = {});
	Task<> loadOlder(Run run);
	[[nodiscard]] QSet<QString> singles(); // Of linked apps, chosen one by one, and still there.
	[[nodiscard]] static QString allBut(qsizetype chosen);
	ChatAgent::Detached loadList(Run run, std::function<void()> done);
	Task<> rest(Run run, int milliseconds);
	[[nodiscard]] const ChatAgent::Folders &folders() const;
	[[nodiscard]] bool inside(const ChatAgent::Access &access, const QString &chat) const;
	[[nodiscard]] bool wouldInclude() const; // One more folder also means the linked apps in it.
	[[nodiscard]] bool linkedIn(const QSet<QString> &folders) const;

	// Access.
	void refresh();
	[[nodiscard]] bool blocked(const QString &chat) const;
	[[nodiscard]] bool ofBlocked(const QString &chat, const QString &name) const; // Somebody in a group.
	Task<> learnBlocked(Run run, QString chat, QStringList names); // Before their names are used.
	[[nodiscard]] bool covers(const ChatAgent::Access &access, const QString &chat) const;
	[[nodiscard]] bool meant(const QString &chat) const;
	[[nodiscard]] bool everything() const;
	[[nodiscard]] bool own() const;
	[[nodiscard]] bool reads(const QString &chat) const; // Empty: all.
	[[nodiscard]] bool always(const QString &chat) const;
	[[nodiscard]] ChatAgent::Lasting lasting() const; // The same for all chats.
	[[nodiscard]] bool named(const QString &chat) const;
	[[nodiscard]] bool apart() const; // All chats may be read but those of linked apps.
	[[nodiscard]] bool unasked(const QString &tool, const QVariantMap &given) const;
	[[nodiscard]] QStringList needs(const QString &tool, const QVariantMap &given) const;
	Task<> allow(Run run, QString chat, bool lasting, bool linked);
	[[nodiscard]] QStringList opened(const ChatAgent::Folder &folder, const QStringList &add) const;

	// The tools.
	Task<ChatAgent::Prepared> prepare(Run run, QString tool, QVariantMap given);
	[[nodiscard]] QString title(const QString &chat) const;
	[[nodiscard]] QString several(const QStringList &chats) const;
	[[nodiscard]] QString notThere(const QString &chat, const QString &whole, const QString &shutAway) const;
	[[nodiscard]] QString refOf(const QVariantMap &given, const QString &field = QStringLiteral("chat")) const;
	[[nodiscard]] QStringList refsOf(const QVariantMap &given, const QString &field) const;
	[[nodiscard]] bool said(const QString &query) const;
	[[nodiscard]] bool clearly(const QStringList &some) const;
	[[nodiscard]] QString sender(const QString &chat, const QString &name) const;
	[[nodiscard]] QStringList matching(const QVariantMap &given) const;
	QJsonObject findChats(const QVariantMap &given);
	QJsonObject listFolders();
	// A chat of a linked app that has brought no message so far.
	[[nodiscard]] bool bare(const QString &chat) const;
	// Tells what may be missing in these. Only for chats that it may read.
	void addGaps(QJsonObject &told, const QStringList &asked);
	Task<QJsonObject> facts(Run run, QString chat);
	Task<QJsonObject> thread(Run run, QString chat); // The chat as its page shows it.
	[[nodiscard]] static QJsonArray itemsOf(const QString &chat, const QJsonObject &view);
	Task<QJsonArray> items(Run run, QString chat);
	Task<QJsonObject> readChat(Run run, QString chat, int count);
	Task<QJsonObject> readLast(Run run, QStringList asked, int count);
	Task<QJsonObject> search(Run run, QString words, QString chat);
	Task<ChatAgent::Outcome> changeChats(Run run, QStringList refs, QVariantMap given);
	Task<ChatAgent::Outcome> createFolder(Run run, QString name, QStringList refs, ChatAgent::Folder into);
	Task<ChatAgent::Outcome> renameFolder(Run run, ChatAgent::Folder folder, QString name);
	Task<ChatAgent::Outcome> changeFolder(Run run, ChatAgent::Folder folder, QStringList add, QStringList remove);
	Task<ChatAgent::Outcome> moveFolder(Run run, QVariantMap given);
	Task<ChatAgent::Outcome> deleteFolder(Run run, ChatAgent::Folder folder);
	Task<ChatAgent::Outcome> planFolders(Run run, std::shared_ptr<ChatAgent::FolderPlan> plan, int revision);
	ChatAgent::Prepared plan(const QVariantMap &given);
	ChatAgent::Outcome page(const QVariantMap &given);
	ChatAgent::Outcome dial(const QString &chat);

	// Messages.
	struct Live {
		QString chat;
		QJsonObject view, item;
	};
	[[nodiscard]] QString whom(const QString &chat) const;
	Task<Live> live(Run run, QString ref); // As it is now.
	Task<QString> deliver(Run run, QString chat, QString text, QString quote);
	[[nodiscard]] ChatAgent::Outcome delivered(const QString &sign, const QString &sent, const QString &chat, const QString &text) const;
	Task<ChatAgent::Prepared> writeMessage(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> forwardMessage(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> reactTo(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> editMessage(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> deleteMessage(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> messageAction(Run run, QVariantMap given);
	Task<ChatAgent::Outcome> writeDraft(Run run, QString chat, QString text);
	Task<QJsonArray> chatActions(Run run, QString chat);
	Task<ChatAgent::Prepared> chatAction(Run run, QString chat, QString name);

	// Groups, friends, names, updates and feedback.
	Task<QJsonObject> groupView(Run run, QString chat);
	Task<QJsonObject> groupFacts(Run run, QString chat);
	ChatAgent::Prepared createGroup(Run run, const QString &name, const QStringList &asked);
	Task<ChatAgent::Prepared> renameGroup(Run run, QString chat, QString name);
	Task<ChatAgent::Prepared> answerGroup(Run run, QString chat, bool join);
	[[nodiscard]] QList<QJsonObject> friendRequests() const; // Those that wait for the person.
	QJsonObject listRequests();
	ChatAgent::Prepared addFriend(Run run, const QString &given);
	ChatAgent::Prepared answerFriend(Run run, const QString &key, bool accept);
	Task<ChatAgent::Outcome> showNearby(Run run, bool on);
	ChatAgent::Prepared changeName(Run run, const QString &name);
	Task<ChatAgent::Outcome> renameDevice(Run run, QString name);
	[[nodiscard]] QPushButton *updateButton() const; // Null where this build doesn’t update itself.
	Task<QJsonObject> checkUpdate(Run run);
	ChatAgent::Outcome writeFeedback(const QString &text);

	// The web.
	Task<> mayGoOut(Run run, QString tool, QVariantMap given);
	Task<QJsonObject> searchWeb(Run run, QString words);
	Task<QJsonObject> readPage(Run run, QString address);

	void know(const QString &address);
	bool unseen = false; // The words of this search went out only because the person allowed that for good.

	// Pictures.
	Task<QImage> loadPicture(Run run, QString address);
	Task<ChatAgent::FoundImage> findPicture(Run run, QString words, bool onSite);
	Task<ChatAgent::FoundImage> generatePicture(Run run, QString words);
	Task<ChatAgent::FoundImage> pictureFrom(Run run, QVariantMap given);
	[[nodiscard]] std::optional<QJsonObject> folderPicture(const QString &folder) const; // To put it back.
	[[nodiscard]] QString pictureFile(const QString &folder) const;
	Task<> putFolderPicture(Run run, QString folder, QJsonObject picture);
	Task<> undoFolderPicture(Run run, QString folder, QString mine, QString was, QJsonObject before);
	Task<ChatAgent::Outcome> setFolderPicture(Run run, ChatAgent::Folder folder, ChatAgent::FoundImage next);
	Task<ChatAgent::Prepared> changeFolderPicture(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> changeGroupPicture(Run run, QVariantMap given);
	Task<ChatAgent::Prepared> changeMyPicture(Run run, QVariantMap given);

	// The settings, by their names in the table. One that isn’t there on this computer is missing.
	[[nodiscard]] QMap<QString, QString> settingsNow() const;
	Task<ChatAgent::Outcome> changeSetting(Run run, QString name, QString value);
	Task<> applySetting(Run run, QString name, QString value);

	QHash<QString, QString> putBackAs; // The file a folder’s picture got when Undo put it back.

	State *s = nullptr;
	Run run;
	Run beside; // For what goes on besides it: Undo, and filling a list.
	qsizetype before = 0; // The lines there were when it began.
	std::shared_ptr<ChatAgent::Pause> pause;
	QHash<QString, std::function<void(QJsonObject)>> looking;
	QHash<QString, ChatAgent::Chat> chats; // Every one it can act on, as of the last refresh().
	QStringList order; // The newest first.
	QHash<QString, QString> fresh; // Names of those that aren’t in there yet: friend requests, and a group just made.
	QSet<QString> shut; // Chats of linked apps that want none of this. They stay in their folders, and it learns of none.
	QHash<QString, bool> barred; // Whether somebody in a group is blocked, by the group and the number they have there.
	QHash<QString, ChatAgent::Chat> older; // Those of linked apps that the list leaves out.
	qint64 olderAt = -1;

	mutable ChatAgent::Folders sorted; // The folders as they are, read once,
	mutable QJsonObject sortedFrom;
	mutable QHash<QString, QSet<QString>> homes; // and in which of them a chat is.
	bool sought = false; // These were asked for, to count the chosen ones.

	// The work in hand.
	ChatAgent::Access now; // For this message only. A folder is the chats that were in it then.
	ChatAgent::Access given; // The same as the person chose it,
	ChatAgent::Access first; // and without what they added during the work.
	ChatAgent::Lasting aware; // The lasting access that the model knows of.
	QString words; // The person’s own.
	QSet<QString> groups; // Of tools, that were opened.
	QSet<QString> known; // Addresses that were found, or that the person agreed to.
	bool generating = false; // A picture that costs something is being made.
	bool declined = false; // The person said no to something, so there is nothing more to look for.
	bool without = false; // “All chats” for this message leaves out linked apps.
	bool saidNo = false; // The person left the linked apps out just now, so they aren’t asked about them again.
	std::function<void()> after;
	ChatAgent::Web web;

};
