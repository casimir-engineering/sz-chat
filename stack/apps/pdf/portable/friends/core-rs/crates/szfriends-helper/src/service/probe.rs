//! Reachability probes: after every network change, and every second while this device has no Friends
//! host connection, three small checks on a thread of their own, one log line each, with the interface the packet
//! left by, the result and the time it took:
//! - `dns`: the Friends host's name looked up;
//! - `tcp`: a TCP connection to the host's port and the first byte it answers (a line of plain text to a TLS port
//!   gets an error page back: a round trip through every hop, with no TLS stack);
//! - `udp`: a QUIC packet of an unknown version to the iroh relay's address-discovery port, which any QUIC server
//!   answers with its version list: a UDP round trip.
//!
//! When the host answers while its connection is missing, the next try for that connection goes at once
//! (`Online::host_probed`).
//!
//! Only names, addresses, interfaces and times; nothing from a session.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// iroh-relay's QUIC address discovery port (ADR 0028 § 2).
const QAD_PORT: u16 = 7842;
const WAIT: Duration = Duration::from_secs(3);

static RUNNING: AtomicBool = AtomicBool::new(false);

/// What the probes reach: the Friends host (name, port) and the iroh relay's name.
#[derive(Clone, Debug, Default)]
pub(super) struct Targets {
    pub host: Option<(String, u16)>,
    pub relay: Option<String>,
}

/// `scheme://name[:port]/…` → (name, port), the port from the scheme when none is written.
fn authority(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?']).next()?;
    let default = match scheme {
        "wss" | "https" => 443,
        "ws" | "http" => 80,
        _ => return None,
    };
    if let Some(stripped) = authority.strip_prefix('[') {
        let (name, after) = stripped.split_once(']')?;
        let port = after.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default);
        return Some((name.to_owned(), port));
    }
    match authority.rsplit_once(':') {
        Some((name, port)) => Some((name.to_owned(), port.parse().ok()?)),
        None => Some((authority.to_owned(), default)),
    }
}

impl Targets {
    pub fn from_urls(host: Option<&str>, relay: Option<&str>) -> Self {
        Self { host: host.and_then(authority), relay: relay.and_then(authority).map(|(name, _)| name) }
    }
}

/// Starts one round of probes unless one is still running; `why` goes in each line.
/// `probed` is called with whether the host answered.
pub(super) fn start(targets: Targets, why: &'static str, probed: impl FnOnce(bool) + Send + 'static) {
    if targets.host.is_none() && targets.relay.is_none() {
        return;
    }
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().name("szfriends-probe".into()).spawn(move || {
        run(&targets, why, probed);
        RUNNING.store(false, Ordering::Release);
    });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::Release);
    }
}

fn ms(since: Instant) -> u128 {
    since.elapsed().as_millis()
}

/// The interface holding `local`, by name, or the address itself when none is found.
fn interface_of(local: IpAddr) -> String {
    if_addrs::get_if_addrs()
        .ok()
        .and_then(|list| list.into_iter().find(|i| i.ip() == local).map(|i| i.name))
        .unwrap_or_else(|| local.to_string())
}

fn lookup(name: &str, port: u16, why: &str) -> Option<SocketAddr> {
    let start = Instant::now();
    match (name, port).to_socket_addrs() {
        Ok(addresses) => {
            let addresses: Vec<SocketAddr> = addresses.collect();
            let shown: Vec<String> = addresses.iter().map(|a| a.ip().to_string()).collect();
            crate::log!("probe dns {name} ({why}): {} in {} ms", shown.join(" "), ms(start));
            // IPv4 first: a phone's VPN may hold IPv6 unreachable while IPv4 works.
            addresses.iter().find(|a| a.is_ipv4()).or(addresses.first()).copied()
        }
        Err(error) => {
            crate::log!("probe dns {name} ({why}): failed after {} ms: {}", ms(start), error.kind());
            None
        }
    }
}

/// Whether it answered.
fn tcp(address: SocketAddr, name: &str, why: &str) -> bool {
    let start = Instant::now();
    let mut stream = match TcpStream::connect_timeout(&address, WAIT) {
        Ok(stream) => stream,
        Err(error) => {
            crate::log!("probe tcp {name} {address} ({why}): no connection after {} ms: {}", ms(start), error.kind());
            return false;
        }
    };
    let connected = ms(start);
    let via = stream.local_addr().map(|a| interface_of(a.ip())).unwrap_or_default();
    let _ = stream.set_read_timeout(Some(WAIT));
    let _ = stream.write_all(b"HEAD / HTTP/1.0\r\n\r\n");
    let mut byte = [0u8; 1];
    let read = stream.read(&mut byte);
    match &read {
        Ok(n) if *n > 0 => {
            crate::log!("probe tcp {name} {address} via {via} ({why}): connected {connected} ms, answer {} ms", ms(start))
        }
        Ok(_) => crate::log!(
            "probe tcp {name} {address} via {via} ({why}): connected {connected} ms, closed with no answer at {} ms",
            ms(start)
        ),
        Err(error) => crate::log!(
            "probe tcp {name} {address} via {via} ({why}): connected {connected} ms, no answer after {} ms: {}",
            ms(start),
            error.kind()
        ),
    }
    matches!(read, Ok(n) if n > 0)
}

/// A QUIC long-header packet of a reserved version, padded to 1200 bytes: servers answer it with Version Negotiation.
fn quic_version_probe() -> Vec<u8> {
    let mut packet = vec![0xc0, 0x1a, 0x2a, 0x3a, 0x4a, 8];
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64);
    packet.extend_from_slice(&seed.to_be_bytes());
    packet.push(8);
    packet.extend_from_slice(&seed.rotate_left(17).to_be_bytes());
    packet.resize(1200, 0);
    packet
}

fn udp(address: SocketAddr, name: &str, why: &str) {
    let start = Instant::now();
    let bind: SocketAddr = if address.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().unwrap_or(address);
    let socket = match UdpSocket::bind(bind).and_then(|s| s.connect(address).map(|()| s)) {
        Ok(socket) => socket,
        Err(error) => {
            crate::log!("probe udp {name} {address} ({why}): no socket: {}", error.kind());
            return;
        }
    };
    let via = socket.local_addr().map(|a| interface_of(a.ip())).unwrap_or_default();
    let _ = socket.set_read_timeout(Some(Duration::from_millis(700)));
    let packet = quic_version_probe();
    let mut buffer = [0u8; 1500];
    // Three tries, 700 ms apart: one lost datagram is no verdict.
    for attempt in 1..=3 {
        if let Err(error) = socket.send(&packet) {
            crate::log!("probe udp {name} {address} via {via} ({why}): send failed: {}", error.kind());
            return;
        }
        if let Ok(n) = socket.recv(&mut buffer) {
            if n > 0 {
                crate::log!("probe udp {name} {address} via {via} ({why}): answer {} ms (try {attempt})", ms(start));
                return;
            }
        }
    }
    crate::log!("probe udp {name} {address} via {via} ({why}): no answer after {} ms (3 tries)", ms(start));
}

fn run(targets: &Targets, why: &str, probed: impl FnOnce(bool)) {
    if let Some((name, port)) = &targets.host {
        probed(lookup(name, *port, why).is_some_and(|address| tcp(address, name, why)));
    }
    if let Some(name) = &targets.relay {
        if let Some(address) = lookup(name, QAD_PORT, why) {
            udp(address, name, why);
        }
    }
}
