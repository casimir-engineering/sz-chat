//! Around this side's VPN (ADR 0027 rule 6; ADR 0011 § VPN and tunnels, Revised): while a VPN or TUN proxy holds the
//! route toward the Internet and the physical interface beneath it keeps a route of its own (the helper names it,
//! [`crate::set_around_interface`]), the endpoint's UDP sockets and its relay connection leave on that interface
//! (`IP_BOUND_IF` / `IPV6_BOUND_IF`, Apple platforms only), so direct paths, address discovery and the relay skip the
//! tunnel. Each goes through the VPN again after two failures around since the planner's inputs last changed: direct
//! Internet tries for the UDP sockets ([`note_failure`], [`failures`], [`forget_failures`]), relay connections for
//! the relay.
//!
//! iroh 1.6 has no hook on its sockets. Its relay connection (and the relay's HTTPS probes) go through a CONNECT proxy
//! of ours on 127.0.0.1 (iroh's `proxy_url`), which dials the relay from a bound socket, and only the relay. Its UDP
//! sockets ([`crate::udp_ports`]) are bound by the helper after the fact, again at each status pass (iroh rebinds them
//! on a network change; the option is read at every send).

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};

/// The interface to go around on, by index; 0 for none.
static INTERFACE: AtomicU32 = AtomicU32::new(0);
/// Direct Internet tries kept around that failed since going around last worked or was forgotten.
static FAILURES: AtomicU32 = AtomicU32::new(0);
/// Relay connections around that failed since one last worked or the failures were forgotten.
static RELAY_FAILURES: AtomicU32 = AtomicU32::new(0);
/// Failures around after which the path goes through the VPN (ADR 0027 rule 6): relay connections after two; direct
/// paths after one, since only a try on a session the relay already carries counts (the helper's `update_tracks`).
const FAILURES_MAX: u32 = 2;
pub const DIRECT_FAILURES_MAX: u32 = 1;
/// How the relay connection was opened last: 0 not yet, 1 around the VPN, 2 through it.
static RELAY_PATH: AtomicU8 = AtomicU8::new(0);
/// The same, as the helper's log last heard it.
static RELAY_TOLD: AtomicU8 = AtomicU8::new(0);
/// A TCP connection to the relay within this.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A CONNECT request's head is no longer than this.
const HEAD_MAX: usize = 4096;
/// The proxy's address, once it listens (one per run: the runtime outlives endpoints).
static PROXY: Mutex<Option<SocketAddr>> = Mutex::new(None);

/// Whether this platform can bind a socket to an interface without privileges.
pub const CAN_GO_AROUND: bool = cfg!(any(target_os = "macos", target_os = "ios"));

pub(crate) fn set_interface(index: Option<u32>) {
    INTERFACE.store(index.filter(|_| CAN_GO_AROUND).unwrap_or(0), Ordering::SeqCst);
}

/// Direct Internet tries kept around the VPN that failed since going around last worked or was forgotten.
pub fn failures() -> u32 {
    FAILURES.load(Ordering::SeqCst)
}

/// The planner's inputs changed (another network, or its rule 6 says around again): around is tried afresh. On
/// another network, the relay's failures go too.
pub fn forget_failures(network_moved: bool) {
    FAILURES.store(0, Ordering::SeqCst);
    if network_moved {
        RELAY_FAILURES.store(0, Ordering::SeqCst);
    }
}

/// A direct Internet try kept around the VPN did not connect (`false`), or one did.
pub fn note_try(connected: bool) {
    if connected {
        FAILURES.store(0, Ordering::SeqCst);
    } else if going_around() {
        FAILURES.fetch_add(1, Ordering::SeqCst);
    }
}

fn interface() -> Option<NonZeroU32> {
    NonZeroU32::new(INTERFACE.load(Ordering::SeqCst))
}

/// The interface the UDP sockets are bound to now: the physical one while going around, none once direct tries
/// around failed twice.
pub fn index() -> Option<NonZeroU32> {
    interface().filter(|_| failures() < DIRECT_FAILURES_MAX)
}

/// The interface a relay connection opens on now: the same, judged on relay connections' own failures.
fn relay_index() -> Option<NonZeroU32> {
    interface().filter(|_| RELAY_FAILURES.load(Ordering::SeqCst) < FAILURES_MAX)
}

/// Whether direct paths go around this side's VPN now.
pub fn going_around() -> bool {
    index().is_some()
}

/// Whether a relay connection opened now would go around this side's VPN.
pub(crate) fn relay_going_around() -> bool {
    relay_index().is_some()
}

/// The path a relay connection was last reopened for: 0 none, 1 around, 2 through.
static REOPENED_FOR: AtomicU8 = AtomicU8::new(0);

/// Whether the relay connection should reopen to go around (`true`) or through: once per change of path wanted.
pub(crate) fn relay_reopen(around: bool) -> bool {
    let wanted = if around { 1 } else { 2 };
    REOPENED_FOR.swap(wanted, Ordering::SeqCst) != wanted
}

/// Whether the relay connection went around this side's VPN when it last opened (`None`: none opened yet).
pub fn relay_around() -> Option<bool> {
    match RELAY_PATH.load(Ordering::SeqCst) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// How the relay connection opened, once per change, for the log.
pub fn relay_news() -> Option<bool> {
    let now = RELAY_PATH.load(Ordering::SeqCst);
    (RELAY_TOLD.swap(now, Ordering::SeqCst) != now).then(relay_around).flatten()
}

/// Only endpoints authorized by the signed list can use this proxy.
fn relay_allowed(host: &str, port: u16) -> bool {
    crate::RELAYS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|relay| {
        let Ok(url) = relay.parse::<url::Url>() else { return false };
        url.host_str().is_some_and(|h| h.trim_matches(['[', ']']).eq_ignore_ascii_case(host))
            && url.port_or_known_default() == Some(port)
    })
}

/// The proxy iroh's relay client goes through, started at the first call (on the runtime's thread).
pub(crate) async fn proxy() -> io::Result<url::Url> {
    let address = {
        let mut slot = PROXY.lock().unwrap_or_else(|e| e.into_inner());
        match *slot {
            Some(address) => address,
            None => {
                let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
                listener.set_nonblocking(true)?;
                let address = listener.local_addr()?;
                let listener = TcpListener::from_std(listener)?;
                tokio::spawn(async move {
                    while let Ok((client, _)) = listener.accept().await {
                        tokio::spawn(serve(client));
                    }
                });
                *slot = Some(address);
                address
            }
        }
    };
    format!("http://{address}").parse().map_err(|_| io::Error::other("proxy address"))
}

/// One CONNECT to the relay's host: dialled around the VPN while going around (through it when that fails), then the
/// bytes go both ways untouched (TLS runs end to end through it).
async fn serve(mut client: TcpStream) {
    let mut head = Vec::with_capacity(512);
    let mut piece = [0u8; 512];
    let end = loop {
        match client.read(&mut piece).await {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&piece[..n]),
        }
        if let Some(at) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if head.len() > HEAD_MAX {
            return;
        }
    };
    let line = String::from_utf8_lossy(&head[..head.iter().position(|b| *b == b'\r').unwrap_or(0)]).into_owned();
    let target = match line.split(' ').collect::<Vec<_>>()[..] {
        ["CONNECT", target, _] => target.to_owned(),
        _ => {
            let _ = client.write_all(b"HTTP/1.1 405 Method Not Allowed\r\ncontent-length: 0\r\n\r\n").await;
            return;
        }
    };
    let Some((host, port)) =
        target.rsplit_once(':').and_then(|(h, p)| Some((h.trim_matches(['[', ']']), p.parse::<u16>().ok()?)))
    else {
        return;
    };
    if !relay_allowed(host, port) {
        let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n").await;
        return;
    }
    let Some((mut upstream, around)) = dial(host, port).await else {
        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n").await;
        return;
    };
    RELAY_PATH.store(if around { 1 } else { 2 }, Ordering::SeqCst);
    if client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.is_err() {
        return;
    }
    if head.len() > end && upstream.write_all(&head[end..]).await.is_err() {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

/// The relay's host, dialled around the VPN while relay connections go around; through it when that failed (counted)
/// or cannot work (a TUN proxy's fake address). Whether it went around.
async fn dial(host: &str, port: u16) -> Option<(TcpStream, bool)> {
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await.ok()?.collect();
    if let Some(index) = relay_index() {
        let mut tried = false;
        for address in addresses.iter().filter(|a| !fake(a)) {
            tried = true;
            if let Ok(stream) = connect(*address, Some(index)).await {
                RELAY_FAILURES.store(0, Ordering::SeqCst);
                return Some((stream, true));
            }
        }
        if tried {
            RELAY_FAILURES.fetch_add(1, Ordering::SeqCst);
        }
    }
    for address in &addresses {
        if let Ok(stream) = connect(*address, None).await {
            return Some((stream, false));
        }
    }
    None
}

/// A TUN proxy's fake addresses (198.18.0.0/15) mean something only inside it.
fn fake(address: &SocketAddr) -> bool {
    matches!(address.ip(), IpAddr::V4(v4) if v4.octets()[0] == 198 && v4.octets()[1] & 0xfe == 18)
}

/// Whether [`connect_around`] has an interface to use.
pub fn can_connect_around() -> bool {
    #[cfg(feature = "netsim")]
    if test_around().is_some() {
        return true;
    }
    interface().is_some()
}

/// A test's own way around: every connection around goes to this address (`SZFRIENDS_TEST_AROUND`).
#[cfg(feature = "netsim")]
fn test_around() -> Option<SocketAddr> {
    std::env::var("SZFRIENDS_TEST_AROUND").ok()?.parse().ok()
}

/// A TCP connection on the physical interface beneath this side's VPN, for the Friends host. Blocks.
pub fn connect_around(address: SocketAddr, timeout: Duration) -> io::Result<std::net::TcpStream> {
    #[cfg(feature = "netsim")]
    if let Some(address) = test_around() {
        return std::net::TcpStream::connect_timeout(&address, timeout);
    }
    let index = interface().filter(|_| !fake(&address)).ok_or(io::ErrorKind::Unsupported)?;
    let socket = bound(address, Some(index))?;
    socket.connect_timeout(&address.into(), timeout)?;
    Ok(socket.into())
}

/// A TCP socket for `address`, on interface `index` where one is given.
fn bound(address: SocketAddr, index: Option<NonZeroU32>) -> io::Result<socket2::Socket> {
    let domain = if address.is_ipv6() { socket2::Domain::IPV6 } else { socket2::Domain::IPV4 };
    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    if index.is_some() {
        if address.is_ipv6() {
            socket.bind_device_by_index_v6(index)?;
        } else {
            socket.bind_device_by_index_v4(index)?;
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let _ = index;
    Ok(socket)
}

async fn connect(address: SocketAddr, index: Option<NonZeroU32>) -> io::Result<TcpStream> {
    let socket = bound(address, index)?;
    socket.set_nonblocking(true)?;
    let socket = TcpSocket::from_std_stream(std::net::TcpStream::from(socket));
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, socket.connect(address))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "relay connect"))??;
    stream.set_nodelay(true)?;
    Ok(stream)
}
