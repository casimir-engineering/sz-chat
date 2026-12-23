#pragma once

#include <QtCore/QHash>
#include <QtCore/QObject>

#include <functional>

class FriendsClient;

class ChatMesh final : public QObject {
public:
	using Completion = std::function<void(QByteArray, int)>;
	using Receiver = std::function<void(QByteArray, int, Completion)>;
	using Listen = std::function<void(Receiver)>;

	explicit ChatMesh(FriendsClient *host, Listen listen = {});
	~ChatMesh() override;
	void setEnabled(bool enabled);

private:
	void receive(QByteArray packet, int fanout, Completion done);
	FriendsClient *_host;
	Listen _listen;
	QHash<QString, Completion> _pending;
	quint64 _generation = 0;
	bool _enabled = false;

};

#ifdef SZCHAT_MAC_MESH
void ListenMacMesh(ChatMesh::Receiver receive);
#endif
