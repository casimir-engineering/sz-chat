#include "ChatMesh.h"
#include "DesktopPch.h"
#include "FriendsClient.h"

#include <QtCore/QPointer>

namespace {
constexpr auto kPendingLimit = 8;
constexpr auto kMaxPacket = 4096;
}

ChatMesh::ChatMesh(FriendsClient *host, Listen listen)
: _host(host)
, _listen(std::move(listen)) {
#ifdef SZCHAT_MAC_MESH
	if (!_listen) _listen = ListenMacMesh;
#endif
	connect(host, &FriendsClient::closing, this, [this] { setEnabled(false); });
	connect(host, &FriendsClient::reply, this, [this](
			const QString &id, bool ok, const QJsonObject &result, const QJsonObject &) {
		const auto done = _pending.take(id);
		if (!done) return;
		const auto delay = result[u"delay_ms"].toInt(-1);
		const auto encoded = result[u"packet"].toString();
		if (!ok || delay < 0 || delay > 1000 || encoded.isEmpty() || encoded.size() > 2 * kMaxPacket) {
			done({}, 0);
			return;
		}
		const auto packet = QByteArray::fromBase64(
			encoded.toLatin1(), QByteArray::AbortOnBase64DecodingErrors);
		if (packet.isEmpty() || packet.size() > kMaxPacket) done({}, 0);
		else done(packet, delay);
	});
}

ChatMesh::~ChatMesh() {
	setEnabled(false);
}

void ChatMesh::setEnabled(bool enabled) {
	if (!_listen || _enabled == enabled) return;
	_enabled = enabled;
	const auto generation = ++_generation;
	if (!enabled) {
		_listen({});
		const auto pending = std::exchange(_pending, {});
		for (const auto &done : pending) done({}, 0);
		return;
	}
	const auto weak = QPointer<ChatMesh>(this);
	_listen([weak, generation](QByteArray packet, int fanout, Completion done) {
		if (!weak || weak->_generation != generation) done({}, 0);
		else weak->receive(std::move(packet), fanout, std::move(done));
	});
}

void ChatMesh::receive(QByteArray packet, int fanout, Completion done) {
	if (!_host->isReady() || _pending.size() >= kPendingLimit || fanout < 1
			|| fanout > 16 || packet.isEmpty() || packet.size() > kMaxPacket) {
		done({}, 0);
		return;
	}
	const auto key = _host->send(u"relay_bitchat"_q, {
		{ "packet", QString::fromLatin1(packet.toBase64()) },
		{ "fanout", fanout },
	});
	_pending.insert(key, std::move(done));
}
