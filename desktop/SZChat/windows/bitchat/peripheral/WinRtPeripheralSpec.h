#pragma once

#include "PeripheralBackend.h"

#include <windows.h>
#include <winrt/base.h>
#include <winrt/Windows.Devices.Bluetooth.h>
#include <winrt/Windows.Devices.Bluetooth.GenericAttributeProfile.h>
#include <winrt/Windows.Devices.Radios.h>
#include <winrt/Windows.Foundation.h>

namespace WinBitchat::WinRtPeripheralSpec {

inline constexpr winrt::guid Service{ 0xF47B5E2D, 0x4A9E, 0x4C5A, { 0x9B, 0x3F, 0x8E, 0x1D, 0x2C, 0x3A, 0x4B, 0x5C } };
inline constexpr winrt::guid Channel{ 0xA1B2C3D4, 0xE5F6, 0x4A5B, { 0x8C, 0x9D, 0x0E, 0x1F, 0x2A, 0x3B, 0x4C, 0x5D } };

[[nodiscard]] bool RuntimeSupported();
[[nodiscard]] Availability Status(
	const winrt::Windows::Devices::Bluetooth::BluetoothAdapter &adapter,
	const winrt::Windows::Devices::Radios::Radio &radio);
[[nodiscard]] Availability Error(winrt::Windows::Devices::Bluetooth::BluetoothError error);

// Source-only provisioning for a later explicit foreground port. None of these
// helpers starts advertising. The integrating port has to register its events,
// lease, deferral gate, cancellation and stop hooks before publishing.
[[nodiscard]] winrt::Windows::Foundation::IAsyncOperation<
	winrt::Windows::Devices::Bluetooth::GenericAttributeProfile::GattServiceProviderResult> CreateProvider(
	const ChatBitchat::Active &active,
	const winrt::Windows::Devices::Bluetooth::BluetoothAdapter &adapter,
	const winrt::Windows::Devices::Radios::Radio &radio);
[[nodiscard]] winrt::Windows::Foundation::IAsyncOperation<
	winrt::Windows::Devices::Bluetooth::GenericAttributeProfile::GattLocalCharacteristicResult> CreateChannel(
	const ChatBitchat::Active &active,
	const winrt::Windows::Devices::Bluetooth::GenericAttributeProfile::GattServiceProvider &provider);
[[nodiscard]] winrt::Windows::Devices::Bluetooth::GenericAttributeProfile::GattServiceProviderAdvertisingParameters
	AdvertisingParameters();

} // namespace WinBitchat::WinRtPeripheralSpec
