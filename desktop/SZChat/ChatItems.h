#pragma once

#include "ChatStyle.h"
#include "ChatRoutes.h"
#include <QtCore/QPropertyAnimation>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QVBoxLayout>
#include <functional>

namespace ChatUi {

class Wallpaper final : public QWidget {
public:
	void setTheme(const Colors &c);

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QBrush _brush;

};

class Elided final : public QLabel {
public:
	Elided(QString text, QString kind = {}, int align = Qt::AlignLeft);
	QSize minimumSizeHint() const override;
	void setRoutes(RouteStatus routes, bool leading = false);

protected:
	void paintEvent(QPaintEvent *) override;

private:
	RouteStatus _routes;
	bool _leading = false;
};

class Composer final : public QPlainTextEdit {
public:
	Composer();
	std::function<void()> submit;

protected:
	void keyPressEvent(QKeyEvent *event) override;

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
};

QAbstractButton *rowButton(const ChatRow &row, const Colors &c);
QJsonObject groupItem(const QJsonObject &message);
QWidget *bubble(
	const QJsonObject &item,
	int limit,
	bool canReply,
	bool canInspect,
	std::function<void(QString, QJsonObject)> action);

}
