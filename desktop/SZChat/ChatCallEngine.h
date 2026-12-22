#pragma once

#include <QImage>
#include <QJsonObject>
#include <QObject>

#include <functional>
#include <memory>

class FriendsClient;

class ChatCallEngine final : public QObject {
	Q_OBJECT

public:
	explicit ChatCallEngine(FriendsClient *client, QObject *parent = nullptr);
	~ChatCallEngine() override;

	QJsonObject state() const;
	// Only the visible foreground call window may open a presentation.
	std::function<bool()> canPresentScreen;

public Q_SLOTS:
	void start(QString conversationId);
	void startGroup(QString groupId);
	void answer();
	void end();
	void setMuted(bool enabled);
	void setCamera(bool enabled);
	void setScreen(bool enabled);
	void setViewing(bool enabled);
	void setTextPriority(bool enabled);
	void focusSource(QString id);

Q_SIGNALS:
	void stateChanged(QJsonObject state);
	void error(QString message);
	void tileFrame(QString id, QImage image);
	void localFrame(QImage image);
	void remoteFrame(QImage image);

private:
	struct Session;
	std::unique_ptr<Session> _session;

};
