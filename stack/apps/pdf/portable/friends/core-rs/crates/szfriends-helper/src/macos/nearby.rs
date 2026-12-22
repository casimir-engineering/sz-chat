//! Nearby on a Mac (ADR 0028 § 1, stage 1b): the platform discovery and radio the core's LAN and Bluetooth adapters
//! run over (`nearby::platform`), as an iPhone's app installs them, over `szfriends-helper-sys::macos::nearby`.
//!
//! - Bonjour and peer-to-peer Wi-Fi (AWDL) through Network.framework: an `NWListener` per entry, an `NWBrowser`, an
//!   `NWConnection` per dial (the platform owns its TCP connections), since only those reach AWDL, and the glue
//!   follows the owner's rule itself (ADR 0021, 0022: AWDL only while this Mac is on no Wi-Fi network; LAN dials never
//!   over it).
//! - Friends protocol 3 (ADR 0028 § 2) from the core's own iroh endpoint: each entry advertises its port as
//!   `q=<port>`, and a device seen on the LAN whose endpoint id the core knows is dialled over iroh first and over the
//!   platform's TCP 300 ms later, the first connection carrying the session, as on the other desktops.
//! - The CoreBluetooth radio (bluetooth.m), its L2CAP channels crossing into the core as platform streams.
//! - This Mac's side of the direct Wi-Fi rule and of STATUS (status.m).

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use szfriends_core::nearby::txt::{admission_key, QUIC_KEY};
use szfriends_core::nearby::WifiStanding;
use szfriends_helper_sys::macos::nearby::{self as glue, kind, Report};

use super::radio::MacRadio;
use super::streams::StreamTable;
use crate::log;
use crate::nearby::bluetooth::Radio;
use crate::nearby::platform::{self, PlatformDiscovery, Reports};
use crate::nearby::platform_status::PlatformStatus;
use crate::nearby::quic;
use crate::nearby::radio::RadioReports;
use crate::nearby::stream::{LinkStream, PlatformStream};

/// How long resolving a peer's LAN addresses for an iroh dial may take before the platform's TCP dial goes alone.
const RESOLVE_TIMEOUT: Duration = Duration::from_millis(1500);
/// A raced dial gives up after this (the platform's own TCP dial answers within 10 s).
const DIAL_TIMEOUT: Duration = Duration::from_secs(12);

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

/// An instance the browser found: its QUIC port, and whether it was seen on the LAN (not only over AWDL).
#[derive(Clone, Copy, Debug)]
struct Found {
    quic: Option<u16>,
    on_lan: bool,
}

/// One side of a raced dial: whether it was QUIC, and its stream.
type RaceResult = (bool, Option<LinkStream>);

/// Everything the sink and the core's calls share.
#[derive(Default)]
pub(super) struct Shared {
    streams: Mutex<StreamTable>,
    reports: Mutex<Option<Reports>>,
    pub(super) radio: Mutex<Option<RadioReports>>,
    found: Mutex<HashMap<String, Found>>,
    /// Platform TCP dials an iroh race waits for: their result goes to the race, not the core.
    raced: Mutex<HashMap<u64, Sender<RaceResult>>>,
}

impl Shared {
    /// The glue's stream `id` as a platform stream: writes go out through the glue, the end as its close.
    pub(super) fn stream(&self, id: u64) -> PlatformStream {
        let (stream, sender) = PlatformStream::new(Box::new(move |bytes| match bytes {
            Some(bytes) => glue::stream_write(id, &bytes),
            None => glue::stream_close(id),
        }));
        lock(&self.streams).claim(id, sender);
        stream
    }

    // Only the two Network.framework TCP callbacks call this. The radio also
    // uses stream(), but must never be treated as a direct IP transport.
    fn network_stream(&self, id: u64, event: &Value) -> PlatformStream {
        let mut stream = self.stream(id);
        stream.direct_tcp = true;
        let port = event["port"].as_u64().and_then(|n| u16::try_from(n).ok()).unwrap_or(0);
        let scope = event["scope"].as_u64().and_then(|s| u32::try_from(s).ok()).unwrap_or(0);
        stream.peer_addr = event["ip"].as_str().and_then(|ip| match ip.parse::<IpAddr>().ok()? {
            IpAddr::V6(v6) if v6.is_unicast_link_local() && scope == 0 => None,
            IpAddr::V6(v6) if !v6.is_unspecified() && !v6.is_multicast() => {
                Some(SocketAddr::V6(SocketAddrV6::new(v6, port, 0, scope)))
            }
            IpAddr::V4(v4) if !v4.is_unspecified() && !v4.is_multicast() => Some(SocketAddr::new(v4.into(), port)),
            _ => None,
        });
        stream
    }

    fn reports(&self) -> Option<Reports> {
        lock(&self.reports).clone()
    }

    pub(super) fn radio(&self) -> Option<RadioReports> {
        lock(&self.radio).clone()
    }

    /// One report from the glue, on the glue's queue or thread.
    fn report(&self, report: Report<'_>) {
        let text = report.text.unwrap_or_default();
        let json = || serde_json::from_str::<Value>(text).unwrap_or_default();
        match report.kind {
            kind::STREAM_BYTES => lock(&self.streams).bytes(report.id, report.bytes),
            kind::STREAM_CLOSED => lock(&self.streams).closed(report.id),
            kind::LOG => log!("{text}"),
            kind::NET_READY
            | kind::NET_DENIED
            | kind::NET_FAILED
            | kind::NET_RADIO
            | kind::NET_FOUND
            | kind::NET_LOST
            | kind::NET_ACCEPTED
            | kind::NET_OPENED => self.network_report(report.kind, report.id, text, json()),
            _ => self.radio_report(report.kind, report.id, text, json()),
        }
    }

    fn network_report(&self, kind: i32, id: u64, text: &str, json: Value) {
        if kind == kind::NET_OPENED {
            let stream = json["stream"].as_u64().filter(|s| *s != 0).map(|s| self.network_stream(s, &json));
            if let Some(race) = lock(&self.raced).remove(&id) {
                if let Err(lost) = race.send((false, stream.map(LinkStream::Platform))) {
                    close(lost.0 .1);
                }
                return;
            }
            return match self.reports() {
                Some(reports) => reports.opened(id, stream),
                None => close(stream.map(LinkStream::Platform)),
            };
        }
        let Some(reports) = self.reports() else {
            if kind == kind::NET_ACCEPTED {
                let mut stream = self.stream(id);
                (stream.outgoing)(None);
            }
            return;
        };
        match kind {
            kind::NET_READY => reports.ready(),
            kind::NET_DENIED => reports.denied(),
            kind::NET_FAILED => reports.failed(text),
            kind::NET_RADIO => reports.radio(id == 1),
            kind::NET_FOUND => {
                let name = json["name"].as_str().unwrap_or_default().to_owned();
                let txt: Vec<(String, Vec<u8>)> = json["txt"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), hex_decode(pair[1].as_str()?)?)))
                    .collect();
                let peer_to_peer = json["p2p"].as_bool().unwrap_or(false);
                let quic = txt
                    .iter()
                    .find(|(key, _)| key == QUIC_KEY)
                    .and_then(|(_, value)| std::str::from_utf8(value).ok()?.parse::<u16>().ok())
                    .filter(|port| *port != 0);
                lock(&self.found).insert(name.clone(), Found { quic, on_lan: !peer_to_peer });
                reports.found_by_platform(&name, txt, peer_to_peer);
            }
            kind::NET_LOST => {
                lock(&self.found).remove(text);
                reports.lost(text);
            }
            kind::NET_ACCEPTED => {
                let stream = self.network_stream(id, &json);
                let scope = json["scope"].as_u64().and_then(|s| u32::try_from(s).ok()).unwrap_or(0);
                let address =
                    json["ip"].as_str().and_then(|ip| ip.parse::<IpAddr>().ok()).map(|ip| admission_key(ip, scope));
                let peer_to_peer = json["p2p"].as_bool().unwrap_or(false);
                reports.accepted(json["name"].as_str().unwrap_or_default(), stream, address, peer_to_peer);
            }
            _ => {}
        }
    }
}

/// Ends a stream nobody will use.
fn close(stream: Option<LinkStream>) {
    if let Some(LinkStream::Platform(mut stream)) = stream {
        (stream.outgoing)(None);
    }
    // Any other stream closes as it drops.
}

/// A resolved LAN address: "192.168.1.5", or "fe80::1%4" with its interface index.
fn parse_address(text: &str, port: u16) -> Option<SocketAddr> {
    match text.split_once('%') {
        Some((address, scope)) => {
            let address: Ipv6Addr = address.parse().ok()?;
            Some(SocketAddr::V6(SocketAddrV6::new(address, port, 0, scope.parse().ok()?)))
        }
        None => Some(SocketAddr::new(text.parse().ok()?, port)),
    }
}

/// Whether a connection's address is on peer-to-peer Wi-Fi: a link-local address on an AWDL interface.
pub fn is_peer_to_peer(from: &SocketAddr) -> bool {
    match from {
        SocketAddr::V6(v6) if v6.scope_id() != 0 => {
            glue::interface_name(v6.scope_id()).is_some_and(|name| name.starts_with("awdl") || name.starts_with("llw"))
        }
        _ => false,
    }
}

/// The Mac's DNS-SD, listeners and connections (see the module documentation).
struct MacDiscovery {
    shared: Arc<Shared>,
    quic: bool,
}

impl MacDiscovery {
    fn dial(&self, name: &str, dial: u64, prefer_tcp: bool) -> bool {
        let found = lock(&self.shared.found).get(name).copied();
        let peer = quic::expected(name).filter(|_| self.quic && quic::port().is_some());
        let (Some(found), Some(peer)) = (found.filter(|f| f.on_lan), peer) else {
            return glue::net_connect(name, dial);
        };
        let (shared, name) = (self.shared.clone(), name.to_owned());
        std::thread::Builder::new()
            .name("szfriends-dial".into())
            .spawn(move || Self::race(shared, name, dial, found.quic, peer, prefer_tcp))
            .is_ok()
    }

    /// Give the preferred transport a head start. A failed TCP dial still allows
    /// ordinary messaging over iroh; that stream cannot be used for calls.
    fn race(shared: Arc<Shared>, name: String, dial: u64, port: Option<u16>, peer: quic::book::Peer, prefer_tcp: bool) {
        let label = format!("lan dial #{dial}");
        let (results, arrived) = channel::<RaceResult>();
        let mut pending = 0;
        let mut tcp_started = false;
        let start_tcp = |pending: &mut usize| {
            lock(&shared.raced).insert(dial, results.clone());
            if glue::net_connect(&name, dial) {
                *pending += 1;
            } else {
                lock(&shared.raced).remove(&dial);
            }
        };
        if prefer_tcp {
            start_tcp(&mut pending);
            tcp_started = true;
            if pending > 0 {
                if let Ok((_, result)) = arrived.recv_timeout(quic::TCP_AFTER) {
                    if let Some(stream) = result {
                        if let Some(reports) = shared.reports() {
                            reports.opened_link(dial, Some(stream));
                        } else {
                            close(Some(stream));
                        }
                        return;
                    }
                    pending -= 1;
                }
            }
        }
        let ips: Vec<IpAddr> = match port {
            Some(port) => glue::net_resolve(&name, RESOLVE_TIMEOUT)
                .iter()
                .filter_map(|a| parse_address(a, port))
                .map(|a| a.ip())
                .collect(),
            None => Vec::new(),
        };
        let peer = quic::lan_peer(&peer, &ips, port);
        if !peer.direct.is_empty() {
            let (results, label) = (results.clone(), label.clone());
            let spawned = std::thread::Builder::new()
                .name("szfriends-dial-iroh".into())
                .spawn(move || {
                    let _ = results.send((true, quic::connect_quic(&peer, &label)));
                })
                .is_ok();
            pending += usize::from(spawned);
        }
        let started = Instant::now();
        if pending == 0 && !tcp_started {
            start_tcp(&mut pending);
            tcp_started = true;
        }
        let mut winner = None;
        while pending > 0 {
            let wait = if tcp_started {
                DIAL_TIMEOUT.saturating_sub(started.elapsed())
            } else {
                quic::TCP_AFTER.saturating_sub(started.elapsed())
            };
            match arrived.recv_timeout(wait) {
                Ok((_, Some(stream))) => {
                    winner = Some(stream);
                    pending -= 1;
                    break;
                }
                Ok((_, None)) => {
                    pending -= 1;
                    if !tcp_started {
                        start_tcp(&mut pending);
                        tcp_started = true;
                    }
                }
                Err(RecvTimeoutError::Timeout) if !tcp_started => {
                    start_tcp(&mut pending);
                    tcp_started = true;
                }
                Err(_) => break,
            }
        }
        lock(&shared.raced).remove(&dial);
        if pending > 0 {
            drain(arrived, pending);
        }
        if winner.is_none() {
            log!("{label}: neither iroh nor TCP connected");
        }
        if let Some(reports) = shared.reports() {
            reports.opened_link(dial, winner);
        } else {
            close(winner);
        }
    }
}

/// Closes the race's losers as they come in.
fn drain(arrived: Receiver<RaceResult>, pending: usize) {
    let _ = std::thread::Builder::new().name("szfriends-dial-drain".into()).spawn(move || {
        for _ in 0..pending {
            match arrived.recv_timeout(DIAL_TIMEOUT) {
                Ok((_, stream)) => close(stream),
                Err(_) => return,
            }
        }
    });
}

impl PlatformDiscovery for MacDiscovery {
    fn register(&self, service_type: &str, name: &str, _port: u16, txt: &[(String, String)]) -> io::Result<()> {
        let mut fields: Vec<(String, String)> = txt.iter().filter(|(key, _)| key != QUIC_KEY).cloned().collect();
        if let Some(port) = quic::port().filter(|_| self.quic) {
            fields.push((QUIC_KEY.to_owned(), port.to_string()));
        }
        match glue::net_register(service_type, name, &fields) {
            true => Ok(()),
            false => Err(io::Error::other("the entry could not be registered")),
        }
    }

    fn unregister(&self, name: &str) {
        glue::net_unregister(name);
    }

    fn browse(&self, service_type: &str, reports: Reports) -> io::Result<()> {
        *lock(&self.shared.reports) = Some(reports);
        glue::net_browse(service_type);
        Ok(())
    }

    fn stop(&self) {
        glue::net_stop();
        lock(&self.shared.found).clear();
        *lock(&self.shared.reports) = None;
    }

    fn owns_connections(&self) -> bool {
        true
    }

    fn withdraw(&self, name: &str) {
        glue::net_withdraw(name);
    }

    fn connect(&self, name: &str, dial: u64) -> bool {
        self.dial(name, dial, false)
    }

    fn connect_for_calls(&self, name: &str, dial: u64) -> bool {
        self.dial(name, dial, true)
    }

    fn wifi_standing(&self) -> Option<WifiStanding> {
        Some(WifiStanding { on_wifi: glue::net_on_wifi(), phone_on_mobile: false })
    }

    fn route_status(&self) -> Option<PlatformStatus> {
        let json = glue::local_status()?;
        PlatformStatus::from_json(&serde_json::from_str(&json).ok()?)
    }
}

/// Installs the Mac's discovery and radio for the core, once per process; `quic` whether this helper speaks protocol 3.
pub fn install(quic: bool) {
    static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
    let mut first = false;
    let shared = SHARED.get_or_init(|| {
        first = true;
        Arc::new(Shared::default())
    });
    if !first {
        return;
    }
    let sink = shared.clone();
    glue::set_sink(move |report| sink.report(report));
    platform::install(Arc::new(MacDiscovery { shared: shared.clone(), quic }));
    let shared = shared.clone();
    platform::install_radio(Box::new(move || -> Box<dyn Radio> { Box::new(MacRadio { shared: shared.clone() }) }));
}

#[cfg(test)]
mod tests;
