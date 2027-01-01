#include "WinBitchatRadio.h"
#include "backend/WinRtCentral.h"
#include "peripheral/PeripheralBackend.h"
#include "peripheral/native/WinRtPeripheralPort.h"

#include <QtGui/QGuiApplication>

#include <algorithm>
#include <array>
#include <utility>

namespace WinBitchat {
namespace {

constexpr auto kPeripheral = 0;
constexpr auto kCentral = 1;

class Lease final : public std::enable_shared_from_this<Lease> {
public:
	explicit Lease(Session session)
	: _session(std::move(session))
	, _roles{ MakePeripheral(MakeWinRtPeripheralPort(WinRtCentralRuntimeSupported)), MakeWinRtCentral() } {
	}
	~Lease() { stop(); }

	void start() {
		startRole(kPeripheral);
	}

	void stop() noexcept {
		if (std::exchange(_stopped, true)) return;
		_roles[kCentral]->stop();
		_roles[kPeripheral]->stop();
		_session = {};
	}

	void send(QByteArray announcement, QByteArray packet, ChatBitchat::Sent done) {
		if (!live() || !ready() || (!_counts[kCentral] && !_counts[kPeripheral])) {
			if (done) done(false);
			return;
		}
		const auto role = _counts[kCentral] ? kCentral : kPeripheral;
		const auto weak = weak_from_this();
		_roles[role]->send(std::move(announcement), std::move(packet), [weak, done = std::move(done)](bool queued) mutable {
			if (const auto self = weak.lock(); self && self->live()) {
				if (auto once = std::exchange(done, {})) once(queued);
			}
		});
	}

private:
	bool live() const {
		const auto active = _session.active;
		return !_stopped && active && active() && !_stopped;
	}

	bool ready() const {
		return _ready[kCentral] && _ready[kPeripheral];
	}

	void startRole(int role) {
		if (!live()) return;
		const auto weak = weak_from_this();
		_roles[role]->start(Session{
			_session.announcement,
			[weak](ChatBitchat::Packet reply) {
				if (const auto self = weak.lock(); self && self->live()) {
					const auto refresh = self->_session.refresh;
					if (refresh) return refresh(std::move(reply));
				}
				if (reply) reply({});
			},
			[weak] {
				const auto self = weak.lock();
				return self && self->live();
			},
			[weak](QByteArray packet) {
				if (const auto self = weak.lock(); self && self->live() && self->ready()) {
					if (const auto receive = self->_session.receive) receive(std::move(packet));
				}
			},
			[weak, role](int count) {
				if (const auto self = weak.lock(); self && self->live()) {
					self->_counts[role] = std::clamp(count, 0, 4);
					self->publishCount();
				}
			},
			[weak](Availability status) {
				if (const auto self = weak.lock(); self && self->live()) {
					const auto failed = self->_session.failed;
					self->stop();
					if (failed) failed(status);
				}
			},
			[weak, role] {
				if (const auto self = weak.lock(); self && self->live() && !std::exchange(self->_ready[role], true)) {
					if (role == kPeripheral) self->startRole(kCentral);
					else self->publishCount();
				}
			},
			[weak] {
				const auto self = weak.lock();
				return self && self->live() && self->ready();
			},
		});
	}

	void publishCount() {
		if (!live() || !ready()) return;
		if (const auto count = _session.count) count(_counts[kCentral] + _counts[kPeripheral]);
	}

	Session _session;
	std::array<std::unique_ptr<Backend>, 2> _roles;
	std::array<bool, 2> _ready{};
	std::array<int, 2> _counts{};
	bool _stopped = false;
};

class DualRole final : public Backend {
public:
	~DualRole() override { stop(); }
	Availability availability() const noexcept override { return Availability::Unknown; }

	void start(Session session) override {
		stop();
		if (!session.active || !session.active()) return;
		const auto lease = _lease = std::make_shared<Lease>(std::move(session));
		lease->start();
	}

	void stop() noexcept override {
		if (const auto lease = std::exchange(_lease, {})) lease->stop();
	}

	void send(QByteArray announcement, QByteArray packet, ChatBitchat::Sent done) override {
		if (const auto lease = _lease) lease->send(std::move(announcement), std::move(packet), std::move(done));
		else if (done) done(false);
	}

private:
	std::shared_ptr<Lease> _lease;
};

} // namespace
} // namespace WinBitchat

ChatBitchat::Radio WindowsBitchatRadio() {
	if (QGuiApplication::platformName() != QStringLiteral("windows")) return {};
	return WinBitchat::MakeRadio(std::make_unique<WinBitchat::DualRole>());
}
