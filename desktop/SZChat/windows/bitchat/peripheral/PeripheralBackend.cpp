#include "PeripheralBackend.h"

#include "../backend/CentralPair.h"

#include <algorithm>
#include <map>
#include <optional>
#include <utility>

namespace WinBitchat {
namespace {

constexpr auto kMinimumPacket = 22;
constexpr auto kMaximumPacket = 512;
constexpr auto kMaxSubscribers = 4;
constexpr auto kMaxSnapshot = 16;
constexpr auto kAnnouncementLife = std::chrono::minutes(8);

bool validPacket(const QByteArray &packet) {
	return packet.size() >= kMinimumPacket && packet.size() <= kMaximumPacket;
}

struct Link {
	quint64 lease = 0;
	int maximum = 0;
	bool busy = false;
	bool announced = false;
};

struct Outgoing {
	quint64 ticket = 0;
	SubscriptionId id = 0;
	quint64 lease = 0;
	ChatBitchat::Sent done;
};

struct Introduction {
	bool offered = false;
	bool settled = false;
};

class Owner final : public std::enable_shared_from_this<Owner> {
public:
	Owner(std::unique_ptr<PeripheralPort> port, PeripheralClock clock)
	: _port(std::move(port)), _clock(std::move(clock)) {}
	~Owner() { stop(); }

	Availability availability() const noexcept { return _port->availability(); }

	void start(Session session) {
		stop();
		if (!session.active || !session.active()) return;
		const auto status = availability();
		if (status != Availability::Ready && status != Availability::Unknown) {
			if (session.failed) session.failed(status);
			return;
		}
		if (!validPacket(session.announcement)) {
			if (session.failed) session.failed(Availability::Unavailable);
			return;
		}
		_session = std::move(session);
		_started = true;
		_announcementAt = _clock();
		_cachedRenewal = 0;
		const auto generation = ++_generation;
		const auto weak = weak_from_this();
		_port->start(PeripheralEvents{
			[weak, generation] {
				const auto owner = weak.lock();
				return owner && owner->live(generation);
			},
			[weak, generation] {
				if (const auto owner = weak.lock(); owner && owner->live(generation)) {
					owner->_advertised = true;
					if (const auto ready = owner->_session.ready) ready();
					if (owner->live(generation)) owner->publish(generation);
				}
			},
			[weak, generation](QList<Subscriber> clients) {
				if (const auto owner = weak.lock(); owner && owner->live(generation)) {
					owner->subscribers(generation, std::move(clients));
				}
			},
			[weak, generation](SubscriptionId id, quint32 offset, QByteArray packet) {
				if (const auto owner = weak.lock()) return owner->receive(generation, id, offset, std::move(packet));
				return WriteAdmission::Unavailable;
			},
			[weak, generation](Availability status) {
				if (const auto owner = weak.lock(); owner && owner->live(generation)) {
					const auto failed = owner->_session.failed;
					owner->stop();
					if (failed) failed(status);
				}
			},
		});
	}

	void stop() noexcept {
		if (!std::exchange(_started, false)) return;
		++_generation;
		_advertised = false;
		_subscribers.clear();
		_outgoing.reset();
		_session = {};
		_port->stop();
	}

	void send(QByteArray announcement, QByteArray message, ChatBitchat::Sent done) {
		const auto generation = _generation;
		if (_outgoing || !live(generation) || !_advertised || !validPacket(announcement) || !validPacket(message)) {
			if (done) done(false);
			return;
		}
		const auto needed = std::max(announcement.size(), message.size());
		for (auto &[id, link] : _subscribers) {
			if (link.busy || link.maximum < needed) continue;
			const auto ticket = ++_nextTicket;
			const auto lease = link.lease;
			link.busy = true;
			_outgoing = Outgoing{ ticket, id, lease, std::move(done) };
			const auto weak = weak_from_this();
			OfferCentralPair(std::move(announcement), std::move(message),
				[weak, generation, id, lease](qsizetype size) {
					const auto owner = weak.lock();
					return owner && owner->fits(generation, id, lease, size);
				},
				[weak, generation, id, lease](QByteArray packet, ChatBitchat::Sent complete) {
					const auto owner = weak.lock();
					if (owner && owner->fits(generation, id, lease, packet.size())) {
						owner->_port->notify(id, std::move(packet), std::move(complete));
					} else if (complete) {
						complete(false);
					}
				},
				[weak, generation, ticket](bool accepted) {
					if (const auto owner = weak.lock()) owner->finish(generation, ticket, accepted);
				});
			return;
		}
		if (done) done(false);
	}

private:
	bool live(quint64 generation) const {
		const auto active = _session.active;
		if (!_started || generation != _generation || !active || !active()) return false;
		return _started && generation == _generation;
	}

	Link *linkFor(SubscriptionId id, quint64 lease) {
		const auto found = _subscribers.find(id);
		return found != _subscribers.end() && found->second.lease == lease ? &found->second : nullptr;
	}

	bool fits(quint64 generation, SubscriptionId id, quint64 lease, qsizetype size) {
		if (!live(generation) || !_advertised) return false;
		const auto link = linkFor(id, lease);
		return link && size >= kMinimumPacket && size <= link->maximum;
	}

	void subscribers(quint64 generation, QList<Subscriber> clients) {
		std::map<SubscriptionId, Link> next;
		const auto rows = std::min<qsizetype>(clients.size(), kMaxSnapshot);
		for (qsizetype i = 0; i != rows && next.size() < kMaxSubscribers; ++i) {
			const auto &entry = clients[i];
			if (!entry.id || next.contains(entry.id)) continue;
			const auto found = _subscribers.find(entry.id);
			auto link = found == _subscribers.end() ? Link{++_nextLease} : found->second;
			link.maximum = std::clamp(entry.maximumNotification, 0, kMaximumPacket);
			next.emplace(entry.id, link);
		}
		_subscribers = std::move(next);
		if (_outgoing && !linkFor(_outgoing->id, _outgoing->lease)) finish(generation, _outgoing->ticket, false);
		publish(generation);
	}

	void publish(quint64 generation) {
		if (!live(generation) || !_advertised) return;
		QList<std::pair<SubscriptionId, quint64>> eligible;
		for (const auto &[id, link] : _subscribers) {
			if (link.maximum >= kMinimumPacket) eligible.append(std::pair(id, link.lease));
		}
		if (const auto count = _session.count) count(int(eligible.size()));
		for (const auto &[id, lease] : eligible) introduce(generation, id, lease);
	}

	void introduce(quint64 generation, SubscriptionId id, quint64 lease) {
		if (!fits(generation, id, lease, kMinimumPacket)) return;
		const auto link = linkFor(id, lease);
		if (!link || link->announced || link->busy) return;
		link->busy = true;
		const auto weak = weak_from_this();
		const auto intro = std::make_shared<Introduction>();
		const auto offer = [weak, generation, id, lease, intro](QByteArray announcement, quint64 renewal) {
			if (std::exchange(intro->offered, true)) return;
			const auto owner = weak.lock();
			if (!owner || !owner->live(generation)) return;
			if (renewal && renewal < owner->_cachedRenewal) announcement = owner->_session.announcement;
			if (!owner->fits(generation, id, lease, announcement.size())) {
				if (const auto link = owner->linkFor(id, lease)) link->busy = false;
				return;
			}
			if (renewal > owner->_cachedRenewal) {
				owner->_cachedRenewal = renewal;
				owner->_session.announcement = announcement;
				owner->_announcementAt = owner->_clock();
			}
			owner->_port->notify(id, std::move(announcement), [weak, generation, id, lease, intro](bool accepted) {
				if (std::exchange(intro->settled, true)) return;
				if (const auto owner = weak.lock(); owner && owner->live(generation)) {
					if (const auto link = owner->linkFor(id, lease)) {
						link->busy = false;
						link->announced = accepted;
					}
				}
			});
		};
		if (_clock() - _announcementAt < kAnnouncementLife) {
			offer(_session.announcement, 0);
		} else if (const auto refresh = _session.refresh) {
			const auto renewal = ++_nextRenewal;
			refresh([offer, renewal](QByteArray packet) { offer(std::move(packet), renewal); });
		} else {
			offer({}, 0);
		}
	}

	WriteAdmission receive(quint64 generation, SubscriptionId id, quint32 offset, QByteArray packet) {
		if (!live(generation) || !_advertised) return WriteAdmission::Unavailable;
		const auto admit = _session.admitInbound;
		if (admit && (!admit() || !live(generation))) return WriteAdmission::Unavailable;
		if (!_subscribers.contains(id)) return WriteAdmission::NotSubscribed;
		if (offset) return WriteAdmission::InvalidOffset;
		if (!validPacket(packet)) return WriteAdmission::InvalidLength;
		const auto receive = _session.receive;
		if (!receive) return WriteAdmission::Unavailable;
		receive(std::move(packet));
		return live(generation) ? WriteAdmission::Accepted : WriteAdmission::Unavailable;
	}

	void finish(quint64 generation, quint64 ticket, bool accepted) {
		if (!live(generation) || !_outgoing || _outgoing->ticket != ticket) return;
		auto pending = std::move(*_outgoing);
		_outgoing.reset();
		if (const auto link = linkFor(pending.id, pending.lease)) {
			link->busy = false;
			link->announced |= accepted;
		} else {
			accepted = false;
		}
		if (pending.done) pending.done(accepted);
	}

	std::unique_ptr<PeripheralPort> _port;
	PeripheralClock _clock;
	Session _session;
	std::map<SubscriptionId, Link> _subscribers;
	std::optional<Outgoing> _outgoing;
	std::chrono::steady_clock::time_point _announcementAt;
	quint64 _generation = 0;
	quint64 _nextLease = 0;
	quint64 _nextTicket = 0;
	quint64 _nextRenewal = 0;
	quint64 _cachedRenewal = 0;
	bool _started = false;
	bool _advertised = false;
};

class Peripheral final : public Backend {
public:
	Peripheral(std::unique_ptr<PeripheralPort> port, PeripheralClock clock)
	: _owner(std::make_shared<Owner>(std::move(port), std::move(clock))) {}
	Availability availability() const noexcept override { return _owner->availability(); }
	void start(Session session) override { const auto owner = _owner; owner->start(std::move(session)); }
	void stop() noexcept override { const auto owner = _owner; owner->stop(); }
	void send(QByteArray announcement, QByteArray packet, ChatBitchat::Sent done) override {
		const auto owner = _owner;
		owner->send(std::move(announcement), std::move(packet), std::move(done));
	}
private:
	std::shared_ptr<Owner> _owner;
};

} // namespace

std::unique_ptr<Backend> MakePeripheral(std::unique_ptr<PeripheralPort> port, PeripheralClock clock) {
	return port && clock ? std::make_unique<Peripheral>(std::move(port), std::move(clock)) : nullptr;
}

} // namespace WinBitchat
