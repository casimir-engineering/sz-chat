#pragma once

#include "Chat.style"
#include "ChatHide.h"
#include "ChatWords.h"
#include "DesktopPch.h"
#include <QtCore/QJsonObject>
#include <QtGui/QIcon>
#include <QtGui/QImage>
#include <QtWidgets/QAbstractButton>
#include <QtWidgets/QLabel>
#include <QtWidgets/QPushButton>

#include <functional>

class QCheckBox;
class QTextCharFormat;
class QTextLayout;
class QVBoxLayout;

namespace ChatUi {

struct Colors {
	bool dark = false;
	QColor surface, text, muted, accent, ink, wash, edge, hover, selected;
	QColor incoming, outgoing, incomingText, outgoingText, overlay;
};

[[nodiscard]] Colors colors(bool dark);
void applyTheme(QWidget *window, const Colors &c);
QCheckBox *settingCheck(QVBoxLayout *box, QString key, QString title, bool checked);
QLabel *label(QString value, QString kind = {}, bool wrap = false);
QPushButton *button(QString text, QString name, QString kind = {});
QPushButton *iconButton(QString name, QString text, QString icon);
void refreshIcons(QWidget *root, const Colors &c);
void setIcon(QPushButton *button, QString name, const Colors &c);
QWidget *panel(QString name = {});
QFont font(int pixels, bool bold = false);

// One line of words, left in the box. What is hidden in it (see ChatWords) shows as bars.
void drawLine(QPainter &p, const QRect &box, const QString &text);
// How the words of a message look that have this mark. Its colors are up to the place.
[[nodiscard]] QTextCharFormat wordsFormat(ChatWords::Mark mark);
// The bars alone, over words that were drawn without color.
void drawCovered(QPainter &p, const QTextLayout &area, QColor ink);
QString str(const QJsonObject &data, const char *key);
QJsonObject obj(const QJsonObject &data, const char *key);
bool flag(const QJsonObject &data, const char *key);
QString route(const QJsonObject &data);
QString timeLabel(const QJsonObject &item);
QString token();
// A name as it is drawn: without the signs this computer has no picture for. Never for what is kept, sent or looked up.
QString legible(const QString &text);
// The mark of a folder at the lower right of its picture. It stands out of the picture a little.
void drawFolderMark(QPainter &p, QRectF picture, bool dark);
void drawApp(QPainter &p, QRectF box, const QString &source, const QString &name);
// New widgets in a layout show only later. This avoids an empty frame in between.
void showAll(QLayout *layout);
// The app’s own icon, for every place that shows this source.
void setAppPicture(const QString &source, const QString &path);
// With `link` it carries a dot that says whether its messages come in.
void drawLinkDot(QPainter &p, const QRect &dot, const QString &link);
QIcon appIcon(const QString &source, const QString &name, const QString &link = {});
void reveal(QWidget *view);
// Makes a picture or a name open something, by click and by keyboard, while this says it can.
void tappable(QWidget *view, std::function<bool()> can, std::function<void()> open);
void clear(QLayout *layout);

class Avatar;
// What a camera reads as this text, about so many pixels wide. Nothing if it is too long.
[[nodiscard]] QImage codePicture(const QString &text, int side);
// The same from squares that are drawn already: `size` along a side, eight to a byte in `squares`.
[[nodiscard]] QImage squaresPicture(const QJsonObject &code, int side);
// An animal that a person chose as their picture. Null for any other picture, and for one this version doesn’t have.
QImage animalPicture(const QJsonObject &avatar, int side);
// The same picture for a list.
QIcon iconOf(Avatar &view, qreal ratio);

class Avatar final : public QWidget, public ChatHide::Personal {
public:
	Avatar(const QJsonObject &data, const QString &name, int size);
	void setPerson(const QJsonObject &data, const QString &name);
	// A small app icon in the corner, or the app icon alone.
	void setApp(const QString &source, const QString &name, bool alone = false);
	// What isn’t a person has an icon in place of initials, until it has a picture.
	void setIcon(const QString &icon, QColor color, QColor ink);
	void setPicture(const QImage &picture);
	// A folder with a picture of its own leaves room for its mark, which drawFolderMark() paints over it.
	void setFolder();
	[[nodiscard]] bool marked() const;
	QRegion personal() const override;

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QString _initials;
	QColor _color;
	QImage _picture;
	QString _source, _app;
	bool _alone = false;
	QString _icon;
	QColor _ink;
	bool _folder = false;

};

// A picture that opens something. It says so with a sign in its corner where the picture itself can be changed.
class PictureButton final : public QAbstractButton {
public:
	PictureButton(Avatar *picture, const QString &label);
	// `opens`: there is a photo to see large.
	void setChange(bool can, const Colors &c, bool opens = false);
	// Whether the last click was on the sign for changing it.
	[[nodiscard]] bool onSign() const;

protected:
	void paintEvent(QPaintEvent *) override {}
	void mousePressEvent(QMouseEvent *event) override;
	void focusInEvent(QFocusEvent *event) override;
	void focusOutEvent(QFocusEvent *event) override;

private:
	[[nodiscard]] QRect sign() const;
	QWidget *_over = nullptr;
	bool _change = false;
	QPoint _at;
	Colors _c;

};

}
