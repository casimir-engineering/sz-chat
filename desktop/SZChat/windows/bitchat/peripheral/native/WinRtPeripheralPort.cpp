#include "WinRtPeripheralPort.h"

#include "../AttDeferralGate.h"
#include "../WinRtPeripheralSpec.h"

#include <QtCore/QMetaObject>
#include <QtCore/QObject>
#include <QtCore/QTimer>

#include <windows.h>
#include <roapi.h>
#include <winrt/base.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Storage.Streams.h>
#include <winrt/Windows.System.Threading.h>

#include <algorithm>
#include <cstdint>
#include <map>
#include <mutex>
#include <optional>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

namespace WinBitchat {
namespace {

namespace Foundation = winrt::Windows::Foundation;
namespace Streams = winrt::Windows::Storage::Streams;
using winrt::Windows::System::Threading::ThreadPoolTimer;
using namespace winrt::Windows::Devices::Bluetooth;
using namespace winrt::Windows::Devices::Bluetooth::GenericAttributeProfile;
using namespace winrt::Windows::Devices::Radios;
using Clock = std::chrono::steady_clock;

constexpr auto kMaxPeers = 4;
constexpr auto kMaxSnapshot = 16;
constexpr auto kMaxQueued = 32;
constexpr auto kPacketMin = 22;
constexpr auto kPacketMax = 512;
constexpr auto kSdkTimeoutMs = 5000;
constexpr auto kStartTimeoutMs = 9000;
constexpr auto kAttTimeout = std::chrono::milliseconds(2000);

template <typename Work>
void ignoreNative(Work work) noexcept {
	try { work(); } catch (const winrt::hresult_error &) {}
}

Availability errorStatus(winrt::hresult code) {
	if (code == E_ACCESSDENIED) return Availability::PermissionDenied;
	if (code == REGDB_E_CLASSNOTREG || code == E_NOINTERFACE || code == E_NOTIMPL) return Availability::Unsupported;
	return Availability::Unavailable;
}

int attError(WriteAdmission reason) {
	switch (reason) {
	case WriteAdmission::InvalidOffset: return 0x07;
	case WriteAdmission::InvalidLength: return 0x0d;
	case WriteAdmission::NotSubscribed: return 0x06;
	default: return 0x0e;
	}
}

Streams::IBuffer buffer(const QByteArray &packet) {
	auto writer = Streams::DataWriter();
	if (!packet.isEmpty()) {
		const auto first = reinterpret_cast<const uint8_t *>(packet.constData());
		writer.WriteBytes(winrt::array_view<const uint8_t>(first, first + packet.size()));
	}
	return writer.DetachBuffer();
}

class DeferredReply final {
public:
	explicit DeferredReply(Foundation::Deferral deferral) : _deferral(std::move(deferral)) {}
	~DeferredReply() { complete(WriteAdmission::Unavailable); }

	void bind(AttDeferralGate::Finish reply) {
		std::lock_guard lock(_mutex);
		if (_deferral) _reply = std::move(reply);
	}

	void arm(ThreadPoolTimer timer) {
		{
			std::lock_guard lock(_mutex);
			if (_deferral) {
				_timer = std::move(timer);
				return;
			}
		}
		ignoreNative([&] { timer.Cancel(); });
	}

	void complete(WriteAdmission status) noexcept {
		Foundation::Deferral deferral{ nullptr };
		ThreadPoolTimer timer{ nullptr };
		AttDeferralGate::Finish reply;
		{
			std::lock_guard lock(_mutex);
			deferral = std::exchange(_deferral, nullptr);
			timer = std::exchange(_timer, nullptr);
			reply = std::move(_reply);
		}
		if (!deferral) return;
		if (timer) ignoreNative([&] { timer.Cancel(); });
		if (reply) {
			try { reply(status); } catch (...) {}
		}
		ignoreNative([&] { deferral.Complete(); });
	}

private:
	std::mutex _mutex;
	Foundation::Deferral _deferral;
	ThreadPoolTimer _timer{ nullptr };
	AttDeferralGate::Finish _reply;
};

class Inbox final : public std::enable_shared_from_this<Inbox> {
public:
	explicit Inbox(QObject *target) : _target(target) {}

	void close() noexcept {
		std::lock_guard lock(_mutex);
		_target = nullptr;
	}

	bool post(std::function<void()> work, bool emergency = false) {
		std::lock_guard lock(_mutex);
		if (!_target || (emergency ? _emergencyPending : (_pending >= kMaxQueued))) return false;
		if (emergency) _emergencyPending = true;
		else ++_pending;
		const auto queued = QMetaObject::invokeMethod(_target,
			[self = shared_from_this(), work = std::move(work), emergency] {
				{
					std::lock_guard lock(self->_mutex);
					if (emergency) self->_emergencyPending = false;
					else --self->_pending;
				}
				work();
			}, Qt::QueuedConnection);
		if (!queued) {
			if (emergency) _emergencyPending = false;
			else --_pending;
		}
		return queued;
	}

private:
	std::mutex _mutex;
	QObject *_target;
	int _pending = 0;
	bool _emergencyPending = false;
};

using DeviceKey = std::wstring;

bool sameNativeObject(const Foundation::IUnknown &left, const Foundation::IUnknown &right) {
	return left && right && left.as<::IUnknown>().get() == right.as<::IUnknown>().get();
}

DeviceKey keyOf(const GattSession &session) {
	const auto device = session ? session.DeviceId() : BluetoothDeviceId{ nullptr };
	const auto name = device ? device.Id() : winrt::hstring();
	if (name.empty() || name.size() > 1024) return {};
	return DeviceKey(name.data(), name.size());
}

struct Peer {
	Peer(SubscriptionId id, GattSubscribedClient client, GattSession session)
	: id(id), client(std::move(client)), session(std::move(session)) {}
	~Peer() {
		if (mtuChanged) ignoreNative([&] { client.MaxNotificationSizeChanged(*mtuChanged); });
	}
	Peer(const Peer &) = delete;
	Peer &operator=(const Peer &) = delete;

	SubscriptionId id;
	GattSubscribedClient client;
	GattSession session;
	std::optional<winrt::event_token> mtuChanged;
};

class Run final : public std::enable_shared_from_this<Run> {
	using Work = std::function<void(Run &)>;
	struct Post {
		std::weak_ptr<Run> run;
		std::shared_ptr<Inbox> inbox;

		bool operator()(Work work, bool mayDrop = false) const {
			if (inbox->post([weak = run, work = std::move(work)] {
				const auto self = weak.lock();
				if (!self) return;
				if (!self->active()) return self->stop();
				try { work(*self); } catch (const winrt::hresult_error &error) { self->fail(errorStatus(error.code())); }
			})) return true;
			if (!mayDrop) {
				inbox->post([weak = run] {
					if (const auto self = weak.lock(); self && self->active()) self->fail(Availability::Unavailable);
				}, true);
			}
			return false;
		}
	};

public:
	Run(PeripheralEvents events, ChatBitchat::Active additionallySupported)
	: _events(std::move(events)), _additionallySupported(std::move(additionallySupported)) {}
	~Run() { stop(); }

	bool active() const {
		const auto predicate = _events.active;
		if (_stopped || !predicate || !predicate()) return false;
		return !_stopped;
	}

	void start() {
		if (!active()) return;
		try {
			if (!WinRtPeripheralSpec::RuntimeSupported() || (_additionallySupported && !_additionallySupported())) {
				return fail(Availability::Unsupported);
			}
			const auto weak = weak_from_this();
			QTimer::singleShot(kStartTimeoutMs, _target.get(), [weak] {
				if (const auto self = weak.lock(); self && !self->_started) {
					if (self->active()) self->fail(Availability::Unavailable);
					else self->stop();
				}
			});
			await(BluetoothAdapter::GetDefaultAsync(), kSdkTimeoutMs,
				[](Run &self, BluetoothAdapter adapter, winrt::hresult error) {
					if (error.value) return self.fail(errorStatus(error));
					if (!adapter || !adapter.IsLowEnergySupported() || !adapter.IsPeripheralRoleSupported()
							|| (self._additionallySupported && !adapter.IsCentralRoleSupported())) {
						return self.fail(Availability::Unsupported);
					}
					self._adapter = adapter;
					self.await(adapter.GetRadioAsync(), kSdkTimeoutMs, [](Run &self, Radio radio, winrt::hresult error) {
						if (error.value) return self.fail(errorStatus(error));
						self._radio = radio;
						if (!self.checkRadio()) return;
						self._radioChanged = radio.StateChanged([post = self.poster()](
								const Radio &, const Foundation::IInspectable &) {
							post([](Run &self) { self.checkRadio(); });
						});
						self.provision();
					});
				});
		} catch (const winrt::hresult_error &error) {
			fail(errorStatus(error.code()));
		}
	}

	void stop() noexcept {
		if (std::exchange(_stopped, true)) return;
		_started = false;
		_inbox->close();
		_deferrals->close();
		if (_provider) {
			if (_publishRequested) ignoreNative([&] { _provider.StopAdvertising(); });
			if (_advertChanged) ignoreNative([&] { _provider.AdvertisementStatusChanged(*_advertChanged); });
		}
		if (_channel) {
			if (_subscribersChanged) ignoreNative([&] { _channel.SubscribedClientsChanged(*_subscribersChanged); });
			if (_read) ignoreNative([&] { _channel.ReadRequested(*_read); });
			if (_write) ignoreNative([&] { _channel.WriteRequested(*_write); });
		}
		_peers.clear();
		for (const auto &[id, pending] : _operations) ignoreNative([&] { pending.Cancel(); });
		_operations.clear();
		if (_radio && _radioChanged) ignoreNative([&] { _radio.StateChanged(*_radioChanged); });
		_channel = nullptr;
		_provider = nullptr;
		_radio = nullptr;
		_adapter = nullptr;
		_events = {};
	}

	void notify(SubscriptionId id, QByteArray bytes, ChatBitchat::Sent completion) {
		const auto once = std::make_shared<ChatBitchat::Sent>(std::move(completion));
		const auto done = [once](bool accepted) {
			if (auto callback = std::exchange(*once, {})) callback(accepted);
		};
		if (!active() || !_started || bytes.size() < kPacketMin || bytes.size() > kPacketMax) return done(false);
		try {
			const auto peer = byId(id);
			if (!peer) return done(false);
			const auto client = peer->client;
			const auto value = buffer(bytes);
			if (bytes.size() > client.MaxNotificationSize() || !active() || !_started || !byId(id)) return done(false);
			const auto channel = _channel;
			await(channel.NotifyValueAsync(value, client), kSdkTimeoutMs,
				[id, done](Run &self, GattClientNotificationResult result, winrt::hresult error) {
					if (self.denied(error, result && result.Status() == GattCommunicationStatus::AccessDenied)) return;
					done(self.byId(id) && result && result.Status() == GattCommunicationStatus::Success);
				});
		} catch (const winrt::hresult_error &error) {
			if (!denied(error.code())) done(false);
		}
	}

private:
	Post poster() { return { weak_from_this(), _inbox }; }

	template <typename Async, typename Completion>
	void await(Async operation, int timeout, Completion completion) {
		using Result = decltype(operation.GetResults());
		if (!active()) {
			ignoreNative([&] { operation.Cancel(); });
			stop();
			return;
		}
		const auto id = ++_nextOperation;
		try {
			_operations.emplace(id, operation.template as<Foundation::IAsyncInfo>());
			operation.Completed([post = poster(), id, completion](const Async &ending, Foundation::AsyncStatus status) {
				post([ending, status, id, completion](Run &self) {
					if (!self._operations.erase(id)) return;
					Result result{ nullptr };
					winrt::hresult error{ E_FAIL };
					try {
						if (status == Foundation::AsyncStatus::Completed) {
							result = ending.GetResults();
							error = {};
						} else {
							error = ending.ErrorCode();
							if (!error.value) error = winrt::hresult{ E_FAIL };
						}
					} catch (const winrt::hresult_error &failure) {
						error = failure.code();
					}
					completion(self, std::move(result), error);
				});
			});
		} catch (const winrt::hresult_error &) {
			_operations.erase(id);
			ignoreNative([&] { operation.Cancel(); });
			throw;
		}
		QTimer::singleShot(timeout, _target.get(), [weak = weak_from_this(), id, completion] {
			const auto self = weak.lock();
			if (!self) return;
			if (!self->active()) return self->stop();
			const auto pending = self->_operations.extract(id);
			if (pending.empty()) return;
			ignoreNative([&] { pending.mapped().Cancel(); });
			try {
				const auto error = winrt::hresult{ static_cast<int32_t>(HRESULT_FROM_WIN32(ERROR_TIMEOUT)) };
				completion(*self, Result{ nullptr }, error);
			} catch (const winrt::hresult_error &error) {
				self->fail(errorStatus(error.code()));
			}
		});
	}

	void fail(Availability status) {
		const auto report = _events.failed;
		stop();
		if (report) report(status);
	}

	bool denied(winrt::hresult code, bool deniedByGatt = false) {
		if (code != E_ACCESSDENIED && !deniedByGatt) return false;
		fail(Availability::PermissionDenied);
		return true;
	}

	bool checkRadio() {
		const auto status = WinRtPeripheralSpec::Status(_adapter, _radio);
		if (status == Availability::Ready) return true;
		fail(status);
		return false;
	}

	void provision() {
		const auto present = WinRtPeripheralSpec::CreateProvider([this] { return active(); }, _adapter, _radio);
		if (!present) return fail(Availability::Unavailable);
		await(present, kSdkTimeoutMs, [](Run &self, GattServiceProviderResult result, winrt::hresult error) {
			if (error.value || !result) return self.fail(errorStatus(error));
			if (result.Error() != BluetoothError::Success) return self.fail(WinRtPeripheralSpec::Error(result.Error()));
			self._provider = result.ServiceProvider();
			const auto publication = WinRtPeripheralSpec::CreateChannel([&] { return self.active(); }, self._provider);
			if (!publication) return self.fail(Availability::Unavailable);
			self.await(publication, kSdkTimeoutMs, [](Run &self, GattLocalCharacteristicResult result, winrt::hresult error) {
				if (error.value || !result) return self.fail(errorStatus(error));
				if (result.Error() != BluetoothError::Success) return self.fail(WinRtPeripheralSpec::Error(result.Error()));
				self._channel = result.Characteristic();
				if (!self._channel) return self.fail(Availability::Unavailable);
				self.installEvents();
			});
		});
	}

	void installEvents() {
		const auto post = poster();
		const auto deferrals = _deferrals;
		_advertChanged = _provider.AdvertisementStatusChanged([post](
				const GattServiceProvider &, const GattServiceProviderAdvertisementStatusChangedEventArgs &event) {
			post([event](Run &self) { self.advertStatus(event); });
		});
		_subscribersChanged = _channel.SubscribedClientsChanged([post](
				const GattLocalCharacteristic &, const Foundation::IInspectable &) {
			post([](Run &self) { self.refreshPeers(); });
		});
		_read = _channel.ReadRequested([post, deferrals](const GattLocalCharacteristic &, const GattReadRequestedEventArgs &event) {
			queueRequest(post, deferrals, event);
		});
		_write = _channel.WriteRequested([post, deferrals](const GattLocalCharacteristic &, const GattWriteRequestedEventArgs &event) {
			queueRequest(post, deferrals, event);
		});
		const auto provider = _provider;
		const auto advertising = WinRtPeripheralSpec::AdvertisingParameters();
		if (!active() || !checkRadio() || !active()) return;
		_publishRequested = true;
		provider.StartAdvertising(advertising);
		if (_stopped) ignoreNative([&] { provider.StopAdvertising(); });
	}

	void advertStatus(const GattServiceProviderAdvertisementStatusChangedEventArgs &event) {
		if (event.Error() != BluetoothError::Success) return fail(WinRtPeripheralSpec::Error(event.Error()));
		switch (event.Status()) {
		case GattServiceProviderAdvertisementStatus::Created:
			return;
		case GattServiceProviderAdvertisementStatus::Started:
			if (!std::exchange(_started, true)) {
				if (const auto advertised = _events.advertised) advertised();
				if (active()) refreshPeers();
			}
			return;
		default:
			fail(Availability::Unavailable);
		}
	}

	template <typename Args>
	static void queueRequest(Post post, const std::shared_ptr<AttDeferralGate> &gate, Args event) noexcept {
		Foundation::Deferral deferral{ nullptr };
		quint64 ticket = 0;
		try {
			const auto deadline = Clock::now() + kAttTimeout;
			deferral = event.GetDeferral();
			if (!deferral) return;
			const auto request = std::make_shared<DeferredReply>(std::move(deferral));
			ticket = gate->reserve([request](WriteAdmission decision) { request->complete(decision); });
			if (!ticket) return;
			const auto left = std::chrono::duration_cast<Foundation::TimeSpan>(deadline - Clock::now());
			if (left <= Foundation::TimeSpan::zero()) return gate->decide(ticket, WriteAdmission::Unavailable);
			request->arm(ThreadPoolTimer::CreateTimer([weak = std::weak_ptr(gate), ticket](const ThreadPoolTimer &) {
				if (const auto current = weak.lock()) current->decide(ticket, WriteAdmission::Unavailable);
			}, left));
			if (!post([event = std::move(event), ticket, request, deadline](Run &self) {
				self.obtainRequest(event, ticket, request, deadline);
			}, true)) {
				gate->decide(ticket, WriteAdmission::Unavailable);
			}
		} catch (...) {
			if (ticket) gate->decide(ticket, WriteAdmission::Unavailable);
			if (deferral) ignoreNative([&] { deferral.Complete(); });
		}
	}

	template <typename Args>
	void obtainRequest(const Args &event, quint64 ticket, const std::shared_ptr<DeferredReply> &held, Clock::time_point deadline) {
		if (!_started || Clock::now() >= deadline) return _deferrals->decide(ticket, WriteAdmission::Unavailable);
		try {
			SubscriptionId subscriber = 0;
			if constexpr (std::is_same_v<Args, GattWriteRequestedEventArgs>) {
				const auto session = event.Session();
				const auto device = keyOf(session);
				const auto found = _peers.find(device);
				if (found != _peers.end() && sameNativeObject(session, found->second->session)) {
					subscriber = found->second->id;
				}
			}
			if (!active() || !_started) return _deferrals->decide(ticket, WriteAdmission::Unavailable);
			const auto left = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - Clock::now()).count();
			if (left <= 0) return _deferrals->decide(ticket, WriteAdmission::Unavailable);
			using Request = decltype(event.GetRequestAsync().GetResults());
			await(event.GetRequestAsync(), int(left),
				[ticket, held, subscriber, deadline](Run &self, Request request, winrt::hresult error) {
					if (self.denied(error)) return;
					if (!request || Clock::now() >= deadline) {
						return self._deferrals->decide(ticket, WriteAdmission::Unavailable);
					}
					try {
						self.handleRequest(ticket, held, subscriber, request, deadline);
					} catch (const winrt::hresult_error &failure) {
						if (!self.denied(failure.code())) self._deferrals->decide(ticket, WriteAdmission::Unavailable);
					}
				});
		} catch (const winrt::hresult_error &error) {
			if (!denied(error.code())) _deferrals->decide(ticket, WriteAdmission::Unavailable);
		}
	}

	void handleRequest(quint64 ticket, const std::shared_ptr<DeferredReply> &held,
			SubscriptionId, const GattReadRequest &request, Clock::time_point deadline) {
		held->bind([request](WriteAdmission decision) {
			if (decision == WriteAdmission::Accepted) request.RespondWithValue(buffer({}));
			else request.RespondWithProtocolError(uint8_t(attError(decision)));
		});
		const auto verdict = request.Offset() ? WriteAdmission::InvalidOffset : WriteAdmission::Accepted;
		_deferrals->decide(ticket, Clock::now() < deadline ? verdict : WriteAdmission::Unavailable);
	}

	void handleRequest(quint64 ticket, const std::shared_ptr<DeferredReply> &held,
			SubscriptionId subscriber, const GattWriteRequest &request, Clock::time_point deadline) {
		const auto responds = request.Option() == GattWriteOption::WriteWithResponse;
		held->bind([request, responds](WriteAdmission decision) {
			if (!responds) return;
			if (decision == WriteAdmission::Accepted) request.Respond();
			else request.RespondWithProtocolError(uint8_t(attError(decision)));
		});
		if (!subscriber || !byId(subscriber)) return _deferrals->decide(ticket, WriteAdmission::NotSubscribed);
		if (request.Offset()) return _deferrals->decide(ticket, WriteAdmission::InvalidOffset);
		const auto data = request.Value();
		if (!data || data.Length() < kPacketMin || data.Length() > kPacketMax) {
			return _deferrals->decide(ticket, WriteAdmission::InvalidLength);
		}
		auto bytes = QByteArray(data.Length(), Qt::Uninitialized);
		auto first = reinterpret_cast<uint8_t *>(bytes.data());
		Streams::DataReader::FromBuffer(data).ReadBytes(winrt::array_view<uint8_t>(first, first + bytes.size()));
		if (!active() || !_started || !byId(subscriber) || Clock::now() >= deadline) {
			return _deferrals->decide(ticket, WriteAdmission::Unavailable);
		}
		const auto write = _events.write;
		if (!write) return _deferrals->decide(ticket, WriteAdmission::Unavailable);
		const auto reply = _deferrals->claim(ticket);
		if (!reply) return;
		auto decision = WriteAdmission::Unavailable;
		try {
			if (Clock::now() < deadline) decision = write(subscriber, 0, std::move(bytes));
		} catch (...) {
			reply(decision);
			throw;
		}
		reply(decision);
	}

	void refreshPeers() {
		const auto channel = _channel;
		if (!channel) return;
		const auto clients = channel.SubscribedClients();
		const auto count = std::min<uint32_t>(clients.Size(), kMaxSnapshot);
		std::vector<GattSubscribedClient> list;
		list.reserve(count);
		for (uint32_t i = 0; i != count; ++i) list.push_back(clients.GetAt(i));
		updatePeers(list);
	}

	void updatePeers(const std::vector<GattSubscribedClient> &list) {
		std::map<DeviceKey, std::unique_ptr<Peer>> next;
		for (const auto &client : list) {
			if (next.size() == kMaxPeers) break;
			if (!client) continue;
			const auto session = client.Session();
			const auto device = keyOf(session);
			if (!active()) return;
			if (device.empty() || next.contains(device)) continue;
			auto found = _peers.find(device);
			if (found != _peers.end() && sameNativeObject(found->second->client, client)
					&& sameNativeObject(found->second->session, session)) {
				next.insert(_peers.extract(found));
			} else {
				const auto id = ++_nextPeer;
				auto peer = std::make_unique<Peer>(id, client, session);
				peer->mtuChanged = client.MaxNotificationSizeChanged([post = poster(), id](
						const GattSubscribedClient &, const Foundation::IInspectable &) {
					post([id](Run &self) { if (self.byId(id)) self.publishPeers(); });
				});
				if (!active()) return;
				next.emplace(device, std::move(peer));
			}
		}
		auto removed = std::exchange(_peers, std::move(next));
		removed.clear();
		publishPeers();
	}

	Peer *byId(SubscriptionId id) {
		for (auto &[name, peer] : _peers) if (peer->id == id) return peer.get();
		return nullptr;
	}

	void publishPeers() {
		if (!active() || !_started) return;
		std::vector<std::pair<SubscriptionId, GattSubscribedClient>> snapshot;
		snapshot.reserve(_peers.size());
		for (const auto &[name, peer] : _peers) snapshot.emplace_back(peer->id, peer->client);
		QList<Subscriber> current;
		for (const auto &[id, client] : snapshot) {
			const auto maximum = std::min<int>(client.MaxNotificationSize(), kPacketMax);
			if (!active()) return;
			if (byId(id)) current.append(Subscriber{ id, maximum });
		}
		if (const auto subscriber = _events.subscribers) subscriber(std::move(current));
	}

	std::unique_ptr<QObject, void(*)(QObject *)> _target{ new QObject, [](QObject *target) { target->deleteLater(); } };
	std::shared_ptr<Inbox> _inbox = std::make_shared<Inbox>(_target.get());
	std::shared_ptr<AttDeferralGate> _deferrals = std::make_shared<AttDeferralGate>();
	PeripheralEvents _events;
	ChatBitchat::Active _additionallySupported;
	BluetoothAdapter _adapter{ nullptr };
	Radio _radio{ nullptr };
	GattServiceProvider _provider{ nullptr };
	GattLocalCharacteristic _channel{ nullptr };
	std::optional<winrt::event_token> _radioChanged, _advertChanged, _subscribersChanged, _read, _write;
	std::map<DeviceKey, std::unique_ptr<Peer>> _peers;
	std::map<quint64, Foundation::IAsyncInfo> _operations;
	SubscriptionId _nextPeer = 0;
	quint64 _nextOperation = 0;
	bool _publishRequested = false;
	bool _started = false;
	bool _stopped = false;
};

class NativePort final : public PeripheralPort {
public:
	explicit NativePort(ChatBitchat::Active additionallySupported)
	: _additionallySupported(std::move(additionallySupported)) {}

	~NativePort() override {
		stop();
		if (_balancedApartment) RoUninitialize();
	}

	Availability availability() const noexcept override { return Availability::Unknown; }

	void start(PeripheralEvents events) override {
		stop();
		if (!events.active || !events.active()) return;
		if (!_apartmentReady) {
			const auto result = RoInitialize(RO_INIT_SINGLETHREADED);
			if (FAILED(result) && result != RPC_E_CHANGED_MODE) {
				if (events.failed) events.failed(errorStatus(winrt::hresult{ static_cast<int32_t>(result) }));
				return;
			}
			_balancedApartment = SUCCEEDED(result);
			_apartmentReady = true;
		}
		const auto run = _run = std::make_shared<Run>(std::move(events), _additionallySupported);
		run->start();
	}

	void stop() noexcept override {
		if (const auto run = std::exchange(_run, {})) run->stop();
	}

	void notify(SubscriptionId id, QByteArray packet, ChatBitchat::Sent handedOff) override {
		if (const auto run = _run) run->notify(id, std::move(packet), std::move(handedOff));
		else if (handedOff) handedOff(false);
	}

private:
	ChatBitchat::Active _additionallySupported;
	std::shared_ptr<Run> _run;
	bool _apartmentReady = false;
	bool _balancedApartment = false;
};

} // namespace

std::unique_ptr<PeripheralPort> MakeWinRtPeripheralPort(ChatBitchat::Active additionallySupported) {
	return std::make_unique<NativePort>(std::move(additionallySupported));
}

} // namespace WinBitchat
