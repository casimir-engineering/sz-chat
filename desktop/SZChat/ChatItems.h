#pragma once

#include "ChatStyle.h"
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

protected:
	void keyPressEvent(QKeyEvent *event) override;
	bool canInsertFromMimeData(const QMimeData *data) const override;
	void insertFromMimeData(const QMimeData *data) override;

};

class TabStrip final : public QWidget {
public:
	TabStrip();
	void select(int index, bool animate);
	void updateCounts(int requests, int invitations);
	void setTheme(const Colors &c);
	std::function<void(int)> changed;

protected:
	void resizeEvent(QResizeEvent *) override;

private:
	QList<QPushButton*> _buttons;
	QWidget *_bar = nullptr;
	QPropertyAnimation *_slide = nullptr;
	int _index = 0;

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
	QString source; // Set for a linked app.
	QString app;
	bool appOnly = false;
	bool pinned = false;
	bool muted = false;
};

QAbstractButton *rowButton(const ChatRow &row, const Colors &c);
// One of the person’s folders, above the chats. With back it stands above its own chats and leaves it.
QAbstractButton *folderRow(const QString &key, const QString &name, int unread, bool back, const Colors &c);
QJsonObject groupItem(const QJsonObject &message);

// What a message answers, whether the chat says so itself or the text starts with it.
struct Quote {
	QString sender, text, item, body;
};
Quote quoted(const QJsonObject &item);
// Where the file of this message is on this Mac, if it is here.
QString filePath(const QJsonObject &item);
// The words of a message as a person would copy them.
QString plainText(const QJsonObject &item);

struct Bubble {
	int limit = 0;
	bool reply = false;
	bool forward = false;
	bool info = false;
	bool remove = false;
	bool react = false;
	bool select = false;
	bool picking = false;
	bool picked = false;
	std::function<void(QString, QJsonObject)> action;
};
// A line about the chat itself, in the middle.
QLabel *notice(const QString &text, int limit);
QWidget *bubble(const QJsonObject &item, const Bubble &options);

}
