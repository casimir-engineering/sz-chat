#pragma once

#include "ChatAssistantFiles.h"
#include "ChatStyle.h"
#include "ChatWords.h"

#include <QtGui/QPainter>
#include "ChatRoutes.h"
#include <QtCore/QPropertyAnimation>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QVBoxLayout>
#include <functional>

class QMimeData;

namespace ChatUi {

class Wallpaper final : public QWidget {
public:
	void setTheme(const Colors &c);

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QBrush _brush;
	bool _dark = false;
	QString _own; // What the person chose instead.
	QPixmap _drawn; // That, as large as this is now.
	QPixmap _lines; // The drawings on it.

};

class Elided final : public QLabel, public ChatHide::Personal {
public:
	Elided(QString text, QString kind = {}, int align = Qt::AlignLeft);
	QSize minimumSizeHint() const override;
	void setRoutes(RouteStatus routes, bool leading = false);
	QRegion personal() const override;

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QRect _painted;
	RouteStatus _routes;
	bool _leading = false;
};

class Composer final : public QPlainTextEdit {
public:
	Composer();
	std::function<void()> submit;
	// Takes pasted or dropped files and pictures. Without the last step it only says whether it would.
	std::function<bool(const QMimeData*, bool)> files;
	// Offers bold and the like for marked words, and shows how they will look.
	void useStyles(bool on);

protected:
	void keyPressEvent(QKeyEvent *event) override;
	bool canInsertFromMimeData(const QMimeData *data) const override;
	void insertFromMimeData(const QMimeData *data) override;
	void contextMenuEvent(QContextMenuEvent *event) override;
	void changeEvent(QEvent *event) override;

private:
	void toggle(ChatWords::Mark mark);

	class Styles;
	Styles *_styles = nullptr;

};

// What is unread in several chats: in those that notify, and in the muted ones.
struct Unread {
	int loud = 0;
	int muted = 0;
	void add(int count, bool quiet);
	[[nodiscard]] QStringList words() const;
	bool operator==(const Unread&) const = default;
};

struct ChatRow {
	QString key;
	QString title;
	QString detail;
	QString time;
	QJsonObject avatar;
	RouteStatus routes;
	bool unread = false;
	bool selected = false;
	bool group = false;
	int count = 0;
	Unread unreads; // Of a folder, instead of the count.
	bool mentioned = false; // Something unread speaks to the person.
	QString source; // Set for a linked app.
	QString app;
	bool appOnly = false;
	bool pinned = false;
	bool muted = false;
	bool folder = false; // One of the person’s folders, standing for its chats, or the archive.
	QString icon = QStringLiteral("folder");
	bool quiet = false; // All that is unread is in muted chats.
	QString about; // What a click on the picture opens, in the words of a screen reader.
	QString sign; // How far one’s own newest message got, see signOf().
	bool choosing = false; // Several rows are being chosen, and this can be one of them.
	bool chosen = false;
	std::function<void()> face; // Opens it. Without it the picture is part of the row.
	QList<std::pair<int, int>> found = {}; // Where the words searched for are in the detail, and how long they are.
};

QAbstractButton *rowButton(const ChatRow &row, const Colors &c);

// The two numbers of a folder, here on the tab of a linked app.
class UnreadMarks final : public QWidget {
public:
	UnreadMarks();
	bool setUnread(Unread unread, const Colors &c); // Whether that changed the size.

protected:
	void paintEvent(QPaintEvent *) override;

private:
	Unread _unread;
	QColor _loud, _muted;

};

// Whether it is chosen, in the messages and in the chat list.
class PickMark final : public QWidget {
public:
	explicit PickMark(bool on, bool small = false, QColor around = {});

protected:
	void paintEvent(QPaintEvent *) override;

private:
	bool _on = false, _small = false;
	QColor _around;

};

// Above the chats of an open folder. It goes back to the folder around it, or to the main list.
QAbstractButton *folderRow(const QString &key, const QString &name, const QString &outer, const Colors &c);
QJsonObject groupItem(const QJsonObject &message);

// What a message answers, whether the chat says so itself or the text starts with it.
struct Quote {
	QString sender, text, item, body;
};
// `whole`: a translated quote can be longer than what was cut from the original.
Quote quoted(const QJsonObject &item, bool whole = false);
// The words of a message in the reader’s language, if they are there.
QString translated(const QJsonObject &item);
// It came just now, and its words wait a few seconds for their translation.
[[nodiscard]] bool arriving(const QJsonObject &item);
// The same for the words it answers, where they were translated with it.
QString translatedQuote(const QJsonObject &item);
// What a voice message says, once it is written down.
QString voiceWords(const QJsonObject &item);
QString spokenLanguage(const QString &code);
// What was said to the assistant or by it. The model reads `told`, which can hold more.
struct AssistantTurn {
	bool user = false;
	QString text, told;
	bool apart = false; // An answer from while the agent couldn’t read chats.
	QList<QByteArray> pictures; // In memory only, by the name of their album.
	QString album;
	int gone = 0; // So many there were before the app was closed.
	QList<AssistantFile> files;
	bool away = false; // Its pictures don’t go along any more.
	bool stays = false; // An answer that may hold words of a chat closed to the Assistant since. It goes to no model.
};
// What is added to one message.
struct AssistantAdded {
	[[nodiscard]] bool empty() const { return pictures.isEmpty() && files.isEmpty(); }

	QList<QByteArray> pictures;
	QList<AssistantFile> files;
};
// The newest messages that the model has room for, with as many of their files and pictures. Those of the newest come first.
[[nodiscard]] QList<AssistantTurn> turnsGoing(const QList<AssistantTurn> &turns, const ModelTakes &takes);
// The message only shows its pictures and names its files from now on.
void leaveBehind(AssistantTurn &turn);
// What the model gets for each message. Takes a while, for a thread of its own.
[[nodiscard]] QJsonArray turnsForModel(const QList<AssistantTurn> &turns, const ModelTakes &takes);
// Tells simplified from traditional Chinese.
QString fullLanguage(const QString &code);
// The first of the person’s own languages that is on the list.
QString ownLanguage(const QStringList &known);
// What our own translation does with messages.
QString serverNote();
bool pictureFile(const QString &path);
// Where the file of this message is on this Mac, if it is here.
QString filePath(const QJsonObject &item);
bool isPicture(const QJsonObject &item); // A sticker counts too.
bool canBeSticker(const QJsonObject &item); // Its picture is here, and isn’t a video.
// The words of a message as a person would copy them.
QString plainText(const QJsonObject &item);

// Somebody to write to. Those of a linked app have its key, and an id where the app’s own list is known.
struct Contact {
	QString ref, name, app; // Without a chat the ref is only the place in the list.
	QString spoken, letter;
	QString id;
	QString tagRef;
};

// A part of a message that somebody chose with the mouse, to copy it.
struct PickedText {
	QString item, text;
	int from = 0, to = 0;
	bool dragging = false;
};
[[nodiscard]] PickedText pickedText();
// The same part of a message that was drawn anew.
void pickAgain(QWidget *row, const PickedText &before);
bool copyPicked();
// Ends it. False if nothing chosen was to be seen.
bool dropPicked();

struct Bubble {
	int limit = 0;
	bool reply = false;
	bool forward = false;
	bool info = false;
	bool remove = false;
	bool collects = false; // Stickers can be added to one’s own.
	bool makes = false; // And made from any picture.
	bool react = false;
	bool localReactions = false;
	QJsonValue reactionChoices;
	bool select = false;
	bool picking = false;
	bool picked = false;
	bool original = false; // Shows what was written although there is a translation.
	bool everywhere = false; // The whole chat is translated, as the bar above it says.
	QString answered; // The translation of what it answers.
	bool keyless = false; // There is no key for OpenRouter.
	bool joined = false; // Right after one of the same person.
	bool translate = false; // This message can be translated by itself.
	bool slow = false; // Our server takes a while for a long one.
	bool arrived = false; // Its translation has just taken the place of the gray lines.
	bool quiet = false; // The person didn’t want to download this message’s language.
	bool person = false; // The sender’s name opens their profile.
	bool inPlace = false; // What isn’t here yet comes after a click on its place. Nobody has to be asked.
	bool hears = false; // Voice messages can be written down.
	QString hearing; // How that is going.
	QString mark; // “mark_done” or “mark_open”, where that can be chosen.
	QWidget *note = nullptr; // Below the words.
	int unsent = 1; // How many up to this one weren’t sent. 0: the line about it stands below a later one.
	QWidget *album = nullptr; // Photos that belong together, in place of one.
	QSize tile; // One of those photos: only its picture, this large.
	std::function<void(QString, QJsonObject)> action;
};
// A line about the chat itself, in the middle.
QLabel *notice(const QString &text, int limit);
QWidget *bubble(const QJsonObject &item, const Bubble &options);
// Words as the search compares them: small letters without accents.
QStringList searchTerms(const QString &query);
bool hasTerms(const QString &text, const QStringList &terms);
// Colors them in the messages below `list` that have them all. No terms take the color away.
void colorTerms(QWidget *list, const QStringList &terms);
// How large a photo or video is that can stand among others. Empty for everything else.
QSize albumShape(const QJsonObject &item, bool inPlace);
// Which messages are shown together, in the order of the chat.
QList<QList<int>> albums(const QList<QJsonObject> &items, const QList<QSize> &shapes, const QStringList &writers);
QList<QRect> mosaic(const QList<QSize> &sizes, int width);
// Which of them has the words.
int albumWords(const QList<QJsonObject> &photos);
QJsonObject albumLead(const QList<QJsonObject> &photos);
// The messages that a line of the chat shows.
QStringList keysOf(const QWidget *line);
// How far one’s own message got: “waiting” (still on this device), “sent” (it left here or arrived), “read” or “failed”.
QString signOf(const QJsonObject &item);
// It wasn’t sent, and trying again can help.
bool canGoAgain(const QJsonObject &item);
QJsonObject editQuestion(const QJsonObject &item); // What is asked before a changed text goes out, if anything.
// A call as the other app writes it down. Empty for everything else.
QString callWords(const QString &text);
// Draws it at the right end of `area` and tells how wide it is.
int drawSign(QPainter &p, const QString &sign, const QRect &area, QColor ink);

}
