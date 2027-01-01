#pragma once

#include "../WinBitchatRadio.h"

#include <algorithm>
#include <memory>
#include <utility>

namespace WinBitchat {

// This writer is bound to one specific link. Once the first write is submitted,
// a failure leaves the draft available for explicit retry. It does not send the
// message on a different link or count an incomplete pair as accepted.
inline void OfferCentralPair(QByteArray announcement, QByteArray packet,
		std::function<bool(qsizetype)> fits, std::function<void(QByteArray, ChatBitchat::Sent)> write,
		ChatBitchat::Sent done) {
	const auto size = std::max(announcement.size(), packet.size());
	if (announcement.size() < 22 || packet.size() < 22 || size > 512 || !fits(size)) {
		if (done) done(false);
		return;
	}
	struct State {
		QByteArray packet;
		std::function<bool(qsizetype)> fits;
		std::function<void(QByteArray, ChatBitchat::Sent)> write;
		ChatBitchat::Sent done;
		bool firstSettled = false;

		void finish(bool accepted) {
			if (auto callback = std::exchange(done, {})) callback(accepted);
		}
	};
	const auto state = std::make_shared<State>(State{ std::move(packet), std::move(fits), write, std::move(done) });
	write(std::move(announcement), [state](bool accepted) {
		if (std::exchange(state->firstSettled, true)) return;
		if (!accepted || !state->fits(state->packet.size())) {
			state->finish(false);
			return;
		}
		state->write(std::move(state->packet), [state](bool handedOff) {
			state->finish(handedOff);
		});
	});
}

} // namespace WinBitchat
