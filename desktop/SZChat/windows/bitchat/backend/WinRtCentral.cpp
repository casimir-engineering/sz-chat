#include "WinRtCentral.h"

#include "CentralPair.h"

#include <QtCore/QElapsedTimer>
#include <QtCore/QMetaObject>
#include <QtCore/QObject>
#include <QtCore/QTimer>

#include <windows.h>
#include <roapi.h>
#include <winrt/base.h>
#include <winrt/Windows.Devices.Bluetooth.h>
#include <winrt/Windows.Devices.Bluetooth.Advertisement.h>
#include <winrt/Windows.Devices.Bluetooth.GenericAttributeProfile.h>
#include <winrt/Windows.Devices.Radios.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Storage.Streams.h>

#include <algorithm>
#include <cstdint>
#include <map>
#include <mutex>
#include <optional>
#include <utility>

namespace WinBitchat {
namespace {

using namespace winrt::Windows::Devices::Bluetooth;
using namespace winrt::Windows::Devices::Bluetooth::Advertisement;
using namespace winrt::Windows::Devices::Bluetooth::GenericAttributeProfile;
using namespace winrt::Windows::Devices::Radios;
using winrt::Windows::Foundation::Metadata::ApiInformation;
using namespace winrt::Windows::Storage::Streams;

constexpr winrt::guid kService{ 0xF47B5E2D, 0x4A9E, 0x4C5A, { 0x9B, 0x3F, 0x8E, 0x1D, 0x2C, 0x3A, 0x4B, 0x5C } };
constexpr winrt::guid kChannel{ 0xA1B2C3D4, 0xE5F6, 0x4A5B, { 0x8C, 0x9D, 0x0E, 0x1F, 0x2A, 0x3B, 0x4C, 0x5D } };
constexpr auto kMaxLinks = 4;
constexpr auto kInteractionTimeout = 8000;
constexpr auto kAnnounceLife = 8 * 60 * 1000;

Availability fromError(winrt::hresult error) {
	if (error == E_ACCESSDENIED) return Availability::PermissionDenied;
	if (error == REGDB_E_CLASSNOTREG || error == E_NOTIMPL) return Availability::Unsupported;
	return Availability::Unavailable;
}

Availability fromBluetooth(BluetoothError error) {
	switch (error) {
	case BluetoothError::DisabledByPolicy:
	case BluetoothError::ConsentRequired: return Availability::PermissionDenied;
	case BluetoothError::DisabledByUser: return Availability::PoweredOff;
	case BluetoothError::NotSupported: return Availability::Unsupported;
	default: return Availability::Unavailable;
	}
}

template <typename Cleanup>
void ignoreError(Cleanup cleanup) noexcept {
	try { cleanup(); } catch (const winrt::hresult_error &) {}
}

bool requiredApiPresent() {
	constexpr auto characteristic = L"Windows.Devices.Bluetooth.GenericAttributeProfile.GattCharacteristic";
	return ApiInformation::IsPropertyPresent(
			L"Windows.Devices.Bluetooth.BluetoothAdapter", L"IsCentralRoleSupported")
		&& ApiInformation::IsPropertyPresent(
			L"Windows.Devices.Bluetooth.Advertisement.BluetoothLEAdvertisementReceivedEventArgs", L"BluetoothAddressType")
		&& ApiInformation::IsMethodPresent(L"Windows.Devices.Bluetooth.BluetoothLEDevice", L"FromBluetoothAddressAsync", 2)
		&& ApiInformation::IsMethodPresent(characteristic, L"WriteValueWithResultAsync", 2)
		&& ApiInformation::IsMethodPresent(characteristic, L"WriteClientCharacteristicConfigurationDescriptorWithResultAsync");
}

// WinRT callbacks hold a weak Run and only use this inbox off thread. The
// target QObject outlives posting while the gate is locked, and destroying it
// on Qt's thread removes queued work. Traffic callbacks have a hard queue cap.
class Inbox final : public std::enable_shared_from_this<Inbox> {
public:
	void close() noexcept {
		std::lock_guard lock(_gate);
		_target = nullptr;
	}

	void open(QObject *target) {
		std::lock_guard lock(_gate);
		_target = target;
	}

	void post(std::function<void()> work, bool traffic = false) {
		std::lock_guard lock(_gate);
		if (!_target || (traffic && _pending >= 24)) return;
		if (traffic) ++_pending;
		const auto queued = QMetaObject::invokeMethod(_target, [inbox = shared_from_this(), work = std::move(work), traffic] {
			if (traffic) {
				std::lock_guard lock(inbox->_gate);
				--inbox->_pending;
			}
			work();
		}, Qt::QueuedConnection);
		if (!queued && traffic) --_pending;
	}

private:
	std::mutex _gate;
	QObject *_target = nullptr;
	int _pending = 0;
};

class Run final : public std::enable_shared_from_this<Run> {
	using Work = std::function<void(Run &)>;
	struct Post {
		std::weak_ptr<Run> run;
		std::shared_ptr<Inbox> inbox;

		void operator()(Work work, bool traffic = false) const {
			inbox->post([weak = run, work = std::move(work)] {
				const auto self = weak.lock();
				if (!self || !self->alive()) return;
				try { work(*self); } catch (const winrt::hresult_error &error) { self->fail(fromError(error.code())); }
			}, traffic);
		}
	};

public:
	explicit Run(Session session) : _session(std::move(session)) {
		_inbox->open(_target.get());
		_announceAge.start();
		_discoveryAge.start();
	}
	~Run() { stop(); }

	bool alive() const {
		const auto active = _session.active;
		return !_stopped && active && active() && !_stopped;
	}

	void start() {
		if (!alive()) return;
		try {
			if (!requiredApiPresent()) return fail(Availability::Unsupported);
			observe(BluetoothAdapter::GetDefaultAsync(), [](Run &self, BluetoothAdapter adapter, winrt::hresult error) {
				if (error.value) return self.fail(fromError(error));
				if (!adapter || !adapter.IsLowEnergySupported() || !adapter.IsCentralRoleSupported()) {
					return self.fail(Availability::Unsupported);
				}
				self.observe(adapter.GetRadioAsync(), [](Run &self, Radio radio, winrt::hresult error) {
					if (error.value) return self.fail(fromError(error));
					if (!radio) return self.fail(Availability::Unavailable);
					self._radio = radio;
					self._radioChanged = radio.StateChanged([post = self.poster()](
							const Radio &, const winrt::Windows::Foundation::IInspectable &) {
						post([](Run &self) { self.checkRadio(); });
					});
					if (self.checkRadio()) self.watch();
				});
			});
		} catch (const winrt::hresult_error &error) {
			fail(fromError(error.code()));
		}
	}

	void stop() noexcept {
		if (std::exchange(_stopped, true)) return;
		_inbox->close();
		if (_watcher) {
			if (_seen) ignoreError([&] { _watcher.Received(*_seen); });
			if (_watcherStopped) ignoreError([&] { _watcher.Stopped(*_watcherStopped); });
			ignoreError([&] { _watcher.Stop(); });
			_watcher = nullptr;
		}
		if (_radio && _radioChanged) ignoreError([&] { _radio.StateChanged(*_radioChanged); });
		_radio = nullptr;
		for (const auto &[id, operation] : _operations) ignoreError([&] { operation.Cancel(); });
		_operations.clear();
		for (auto &[id, link] : _links) closeLink(link);
		_links.clear();
		_session = {};
	}

	void send(QByteArray announce, QByteArray packet, ChatBitchat::Sent done) {
		const auto size = std::max(announce.size(), packet.size());
		for (auto &[id, link] : _links) {
			if (link.busy || !fits(id, size)) continue;
			link.busy = true;
			const auto weak = weak_from_this();
			OfferCentralPair(std::move(announce), std::move(packet),
				[weak, id](qsizetype need) {
					const auto self = weak.lock();
					return self && self->fits(id, need);
				},
				[weak, id](QByteArray bytes, ChatBitchat::Sent complete) {
					if (const auto self = weak.lock()) self->write(id, std::move(bytes), std::move(complete));
					else if (complete) complete(false);
				},
				[weak, id, done = std::move(done)](bool accepted) {
					if (const auto self = weak.lock(); self && self->alive()) {
						if (const auto found = self->_links.find(id); found != self->_links.end()) found->second.busy = false;
						if (done) done(accepted);
					}
				});
			return;
		}
		if (done) done(false);
	}

private:
	using LinkId = quint64;
	struct Link {
		uint64_t address;
		BluetoothAddressType type;
		BluetoothLEDevice device{ nullptr };
		GattDeviceService service{ nullptr };
		GattSession session{ nullptr };
		GattCharacteristic channel{ nullptr };
		std::optional<winrt::event_token> received, linkStatus, mtuChanged;
		QList<QByteArray> early;
		GattWriteOption mode = GattWriteOption::WriteWithResponse;
		int capacity = 0;
		bool ready = false;
		bool busy = false;
		bool announced = false;
	};
	Post poster() { return { weak_from_this(), _inbox }; }

	template <typename Async, typename Completed>
	void observe(Async operation, Completed completed) {
		using Result = decltype(operation.GetResults());
		const auto id = ++_nextOperation;
		const auto handler = [post = poster(), id, completed](
				const Async &ending, winrt::Windows::Foundation::AsyncStatus state) {
			post([ending, state, id, completed](Run &self) {
				if (!self._operations.erase(id)) return;
				auto result = Result{ nullptr };
				winrt::hresult error{ E_FAIL };
				try {
					if (state == winrt::Windows::Foundation::AsyncStatus::Completed) {
						result = ending.GetResults();
						error = winrt::hresult{};
					} else {
						error = ending.ErrorCode();
						if (!error.value) error = winrt::hresult{ E_FAIL };
					}
				} catch (const winrt::hresult_error &failure) {
					error = failure.code();
				}
				completed(self, std::move(result), error);
			});
		};
		try {
			_operations.emplace(id, operation.template as<winrt::Windows::Foundation::IAsyncInfo>());
			operation.Completed(handler);
		} catch (const winrt::hresult_error &) {
			_operations.erase(id);
			ignoreError([&] { operation.Cancel(); });
			throw;
		}
		QTimer::singleShot(kInteractionTimeout, _target.get(), [weak = weak_from_this(), id, completed] {
			const auto self = weak.lock();
			if (!self || !self->alive()) return;
			const auto operation = self->_operations.extract(id);
			if (operation.empty()) return;
			ignoreError([&] { operation.mapped().Cancel(); });
			try {
				completed(*self, Result{ nullptr }, winrt::hresult{ static_cast<int32_t>(HRESULT_FROM_WIN32(ERROR_TIMEOUT)) });
			} catch (const winrt::hresult_error &error) {
				self->fail(fromError(error.code()));
			}
		});
	}

	void fail(Availability status) {
		const auto notify = _session.failed;
		stop();
		if (notify) notify(status);
	}

	bool permissionDenied(winrt::hresult error, bool deniedByGatt = false) {
		if (error != E_ACCESSDENIED && !deniedByGatt) return false;
		fail(Availability::PermissionDenied);
		return true;
	}

	bool checkRadio() {
		const auto state = _radio.State();
		if (state == RadioState::On) return true;
		fail(state == RadioState::Off ? Availability::PoweredOff
			: state == RadioState::Disabled ? Availability::PermissionDenied : Availability::Unavailable);
		return false;
	}

	void watch() {
		_watcher = BluetoothLEAdvertisementWatcher();
		auto filter = BluetoothLEAdvertisementFilter();
		filter.Advertisement().ServiceUuids().Append(kService);
		_watcher.AdvertisementFilter(filter);
		_watcher.ScanningMode(BluetoothLEScanningMode::Active);
		_seen = _watcher.Received([post = poster()](const BluetoothLEAdvertisementWatcher &, const BluetoothLEAdvertisementReceivedEventArgs &event) {
			ignoreError([&] {
				const auto address = event.BluetoothAddress();
				const auto type = event.BluetoothAddressType();
				post([address, type](Run &self) { self.discovered(address, type); }, true);
			});
		});
		_watcherStopped = _watcher.Stopped([post = poster()](const BluetoothLEAdvertisementWatcher &,
				const BluetoothLEAdvertisementWatcherStoppedEventArgs &event) {
			post([event](Run &self) { self.fail(fromBluetooth(event.Error())); });
		});
		const auto watcher = _watcher;
		if (!alive()) return;
		watcher.Start();
		if (!alive()) {
			ignoreError([&] { watcher.Stop(); });
			return;
		}
		if (watcher.Status() != BluetoothLEAdvertisementWatcherStatus::Started) {
			return fail(Availability::Unavailable);
		}
		if (const auto ready = _session.ready) ready();
	}

	void discovered(uint64_t address, BluetoothAddressType type) {
		if (!address || _links.size() >= kMaxLinks || _discoveryAge.elapsed() < 800) return;
		for (const auto &[id, link] : _links) if (link.address == address && link.type == type) return;
		_discoveryAge.restart();
		const auto id = ++_nextLink;
		_links.emplace(id, Link{ address, type });
		const auto weak = weak_from_this();
		QTimer::singleShot(kInteractionTimeout, _target.get(), [weak, id] {
			if (const auto self = weak.lock(); self && self->alive()) {
				const auto link = self->find(id);
				if (link && !link->ready) self->drop(id);
			}
		});
		observe(BluetoothLEDevice::FromBluetoothAddressAsync(address, type), [id](Run &self, BluetoothLEDevice device, winrt::hresult error) {
			const auto link = self.find(id);
			if (!link) { if (device) ignoreError([&] { device.Close(); }); return; }
			if (self.permissionDenied(error)) return;
			if (!device) return self.drop(id);
			link->device = device;
			self.observe(device.GetGattServicesForUuidAsync(kService, BluetoothCacheMode::Uncached),
				[id](Run &self, GattDeviceServicesResult result, winrt::hresult error) { self.haveService(id, result, error); });
		});
	}

	void haveService(LinkId id, const GattDeviceServicesResult &result, winrt::hresult error) {
		const auto link = find(id);
		if (!link) return;
		if (permissionDenied(error, result && result.Status() == GattCommunicationStatus::AccessDenied)) return;
		if (!result || result.Status() != GattCommunicationStatus::Success || !result.Services().Size()) return drop(id);
		link->service = result.Services().GetAt(0);
		if (link->service.Uuid() != kService) return drop(id);
		observe(link->service.GetCharacteristicsForUuidAsync(kChannel, BluetoothCacheMode::Uncached),
			[id](Run &self, GattCharacteristicsResult result, winrt::hresult error) { self.haveChannel(id, result, error); });
	}

	void haveChannel(LinkId id, const GattCharacteristicsResult &result, winrt::hresult error) {
		const auto link = find(id);
		if (!link) return;
		if (permissionDenied(error, result && result.Status() == GattCommunicationStatus::AccessDenied)) return;
		if (!result || result.Status() != GattCommunicationStatus::Success || !result.Characteristics().Size()) return drop(id);
		link->channel = result.Characteristics().GetAt(0);
		if (link->channel.Uuid() != kChannel) return drop(id);
		const auto properties = link->channel.CharacteristicProperties();
		const auto has = [properties](GattCharacteristicProperties bit) { return (properties & bit) == bit; };
		if (!has(GattCharacteristicProperties::Notify) || (!has(GattCharacteristicProperties::Write)
				&& !has(GattCharacteristicProperties::WriteWithoutResponse))) return drop(id);
		if (has(GattCharacteristicProperties::WriteWithoutResponse)) link->mode = GattWriteOption::WriteWithoutResponse;
		link->session = link->service.Session();
		if (!link->session) return drop(id);
		link->session.MaintainConnection(true);
		link->linkStatus = link->session.SessionStatusChanged([post = poster(), id](const GattSession &, const GattSessionStatusChangedEventArgs &event) {
			post([id, event](Run &self) {
				if (event.Status() == GattSessionStatus::Closed) self.drop(id);
			});
		});
		link->mtuChanged = link->session.MaxPduSizeChanged([post = poster(), id](
				const GattSession &, const winrt::Windows::Foundation::IInspectable &) {
			post([id](Run &self) { self.updateCapacity(id); });
		});
		link->received = link->channel.ValueChanged([post = poster(), id](const GattCharacteristic &, const GattValueChangedEventArgs &event) {
			ignoreError([&] {
				const auto bytes = event.CharacteristicValue();
				if (!bytes || bytes.Length() < 22 || bytes.Length() > 512) return;
				auto copy = QByteArray(bytes.Length(), Qt::Uninitialized);
				auto first = reinterpret_cast<uint8_t *>(copy.data());
				DataReader::FromBuffer(bytes).ReadBytes(winrt::array_view<uint8_t>(first, first + copy.size()));
				post([id, copy = std::move(copy)](Run &self) { self.incoming(id, copy); }, true);
			});
		});
		observe(link->channel.WriteClientCharacteristicConfigurationDescriptorWithResultAsync(
			GattClientCharacteristicConfigurationDescriptorValue::Notify),
			[id](Run &self, GattWriteResult result, winrt::hresult error) {
				const auto link = self.find(id);
				if (!link) return;
				if (self.permissionDenied(error, result && result.Status() == GattCommunicationStatus::AccessDenied)) return;
				if (!result || result.Status() != GattCommunicationStatus::Success
						|| link->session.SessionStatus() != GattSessionStatus::Active) return self.drop(id);
				link->ready = true;
				const auto first = std::exchange(link->early, {});
				self.updateCapacity(id);
				for (const auto &packet : first) self.incoming(id, packet);
			});
	}

	void incoming(LinkId id, QByteArray packet) {
		const auto link = find(id);
		if (!link || !alive()) return;
		if (!link->ready) {
			// Some peripherals notify their announcement while the CCCD result
			// is still returning. Preserve that order until subscription succeeds.
			// Allow one full 16-piece public announce and its following message.
			if (link->early.size() >= 17) return drop(id);
			link->early.push_back(std::move(packet));
		} else if (const auto receive = _session.receive) {
			receive(std::move(packet));
		}
	}

	void updateCapacity(LinkId id) {
		const auto link = find(id);
		if (!link || !link->ready) return;
		link->capacity = std::clamp(int(link->session.MaxPduSize()) - 3, 0, 512);
		count();
		if (alive()) announce(id);
	}

	void announce(LinkId id) {
		const auto link = find(id);
		if (!link || link->busy || link->announced || link->capacity < 22) return;
		link->busy = true;
		const auto weak = weak_from_this();
		const auto use = [weak, id](QByteArray packet) {
			if (const auto self = weak.lock(); self && self->alive()) {
				self->write(id, std::move(packet), [weak, id](bool accepted) {
					if (const auto self = weak.lock()) if (const auto link = self->find(id)) {
						link->busy = false;
						link->announced = accepted;
					}
				});
			}
		};
		if (_announceAge.elapsed() < kAnnounceLife) use(_session.announcement);
		else if (const auto refresh = _session.refresh) {
			refresh([weak, use](QByteArray packet) {
				if (const auto self = weak.lock(); self && self->alive() && packet.size() >= 22 && packet.size() <= 512) {
					self->_session.announcement = packet;
					self->_announceAge.restart();
				}
				use(std::move(packet));
			});
		} else {
			use({});
		}
	}

	void write(LinkId id, QByteArray packet, ChatBitchat::Sent done) {
		if (packet.size() < 22 || packet.size() > 512 || !fits(id, packet.size())) {
			if (done) done(false);
			return;
		}
		const auto link = find(id);
		const auto callback = std::make_shared<ChatBitchat::Sent>(std::move(done));
		const auto complete = [callback](bool accepted) {
			if (auto settled = std::exchange(*callback, {})) settled(accepted);
		};
		try {
			if (link->session.SessionStatus() != GattSessionStatus::Active) {
				drop(id);
				complete(false);
				return;
			}
			auto writer = DataWriter();
			const auto first = reinterpret_cast<const uint8_t *>(packet.constData());
			writer.WriteBytes(winrt::array_view<const uint8_t>(first, first + packet.size()));
			observe(link->channel.WriteValueWithResultAsync(writer.DetachBuffer(), link->mode),
				[id, complete](Run &self, GattWriteResult result, winrt::hresult error) {
					if (!self.find(id)) return complete(false);
					if (self.permissionDenied(error, result && result.Status() == GattCommunicationStatus::AccessDenied)) return;
					complete(result && result.Status() == GattCommunicationStatus::Success);
				});
		} catch (const winrt::hresult_error &error) {
			if (!permissionDenied(error.code())) complete(false);
		}
	}

	bool fits(LinkId id, qsizetype size) const {
		const auto where = _links.find(id);
		return alive() && where != _links.end() && where->second.ready && size <= where->second.capacity;
	}
	Link *find(LinkId id) {
		const auto where = _links.find(id);
		return where != _links.end() ? &where->second : nullptr;
	}
	void count() {
		const auto result = std::count_if(_links.begin(), _links.end(), [](const auto &one) {
			return one.second.ready && one.second.capacity >= 22;
		});
		if (const auto callback = _session.count) callback(int(result));
	}
	void drop(LinkId id) {
		auto node = _links.extract(id);
		if (!node.empty()) {
			// The extracted link remains valid during WinRT revocation.
			closeLink(node.mapped());
			count();
		}
	}
	static void closeLink(Link &link) noexcept {
		if (link.channel && link.received) ignoreError([&] { link.channel.ValueChanged(*link.received); });
		if (link.session) {
			if (link.linkStatus) ignoreError([&] { link.session.SessionStatusChanged(*link.linkStatus); });
			if (link.mtuChanged) ignoreError([&] { link.session.MaxPduSizeChanged(*link.mtuChanged); });
			ignoreError([&] { link.session.MaintainConnection(false); });
			ignoreError([&] { link.session.Close(); });
		}
		if (link.service) ignoreError([&] { link.service.Close(); });
		if (link.device) ignoreError([&] { link.device.Close(); });
	}

	// Failure can retire the Run from a posted event on this object.
	std::unique_ptr<QObject, void(*)(QObject *)> _target{ new QObject, [](QObject *target) { target->deleteLater(); } };
	std::shared_ptr<Inbox> _inbox = std::make_shared<Inbox>();
	Session _session;
	BluetoothLEAdvertisementWatcher _watcher{ nullptr };
	Radio _radio{ nullptr };
	std::optional<winrt::event_token> _seen, _watcherStopped, _radioChanged;
	std::map<LinkId, Link> _links;
	std::map<quint64, winrt::Windows::Foundation::IAsyncInfo> _operations;
	LinkId _nextLink = 0;
	quint64 _nextOperation = 0;
	QElapsedTimer _announceAge, _discoveryAge;
	bool _stopped = false;
};

class Central final : public Backend {
public:
	~Central() override {
		stop();
		if (_balancedApartment) RoUninitialize();
	}

	Availability availability() const noexcept override { return Availability::Unknown; }

	void start(Session session) override {
		stop();
		if (!session.active || !session.active()) return;
		if (!_apartmentReady) {
			const auto result = RoInitialize(RO_INIT_SINGLETHREADED);
			if (FAILED(result) && result != RPC_E_CHANGED_MODE) {
				if (session.failed) session.failed(fromError(winrt::hresult{ static_cast<int32_t>(result) }));
				return;
			}
			_balancedApartment = SUCCEEDED(result);
			_apartmentReady = true;
		}
		const auto run = _run = std::make_shared<Run>(std::move(session));
		run->start();
	}
	void stop() noexcept override {
		if (const auto run = std::exchange(_run, {})) run->stop();
	}
	void send(QByteArray announce, QByteArray packet, ChatBitchat::Sent done) override {
		if (const auto run = _run) run->send(std::move(announce), std::move(packet), std::move(done));
		else if (done) done(false);
	}

private:
	std::shared_ptr<Run> _run;
	bool _apartmentReady = false;
	bool _balancedApartment = false;
};

} // namespace

bool WinRtCentralRuntimeSupported() {
	return requiredApiPresent();
}

std::unique_ptr<Backend> MakeWinRtCentral() {
	return std::make_unique<Central>();
}

} // namespace WinBitchat
