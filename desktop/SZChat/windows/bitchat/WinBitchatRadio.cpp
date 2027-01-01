#include "WinBitchatRadio.h"

#include <QtCore/QCoreApplication>

#include <algorithm>
#include <utility>

namespace WinBitchat {
namespace {

bool fits(const QByteArray &packet) {
	return packet.size() >= 22 && packet.size() <= 512;
}

bool mayStart(Availability value) {
	return value == Availability::Unknown || value == Availability::Ready;
}

QString explanation(Availability value) {
	switch (value) {
	case Availability::PermissionDenied:
		return QCoreApplication::translate("ChatBitchat", "Bluetooth access is unavailable for SZ Chat.");
	case Availability::PoweredOff:
		return QCoreApplication::translate("ChatBitchat", "Turn on Bluetooth to join nearby chat.");
	default:
		return QCoreApplication::translate("ChatBitchat", "Nearby Bluetooth chat is unavailable.");
	}
}

class Radio final : public std::enable_shared_from_this<Radio> {
public:
	explicit Radio(std::unique_ptr<Backend> backend) : _backend(std::move(backend)) {}
	~Radio() { stop(); }

	bool mayRequest() const {
		return mayStart(_backend->availability());
	}

	void start(QByteArray announcement, ChatBitchat::Refresh refresh, ChatBitchat::Active active,
			ChatBitchat::Packet receive, ChatBitchat::Count count, ChatBitchat::Unavailable unavailable) {
		stop();
		if (!active || !active()) return;
		const auto availability = _backend->availability();
		if (!mayStart(availability) || !fits(announcement) || !refresh) {
			if (unavailable) unavailable(explanation(availability));
			return;
		}
		_refresh = std::move(refresh);
		_active = std::move(active);
		_unavailable = std::move(unavailable);
		const auto generation = ++_generation;
		const auto weak = weak_from_this();
		_backend->start(Session{
			std::move(announcement),
			[weak, generation](ChatBitchat::Packet reply) {
				if (const auto radio = weak.lock()) radio->renew(generation, std::move(reply));
				else if (reply) reply({});
			},
			[weak, generation] {
				const auto radio = weak.lock();
				return radio && radio->live(generation);
			},
			[weak, generation, receive = std::move(receive)](QByteArray packet) {
				const auto radio = weak.lock();
				if (radio && radio->live(generation) && fits(packet) && receive) receive(std::move(packet));
			},
			[weak, generation, count = std::move(count)](int peers) {
				const auto radio = weak.lock();
				if (radio && radio->live(generation) && count) count(std::clamp(peers, 0, 16));
			},
			[weak, generation](Availability status) {
				if (const auto radio = weak.lock()) radio->failed(generation, status);
			},
		});
	}

	void stop() noexcept {
		if (!_active) return;
		++_generation;
		_active = {};
		_refresh = {};
		_unavailable = {};
		_pending = 0;
		_offered = false;
		_backend->stop();
	}

	void send(QByteArray packet, ChatBitchat::Sent accepted) {
		const auto generation = _generation;
		if (_pending || !live(generation) || !fits(packet)) {
			if (accepted) accepted(false);
			return;
		}
		const auto ticket = _pending = ++_nextTicket;
		const auto weak = weak_from_this();
		renew(generation, [weak, generation, ticket, packet = std::move(packet), accepted = std::move(accepted)]
				(QByteArray announcement) mutable {
			const auto radio = weak.lock();
			if (!radio || !radio->live(generation) || radio->_pending != ticket || radio->_offered) return;
			if (announcement.isEmpty()) {
				radio->complete(generation, ticket, false, accepted);
				return;
			}
			radio->_offered = true;
			radio->_backend->send(std::move(announcement), std::move(packet),
				[weak, generation, ticket, accepted = std::move(accepted)](bool queued) {
					if (const auto radio = weak.lock()) radio->complete(generation, ticket, queued, accepted);
				});
		});
	}

private:
	bool live(quint64 generation) const {
		const auto active = _active;
		return generation == _generation && active && active() && generation == _generation;
	}

	void renew(quint64 generation, ChatBitchat::Packet reply) {
		if (!reply) return;
		if (!live(generation)) {
			reply({});
			return;
		}
		const auto refresh = _refresh;
		const auto weak = weak_from_this();
		refresh([weak, generation, reply = std::move(reply)](QByteArray announcement) {
			const auto radio = weak.lock();
			if (radio && radio->live(generation) && fits(announcement)) {
				reply(std::move(announcement));
			} else {
				reply({});
			}
		});
	}

	void complete(quint64 generation, quint64 ticket, bool queued, const ChatBitchat::Sent &accepted) {
		if (!live(generation) || _pending != ticket) return;
		_pending = 0;
		_offered = false;
		if (accepted) accepted(queued);
	}

	void failed(quint64 generation, Availability status) {
		if (!live(generation)) return;
		const auto unavailable = std::move(_unavailable);
		stop();
		if (unavailable) unavailable(explanation(status));
	}

	std::unique_ptr<Backend> _backend;
	ChatBitchat::Active _active;
	ChatBitchat::Refresh _refresh;
	ChatBitchat::Unavailable _unavailable;
	quint64 _generation = 0;
	quint64 _nextTicket = 0;
	quint64 _pending = 0;
	bool _offered = false;
};

} // namespace

ChatBitchat::Radio MakeRadio(std::unique_ptr<Backend> backend) {
	if (!backend) return {};
	const auto radio = std::make_shared<Radio>(std::move(backend));
	return {
		[radio](QByteArray announce, ChatBitchat::Refresh refresh, ChatBitchat::Active active,
				ChatBitchat::Packet receive, ChatBitchat::Count count, ChatBitchat::Unavailable unavailable) {
			radio->start(std::move(announce), std::move(refresh), std::move(active), std::move(receive),
				std::move(count), std::move(unavailable));
		},
		[radio] { radio->stop(); },
		[radio](QByteArray packet, ChatBitchat::Sent accepted) { radio->send(std::move(packet), std::move(accepted)); },
		[radio] { return radio->mayRequest(); },
	};
}

} // namespace WinBitchat
