//! Friends sessions over iroh (ADR 0028 § 2; the owner's decision of 2026-12-05 replaced our own QUIC and TURN with
//! iroh): one iroh endpoint per helper run carries every IP path of protocol 3, LAN, direct Wi-Fi, Internet direct
//! (iroh's hole punching) and the relay, with QUIC multipath moving a connection between paths (Wi-Fi to cellular).
//!
//! iroh is only a pipe. A session runs over one bidirectional stream exactly as over TCP: the Noise session, frames,
//! lanes and the session race above do not change, and peers are authenticated by the Noise handshake. iroh's own
//! identity (an Ed25519 key per device, its `EndpointId`) is bound to the Friends identity above it: the helper sends
//! its endpoint id inside the authenticated session (STATUS) and closes a connection whose iroh peer is not the one
//! bound to the identity it authenticated as.
//!
//! Addresses come from our own lookups only (DNS-SD, STATUS, the host's signalling): the endpoint has no address
//! lookup service, so nothing is published to or asked of n0's DNS. A relay is ours (iroh-relay next to the Friends
//! host), given at run time; test builds may use n0's public relays (`SZFRIENDS_TEST_N0_RELAYS=1`), shipped ones never.
//!
//! iroh needs tokio: one small current-thread runtime runs on a thread of its own here (`szfriends-iroh`); every other
//! thread of the core stays on std threads and channels. What this crate hands out blocks the calling thread.

mod around;
pub mod cellular;
mod config;
mod congestion;
#[cfg(feature = "netsim")]
pub mod netsim;
mod select;
mod stream;
mod subnets;

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iroh::endpoint::{presets, BindOpts, ConnectOptions, Connection};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayConfig, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr};

pub use around::{
    failures as around_failures, forget_failures as forget_around_failures, going_around, settle as settle_around,
};
pub use around::{can_connect_around, connect_around, keep_relay_addresses, relay_around, relay_news, CAN_GO_AROUND};
pub use config::{IDLE_TIMEOUT, KEEP_ALIVE};
pub use stream::{beside_call, set_beside_call, QuicReader, QuicStream, QuicWriter, Via};
pub use subnets::on_local_network;

/// An iroh endpoint id: the device's iroh public key.
pub type EndpointId = [u8; 32];

/// The protocol a connection carries: a Friends session (protocol 3).
pub const ALPN: &[u8] = b"szf/3";
/// The first byte a dialler writes on the session's stream, which makes the stream known to its peer at once (a QUIC
/// stream reaches its peer only with its first bytes, and the side that speaks first in the session may be either).
const OPENING: u8 = 3;
/// A connection must finish its handshake and open its stream within this, or it is dropped.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(10);
/// Handshakes the endpoint runs at once; more are refused at once (the session's admission limits come after).
const PENDING_MAX: usize = 16;
/// How long a connection no claim takes waits for one while an online attempt still expects its friend's dial.
const CLAIM_WAIT: Duration = Duration::from_secs(2);

/// How the endpoint starts.
#[derive(Clone)]
pub struct Config {
    /// The device's iroh secret key (kept with the device's state, never shown).
    pub secret: [u8; 32],
    /// The UDP port to take on every interface, where it is free; 0 for any.
    pub port: u16,
    /// `port` or nothing: when it is taken the endpoint does not start (a Windows firewall admits that port alone, and
    /// another one would meet a prompt).
    pub fixed: bool,
    /// A test home on a loopback network: the endpoint takes 127.0.0.1 only, so no firewall is met.
    pub loopback: bool,
    /// Our relay server, when the host named one.
    pub relay: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("port", &self.port)
            .field("fixed", &self.fixed)
            .field("loopback", &self.loopback)
            .field("relay", &self.relay)
            .finish_non_exhaustive()
    }
}

/// What the endpoint does with each connection whose peer opened its stream: called on the runtime's thread, so it
/// must return at once (hand the stream to a channel).
pub type OnStream = Box<dyn Fn(QuicStream) + Send + Sync>;

struct Shared {
    handle: tokio::runtime::Handle,
    endpoint: Endpoint,
    accepting: tokio::task::JoinHandle<()>,
    port: u16,
}

static SHARED: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
/// The relay the host named last ([`set_relay`]), which an endpoint started later takes too.
static RELAYS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Without a connection to the relay for now, and when a connection was last wanted ([`rest`]).
static RESTING: AtomicBool = AtomicBool::new(false);
static WANTED: Mutex<Option<Instant>> = Mutex::new(None);
/// A connection may take this long to come up and be used.
const WANTED_FOR: Duration = Duration::from_secs(60);
static RUNTIME: Mutex<Option<tokio::runtime::Handle>> = Mutex::new(None);

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn runtime() -> io::Result<tokio::runtime::Handle> {
    let mut slot = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(handle) = slot.as_ref() {
        return Ok(handle.clone());
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let handle = runtime.handle().clone();
    std::thread::Builder::new()
        .name("szfriends-iroh".into())
        .spawn(move || runtime.block_on(std::future::pending::<()>()))?;
    *slot = Some(handle.clone());
    Ok(handle)
}

fn shared() -> io::Result<Arc<Shared>> {
    SHARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "iroh endpoint not started"))
}

/// A free UDP port on both address families, where `wanted` is taken.
fn free_port(wanted: u16, loopback: bool) -> u16 {
    if wanted != 0 {
        return wanted;
    }
    let ip = if loopback { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    std::net::UdpSocket::bind((ip, 0)).and_then(|s| s.local_addr()).map_or(0, |a| a.port())
}

/// Test builds may use n0's public relays instead of ours.
fn n0_relays() -> bool {
    cfg!(feature = "netsim") && std::env::var_os("SZFRIENDS_TEST_N0_RELAYS").is_some_and(|v| v == "1")
}

fn relay_mode() -> RelayMode {
    if n0_relays() {
        return RelayMode::Default;
    }
    if RESTING.load(Ordering::SeqCst) {
        return RelayMode::Custom(RelayMap::empty());
    }
    let urls = RELAYS.lock().unwrap_or_else(|e| e.into_inner());
    let urls: Vec<_> = urls.iter().filter_map(|url| url.parse::<RelayUrl>().ok()).collect();
    // Keep the transport even with no current URLs, for later signed updates.
    if urls.is_empty() {
        RelayMode::Custom(RelayMap::empty())
    } else {
        RelayMode::custom(urls)
    }
}

async fn bind(config: &Config, port: u16) -> io::Result<Endpoint> {
    iroh::szf::set_kept_relay_address(around::kept);
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&config.secret))
        .alpns(vec![ALPN.to_vec()])
        .transport_config(config::transport(false))
        .relay_mode(relay_mode())
        .clear_ip_transports();
    // Our relay is reached through our own proxy, which can dial it around this side's VPN (`around.rs`).
    if around::CAN_GO_AROUND && !config.loopback && !n0_relays() {
        builder = builder.proxy_url(around::proxy().await?);
    }
    // Every path of a connection carries its data at once (`select.rs`).
    builder = builder.path_selector(Arc::new(select::EveryPath));
    if config.loopback {
        subnets::set_bound(&[]);
        builder = builder.bind_addr((Ipv4Addr::LOCALHOST, port)).map_err(other)?;
    } else {
        // A Mac's other local networks each get a socket on the same port (`subnets.rs`), bound after these.
        let subnets = subnets::local();
        subnets::set_bound(&subnets);
        let port = if port == 0 && !subnets.is_empty() { free_port(0, false) } else { port };
        builder = builder.bind_addr((Ipv4Addr::UNSPECIFIED, port)).map_err(other)?;
        let v6 = BindOpts::default().set_is_required(false);
        builder = builder.bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), v6).map_err(other)?;
        for (ip, prefix) in subnets {
            let opts = BindOpts::default().set_prefix_len(prefix).set_is_default_route(false).set_is_required(false);
            builder = builder.bind_addr_with_opts((ip, port), opts).map_err(other)?;
        }
    }
    builder.bind().await.map_err(other)
}

/// Starts this run's endpoint (again, with a new configuration, if it ran): every connection whose peer opens its
/// stream goes to `on_stream`. Returns the UDP port it took.
pub fn start(config: Config, on_stream: OnStream) -> io::Result<u16> {
    stop();
    let handle = runtime()?;
    if let Some(url) = &config.relay {
        *RELAYS.lock().unwrap_or_else(|e| e.into_inner()) = vec![url.clone()];
    }
    let wanted = free_port(config.port, config.loopback);
    let endpoint = handle.block_on(async {
        match bind(&config, wanted).await {
            Err(_) if wanted != 0 && !config.fixed => bind(&config, 0).await,
            other => other,
        }
    })?;
    let port = endpoint.bound_sockets().first().map_or(wanted, SocketAddr::port);
    let accepting = handle.spawn(accept_loop(endpoint.clone(), Arc::new(on_stream), handle.clone()));
    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(Shared { handle, endpoint, accepting, port }));
    Ok(port)
}

/// Stops the endpoint: no more connections in or out; those open end.
pub fn stop() {
    let Some(shared) = SHARED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    shared.accepting.abort();
    let endpoint = shared.endpoint.clone();
    let _ = shared.handle.block_on(async move { tokio::time::timeout(Duration::from_secs(1), endpoint.close()).await });
}

/// Whether the endpoint runs.
pub fn running() -> bool {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// The running endpoint's id.
pub fn local_id() -> Option<EndpointId> {
    shared().ok().map(|s| *s.endpoint.id().as_bytes())
}

/// This device's endpoint id, derived from its secret key.
pub fn endpoint_id_of(secret: &[u8; 32]) -> EndpointId {
    *SecretKey::from_bytes(secret).public().as_bytes()
}

/// The UDP port the endpoint took (what DNS-SD entries say as `q=`).
pub fn port() -> Option<u16> {
    shared().ok().map(|s| s.port)
}

/// The addresses the endpoint can be reached at directly now (its sockets' interface addresses, and the public ones
/// a relay saw), for STATUS and the host's signalling.
pub fn direct_addresses() -> Vec<SocketAddr> {
    let Ok(shared) = shared() else { return Vec::new() };
    let addr = shared.endpoint.addr();
    addr.ip_addrs().copied().collect()
}

/// The relay the endpoint is reachable through now, when it has one.
pub fn home_relay() -> Option<String> {
    let shared = shared().ok()?;
    let addr = shared.endpoint.addr();
    let url = addr.relay_urls().next().map(|u| u.to_string());
    url
}

/// The relay the endpoint uses: its home relay once it reached one, else the one it was given (it is on its way).
pub fn relay() -> Option<String> {
    rest(false);
    home_relay().or_else(|| RELAYS.lock().unwrap_or_else(|e| e.into_inner()).first().cloned().filter(|_| running()))
}

/// Uses `relay` from now on (the host named a new one, or none).
pub fn set_relay(relay: Option<&str>) {
    set_relays(relay.as_slice());
}

/// Replace the complete signed relay map, including routes not currently selected as home.
pub fn set_relays(relays: &[&str]) {
    let previous = {
        let mut slot = RELAYS.lock().unwrap_or_else(|e| e.into_inner());
        let names: Vec<String> = relays.iter().map(|s| s.to_string()).collect();
        if *slot == names {
            return;
        }
        std::mem::replace(&mut *slot, names)
    };
    let old: Vec<_> = previous.iter().filter_map(|s| s.parse::<RelayUrl>().ok()).collect();
    let wanted: Vec<_> = relays.iter().filter_map(|s| s.parse::<RelayUrl>().ok()).collect();
    cellular::set_relays(old.clone(), wanted.clone());
    if RESTING.load(Ordering::SeqCst) {
        return;
    }
    let Ok(shared) = shared() else { return };
    let endpoint = shared.endpoint.clone();
    shared.handle.block_on(async move { apply_relays(&endpoint, old, wanted).await });
}

/// The relay connection costs a phone a packet every few seconds, and so do the questions about its own address that
/// come with it. At rest there is none; whoever wants a connection ([`relay`], every dial) has it back within a round
/// trip or two. `on` counts for nothing within a minute of that.
pub fn rest(on: bool) {
    if on {
        let wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
        if wanted.is_some_and(|at| at.elapsed() < WANTED_FOR) {
            return;
        }
    } else {
        *WANTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }
    if n0_relays() || RESTING.swap(on, Ordering::SeqCst) == on {
        return;
    }
    let Ok(shared) = shared() else { return };
    let endpoint = shared.endpoint.clone();
    shared.handle.spawn(async move {
        // What counts is what is wanted when this runs, not when it was asked.
        let urls = RELAYS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let urls: Vec<_> = urls.iter().filter_map(|s| s.parse::<RelayUrl>().ok()).collect();
        if urls.is_empty() {
            return;
        }
        if RESTING.load(Ordering::SeqCst) {
            apply_relays(&endpoint, urls, Vec::new()).await;
        } else {
            apply_relays(&endpoint, Vec::new(), urls).await;
        }
    });
}

pub(crate) async fn apply_relays(endpoint: &Endpoint, mut previous: Vec<RelayUrl>, wanted: Vec<RelayUrl>) {
    previous.extend(endpoint.addr().relay_urls().cloned());
    for url in previous.iter().filter(|u| !wanted.contains(u)) {
        endpoint.remove_relay(url).await;
    }
    for url in wanted {
        endpoint.insert_relay(url.clone(), Arc::new(RelayConfig::from(url))).await;
    }
    endpoint.network_change().await;
}

/// The physical interface the endpoint goes around this side's VPN on, by index (`None`: no VPN to go around, or one
/// that leaves no such interface; Apple platforms only), set at every status pass: the relay connection opens there
/// from now on, and again at once when going around starts or stops ([`udp_ports`] for the UDP sockets). Whether the
/// endpoint goes around now.
pub fn set_around_interface(index: Option<u32>) -> bool {
    around::set_interface(index);
    let around = around::going_around();
    let Ok(shared) = shared() else { return around };
    // A relay connection open on the other path reopens on this one (once: a reconnect resets what it says). One that
    // opened on this path by itself counts as that once, so the next change is not taken for one already made.
    let wanted = around::relay_going_around();
    if around::relay_around().is_some_and(|went| around::relay_reopen(wanted) && went != wanted) {
        // The relay connection reopens on the new path.
        let endpoint = shared.endpoint.clone();
        shared.handle.spawn(async move { endpoint.relays_moved().await });
    }
    around
}

/// The interface the endpoint's sockets go around this side's VPN on now (none for the short
/// time they go through it, `around.rs`).
pub fn around_index() -> Option<u32> {
    around::index().map(std::num::NonZeroU32::get)
}

/// The ports of the endpoint's UDP sockets, which the helper binds to [`around_index`] (`IP_BOUND_IF` needs a call
/// this crate does not make).
pub fn udp_ports() -> Vec<u16> {
    let Ok(shared) = shared() else { return Vec::new() };
    let mut ports: Vec<u16> = shared.endpoint.bound_sockets().iter().map(SocketAddr::port).collect();
    ports.extend(Some(TRIES_FROM.load(Ordering::SeqCst)).filter(|port| *port != 0));
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// The network changed (interfaces, default route): iroh probes its paths again at once, and abandons at once those
/// whose interface is gone, so their share of the data moves to the others. A test build's conditions may take a path
/// away while the interfaces stay (a dropped Wi-Fi): there the change is forced (a minor one: the sockets stay as they
/// are, since no interface changed), and the shaper says which paths went.
pub fn network_changed() {
    let Ok(shared) = shared() else { return };
    let endpoint = shared.endpoint.clone();
    #[cfg(feature = "netsim")]
    if netsim::enabled() {
        shared.handle.spawn(async move { endpoint.force_network_change(false).await });
        return;
    }
    shared.handle.spawn(async move { endpoint.network_change().await });
}

/// The endpoint's sockets were bound to another interface, or to none: its outside addresses are looked up anew at
/// once, which [`network_changed`] does not do, as no interface changed.
pub fn sockets_moved() {
    let Ok(shared) = shared() else { return };
    let endpoint = shared.endpoint.clone();
    shared.handle.spawn(async move { endpoint.sockets_moved().await });
}

/// The person does something, or what they sent stays without an answer: is the relay still there? One that says nothing
/// gets a second connection beside the first (iroh `szf.rs`, change 20). At rest there is none to ask.
pub fn ask_relays() {
    if !running() {
        return;
    }
    let Ok(shared) = shared() else { return };
    let endpoint = shared.endpoint.clone();
    shared.handle.spawn(async move { endpoint.ask_relays().await });
}

/// The port direct tries go out from while that is not the endpoint's own ([`try_elsewhere`]); 0 for none.
static TRIES_FROM: AtomicU16 = AtomicU16::new(0);

/// The direct tries so far failed and no direct Internet path is in use: the next ones go out from another port (iroh
/// `szf.rs`, change 15). Not on Windows, whose firewall may ask the person about each port an app opens.
pub fn try_elsewhere() {
    let Ok(shared) = shared() else { return };
    if cfg!(windows) {
        return;
    }
    let endpoint = shared.endpoint.clone();
    shared.handle.spawn(async move { TRIES_FROM.store(endpoint.try_elsewhere().await.unwrap_or(0), Ordering::SeqCst) });
}

/// A search for a friend ended without any connection, the relay's included: the next one goes out from another port
/// where nothing would break ([`try_elsewhere`]).
pub fn search_failed() {
    if around::note_search_failed() {
        try_elsewhere();
    }
}

/// Servers that answer what address a datagram came from (the Friends host's STUN ports): the endpoint asks them for its
/// outside address while the relay does not say it (iroh `szf.rs`, change 16).
pub fn set_outside_servers(servers: Vec<SocketAddr>) {
    iroh::szf::set_outside_servers(servers);
}

/// Whether something that takes the whole line moves between us and `peer`: the relay may then help a slow direct path
/// (iroh `szf.rs`, change 17).
pub fn set_moving(peer: &EndpointId, moving: bool) {
    if let Ok(id) = PublicKey::from_bytes(peer) {
        iroh::szf::set_moving(id, moving);
    }
}

/// Where a peer may be reached.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerAddr {
    pub id: EndpointId,
    pub direct: Vec<SocketAddr>,
    pub relay: Option<String>,
}

fn endpoint_addr(peer: &PeerAddr) -> io::Result<EndpointAddr> {
    let id = PublicKey::from_bytes(&peer.id).map_err(other)?;
    let mut addrs: Vec<TransportAddr> = Vec::new();
    for address in &peer.direct {
        addrs.push(TransportAddr::Ip(*address));
    }
    if let Some(url) = peer.relay.as_deref().and_then(|u| u.parse::<RelayUrl>().ok()) {
        addrs.push(TransportAddr::Relay(url));
    }
    Ok(EndpointAddr::from_parts(id, addrs))
}

/// Connects to `peer` and opens the session's stream, within `timeout`: iroh's handshake proves the peer holds
/// `peer.id`'s key.
pub fn connect(peer: &PeerAddr, timeout: Duration) -> io::Result<QuicStream> {
    if peer.relay.is_some() {
        rest(false);
    }
    let shared = shared()?;
    let addr = endpoint_addr(peer)?;
    let endpoint = shared.endpoint.clone();
    let handle = shared.handle.clone();
    shared.handle.block_on(async move {
        let opened = tokio::time::timeout(timeout, async {
            let options = ConnectOptions::new().with_transport_config(config::transport(false));
            let connection =
                endpoint.connect_with_opts(addr, ALPN, options).await.map_err(other)?.await.map_err(other)?;
            let (mut send, recv) = connection.open_bi().await.map_err(other)?;
            send.write_all(&[OPENING]).await.map_err(other)?;
            Ok::<_, io::Error>(QuicStream::new(handle, connection, send, recv))
        });
        opened.await.unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "no iroh connection in time")))
    })
}

/// How long a connection that stands on the relay alone waits for its direct path in [`connect_direct`].
const DIRECT_AFTER: Duration = Duration::from_millis(1500);

/// [`connect`] to the addresses a peer was known at, straight only: `None` of its relay is named, and a connection
/// that stands on the relay all the same (iroh remembers it) counts only once its direct path does. The session's
/// first bytes go with the stream's opening, so the peer knows this dial from the one its online attempt waits for. A
/// released computer does not, so the dial ends where it would break our online attempt with `device` ([`connecting`]).
pub fn connect_direct(
    device: &[u8; 32],
    id: EndpointId,
    direct: Vec<SocketAddr>,
    timeout: Duration,
) -> io::Result<QuicStream> {
    let shared = shared()?;
    let addr = endpoint_addr(&PeerAddr { id, direct, relay: None })?;
    let endpoint = shared.endpoint.clone();
    let handle = shared.handle.clone();
    let none = |why: &str| io::Error::new(io::ErrorKind::TimedOut, why.to_owned());
    let device = *device;
    shared.handle.block_on(async move {
        let opened = tokio::time::timeout(timeout, async {
            let options = ConnectOptions::new().with_transport_config(config::transport(false));
            let connection =
                endpoint.connect_with_opts(addr, ALPN, options).await.map_err(other)?.await.map_err(other)?;
            let until = Instant::now() + DIRECT_AFTER;
            while !matches!(stream::via_of(&connection), Some(Via::Direct(_))) {
                if Instant::now() >= until {
                    connection.close(iroh::endpoint::VarInt::from_u32(0), b"");
                    return Err(none("only the relay answers"));
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if connecting(&device) {
                connection.close(iroh::endpoint::VarInt::from_u32(0), b"");
                return Err(none("our online attempt connects"));
            }
            let (send, recv) = connection.open_bi().await.map_err(other)?;
            Ok::<_, io::Error>(QuicStream::new(handle, connection, send, recv).with_opening(OPENING))
        });
        opened.await.unwrap_or_else(|_| Err(none("no iroh connection in time")))
    })
}

/// What takes a connection from one peer instead of [`OnStream`] (the online side's attempt that expects it): called on
/// the runtime's thread, so it must return at once.
pub type Claim = Box<dyn FnMut(QuicStream) + Send>;

/// Each peer's claim, and whether that peer speaks first on the connection it waits for.
static CLAIMS: Mutex<Option<HashMap<EndpointId, (bool, Claim)>>> = Mutex::new(None);

struct Claims(std::sync::MutexGuard<'static, Option<HashMap<EndpointId, (bool, Claim)>>>);

impl Claims {
    /// The claim a connection from `id` belongs to: none for one whose peer spoke first where the claim's does not.
    fn get_mut(&mut self, id: &EndpointId, spoke: bool) -> Option<&mut Claim> {
        let (speaks, claim) = self.0.as_mut().and_then(|claims| claims.get_mut(id))?;
        (!spoke || *speaks).then_some(claim)
    }
}

fn claims() -> Claims {
    Claims(CLAIMS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// While iroh's relay alone carries the connection to `peer`, hole punch every `every` (`None`: iroh's own pace, a
/// minute): the route planner's pace for that friend, so a friend behind a NAT that never opens costs a phone nothing
/// once nobody is waiting on them.
pub fn set_holepunch_pace(peer: &EndpointId, every: Option<Duration>) {
    if let Ok(id) = PublicKey::from_bytes(peer) {
        iroh::szf::set_holepunch_pace(id, every);
    }
}

/// What a hole punching while the relay alone carries came to: its word, and how many addresses this side and the other
/// had. `hears` must return at once (iroh `szf.rs`, change 21).
pub fn on_holepunch(hears: fn(EndpointId, &'static str, Option<(usize, usize)>)) {
    use iroh::szf::Punch;
    static HEARS: std::sync::OnceLock<fn(EndpointId, &'static str, Option<(usize, usize)>)> = std::sync::OnceLock::new();
    let _ = HEARS.set(hears);
    iroh::szf::on_holepunch(|peer, punch| {
        let Some(hears) = HEARS.get() else { return };
        let (word, addresses) = match punch {
            Punch::Sent { ours, theirs } => ("sent", Some((ours, theirs))),
            Punch::NotEnoughAddresses => ("not-enough-addresses", None),
            Punch::TheirTurn => ("wrong-side", None),
            Punch::Other => ("other", None),
        };
        hears(*peer.as_bytes(), word, addresses);
    });
}

/// Connections from `peer` go to `claim` from now on (until [`release`]), not to the endpoint's [`OnStream`].
/// `speaks`: that peer starts the session's handshake on it. Otherwise one on which it speaks first is a dial of its
/// own, and goes to [`OnStream`].
pub fn claim(peer: EndpointId, speaks: bool, claim: Claim) {
    claims().0.get_or_insert_with(HashMap::new).insert(peer, (speaks, claim));
}

/// Online attempts that may serve and wait for their friend's answer (by attempt connection id, until when): a friend
/// that dials as soon as it answered can reach this endpoint before its answer comes through the host, so until the
/// claim is made a connection nobody claims waits for one a moment instead of going to [`OnStream`].
static EXPECTING: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);

/// Attempt `key` may claim a connection soon (at most `within` from now).
pub fn expect(key: u64, within: Duration) {
    rest(false);
    let mut expecting = EXPECTING.lock().unwrap_or_else(|e| e.into_inner());
    expecting.get_or_insert_with(HashMap::new).insert(key, Instant::now() + within);
}

/// Attempt `key` claimed (or gave up): it expects nothing more.
pub fn expected(key: u64) {
    if let Some(expecting) = EXPECTING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        expecting.remove(&key);
    }
}

fn expecting() -> bool {
    let mut expecting = EXPECTING.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    expecting.as_mut().is_some_and(|e| {
        e.retain(|_, until| *until > now);
        !e.is_empty()
    })
}

/// Online attempts another connection of ours would break, by attempt: the friend's device (its identity key), until when.
static CONNECTING: Mutex<Option<HashMap<u64, ([u8; 32], Instant)>>> = Mutex::new(None);

/// Whether online attempt `attempt` with `device` is such a one now, for so long at most, or no longer (`None`).
pub fn set_connecting(attempt: u64, device: Option<([u8; 32], Duration)>) {
    let mut connecting = CONNECTING.lock().unwrap_or_else(|e| e.into_inner());
    let connecting = connecting.get_or_insert_with(HashMap::new);
    match device {
        // Its time runs from the first word.
        Some((device, within)) => _ = connecting.entry(attempt).or_insert((device, Instant::now() + within)),
        None => _ = connecting.remove(&attempt),
    }
}

/// Whether an online attempt of ours is connecting with `device` and another connection of ours would break it (a
/// released computer's attempt toward this phone).
pub fn connecting(device: &[u8; 32]) -> bool {
    let connecting = CONNECTING.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    connecting.as_ref().is_some_and(|c| c.values().any(|(d, until)| d == device && *until > now))
}

/// Connections from `peer` go to the endpoint's [`OnStream`] again.
pub fn release(peer: &EndpointId) {
    if let Some(claims) = claims().0.as_mut() {
        claims.remove(peer);
    }
}

/// [`connect`] on a thread of its own: `done` hears the outcome there.
pub fn dial(peer: &PeerAddr, timeout: Duration, done: Box<dyn FnOnce(io::Result<QuicStream>) + Send>) {
    dial_after(peer, timeout, Duration::ZERO, done);
}

/// Give an already-running ICE handshake a head start without blocking discovery.
pub fn dial_after(
    peer: &PeerAddr,
    timeout: Duration,
    delay: Duration,
    done: Box<dyn FnOnce(io::Result<QuicStream>) + Send>,
) {
    let peer = peer.clone();
    std::thread::spawn(move || {
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        done(connect(&peer, timeout.saturating_sub(delay)))
    });
}

/// Dials `peer` once and lets the connection go as soon as it stands (or after `timeout`): the way to the peer opens
/// (this side's NAT lets its packets in) and iroh learns its addresses, without a session.
pub fn punch(peer: &PeerAddr, timeout: Duration) {
    if peer.relay.is_some() {
        rest(false);
    }
    let (Ok(shared), Ok(addr)) = (shared(), endpoint_addr(peer)) else { return };
    let endpoint = shared.endpoint.clone();
    shared.handle.spawn(async move {
        if let Ok(Ok(connection)) = tokio::time::timeout(timeout, endpoint.connect(addr, ALPN)).await {
            connection.close(iroh::endpoint::VarInt::from_u32(0), b"");
        }
    });
}

async fn accept_loop(endpoint: Endpoint, on_stream: Arc<OnStream>, handle: tokio::runtime::Handle) {
    let pending = Arc::new(AtomicUsize::new(0));
    while let Some(incoming) = endpoint.accept().await {
        if pending.load(Ordering::SeqCst) >= PENDING_MAX {
            incoming.refuse();
            continue;
        }
        pending.fetch_add(1, Ordering::SeqCst);
        let (pending, on_stream, handle) = (pending.clone(), on_stream.clone(), handle.clone());
        // A transport config of its own; each path picks its congestion controller (`congestion.rs`).
        let server = endpoint
            .create_server_config_builder(vec![ALPN.to_vec()])
            .set_transport_config(config::transport(false))
            .build();
        tokio::spawn(async move {
            let accepted = tokio::time::timeout(ACCEPT_TIMEOUT, async {
                let connection: Connection = incoming.accept_with(Arc::new(server)).ok()?.await.ok()?;
                let (send, mut recv) = connection.accept_bi().await.ok()?;
                let mut opening = [0u8; 1];
                recv.read_exact(&mut opening).await.ok().filter(|_| opening[0] == OPENING)?;
                // What came in the same packet (a dial to a known address: `connect_direct`), without waiting.
                let mut head = vec![0u8; 4096];
                let read = match tokio::time::timeout(Duration::ZERO, recv.read(&mut head)).await {
                    Ok(Ok(Some(n))) => n,
                    _ => 0,
                };
                head.truncate(read);
                Some(QuicStream::new(handle, connection, send, recv).with_head(head))
            });
            let accepted = accepted.await.ok().flatten();
            pending.fetch_sub(1, Ordering::SeqCst);
            let Some(stream) = accepted else { return };
            let (peer, until) = (stream.remote_id(), Instant::now() + CLAIM_WAIT);
            loop {
                if let Some(claim) = claims().get_mut(&peer, stream.peer_spoke()) {
                    claim(stream);
                    break;
                }
                if stream.peer_spoke() || !expecting() || Instant::now() >= until {
                    on_stream(stream);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
    }
}
