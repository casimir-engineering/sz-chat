#pragma once

#include "Chat.style"
#include "ChatHide.h"
#include "DesktopPch.h"
#include <QtCore/QJsonObject>
#include <QtGui/QIcon>
#include <QtGui/QImage>
#include <QtWidgets/QLabel>
#include <QtWidgets/QPushButton>

#include <functional>

class QCheckBox;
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
QString str(const QJsonObject &data, const char *key);
QJsonObject obj(const QJsonObject &data, const char *key);
bool flag(const QJsonObject &data, const char *key);
QString route(const QJsonObject &data);
QString timeLabel(const QJsonObject &item);
QString token();
void drawApp(QPainter &p, QRectF box, const QString &source, const QString &name);
// New widgets in a layout show only later. This avoids an empty frame in between.
void showAll(QLayout *layout);
// The app’s own icon, for every place that shows this source.
void setAppPicture(const QString &source, const QString &path);
QIcon appIcon(const QString &source, const QString &name);
void reveal(QWidget *view);
// Makes a picture or a name open something, by click and by keyboard, while this says it can.
void tappable(QWidget *view, std::function<bool()> can, std::function<void()> open);
void clear(QLayout *layout);

class Avatar final : public QWidget, public ChatHide::Personal {
public:
	Avatar(const QJsonObject &data, const QString &name, int size);
	void setPerson(const QJsonObject &data, const QString &name);
	// A small app icon in the corner, or the app icon alone.
	void setApp(const QString &source, const QString &name, bool alone = false);
	QRegion personal() const override;

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QString _initials;
	QColor _color;
	QImage _picture;
	QString _source, _app;
	bool _alone = false;

};

}
