#pragma once

#include "../WinBitchatRadio.h"

#include <QtCore/QList>

#include <chrono>
namespace WinBitchat {

using SubscriptionId = quint64;

struct Subscriber {
	SubscriptionId id = 0;
	int maximumNotification = 0;
};

enum class WriteAdmission {
	Accepted,
	Unavailable,
	NotSubscribed,
	InvalidOffset,
	InvalidLength,
};

struct PeripheralEvents {
	ChatBitchat::Active active;
	std::function<void()> advertised;
	std::function<void(QList<Subscriber>)> subscribers;
	std::function<WriteAdmission(SubscriptionId, quint32, QByteArray)> write;
	std::function<void(Availability)> failed;
};

// Owner-thread interface. A native port must post SDK events to that thread,
// rotate the opaque ID on resubscribe, and finish outstanding ATT deferrals
// even when the owner no longer accepts any callbacks.
class PeripheralPort {
public:
	virtual ~PeripheralPort() = default;
	[[nodiscard]] virtual Availability availability() const noexcept = 0;
	virtual void start(PeripheralEvents events) = 0;
	virtual void stop() noexcept = 0;
	// The bool reports local SDK handoff to this exact subscriber.
	virtual void notify(SubscriptionId id, QByteArray packet, ChatBitchat::Sent handedOff) = 0;
};

using PeripheralClock = std::function<std::chrono::steady_clock::time_point()>;
[[nodiscard]] std::unique_ptr<Backend> MakePeripheral(std::unique_ptr<PeripheralPort> port,
	PeripheralClock clock = std::chrono::steady_clock::now);

} // namespace WinBitchat
