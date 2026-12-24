//! Nearby discovery on the desktops (ADR 0004, ADR 0015 § 9 and § 15): the adapters that find friends and let them
//! in. The decisions are `szfriends-core::nearby`'s and the service's (`service/nearby`); this is the I/O.
//!
//! One adapter per method, each reporting to the service's thread on its own ([`Event`]):
//!
//! - the LAN adapter ([`lan`]): a hidden TCP listener that moves to a fresh port every presence window, a public one
//!   during the person's 5 minutes, and a DNS-SD backend that registers both and browses for others:
//!   - Linux: `mdns-sd` ([`mdns`]), beside Avahi;
//!   - Windows: the system's DNS-SD API ([`windows_dnssd`]), so no socket of ours meets the firewall, and the
//!     listeners only when the firewall already admits them ([`firewall`]);
//!   - test homes: a directory of entries on loopback ([`registry`]), or on a Mac the system's Bonjour through
//!     `dns-sd -i lo0` ([`dns_sd_cli`]), which is how a Rust helper meets the Objective-C helper's test entries;
//!     either held back until a file is gone ([`hold`]), as Wi-Fi coming up;
//! - the Bluetooth adapter ([`bluetooth`]) over a radio: BlueZ on Linux (`bluez`, the `bluetooth` feature), the
//!   phone's own (installed by the app, [`platform`]), or a test home's test air ([`test_air`]); none on Windows (no
//!   LE L2CAP channels for apps there).
//!
//! Nothing here starts before the service asks (`activate`, or launch once the person was asked), so no prompt or
//! firewall dialog ever appears before Friends is opened.

pub mod around;
pub mod bluetooth;
pub mod cellular;
#[cfg(all(target_os = "linux", feature = "bluetooth"))]
pub mod bluez;
pub mod direct_wifi;
#[cfg(target_os = "macos")]
pub mod dns_sd_cli;
pub mod dnssd;
pub mod firewall;
pub mod hold;
pub mod lan;
pub mod listeners;
#[cfg(target_os = "linux")]
pub mod mdns;
pub mod netinfo;
pub mod platform;
pub mod platform_status;
pub mod quic;
pub mod radio;
pub mod registry;
pub mod stream;
pub mod test_air;
#[cfg(windows)]
pub mod windows_dnssd;

use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};

use szfriends_core::nearby::firewall::Inbound;
use szfriends_core::nearby::{AdapterState, Method, Permission, Sighting, Tag};
use szfriends_core::wire::RouteMethod;

/// A test network instead of the person's: a directory of entries on loopback (`$SZFRIENDS_TEST_LOOPBACK`, in a test
/// home only).
pub const ENV_TEST_NETWORK: &str = "SZFRIENDS_TEST_LOOPBACK";
/// A test service type for the system's DNS-SD on loopback (`$SZFRIENDS_TEST_SERVICE_TYPE`, in a test home only).
pub const ENV_TEST_SERVICE_TYPE: &str = "SZFRIENDS_TEST_SERVICE_TYPE";
/// A Mac's test home on this Mac's own Bonjour, AWDL and Bluetooth: "lan", "bluetooth" or both. The network only
/// under a test service type ([`ENV_TEST_SERVICE_TYPE`]), so no real Friends sees the entries.
pub const ENV_TEST_REAL_NEARBY: &str = "SZFRIENDS_TEST_REAL_NEARBY";
/// With [`ENV_TEST_REAL_NEARBY`] containing "lan" and no test service type: `1` puts the test home on the real service
/// type, so it meets a phone's test build (which has no test type). Device checks only: it also sees the person's own
/// helper's entries, which it must never be asked to dial.
#[cfg(target_os = "macos")]
pub const ENV_TEST_REAL_SERVICE_TYPE: &str = "SZFRIENDS_TEST_REAL_SERVICE_TYPE";
/// Whether a test home on the test network accepts connections (`$SZFRIENDS_TEST_INBOUND`): `blocked` never, as a
/// computer whose firewall admits nothing (`public`: as one on a public network with Friends' rule); `firewall` as this computer's firewall decides (Windows), still on loopback
/// only when it admits. Unset: on loopback. Read again before every hidden listener and every set-up.
pub const ENV_TEST_INBOUND: &str = "SZFRIENDS_TEST_INBOUND";

/// The binding a test home's test network listens with.
fn test_binding(state_dir: &Path) -> (lan::Binding, Inbound) {
    // A disposable test peer on a physical phone, explicitly opted in. Never in a shipping build.
    #[cfg(all(feature = "testing", target_os = "android"))]
    if std::env::var("SZFRIENDS_TEST_DEVICE_LISTEN").as_deref() == Ok("1") {
        return (lan::Binding::Network, Inbound::Open);
    }
    match std::env::var(ENV_TEST_INBOUND).as_deref() {
        Ok("blocked") => (lan::Binding::Nowhere, Inbound::NoRule),
        Ok("public") => (lan::Binding::Nowhere, Inbound::PublicNetwork),
        Ok("firewall") => match firewall::binding(state_dir) {
            (lan::Binding::Nowhere, why) => (lan::Binding::Nowhere, why),
            _ => (lan::Binding::Loopback, Inbound::Open),
        },
        _ => (lan::Binding::Loopback, Inbound::Open),
    }
}

/// What adapters tell the service, each on its own.
#[derive(Debug)]
pub enum Event {
    State(Method, AdapterState),
    /// What a DNS-SD backend found or lost, for the LAN adapter to read on the service's thread.
    Browse(dnssd::BrowseEvent),
    /// What a Bluetooth radio reported, for the Bluetooth adapter.
    Radio(bluetooth::RadioEvent),
    Sighted(Sighting),
    Lost(Method, String),
    /// An incoming connection; nothing is trusted before its handshake completes.
    Accepted {
        stream: stream::LinkStream,
        route: RouteMethod,
        public: bool,
        listener: String,
        address: Option<String>,
    },
    /// The connection a dial asked for, or why not.
    Dialed {
        dial: u64,
        stream: Option<stream::LinkStream>,
    },
}

/// Where adapter events go: the service's input, wrapped.
pub type Sink = Box<dyn Fn(Event) + Send + Sync>;

/// One discovery method (`SZFriendsDiscoveryAdapter`). Methods run on the service's thread and return at once; work
/// that waits runs on the adapter's own threads and reports through the sink.
/// How much a radio that costs power looks for others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Searching {
    #[default]
    Always,
    /// A short while every few minutes: two phones without any other connection still meet.
    NowAndThen,
    Never,
}

pub trait Adapter: Send {
    fn method(&self) -> Method;
    fn state(&self) -> AdapterState;
    /// What the platform says without prompting (ADR 0004 § Permissions at launch).
    fn permission(&self) -> Permission {
        Permission::Unknown
    }
    /// Starting is what may prompt or meet the firewall: only after `activate`, or at launch once asked.
    fn start(&mut self);
    fn stop(&mut self);
    /// What to advertise: our presence tag, exactly four callback slots, and whether the public entry is on. May be
    /// called before `start`. A new tag is a new window: the hidden entry moves to a fresh listener.
    fn advertise(&mut self, tag: Option<Tag>, slots: &[Tag], public: bool);
    /// Reads a browse result, returning what it means for the merger.
    fn browse_event(&mut self, event: dnssd::BrowseEvent) -> Vec<Event>;
    /// Reads a radio report, returning what it means for the merger and the service.
    fn radio_event(&mut self, event: bluetooth::RadioEvent) -> Vec<Event> {
        let _ = event;
        Vec::new()
    }
    /// Opens a stream to a sighted endpoint; the result arrives as [`Event::Dialed`] with this `dial`.
    fn dial(&mut self, endpoint: &str, dial: u64) -> bool;
    /// Prefer a fixed control stream if this adapter supports more than one transport.
    fn dial_for_calls(&mut self, endpoint: &str, dial: u64, _prefer_tcp: bool) -> bool {
        self.dial(endpoint, dial)
    }
    /// A dial to this endpoint got no stream: what was read about it may be out of date (a peer whose helper started
    /// again listens elsewhere now).
    fn dial_failed(&mut self, endpoint: &str) {
        let _ = endpoint;
    }
    /// Looks again now.
    fn refresh(&mut self) {}
    /// How much this adapter looks for others from now on; what it advertises stays.
    fn searching(&mut self, how: Searching) {
        let _ = how;
    }
    /// Our own devices changed (a computer joined the profile or left it): what each device nearby said about itself
    /// is read again now rather than when its cached read expires, since a new device's tags appear only then.
    fn reread(&mut self) {
        self.refresh();
    }
    /// Whether this computer accepts connections nearby (the Nearby page's line when it does not).
    fn listening(&self) -> bool {
        true
    }
    /// Why nobody nearby can connect, while not listening.
    fn inbound(&self) -> Inbound {
        if self.listening() {
            Inbound::Open
        } else {
            Inbound::NoRule
        }
    }
    /// Periodic work: listeners past their overlap close, a failed method sets itself up again.
    fn tick(&mut self) {}
}

/// The adapters this helper runs, by environment: a test home gets test networks only, never the person's network.
pub fn adapters(state_dir: &Path, test_home: bool, sink: std::sync::Arc<Sink>) -> Vec<Box<dyn Adapter>> {
    let env = |key: &str| std::env::var_os(key);
    let mut adapters: Vec<Box<dyn Adapter>> = Vec::new();
    // Friends protocol 3: the iroh endpoint, before any entry advertises its port. A test home takes 127.0.0.1 only,
    // unless it checks the real network.
    if quic::enabled(test_home) {
        let loopback = test_home && env(ENV_TEST_REAL_NEARBY).is_none();
        // A test build's network conditions act on the endpoint's datagrams from its first one.
        #[cfg(feature = "netsim")]
        crate::netsim::install();
        quic::start(state_dir, loopback, sink.clone());
    }
    if test_home {
        let quic = quic::enabled(true);
        if let Some(directory) = env(ENV_TEST_NETWORK).map(PathBuf::from).filter(|d| d.is_absolute() && d.is_dir()) {
            let backend = registry::Registry::new(directory);
            let state_dir = state_dir.to_path_buf();
            let lan = lan::LanAdapter::new(Box::new(backend), test_binding(&state_dir).0, sink.clone()).with_quic(quic);
            adapters.push(Box::new(lan.with_rebind(Box::new(move || test_binding(&state_dir)))));
        }
        #[cfg(target_os = "macos")]
        if let Ok(wanted) = std::env::var(ENV_TEST_REAL_NEARBY) {
            crate::macos::nearby::install(quic);
            let service_type = std::env::var(ENV_TEST_SERVICE_TYPE).ok();
            let service_type = service_type.filter(|t| szfriends_core::nearby::is_test_service_type(t)).or_else(|| {
                // A device check against a phone, which advertises only the real type: asked for by name.
                (std::env::var_os(ENV_TEST_REAL_SERVICE_TYPE).is_some_and(|v| v == "1"))
                    .then(|| szfriends_core::nearby::SERVICE_TYPE.to_string())
            });
            if let (true, Some(service_type), Some(discovery)) =
                (wanted.contains("lan"), service_type, platform::installed())
            {
                let backend = platform::PlatformDnsSd::new(discovery, &service_type, Some(sink.clone()));
                adapters.push(Box::new(lan::LanAdapter::new(Box::new(backend), lan::Binding::Platform, sink.clone())));
            }
            if let Some(radio) = platform::radio().filter(|_| wanted.contains("bluetooth")) {
                adapters.push(Box::new(bluetooth::BluetoothAdapter::new(radio, sink.clone())));
            }
        }
        #[cfg(target_os = "macos")]
        if let Ok(service_type) = std::env::var(ENV_TEST_SERVICE_TYPE) {
            if szfriends_core::nearby::is_test_service_type(&service_type) && adapters.is_empty() {
                let backend = dns_sd_cli::DnsSdCli::new(&service_type);
                let lan = lan::LanAdapter::new(Box::new(backend), lan::Binding::Loopback, sink.clone());
                adapters.push(Box::new(lan.with_quic(quic)));
            }
        }
        #[cfg(target_os = "linux")]
        if let Ok(service_type) = std::env::var(ENV_TEST_SERVICE_TYPE) {
            if szfriends_core::nearby::is_test_service_type(&service_type) && adapters.is_empty() {
                let backend = mdns::Mdns::new(&service_type, mdns::Interfaces::Loopback);
                let lan = lan::LanAdapter::new(Box::new(backend), lan::Binding::Loopback, sink.clone());
                adapters.push(Box::new(lan.with_quic(quic)));
            }
        }
        #[cfg(windows)]
        if let Ok(service_type) = std::env::var(ENV_TEST_SERVICE_TYPE) {
            if szfriends_core::nearby::is_test_service_type(&service_type) && adapters.is_empty() {
                let backend = windows_dnssd::WindowsDnsSd::new(&service_type);
                let lan = lan::LanAdapter::new(Box::new(backend), lan::Binding::Nowhere, sink.clone()).with_quic(quic);
                adapters.push(Box::new(lan.with_rebind(firewall::rebind(state_dir))));
            }
        }
        // Only network adapters so far: a hold file keeps each of them from starting until it is gone.
        if let Some(file) = env(hold::ENV_TEST_NETWORK_HOLD).map(PathBuf::from).filter(|f| f.is_absolute()) {
            adapters = adapters
                .into_iter()
                .map(|lan| Box::new(hold::Held::new(lan, file.clone(), sink.clone())) as Box<dyn Adapter>)
                .collect();
        }
        if let Some(directory) = env(test_air::ENV_TEST_BLUETOOTH).map(PathBuf::from).filter(|d| d.is_absolute()) {
            let radio = Box::new(test_air::TestAir::new(directory));
            adapters.push(Box::new(bluetooth::BluetoothAdapter::new(radio, sink.clone())));
        }
        return adapters;
    }
    let _ = (state_dir, &sink);
    // A Mac: Network.framework and CoreBluetooth, as an iPhone's app (`macos::nearby`).
    #[cfg(target_os = "macos")]
    crate::macos::nearby::install(quic::enabled(false));
    // Phones and Macs: the app's own DNS-SD (NsdManager, Apple's DNS-SD), installed by the app before the core starts.
    #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
    if let Some(discovery) = platform::installed() {
        let binding = if discovery.owns_connections() { lan::Binding::Platform } else { lan::Binding::Network };
        let backend = platform::PlatformDnsSd::new(discovery, szfriends_core::nearby::SERVICE_TYPE, Some(sink.clone()));
        adapters.push(Box::new(lan::LanAdapter::new(Box::new(backend), binding, sink.clone())));
    }
    // Phones and Macs: the app's own Bluetooth (CoreBluetooth, Android's BLE and L2CAP).
    #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
    if let Some(radio) = platform::radio() {
        adapters.push(Box::new(bluetooth::BluetoothAdapter::new(radio, sink.clone())));
    }
    #[cfg(target_os = "linux")]
    {
        let backend = mdns::Mdns::new(szfriends_core::nearby::SERVICE_TYPE, mdns::Interfaces::Network);
        adapters.push(Box::new(lan::LanAdapter::new(Box::new(backend), lan::Binding::Network, sink.clone())));
    }
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    adapters.push(Box::new(bluetooth::BluetoothAdapter::new(Box::new(bluez::BlueZ::new()), sink.clone())));
    #[cfg(windows)]
    {
        let backend = windows_dnssd::WindowsDnsSd::new(szfriends_core::nearby::SERVICE_TYPE);
        let lan = lan::LanAdapter::new(Box::new(backend), lan::Binding::Nowhere, sink.clone());
        adapters.push(Box::new(lan.with_rebind(firewall::rebind(state_dir))));
    }
    adapters
}

/// Connects to the first address that answers, within `timeout` each.
pub fn connect_any(addresses: &[SocketAddr], timeout: std::time::Duration) -> Option<TcpStream> {
    connect_first(addresses, timeout).ok()
}

/// As [`connect_any`], with the last address's error when none answers.
pub fn connect_first(addresses: &[SocketAddr], timeout: std::time::Duration) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no address");
    for address in addresses {
        // A test build's blocked route or dropped Wi-Fi (`crate::netsim`).
        #[cfg(feature = "netsim")]
        if let Err(error) = crate::netsim::dial(*address) {
            last = error;
            continue;
        }
        match TcpStream::connect_timeout(address, timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}
