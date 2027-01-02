#pragma once

#include <QtCore/QElapsedTimer>
#include <QtCore/QHash>
#include <QtCore/QJsonObject>
#include <QtCore/QList>
#include <QtCore/QObject>

#include <functional>

class ChatBitchat final : public QObject {
public:
	using Packet = std::function<void(QByteArray)>;
	using Refresh = std::function<void(Packet)>;
	using Active = std::function<bool()>;
	using Count = std::function<void(int)>;
	using Unavailable = std::function<void(QString)>;
	using Sent = std::function<void(bool)>;
	struct Radio {
		std::function<void(QByteArray, Refresh, Active, Packet, Count, Unavailable)> start;
		std::function<void()> stop;
		std::function<void(QByteArray, Sent)> send;
		std::function<bool()> mayRequest;
	};
	using Request = std::function<QString(QString, QJsonObject)>;
	struct Line {
		QString id, nickname, text;
		bool mine = false;
	};
	static constexpr auto kCapability = QLatin1StringView("bitchat.public.v1");

	ChatBitchat(Request request, Radio radio, std::function<void()> changed,
		std::function<void(QString)> accepted, Active visibleNow = {});
	~ChatBitchat() override;
	void setContext(bool capability, bool visible);
	void reply(const QString &id, bool ok, const QJsonObject &result, const QJsonObject &error);
	void join(const QString &nickname);
	void send(const QString &text);
	void leave(bool discardHistory = false);
	bool supported() const { return _capability; }
	bool foreground() const { return _visible && (!_visibleNow || _visibleNow()); }
	bool mayRequest() const { return !_radio.mayRequest || _radio.mayRequest(); }
	bool joined() const { return _stage == Stage::Joined; }
	bool joining() const { return _stage == Stage::Joining; }
	bool sending() const { return _sending; }
	int peers() const { return _peers; }
	QString error() const { return _error; }
	const QList<Line> &lines() const { return _lines; }
	static bool valid(const QString &text, int limit, bool multiline = false);

private:
	using Reply = std::function<void(bool, const QJsonObject &, const QJsonObject &)>;
	void call(QString intent, QJsonObject fields, Reply callback);
	void requestJoin();
	void receive(QByteArray packet);
	void updateAnnouncement(Packet done);
	void finish(QString error = {});
	void add(Line line);
	static QByteArray packet(const QJsonObject &result);
	static Line line(const QJsonObject &result, bool mine);
	enum class Stage { Idle, Joining, Joined };
	Request _request;
	Radio _radio;
	std::function<void()> _changed;
	std::function<void(QString)> _accepted;
	Active _visibleNow;
	QHash<QString, Reply> _pending;
	QList<Line> _lines;
	QElapsedTimer _incoming;
	QString _nickname, _error;
	quint64 _generation = 0;
	int _peers = 0;
	int _received = 0;
	Stage _stage = Stage::Idle;
	bool _capability = false, _visible = false, _sending = false;
};

#ifdef SZCHAT_MAC_BITCHAT
ChatBitchat::Radio MacBitchatRadio();
#endif
