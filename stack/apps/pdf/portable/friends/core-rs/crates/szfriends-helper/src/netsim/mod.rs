//! Network conditions for test builds (feature `netsim`, never a default nor a release): a rate cap, delay, jitter,
//! loss or a block per route kind and direction, Wi-Fi taken away and given back, and on Android the phone's real
//! cellular network, all driven at run time from the Mac (`control.rs`, `tools/netsim`), so nobody touches a device's
//! settings to try a network. Every helper built with it says `netsim compiled in` in its log at start.
//!
//! Where each condition acts (core-rs/README.md § Network conditions):
//!
//! - iroh: on every datagram of the endpoint's direct paths (`szfriends-iroh`'s `netsim`, judged by [`quic::Conditions`]):
//!   loss drops datagrams, a rate queues them behind each other (a queue of about 100 ms, then tail drops), delay and
//!   jitter hold them; BBR, loss recovery and the idle timeout meet the real thing. A datagram's route kind is the one
//!   its peer's session runs on, or before that a guess from the address (`kind_of_address`).
//! - TCP, a platform's streams (Bluetooth, a Mac's or a phone's own connections) and data channels: at the session's
//!   link (`service/link_netsim.rs`): the rate paces bytes, delay and jitter hold them (in order); loss means nothing
//!   on a reliable stream and is not applied there.
//! - A blocked kind: dials over it fail, a new link of that kind is refused, links of that kind stall, and after the
//!   block's close time (30 s by default, the QUIC idle timeout) they end as a lost route does.
//! - `drop-wifi`: LAN and direct Wi-Fi are gone: their links end at once, their dials and datagrams fail, the local
//!   STATUS says no Wi-Fi and carries no network hashes ([`mask_status`]), and the service hears a network change as
//!   from the system. `restore-wifi` gives it all back with another network change.
//! - `leave-wifi`: off every Wi-Fi network with the radio on. The LAN goes as with `drop-wifi`, direct Wi-Fi stays,
//!   and the owner's direct Wi-Fi rule reads this device as off Wi-Fi (`service/direct_wifi.rs`), so two devices that
//!   both left meet over direct Wi-Fi. `rejoin-wifi` reverses it.

pub mod command;
pub mod control;
#[cfg(feature = "quic")]
mod quic;

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use szfriends_core::wire::RouteMethod;

use crate::nearby::platform_status::PlatformStatus;

/// A route kind, as the planner names routes (and `SZFRIENDS_TEST_ROUTE_RATES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Lan,
    P2pWifi,
    Internet,
    Relay,
    Bluetooth,
}

pub const KINDS: [Kind; 5] = [Kind::Lan, Kind::P2pWifi, Kind::Internet, Kind::Relay, Kind::Bluetooth];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::P2pWifi => "p2p_wifi",
            Self::Internet => "internet",
            Self::Relay => "relay",
            Self::Bluetooth => "bluetooth",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "lan" => Self::Lan,
            "p2p_wifi" | "p2p" => Self::P2pWifi,
            "internet" => Self::Internet,
            "relay" => Self::Relay,
            "bluetooth" | "bt" => Self::Bluetooth,
            _ => return None,
        })
    }

    pub fn of_route(route: RouteMethod) -> Option<Self> {
        Some(match route {
            RouteMethod::Lan => Self::Lan,
            RouteMethod::PeerToPeerWifi => Self::P2pWifi,
            RouteMethod::Internet => Self::Internet,
            RouteMethod::Relay => Self::Relay,
            RouteMethod::Bluetooth => Self::Bluetooth,
            RouteMethod::None => return None,
        })
    }

    fn index(self) -> usize {
        self as usize
    }

    /// The kinds that need this device's Wi-Fi.
    fn on_wifi(self) -> bool {
        matches!(self, Self::Lan | Self::P2pWifi)
    }
}

/// Up is what this device sends, down what it receives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
}

/// One kind's conditions in one direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Bytes per second.
    pub rate: Option<f64>,
    pub delay: Duration,
    pub jitter: Duration,
    /// 0 to 1.
    pub loss: f64,
}

impl Shape {
    pub const CLEAR: Self = Self { rate: None, delay: Duration::ZERO, jitter: Duration::ZERO, loss: 0.0 };

    fn is_clear(&self) -> bool {
        *self == Self::CLEAR
    }
}

/// Whether a kind carries anything now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Open,
    /// Blocked: bytes wait, until the block lifts or its close time ends the link.
    Blocked,
    /// Gone with Wi-Fi: links end at once.
    Down,
}

#[derive(Debug)]
pub(crate) struct Conditions {
    pub shapes: [[Shape; 2]; 5],
    pub blocked: [Option<u64>; 5],
    pub wifi_dropped: bool,
    /// Off every Wi-Fi network with the radio on (`leave-wifi`): the LAN is gone, direct Wi-Fi is not, and the
    /// owner's direct Wi-Fi rule reads this device as off Wi-Fi.
    pub wifi_left: bool,
    pub cellular: bool,
    /// The local STATUS says a VPN keeps this app off the LAN (`vpn-lan`), as a phone's platform says of a VPN that
    /// takes the LAN into its tunnel.
    pub vpn_lan: bool,
    /// The local STATUS names another LAN than this device's (`lan-elsewhere`): every peer address reads as off it.
    pub lan_elsewhere: bool,
    /// Counts every block, so a block's close timer knows it is still the same block.
    pub blocks: u64,
}

pub(crate) static CONDITIONS: RwLock<Conditions> = RwLock::new(Conditions {
    shapes: [[Shape::CLEAR; 2]; 5],
    blocked: [None; 5],
    wifi_dropped: false,
    wifi_left: false,
    cellular: false,
    vpn_lan: false,
    lan_elsewhere: false,
    blocks: 0,
});

/// Whether any condition is set: the fast path of every link and datagram when none is.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Bytes carried per kind and direction since the start (what `status` reports, to read rates from).
static CARRIED: [[AtomicU64; 2]; 5] = [const { [const { AtomicU64::new(0) }; 2] }; 5];

/// A kind's queue in one direction: when it is free again, and when its last datagram or piece is due.
#[derive(Clone, Copy)]
struct Queue {
    free_at: Instant,
    last_due: Instant,
}

static QUEUES: Mutex<Option<[[Queue; 2]; 5]>> = Mutex::new(None);

pub(crate) fn conditions() -> std::sync::RwLockReadGuard<'static, Conditions> {
    CONDITIONS.read().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn update(change: impl FnOnce(&mut Conditions)) {
    let mut conditions = CONDITIONS.write().unwrap_or_else(|e| e.into_inner());
    change(&mut conditions);
    let active = conditions.wifi_dropped
        || conditions.wifi_left
        || conditions.blocked.iter().any(Option::is_some)
        || conditions.shapes.iter().flatten().any(|s| !s.is_clear());
    ACTIVE.store(active, Ordering::SeqCst);
}

/// Whether `lan-elsewhere` is on: every peer address, loopback included, reads as off this side's LAN
/// (`service/routes/local.rs`), as on two devices whose LAN does not reach each other.
pub fn lan_elsewhere() -> bool {
    conditions().lan_elsewhere
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub fn gate(kind: Kind) -> Gate {
    if !active() {
        return Gate::Open;
    }
    let conditions = conditions();
    if (conditions.wifi_dropped && kind.on_wifi()) || (conditions.wifi_left && kind == Kind::Lan) {
        Gate::Down
    } else if conditions.blocked[kind.index()].is_some() {
        Gate::Blocked
    } else {
        Gate::Open
    }
}

pub fn shape(kind: Kind, dir: Dir) -> Shape {
    if !active() {
        return Shape::CLEAR;
    }
    conditions().shapes[kind.index()][dir as usize]
}

pub(crate) fn count(kind: Kind, dir: Dir, bytes: usize) {
    CARRIED[kind.index()][dir as usize].fetch_add(bytes as u64, Ordering::Relaxed);
}

pub(crate) fn carried(kind: Kind, dir: Dir) -> u64 {
    CARRIED[kind.index()][dir as usize].load(Ordering::Relaxed)
}

/// A random number in [0, 1): xorshift64*, seeded from the clock; loss and jitter need nothing better.
fn random() -> f64 {
    static STATE: AtomicU64 = AtomicU64::new(0);
    let mut x = STATE.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    }
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    STATE.store(x, Ordering::Relaxed);
    (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
}

/// The delay one datagram or piece meets: the delay, plus or minus up to the jitter.
fn delay_of(shape: &Shape) -> Duration {
    if shape.jitter.is_zero() {
        return shape.delay;
    }
    let offset = shape.jitter.as_secs_f64() * (2.0 * random() - 1.0);
    Duration::from_secs_f64((shape.delay.as_secs_f64() + offset).max(0.0))
}

/// How long a rate's queue may grow before it drops: about 100 ms, and never fewer than 24 full datagrams.
fn queue_limit(rate: f64) -> Duration {
    Duration::from_millis(100).max(Duration::from_secs_f64(24.0 * 1500.0 / rate))
}

/// When `bytes` sent or received now on `kind` are due, through its queue (`None`: the queue is full, drop them;
/// `drop_when_full` only for datagrams, a stream waits instead), in order with what went before.
fn schedule(kind: Kind, dir: Dir, bytes: usize, shape: &Shape, drop_when_full: bool) -> Option<Instant> {
    let now = Instant::now();
    let mut queues = QUEUES.lock().unwrap_or_else(|e| e.into_inner());
    let queues = queues.get_or_insert([[Queue { free_at: now, last_due: now }; 2]; 5]);
    let queue = &mut queues[kind.index()][dir as usize];
    let mut at = now;
    if let Some(rate) = shape.rate {
        let start = queue.free_at.max(now);
        if drop_when_full && start.duration_since(now) > queue_limit(rate) {
            return None;
        }
        queue.free_at = start + Duration::from_secs_f64(bytes as f64 / rate);
        at = queue.free_at;
    }
    at = (at + delay_of(shape)).max(queue.last_due);
    queue.last_due = at;
    Some(at)
}

/// One datagram of `bytes` on `kind`: through, dropped, or held until an instant.
pub fn datagram(kind: Kind, dir: Dir, bytes: usize) -> Verdict {
    if gate(kind) != Gate::Open {
        return Verdict::Drop;
    }
    let shape = shape(kind, dir);
    if shape.loss > 0.0 && random() < shape.loss {
        return Verdict::Drop;
    }
    if shape.rate.is_none() && shape.delay.is_zero() && shape.jitter.is_zero() {
        count(kind, dir, bytes);
        return Verdict::Pass;
    }
    match schedule(kind, dir, bytes, &shape, true) {
        None => Verdict::Drop,
        Some(at) => {
            count(kind, dir, bytes);
            if at <= Instant::now() {
                Verdict::Pass
            } else {
                Verdict::At(at)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Drop,
    At(Instant),
}

/// For a stream's piece of `bytes`: when its rate has carried it (the caller waits until then), and when it arrives
/// (after the delay, in order).
pub(crate) fn pace(kind: Kind, dir: Dir, bytes: usize) -> (Instant, Instant) {
    let shape = shape(kind, dir);
    let carried = match shape.rate {
        None => Instant::now(),
        Some(_) => schedule(kind, dir, bytes, &Shape { delay: Duration::ZERO, jitter: Duration::ZERO, ..shape }, false)
            .unwrap_or_else(Instant::now),
    };
    count(kind, dir, bytes);
    (carried, carried + delay_of(&shape))
}

/// This device's own IPv6 /64 as the platform last said it (0: none), so a peer's global address in it is the LAN.
static LAN6: AtomicU64 = AtomicU64::new(0);

/// The route kind of a datagram's or a dial's peer, from its address (an iroh connection runs on every path at once,
/// so each datagram is judged by its own): Android's Wi-Fi Direct group (192.168.49.0/24) is direct Wi-Fi; loopback,
/// private, link-local and unique-local addresses are the LAN (an AWDL peer's fe80:: address too), and so is a global
/// IPv6 address in this device's own /64; anything else is the Internet.
///
/// While `lan-elsewhere` is on, what would be the LAN is the Internet: two test homes on one computer then play two
/// networks that punch through to each other.
pub fn kind_of_address(address: SocketAddr) -> Kind {
    match kind_here(address) {
        Kind::Lan if lan_elsewhere() => Kind::Internet,
        kind => kind,
    }
}

fn kind_here(address: SocketAddr) -> Kind {
    match address.ip().to_canonical() {
        IpAddr::V4(v4) if v4.octets()[..3] == [192, 168, 49] => Kind::P2pWifi,
        IpAddr::V4(v4) if v4.is_loopback() || v4.is_private() || v4.is_link_local() => Kind::Lan,
        IpAddr::V6(v6)
            if v6.is_loopback() || v6.segments()[0] & 0xffc0 == 0xfe80 || v6.segments()[0] & 0xfe00 == 0xfc00 =>
        {
            Kind::Lan
        }
        IpAddr::V6(v6) if prefix_of(v6) == LAN6.load(Ordering::Relaxed) && prefix_of(v6) != 0 => Kind::Lan,
        _ => Kind::Internet,
    }
}

fn prefix_of(v6: std::net::Ipv6Addr) -> u64 {
    u64::from_be_bytes(v6.octets()[..8].try_into().unwrap_or_default())
}

/// A dial to `address` over the network (TCP on LAN or direct Wi-Fi): refused while its kind is blocked or gone.
pub fn dial(address: SocketAddr) -> std::io::Result<()> {
    match gate(kind_of_address(address)) {
        Gate::Open => Ok(()),
        _ => Err(std::io::Error::new(std::io::ErrorKind::NetworkUnreachable, "netsim: route blocked")),
    }
}

/// What the local STATUS reads while Wi-Fi is dropped: no Wi-Fi, no network facts unless a cable still carries
/// them, and no validated Internet unless a cable or cellular does.
pub fn mask_status(mut status: PlatformStatus) -> PlatformStatus {
    if let Some(lan6) = status.network.lan6 {
        LAN6.store(u64::from_be_bytes(lan6), Ordering::Relaxed);
    }
    let (off_wifi, vpn_lan, lan_elsewhere) = {
        let c = conditions();
        (c.wifi_dropped || c.wifi_left, c.vpn_lan, c.lan_elsewhere)
    };
    if vpn_lan {
        use szfriends_core::wire::status::{vpn_flag, Vpn, VpnKind};
        let vpn = status.vpn.unwrap_or(Vpn { kind: VpnKind::Full, flags: 0 });
        let kind = if vpn.kind == VpnKind::None { VpnKind::Full } else { vpn.kind };
        status.vpn = Some(Vpn { kind, flags: (vpn.flags | vpn_flag::LAN_BLOCKED) & !vpn_flag::EXCLUDED });
    }
    if lan_elsewhere {
        status.network.lan4 = Some(([10, 213, 77, 0], 24, [10, 213, 77, 1]));
        status.network.lan6 = None;
    }
    if !off_wifi {
        return status;
    }
    let ethernet = status.ethernet == Some(true);
    if status.wifi == Some(true) {
        status.wifi = Some(false);
        if !ethernet {
            status.network = Default::default();
        }
        status.network.ssid = None;
        if !ethernet && status.cellular != Some(true) {
            status.validated = Some(false);
        }
    }
    status
}

/// A live link: what ends it, and its kind.
struct LinkEntry {
    id: u64,
    kind: Kind,
    close: Arc<dyn Fn() + Send + Sync>,
}

static LINKS: Mutex<Vec<LinkEntry>> = Mutex::new(Vec::new());
static NEXT_LINK: AtomicU64 = AtomicU64::new(1);

/// A link's place in the registry, removed when the link is dropped.
#[derive(Debug)]
pub struct Registration(u64);

impl Drop for Registration {
    fn drop(&mut self) {
        LINKS.lock().unwrap_or_else(|e| e.into_inner()).retain(|entry| entry.id != self.0);
    }
}

/// Registers a live link of `kind`; `close` ends it as a lost route would.
pub fn register(kind: Kind, close: Arc<dyn Fn() + Send + Sync>) -> Registration {
    let id = NEXT_LINK.fetch_add(1, Ordering::Relaxed);
    LINKS.lock().unwrap_or_else(|e| e.into_inner()).push(LinkEntry { id, kind, close });
    Registration(id)
}

/// Ends every live link whose kind `which` names; how many.
pub(crate) fn close_links(which: impl Fn(Kind) -> bool) -> usize {
    let closers: Vec<_> = {
        let links = LINKS.lock().unwrap_or_else(|e| e.into_inner());
        links.iter().filter(|entry| which(entry.kind)).map(|entry| entry.close.clone()).collect()
    };
    for close in &closers {
        close();
    }
    closers.len()
}

pub(crate) fn live_links(kind: Kind) -> usize {
    LINKS.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|entry| entry.kind == kind).count()
}

/// Conditions to start with, commands separated by `;` (`lan-elsewhere on; block internet`): a check that sets them
/// through the control port after the start has already let the first packets through.
pub const ENV_START: &str = "SZFRIENDS_NETSIM_START";

/// Installs what the iroh endpoint's datagrams are judged by; called before the endpoint starts (once suffices).
pub(crate) fn install() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        for line in std::env::var(ENV_START).unwrap_or_default().split(';').filter(|l| !l.trim().is_empty()) {
            match command::run(line) {
                Ok((said, _)) => crate::log!("netsim: {said}"),
                Err(error) => crate::log!("netsim: {ENV_START}: {error}"),
            }
        }
    });
    #[cfg(feature = "quic")]
    quic::install();
}
