#pragma once

#include <windows.h>
#include <audioclient.h>
#include <mmdeviceapi.h>
#include <wrl/client.h>

// What calls and voice messages share.
namespace WinSound {

struct Com {
	Com() : ready(SUCCEEDED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) {}
	~Com() { if (ready) CoUninitialize(); }
	const bool ready;
};

// One channel, 16 bits.
inline WAVEFORMATEX format(int rate) {
	auto result = WAVEFORMATEX();
	result.wFormatTag = WAVE_FORMAT_PCM;
	result.nChannels = 1;
	result.nSamplesPerSec = DWORD(rate);
	result.wBitsPerSample = 16;
	result.nBlockAlign = 2;
	result.nAvgBytesPerSec = DWORD(rate * 2);
	return result;
}

// The person's own choice of device, `length` in units of 100 ns.
inline HRESULT open(EDataFlow flow, int rate, REFERENCE_TIME length, AUDIO_STREAM_CATEGORY use,
		Microsoft::WRL::ComPtr<IAudioClient> &client) {
	auto devices = Microsoft::WRL::ComPtr<IMMDeviceEnumerator>();
	auto device = Microsoft::WRL::ComPtr<IMMDevice>();
	auto result = CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, IID_PPV_ARGS(&devices));
	if (SUCCEEDED(result)) result = devices->GetDefaultAudioEndpoint(flow, eConsole, &device);
	if (SUCCEEDED(result)) {
		result = device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
			reinterpret_cast<void**>(client.ReleaseAndGetAddressOf()));
	}
	if (FAILED(result)) return result;
	auto second = Microsoft::WRL::ComPtr<IAudioClient2>();
	if (SUCCEEDED(client.As(&second))) {
		auto wanted = AudioClientProperties();
		wanted.cbSize = sizeof(wanted);
		wanted.eCategory = use;
		second->SetClientProperties(&wanted);
	}
	const auto pcm = format(rate);
	return client->Initialize(AUDCLNT_SHAREMODE_SHARED,
		AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
		length, 0, &pcm, nullptr);
}

}
