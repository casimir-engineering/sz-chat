//! Around this side's VPN (ADR 0027 rule 6; ADR 0011 § VPN and tunnels, Revised): while a VPN or TUN proxy holds the
//! route toward the Internet and the physical interface beneath it keeps a route of its own (the helper names it,
//! [`crate::set_around_interface`]), the endpoint's UDP sockets and its relay connection leave on that interface
//! (`IP_BOUND_IF` / `IPV6_BOUND_IF`, Apple platforms only), so direct paths, address discovery and the relay skip the
//! tunnel. The UDP sockets go through the VPN again after direct Internet tries around failed since the planner's
//! inputs last changed ([`note_try`], [`failures`], [`forget_failures`]). A relay connection has both ways each time it
//! opens: the second starts a second after the first, and the relay's own answer decides ([`open`]).
//!
//! iroh 1.6 has no hook on its sockets. Its relay connection (and the relay's HTTPS probes) go through a CONNECT proxy
//! of ours on 127.0.0.1 (iroh's `proxy_url`), which dials the relay from a bound socket, and only the relay. Its UDP
//! sockets ([`crate::udp_ports`]) are bound by the helper after the fact, again at each status pass (iroh rebinds them
//! on a network change; the option is read at every send).

use std::collections::VecDeque;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::task::JoinSet;
use tokio::time::Instant;

/// The interface to go around on, by index; 0 for none.
static INTERFACE: AtomicU32 = AtomicU32::new(0);
/// Direct Internet tries kept around that failed since going around last worked or was forgotten.
static FAILURES: AtomicU32 = AtomicU32::new(0);
/// Relay connections that began around and were answered through the VPN, since one last worked around or the failures
/// were forgotten; and when the last one was.
static RELAY_FAILURES: AtomicU32 = AtomicU32::new(0);
static LAST_RELAY_FAILURE: Mutex<Option<Instant>> = Mutex::new(None);
/// After this, a relay connection that has to open begins around again, however often that failed.
const FAILURE_COUNTS_FOR: Duration = Duration::from_secs(60);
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
/// A way to the relay that said nothing for this long gets the next one beside it.
const NEXT_AFTER: Duration = Duration::from_secs(1);
/// All ways together have this long: iroh gives up on a relay connection then, and asks again.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// A relay connection that lasted this long was the relay's.
const PROVEN_AFTER: Duration = Duration::from_secs(10);
/// Addresses of one name that are tried.
const ADDRESSES_MAX: usize = 4;
/// The relays' last good addresses ([`keep_relay_addresses`]), and how many are kept.
static KEPT: Mutex<Option<PathBuf>> = Mutex::new(None);
const KEPT_MAX: usize = 8;
/// The first byte of a TLS handshake record.
const TLS_HANDSHAKE: u8 = 0x16;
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

/// The interface the relay connection belongs on now: the same, judged on relay connections' own failures.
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

/// One CONNECT to the relay's host: opened over the way the relay answers on ([`open`]), then the bytes go both ways
/// untouched (TLS runs end to end through it).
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
    // The relay's own answer decides which way it is reached, so what iroh says first is needed before any way is
    // tried.
    if client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.is_err() {
        return;
    }
    let opened = tokio::time::timeout(OPEN_TIMEOUT, async {
        let hello = first_words(&mut client, head[end..].to_vec()).await?;
        open(host, port, &hello).await
    });
    let Ok(Some(mut way)) = opened.await else { return };
    RELAY_PATH.store(if way.around { 1 } else { 2 }, Ordering::SeqCst);
    if client.write_all(&way.answer).await.is_err() {
        return;
    }
    let mut both = std::pin::pin!(tokio::io::copy_bidirectional(&mut client, &mut way.stream));
    // An address is worth keeping once iroh stayed with it: it ends a connection whose certificate is not the relay's.
    tokio::select! {
        _ = &mut both => return,
        () = tokio::time::sleep(PROVEN_AFTER) => keep(host, way.address),
    }
    let _ = both.await;
}

/// What iroh's client says first: its whole TLS hello, or what came first where the relay speaks no TLS (a test's).
async fn first_words(client: &mut TcpStream, mut said: Vec<u8>) -> Option<Vec<u8>> {
    let mut piece = [0u8; 2048];
    loop {
        let whole = match said[..] {
            [TLS_HANDSHAKE, _, _, high, low, ..] => said.len() >= 5 + usize::from(u16::from_be_bytes([high, low])),
            [TLS_HANDSHAKE, ..] | [] => false,
            _ => true,
        };
        if whole {
            return Some(said);
        }
        match client.read(&mut piece).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => said.extend_from_slice(&piece[..n]),
        }
    }
}

/// A way the relay answered on.
struct Way {
    stream: TcpStream,
    address: SocketAddr,
    around: bool,
    /// What the relay said first.
    answer: Vec<u8>,
}

/// The relay's host, over whichever way the relay itself answers `hello` on first. A VPN's app may accept every
/// connection itself, also while it leads nowhere, so a connection alone says nothing. The next way or address starts
/// when the one before failed, or said nothing for [`NEXT_AFTER`]: around the VPN and through it in turn for every
/// address ([`around_first`] says which begins), only the system's way where there is no VPN to go around.
async fn open(host: &str, port: u16, hello: &[u8]) -> Option<Way> {
    let hello: Arc<[u8]> = hello.into();
    let index = interface();
    let first = index.is_some() && around_first();
    let kept = kept(host).map(|ip| SocketAddr::new(ip, port));
    let mut waiting: VecDeque<(SocketAddr, bool)> = VecDeque::new();
    let mut tries: JoinSet<Option<Way>> = JoinSet::new();
    let mut lookup = std::pin::pin!(tokio::net::lookup_host((host, port)));
    let (mut looking, mut kept_waits, mut went_around) = (true, kept.is_some(), false);
    // When the next way starts; until an address is known, when the kept one is taken.
    let mut next = Instant::now() + NEXT_AFTER;
    loop {
        if !waiting.is_empty() && (tries.is_empty() || Instant::now() >= next) {
            if let Some((address, around)) = waiting.pop_front() {
                went_around |= around;
                tries.spawn(try_way(address, index.filter(|_| around), hello.clone()));
                next = Instant::now() + NEXT_AFTER;
            }
            continue;
        }
        if waiting.is_empty() && tries.is_empty() && !looking && !kept_waits {
            return None;
        }
        let mut found = Vec::new();
        tokio::select! {
            Some(ended) = tries.join_next(), if !tries.is_empty() => {
                if let Ok(Some(way)) = ended {
                    if way.around {
                        RELAY_FAILURES.store(0, Ordering::SeqCst);
                    } else if first && went_around {
                        note_relay_failure();
                    }
                    return Some(way);
                }
                next = Instant::now();
            }
            names = &mut lookup, if looking => {
                looking = false;
                found.extend(names.into_iter().flatten().take(ADDRESSES_MAX));
                // The kept address comes last: also a name that is found may lead nowhere (a TUN proxy's fake one).
                found.extend(kept.filter(|k| std::mem::take(&mut kept_waits) && !found.contains(k)));
            }
            () = tokio::time::sleep_until(next), if !waiting.is_empty() || kept_waits => {
                if waiting.is_empty() {
                    kept_waits = false;
                    found.extend(kept);
                }
            }
        }
        for address in found {
            for around in [first, !first] {
                if !around || (index.is_some() && !fake(&address)) {
                    waiting.push_back((address, around));
                }
            }
        }
    }
}

/// One way to the relay: a connection, `hello` on it, and the relay's answer.
async fn try_way(address: SocketAddr, index: Option<NonZeroU32>, hello: Arc<[u8]>) -> Option<Way> {
    let mut stream = connect(address, index).await.ok()?;
    stream.write_all(&hello).await.ok()?;
    let mut answer = vec![0; 4096];
    let n = stream.read(&mut answer).await.ok()?;
    answer.truncate(n);
    // A TLS hello is answered by one; whatever else comes back (an alert, a login page) is not the relay's.
    let theirs = *answer.first()?;
    (hello.first() != Some(&TLS_HANDSHAKE) || theirs == TLS_HANDSHAKE).then_some(Way {
        stream,
        address,
        around: index.is_some(),
        answer,
    })
}

/// Whether a relay connection opened now begins around the VPN: until that failed twice, and again once the last
/// failure is [`FAILURE_COUNTS_FOR`] old.
fn around_first() -> bool {
    relay_index().is_some()
        || LAST_RELAY_FAILURE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none_or(|at| at.elapsed() > FAILURE_COUNTS_FOR)
}

/// Around the VPN began and the relay answered through it.
fn note_relay_failure() {
    RELAY_FAILURES.fetch_add(1, Ordering::SeqCst);
    *LAST_RELAY_FAILURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

/// The file the relays' last good addresses are kept in, for when a name cannot be looked up.
pub fn keep_relay_addresses(file: PathBuf) {
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
}

fn kept_file() -> Option<PathBuf> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The address `host` was last reached at (one `host address` a line).
fn kept(host: &str) -> Option<IpAddr> {
    let text = std::fs::read_to_string(kept_file()?).ok()?;
    text.lines().filter_map(|l| l.split_once(' ')).find(|(h, _)| h.eq_ignore_ascii_case(host))?.1.trim().parse().ok()
}

fn keep(host: &str, address: SocketAddr) {
    if !public(&address) || kept(host) == Some(address.ip()) {
        return;
    }
    let Some(file) = kept_file() else { return };
    let before = std::fs::read_to_string(&file).unwrap_or_default();
    let others = before.lines().filter(|l| l.split_once(' ').is_some_and(|(h, _)| !h.eq_ignore_ascii_case(host)));
    let mut text = format!("{host} {}\n", address.ip());
    others.take(KEPT_MAX - 1).for_each(|l| text.extend([l, "\n"]));
    let _ = std::fs::write(file, text);
}

/// A TUN proxy's fake addresses (198.18.0.0/15) mean something only inside it.
fn fake(address: &SocketAddr) -> bool {
    matches!(address.ip(), IpAddr::V4(v4) if v4.octets()[0] == 198 && v4.octets()[1] & 0xfe == 18)
}

/// An address of the Internet's own: a VPN's app may hand out others for every name, IPv6 ones too.
fn public(address: &SocketAddr) -> bool {
    match address.ip().to_canonical() {
        IpAddr::V4(v4) => {
            // 100.64.0.0/10: a carrier's or an overlay network's own.
            let shared = v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64;
            !(fake(address) || shared || v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified())
        }
        IpAddr::V6(v6) => v6.segments()[0] & 0xe000 == 0x2000,
    }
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
