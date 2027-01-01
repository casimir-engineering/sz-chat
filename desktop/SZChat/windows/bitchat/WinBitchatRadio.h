#pragma once

#include "ChatBitchat.h"

#include <QtCore/QByteArray>

#include <memory>

namespace WinBitchat {

enum class Availability {
	Unknown,
	Ready,
	PermissionDenied,
	PoweredOff,
	Unsupported,
	Unavailable,
};

struct Session {
	QByteArray announcement;
	ChatBitchat::Refresh refresh;
	ChatBitchat::Active active;
	ChatBitchat::Packet receive;
	ChatBitchat::Count count;
	std::function<void(Availability)> failed;
	std::function<void()> ready = {};
	ChatBitchat::Active admitInbound = {};
};

// All calls and callbacks are on the Qt owner thread. The Windows implementation
// must post WinRT results to that thread and retain its own weak session lease.
// Report native errors by callback instead of throwing through Qt.
class Backend {
public:
	virtual ~Backend() = default;

	// Cached, non-prompting and side-effect-free. Unknown allows explicit Join
	// to resolve support then. Constructing the backend does not use the radio.
	[[nodiscard]] virtual Availability availability() const noexcept = 0;
	virtual void start(Session session) = 0;
	virtual void stop() noexcept = 0;

	// Accept only after both packets have been handed off in this order on at
	// least one eligible same link. This is local acceptance, not peer delivery.
	virtual void send(QByteArray announcement, QByteArray packet, ChatBitchat::Sent accepted) = 0;
};

// Start remains unavailable if the native platform supplies no backend.
// The helper capability and the tab's foreground context remain separate gates.
[[nodiscard]] ChatBitchat::Radio MakeRadio(std::unique_ptr<Backend> backend);

} // namespace WinBitchat
