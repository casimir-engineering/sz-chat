#include "WinRtPeripheralSpec.h"

#include <winrt/Windows.Foundation.Metadata.h>

namespace WinBitchat::WinRtPeripheralSpec {
namespace {
using namespace winrt::Windows::Devices::Bluetooth;
using namespace winrt::Windows::Devices::Bluetooth::GenericAttributeProfile;
using namespace winrt::Windows::Devices::Radios;
using winrt::Windows::Foundation::Metadata::ApiInformation;
namespace Foundation = winrt::Windows::Foundation;
}

bool RuntimeSupported() {
	constexpr auto provider = L"Windows.Devices.Bluetooth.GenericAttributeProfile.GattServiceProvider";
	constexpr auto channel = L"Windows.Devices.Bluetooth.GenericAttributeProfile.GattLocalCharacteristic";
	constexpr auto subscriber = L"Windows.Devices.Bluetooth.GenericAttributeProfile.GattSubscribedClient";
	constexpr auto read = L"Windows.Devices.Bluetooth.GenericAttributeProfile.GattReadRequestedEventArgs";
	constexpr auto write = L"Windows.Devices.Bluetooth.GenericAttributeProfile.GattWriteRequestedEventArgs";
	return ApiInformation::IsPropertyPresent(L"Windows.Devices.Bluetooth.BluetoothAdapter", L"IsPeripheralRoleSupported")
		&& ApiInformation::IsMethodPresent(provider, L"CreateAsync")
		&& ApiInformation::IsMethodPresent(provider, L"StartAdvertising", 1)
		&& (ApiInformation::IsMethodPresent(channel, L"NotifyValueAsync", 2)
			|| ApiInformation::IsMethodPresent(channel, L"NotifyValueForSubscribedClientAsync", 2))
		&& ApiInformation::IsEventPresent(channel, L"SubscribedClientsChanged")
		&& ApiInformation::IsPropertyPresent(subscriber, L"Session")
		&& ApiInformation::IsPropertyPresent(subscriber, L"MaxNotificationSize")
		&& ApiInformation::IsEventPresent(subscriber, L"MaxNotificationSizeChanged")
		&& ApiInformation::IsPropertyPresent(write, L"Session")
		&& ApiInformation::IsMethodPresent(read, L"GetDeferral")
		&& ApiInformation::IsMethodPresent(write, L"GetDeferral");
}

Availability Status(const BluetoothAdapter &adapter, const Radio &radio) {
	if (!adapter || !adapter.IsLowEnergySupported() || !adapter.IsPeripheralRoleSupported()) {
		return Availability::Unsupported;
	}
	if (!radio) return Availability::Unavailable;
	switch (radio.State()) {
	case RadioState::On: return Availability::Ready;
	case RadioState::Off: return Availability::PoweredOff;
	case RadioState::Disabled: return Availability::PermissionDenied;
	default: return Availability::Unavailable;
	}
}

Availability Error(BluetoothError error) {
	switch (error) {
	case BluetoothError::DisabledByPolicy:
	case BluetoothError::ConsentRequired: return Availability::PermissionDenied;
	case BluetoothError::DisabledByUser: return Availability::PoweredOff;
	case BluetoothError::NotSupported: return Availability::Unsupported;
	default: return Availability::Unavailable;
	}
}

Foundation::IAsyncOperation<GattServiceProviderResult> CreateProvider(
		const ChatBitchat::Active &active, const BluetoothAdapter &adapter, const Radio &radio) {
	if (!active || !active() || !RuntimeSupported() || Status(adapter, radio) != Availability::Ready) return nullptr;
	return GattServiceProvider::CreateAsync(Service);
}

Foundation::IAsyncOperation<GattLocalCharacteristicResult> CreateChannel(
		const ChatBitchat::Active &active, const GattServiceProvider &provider) {
	if (!active || !active() || !provider) return nullptr;
	auto parameters = GattLocalCharacteristicParameters();
	parameters.CharacteristicProperties(GattCharacteristicProperties::Read | GattCharacteristicProperties::Write
		| GattCharacteristicProperties::WriteWithoutResponse | GattCharacteristicProperties::Notify);
	parameters.ReadProtectionLevel(GattProtectionLevel::Plain);
	parameters.WriteProtectionLevel(GattProtectionLevel::Plain);
	return provider.Service().CreateCharacteristicAsync(Channel, parameters);
}

GattServiceProviderAdvertisingParameters AdvertisingParameters() {
	auto parameters = GattServiceProviderAdvertisingParameters();
	parameters.IsConnectable(true);
	parameters.IsDiscoverable(true);
	return parameters;
}

} // namespace WinBitchat::WinRtPeripheralSpec
