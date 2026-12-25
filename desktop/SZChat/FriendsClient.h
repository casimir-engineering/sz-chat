#pragma once

#include <QJsonObject>
#include <QObject>
#include <QString>

#include <memory>

// “Read”, typing and last seen. Off: neither asked nor shown, and the library is told nothing of it.
inline constexpr bool kSharesPresence = false;

class FriendsClient final : public QObject {
	Q_OBJECT

public:
	explicit FriendsClient(QObject *parent = nullptr);
	~FriendsClient() override;

	void enableCalls() { _calls = true; }
	void start();
	void stop();
	bool isReady() const;
	QString send(const QString &type, QJsonObject fields = {});
	QString subscribe(const QString &view, QJsonObject params = {});
	void unsubscribe(const QString &token);

Q_SIGNALS:
	void ready(QJsonObject welcome);
	void closing();
	void notification(QJsonObject request);
	void withdrawal(QJsonObject what);
	void disconnected(QString reason);
	void snapshot(QString token, QString view, QJsonObject data);
	void reply(QString id, bool ok, QJsonObject result, QJsonObject error);

private:
	void reject(QString id, QString code);
	struct Session;
	std::unique_ptr<Session> _session;
	quint64 _counter = 0;
	bool _calls = false;

};
