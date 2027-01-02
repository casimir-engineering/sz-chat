#include "ChatBitchat.h"

#include "ChatStyle.h"

#include <QtCore/QJsonArray>
#include <QtCore/QPointer>
#include <QtCore/QTimer>

#include <algorithm>
#include <utility>

using namespace ChatUi;

namespace {

constexpr auto kMinimumPacket = 22;
constexpr auto kMaximumPacket = 512;
constexpr auto kMaximumEncoded = 4 * ((kMaximumPacket + 2) / 3);
// Allow one full 16-piece public announce and its following message.
constexpr auto kPendingReceive = 17;
constexpr auto kIncomingPerSecond = 17;

bool fits(const QByteArray &data) {
	return data.size() >= kMinimumPacket && data.size() <= kMaximumPacket;
}

bool lostSession(const QJsonObject &error) {
	const auto code = error.value(u"code"_q).toString();
	return code == u"not_active" || code == u"not_joined" || code == u"not_allowed" || code == u"busy";
}

}

ChatBitchat::ChatBitchat(Request request, Radio radio, std::function<void()> changed,
		std::function<void(QString)> accepted, Active visibleNow)
: _request(std::move(request))
, _radio(std::move(radio))
, _changed(std::move(changed))
, _accepted(std::move(accepted))
, _visibleNow(std::move(visibleNow)) {
}

ChatBitchat::~ChatBitchat() {
	_changed = [] {};
	finish();
}

bool ChatBitchat::valid(const QString &text, int limit, bool multiline) {
	return !text.trimmed().isEmpty() && text.toUtf8().size() <= limit
		&& std::none_of(text.cbegin(), text.cend(), [=](QChar one) {
			const auto c = one.unicode();
			return (one.category() == QChar::Other_Control && !(multiline && c == u'\n'))
				|| (!multiline && (c == 0x2028 || c == 0x2029))
				|| (c >= 0x202a && c <= 0x202e) || (c >= 0x2066 && c <= 0x2069);
		});
}

QByteArray ChatBitchat::packet(const QJsonObject &result) {
	const auto packets = result.value(u"packets"_q).toArray();
	if (packets.size() != 1) return {};
	const auto encoded = packets.at(0).toString();
	if (encoded.size() > kMaximumEncoded) return {};
	const auto bytes = QByteArray::fromBase64(encoded.toLatin1(), QByteArray::AbortOnBase64DecodingErrors);
	return fits(bytes) && QString::fromLatin1(bytes.toBase64()) == encoded ? bytes : QByteArray();
}

ChatBitchat::Line ChatBitchat::line(const QJsonObject &result, bool mine) {
	const auto raw = result.value(u"line"_q).toObject();
	const auto identity = raw.value(u"id"_q).toString();
	const auto nickname = raw.value(u"nickname"_q).toString();
	const auto text = raw.value(u"text"_q).toString();
	const auto owner = raw.value(u"mine"_q);
	const auto nicknameLimit = mine ? 32 : 255;
	const auto textLimit = mine ? 96 : 426;
	if (!valid(identity, 128) || !valid(nickname, nicknameLimit) || !valid(text, textLimit, true)
			|| !owner.isBool() || owner.toBool() != mine) return {};
	return { identity, nickname, text, mine };
}

void ChatBitchat::call(QString intent, QJsonObject fields, Reply callback) {
	fields.insert(u"generation"_q, QString::number(_generation));
	const auto id = _request(std::move(intent), std::move(fields));
	if (id.isEmpty()) { callback(false, {}, {}); return; }
	_pending.insert(id, std::move(callback));
	QTimer::singleShot(4000, this, [this, id] { reply(id, false, {}, {}); });
}

void ChatBitchat::reply(const QString &id, bool ok, const QJsonObject &result, const QJsonObject &error) {
	if (const auto complete = _pending.take(id)) {
		if (foreground()) complete(ok, result, error);
		else finish();
	}
}

void ChatBitchat::setContext(bool capability, bool visible) {
	capability = capability && bool(_radio.start);
	if (capability == _capability && visible == _visible) return;
	_capability = capability;
	_visible = visible;
	if (!capability || !visible) finish();
	else _changed();
}

void ChatBitchat::join(const QString &nickname) {
	if (!_capability || !foreground() || _stage != Stage::Idle || !mayRequest() || !valid(nickname, 32)) return;
	_nickname = nickname;
	_error.clear();
	_stage = Stage::Joining;
	++_generation;
	_changed();
	call(u"bitchat_foreground"_q, {{ u"active"_q, true }}, [this](bool ok, const QJsonObject &, const QJsonObject &) {
		if (ok) requestJoin();
		else finish(tr("Couldn’t join nearby chat. Try again."));
	});
}

void ChatBitchat::requestJoin() {
	const auto generation = _generation;
	const auto guard = QPointer<ChatBitchat>(this);
	const auto sameSession = [guard, generation] {
		return guard && guard->_generation == generation && guard->joined();
	};
	const auto current = [this, sameSession] { return sameSession() && foreground(); };
	call(u"bitchat_join"_q, {{ u"nickname"_q, _nickname }}, [this, current, sameSession](bool ok, const QJsonObject &result, const QJsonObject &) {
		const auto announce = ok ? packet(result) : QByteArray();
		if (announce.isEmpty()) return finish(tr("Couldn’t join nearby chat. Try again."));
		_stage = Stage::Joined;
		_radio.start(announce,
			[this, current](Packet done) { if (current()) updateAnnouncement(std::move(done)); else done({}); },
			current,
			[this, current](QByteArray data) { if (current()) receive(std::move(data)); },
			[this, current](int peers) { if (current()) { _peers = std::clamp(peers, 0, 16); _changed(); } },
			[this, sameSession](QString reason) { if (sameSession()) finish(std::move(reason)); });
		_changed();
	});
}

void ChatBitchat::updateAnnouncement(Packet done) {
	call(u"bitchat_join"_q, {{ u"nickname"_q, _nickname }}, [this, done = std::move(done)](bool ok, const QJsonObject &result, const QJsonObject &error) {
		if (!ok && lostSession(error)) finish(tr("Nearby chat ended. Join again to continue."));
		done(ok ? packet(result) : QByteArray());
	});
}

void ChatBitchat::receive(QByteArray data) {
	if (!fits(data) || _pending.size() >= kPendingReceive) return;
	if (!_incoming.isValid() || _incoming.elapsed() >= 1000) {
		_incoming.start();
		_received = 0;
	}
	if (_received >= kIncomingPerSecond) return;
	++_received;
	call(u"bitchat_receive"_q, {{ u"packet"_q, QString::fromLatin1(data.toBase64()) }},
		[this](bool ok, const QJsonObject &result, const QJsonObject &error) {
			if (ok) add(line(result, false));
			else if (lostSession(error)) finish(tr("Nearby chat ended. Join again to continue."));
		});
}

void ChatBitchat::send(const QString &text) {
	if (!joined() || !foreground() || _sending || !_peers || !valid(text, 96, true)) return;
	_sending = true;
	_error.clear();
	_changed();
	const auto guard = QPointer<ChatBitchat>(this);
	const auto generation = _generation;
	call(u"bitchat_send"_q, {{ u"text"_q, text }}, [this, guard, generation, text](bool ok, const QJsonObject &result, const QJsonObject &error) {
		if (!ok && lostSession(error)) return finish(tr("Nearby chat ended. Join again to continue."));
		const auto outgoing = ok ? packet(result) : QByteArray();
		const auto local = ok ? line(result, true) : Line();
		const auto completed = [this, guard, generation, local, text](bool queued) {
			if (!guard || generation != _generation || !joined()) return;
			if (!foreground()) return finish();
			_sending = false;
			if (queued) { add(local); _accepted(text); }
			else _error = tr("Couldn’t queue this message for nearby devices. Try again.");
			_changed();
		};
		if (outgoing.isEmpty() || local.id.isEmpty()) completed(false);
		else _radio.send(outgoing, completed);
	});
}

void ChatBitchat::add(Line incoming) {
	if (incoming.id.isEmpty() || std::any_of(_lines.cbegin(), _lines.cend(),
			[&](const Line &one) { return one.id == incoming.id; })) return;
	if (_lines.size() == 100) _lines.removeFirst();
	_lines.append(std::move(incoming));
	_changed();
}

void ChatBitchat::finish(QString error) {
	const auto before = std::exchange(_stage, Stage::Idle);
	_pending.clear();
	_nickname.clear();
	_error = std::move(error);
	_peers = 0;
	_sending = false;
	_incoming.invalidate();
	_received = 0;
	if (before == Stage::Joined) _radio.stop();
	if (before != Stage::Idle) _request(u"bitchat_foreground"_q, {
		{ u"generation"_q, QString::number(_generation) }, { u"active"_q, false },
	});
	_changed();
}

void ChatBitchat::leave(bool discardHistory) {
	if (discardHistory) _lines.clear();
	finish();
}
