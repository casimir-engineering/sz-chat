#pragma once

#include <QtCore/QJsonObject>
#include <QtWidgets/QMainWindow>
#include <memory>

class FriendsClient;

class ChatWindow final : public QMainWindow {
	Q_OBJECT

public:
	explicit ChatWindow(FriendsClient *client, QWidget *parent = nullptr);
	~ChatWindow() override;

	void reopen();
	void restorePlace();
	void notificationAction(QString token, QString action, QString text = {});

Q_SIGNALS:
	void ringingChanged(bool ringing);
	void unreadBadge(int count);
	void postAlert(QString token, QJsonObject content);
	void removeAlert(QString token);

protected:
	void closeEvent(QCloseEvent *event) override;
	void hideEvent(QHideEvent *event) override;
	void changeEvent(QEvent *event) override;

private:
	class State;
	std::unique_ptr<State> _state;

};
