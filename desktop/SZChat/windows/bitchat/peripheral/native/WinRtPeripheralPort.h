#pragma once

#include "../PeripheralBackend.h"

namespace WinBitchat {

// Construct an inert port. Explicit foreground Join activates it.
[[nodiscard]] std::unique_ptr<PeripheralPort> MakeWinRtPeripheralPort(ChatBitchat::Active additionallySupported = {});

} // namespace WinBitchat
