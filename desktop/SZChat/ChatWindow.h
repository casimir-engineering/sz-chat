#pragma once

#include <QtCore/QJsonObject>
#include <QtCore/QUrl>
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
	// A code or link that was clicked, here or in another app. Asks before it does anything.
	void useCode(const QString &text);
	// Whether it leads to a friend, a linked app or a channel.
	[[nodiscard]] static bool isCode(const QString &text);

public Q_SLOTS:
	void openLink(const QUrl &link);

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
