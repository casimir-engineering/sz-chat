#pragma once

#include "Chat.style"
#include "DesktopPch.h"
#include <QtCore/QJsonObject>
#include <QtGui/QIcon>
#include <QtWidgets/QLabel>
#include <QtWidgets/QPushButton>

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
void reveal(QWidget *view);
void clear(QLayout *layout);

class Avatar final : public QWidget {
public:
	Avatar(const QJsonObject &data, const QString &name, int size);
	void setPerson(const QJsonObject &data, const QString &name);

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QString _initials;
	QColor _color;

};

}
