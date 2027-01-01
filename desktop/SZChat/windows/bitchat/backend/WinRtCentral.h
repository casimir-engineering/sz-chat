#pragma once

#include "../WinBitchatRadio.h"

namespace WinBitchat {

[[nodiscard]] bool WinRtCentralRuntimeSupported();

// Explicitly central-only. This backend can connect to advertising peers;
// it does not advertise or accept inbound GATT connections.
[[nodiscard]] std::unique_ptr<Backend> MakeWinRtCentral();

} // namespace WinBitchat
