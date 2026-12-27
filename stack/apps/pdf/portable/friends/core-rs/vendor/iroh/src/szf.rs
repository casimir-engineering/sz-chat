//! Shenzhen Friends' changes to iroh 1.6.0 and noq-proto 1.6.0, vendored in `core-rs/vendor/iroh` and
//! `core-rs/vendor/noq-proto` (the workspace's `[patch.crates-io]`). Every changed place in their own files is marked
//! `szf:`. The changes:
//!
//! 1. **Several selected paths** (`PathSelection::add`, `remote_state.rs`): a selector may select more than one path of
//!    a connection. Every selected path is `Available` to noq, which then sends on each of them up to that path's
//!    congestion window, so a connection's data is striped over its LAN, direct Internet and relay paths by what each
//!    delivers, and losing one moves its share to the others without a new connection (ADR 0028 § 2). Selected IP
//!    paths are no longer closed as redundant; the first selected path is the one iroh reports as selected.
//! 2. **A shaper on the IP transport** ([`install_ip_shaper`], `socket/transports/ip.rs`): test builds' network
//!    conditions judge every datagram of iroh's own IP sockets (pass, drop, or hold until an instant), so iroh's hole
//!    punching runs as in a release while only the conditions' blocked kinds are blocked. Nothing is installed in a
//!    release, where the IP transport runs as published.
//! 3. **Network changes the shaper declares** ([`IpShaper::recoverable`], [`crate::Endpoint::force_network_change`]):
//!    on a network change iroh asks noq to abandon at once the IP paths whose interface is gone; the shaper may say
//!    so of paths its conditions took away (a dropped Wi-Fi), and a test build can force the change. noq hears of a
//!    change at once (`socket.rs`, `handle_network_change`), not only once a default route with a gateway exists: a
//!    VPN tunnel as the default route has none, and every change waited 5 s while the dead paths held the data.
//! 4. **A dead path's data goes again at once** (noq-proto, `connection/mod.rs`, `abandon_path`): what a path abandoned
//!    as unusable after a network change, or timed out, had in flight is declared lost there and then, so noq sends it
//!    again on the other paths within a round trip, from what the receiver acknowledged. noq waited until it discarded
//!    the path, three PTOs after the peer answered the abandon: seconds in which the stream's window stood full.
//! 5. **Back to direct at the application's pace** ([`set_holepunch_pace`], `socket/remote_map/remote_state.rs`):
//!    while a connection has no direct path and the relay carries it alone, iroh holepunches as often as the
//!    application asks for that remote (Friends: every second at first, then every 5 to 30 s while the conversation is
//!    open), not only on its 60 s check.
//! 6. **A quiet path holds no data** (noq-proto, `connection/mod.rs`, `quiet`): a path is quiet when the peer was last
//!    heard over it (an ACK of what it carried; or, while nothing it carried waits unanswered, any datagram arriving
//!    on it) a probe timeout before it was last heard over another path. A quiet path carries no data and none of the
//!    frames any path may carry (ACKs, flow control), so the receiver's ACKs leave a dead path too; at its probe
//!    timeout what it has in flight is lost (a path MTU probe too) and goes on the paths that hear, its probes back off
//!    no further than two probe timeouts, never to a timeout already past, and while the connection is busy a quiet
//!    path with nothing in flight gets a PING. A relay slowed by its queue keeps answering and keeps carrying; an idle
//!    path joins again within a round trip; a blocked route stalled the data until the path's idle timeout, 18 s.
//!    Helper 26120801 lacked the two guards: with an MTU probe alone in flight on a quiet path and its timer served
//!    late, the probe timeout fired again and again inside one `handle_timeout`, at full CPU, holding the connection.
//! 7. **A blockable relay for test builds** ([`IpShaper::relay_datagram`], `socket/transports/relay.rs`): the shaper
//!    sees every relay datagram, counts it, and may drop it, so a check can leave Bluetooth alone. Nothing is
//!    installed in a release.
//! 8. **A socket per local network beside the default** (`endpoint.rs`, `socket/transports/ip.rs`): the builder takes
//!    sockets for a subnet beside the default one (it refused any second socket of a family), and on Apple platforms
//!    every IP socket but loopback is bound with `SO_REUSEADDR`, so a socket on one interface's own address shares the
//!    default socket's port, whichever is bound first (a network change binds them again). A Mac going around its VPN
//!    binds its default sockets to the physical interface, which cut it off from its other local networks
//!    (szfriends-iroh's `subnets.rs`).
//! 9. **A standby path takes over from a dead one** (noq-proto, `connection/mod.rs`, `quiet`, `scheduling_info`): the
//!    selector leaves the relay out while a direct path works (ADR 0032), so to noq the relay is a `Backup` path that
//!    carries nothing. When every selected path has left a probe timeout unanswered, the standby is asked (a PING) and,
//!    if it still answers 0.4 s later, it carries until a selected path answers again. An idle direct path is never
//!    judged by the relay's keepalives, and a working one costs the relay nothing. `PathStats::szf_quiet` says so.
//!    What arrives on a standby path is acknowledged on it too (`szf_answer`): noq sends ACKs only on the paths that
//!    carry, so with the direct path dead both ends lost each other's answers there until its idle timeout.
//! 10. **A new connection asks every known address** (`remote_state.rs`, `handle_msg_send_datagram`): iroh sent a new
//!    connection's first datagrams only to the selected path of the connections it already has to that remote, which
//!    may be the relay, or a direct path to an app that has since restarted.
//! 11. **A restarted endpoint says so** ([`restart_keys`], `socket.rs`): the keys for stateless resets (RFC 9000 § 10.3)
//!    and for connection IDs come from the endpoint's secret key, not from chance. Whoever still sends into a connection
//!    of an earlier run is told at once that it is gone; it held that connection until its idle timeout, 30 s.
//! 12. **A dial that fails says so once** (noq-proto, `connection/mod.rs`, `poll_transmit_path_space`): a connection closed
//!    during its handshake sends CONNECTION_CLOSE in the Initial and the Handshake space. The Initial's was padded to a
//!    whole datagram, and where a transmit is one datagram (no segmentation offload: a Mac, an iPhone) the Handshake's
//!    never found room, so the Initial's went out again and again until the close timer: 1 to 3 MB for each dial that
//!    another device answered. Both share one datagram now, the last one padded.
//! 13. **A silent relay is noticed sooner on a Mac** (`socket/transports/relay/actor.rs`, `MAC_PING_INTERVAL`): the app
//!    of a VPN that leads nowhere holds the relay's connection open. It is given up at most 8 s after the relay last
//!    spoke (20 s in iroh), and every other platform keeps iroh's times: each question costs a phone power.
//! 14. **Sockets that go out another way** ([`crate::Endpoint::sockets_moved`], `socket.rs`): the application binds the
//!    endpoint's sockets to an interface after the fact, which no interface or route shows, so iroh found "no change"
//!    and kept the outside address of the way before: a direct try had no address of ours to give for up to 25 s. It
//!    looks the outside addresses up anew at once (0.3 s), without binding its sockets again.
//! 15. **Tries from another port** ([`crate::Endpoint::try_elsewhere`], `socket/transports.rs`,
//!    `socket/transports/ip.rs`, `socket.rs`, `net_report.rs`): some of the outside ports a VPN's exit hands out let no
//!    friend in, and it keeps the one it gave a socket for as long as that sends anything, which iroh's lookups and
//!    tries see to. When the application says so (the tries so far failed and no direct path would break) the IPv4
//!    socket for any address gets a second one beside it, on a port of the system's choice, and what goes to public
//!    addresses goes out there, replacing the one of the last such try. The outside address is looked up anew, the
//!    friend hears of it, and both holepunch at once. The endpoint's own port, which the local network, firewalls and
//!    routers know, stays as it is; a friend who comes in there and not on the second is answered from there, or a
//!    router that maps only that port (each other friend another one) would send the answers out as somebody else's.
//!    What goes to an address nothing has come from yet leaves by both, since a first packet decides whether a friend
//!    hears of us at all; QUIC takes it once.
//!    A change of the network closes the second socket.
//! 16. **An outside address without the relay** ([`set_outside_servers`], `socket.rs`, `socket/transports/ip.rs`,
//!    `net_report/reportgen.rs`): iroh learns the address others see from its relay alone, and by the relay's name. With
//!    the relay gone, or names not found (a VPN that carries nothing), an endpoint had only its local addresses to
//!    give, and no direct path over the Internet could open just when it was the only way left. While the relay does
//!    not say the address, the application's servers are asked (STUN, RFC 8489) from the very socket the tries go out
//!    on; and a relay's name that is not found within a second leads to where the relay was last reached.
//! 17. **The quickest path first, and the relay beside a slow one** (`remote_state.rs`, `relay_beside`; noq-proto,
//!    `connection/mod.rs`, `path_after`): what fits on the path with the shortest round trip goes there, the rest on
//!    the next (noq went by the order the paths were opened in). A direct Internet path that is new keeps the relay
//!    beside it for [`Mix::NEW`]. While something fills the direct path, the relay carries beside it only where the
//!    direct path brings less than a third of what the relay did when it last carried, and leaves when that is over: it
//!    is the last resort, and never tried just to see. Everything is one QUIC stream, so nothing is lost or arrives twice.
//! 18. **The only relay is home at once** (`socket.rs`, `only_relay`): iroh connects to its home relay, where friends
//!    reach it, once a report has measured one. On a line that loses every fourth packet the report often measures
//!    none, and until the next one, 20 s or more later, nobody could reach the endpoint over the relay. With one relay
//!    there is nothing to choose, at the start and when the list changes (an app that rests takes its relay out, and back
//!    in when it is wanted). Nor is it measured (`net_report.rs`): each report did so with three connections over
//!    HTTPS, a full one with a fourth that looks for a sign-in page on the way, and every try from another port (change 15) and every move of the sockets (change 14) asks for a report,
//!    every few seconds while no direct way opens.
//! 19. **The relay connection opens anew when told** ([`crate::Endpoint::relays_moved`], `socket/transports/relay/actor.rs`):
//!    the application sends the relay's connection around a VPN or through it. Taking the relay out of the list and
//!    back in ended a connection only when nothing had gone over it for a minute, so one in use stayed on the way it
//!    was opened on. It ends now and is dialled again at once, and so is one still being dialled.
//! 20. **A relay asked when it matters** ([`crate::Endpoint::ask_relays`], `socket/transports/relay/actor.rs`): a
//!    connection that dies without a word was noticed after 15 to 20 s, and what the person sent waited for that. Now
//!    the application says when the person does something. A relay that said nothing in the last second is asked then,
//!    and without a word within three round trips (1 to 2 s) a second connection is dialled beside the first, which
//!    stays in use: whichever speaks first is kept. A relay's word drops the dial, a dial that comes up takes over, and
//!    QUIC sends again what was lost. One question and one dial at a time, and none unless the application asks. A dial
//!    or a pause between dials does not make the person wait either.
//! 21. **What a hole punching came to** ([`on_holepunch`], `socket/remote_map/remote_state.rs`): while the relay carries a
//!    connection alone, the application may hear of every round: how many addresses each side had, or why none went out.
//!    Never the addresses. Without a listener nothing is counted.

use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, OnceLock},
    time::Instant,
};

/// What happens to one datagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Sent or delivered now.
    Pass,
    /// Lost.
    Drop,
    /// Held until then (a rate's queue, a delay).
    At(Instant),
}

/// Network conditions over iroh's IP sockets (test builds).
pub trait IpShaper: Send + Sync + 'static {
    /// Whether anything is shaped now; when not, datagrams pass untouched and are only counted.
    fn active(&self) -> bool;
    /// One datagram of `len` bytes to `peer` (`outgoing`) or from it.
    fn datagram(&self, peer: SocketAddr, outgoing: bool, len: usize) -> Verdict;
    /// `bytes` went to or came from `peer` while nothing was shaped.
    fn passed(&self, peer: SocketAddr, outgoing: bool, bytes: usize);
    /// At a network change: whether the path from `local` to `remote` can still work (else noq abandons it at once).
    fn recoverable(&self, local: Option<IpAddr>, remote: SocketAddr) -> bool {
        let _ = (local, remote);
        true
    }
    /// One relay datagram of `len` bytes (`outgoing` or arriving): whether it passes (change 7). A blocked relay
    /// drops it; every relay datagram is counted.
    fn relay_datagram(&self, outgoing: bool, len: usize) -> bool {
        let _ = (outgoing, len);
        true
    }
}

/// Change 7: whether a relay datagram passes the test build's conditions (always, with no shaper).
pub(crate) fn relay_passes(outgoing: bool, len: usize) -> bool {
    shaper().is_none_or(|s| s.relay_datagram(outgoing, len))
}

// Change 5: the application's holepunching pace per remote, for while the relay carries a connection alone.
static PUNCH_PACE: std::sync::Mutex<Option<std::collections::HashMap<crate::EndpointId, std::time::Duration>>> =
    std::sync::Mutex::new(None);
static PUNCH_PACE_NEWS: OnceLock<tokio::sync::watch::Sender<u64>> = OnceLock::new();

fn punch_pace_news() -> &'static tokio::sync::watch::Sender<u64> {
    PUNCH_PACE_NEWS.get_or_init(|| tokio::sync::watch::Sender::new(0))
}

/// While the relay alone carries a connection to `remote`, holepunch every `every` (at most every 5 s, iroh's own
/// pace when nothing changed); `None`: iroh's own pace (a 60 s check, and on address changes).
pub fn set_holepunch_pace(remote: crate::EndpointId, every: Option<std::time::Duration>) {
    let mut paces = PUNCH_PACE.lock().unwrap_or_else(|e| e.into_inner());
    let paces = paces.get_or_insert_with(Default::default);
    let before = match every {
        Some(every) => paces.insert(remote, every),
        None => paces.remove(&remote),
    };
    if before != every {
        punch_pace_news().send_modify(|n| *n += 1);
    }
}

/// One round of holepunching while the relay alone carries (change 21).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Punch {
    /// It went out.
    Sent {
        /// How many addresses this side had.
        ours: usize,
        /// How many of the other side's it went to.
        theirs: usize,
    },
    /// One side has told no address yet.
    NotEnoughAddresses,
    /// Only the side that dialled the connection may, and that is the other one.
    TheirTurn,
    /// Anything else, such as a connection that closes.
    Other,
}

static ON_PUNCH: OnceLock<fn(crate::EndpointId, Punch)> = OnceLock::new();

/// `hears` is told of every round from now on. It is called on the connection's own task, so it must return at once.
pub fn on_holepunch(hears: fn(crate::EndpointId, Punch)) {
    let _ = ON_PUNCH.set(hears);
}

pub(crate) fn hears_holepunch() -> Option<fn(crate::EndpointId, Punch)> {
    ON_PUNCH.get().copied()
}

pub(crate) fn holepunch_pace(remote: &crate::EndpointId) -> Option<std::time::Duration> {
    PUNCH_PACE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(remote).copied()
}

pub(crate) fn holepunch_pace_news() -> tokio::sync::watch::Receiver<u64> {
    punch_pace_news().subscribe()
}

/// Change 15: whether `addr` is a public IPv4 one, reached over the Internet.
pub fn public_v4(addr: SocketAddr) -> bool {
    let IpAddr::V4(ip) = addr.ip().to_canonical() else { return false };
    // 100.64.0.0/10: a carrier's or an overlay network's own.
    let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || shared)
}

/// Change 15: the second IPv4 socket, shared by a transport, its senders and the socket actor.
#[derive(Debug, Default)]
pub(crate) struct Away {
    socket: std::sync::Mutex<Option<Arc<UdpSocket>>>,
    /// Change 16: the outside address of the socket that goes to the Internet.
    pub(crate) outside: Arc<Outside>,
    /// Counts the changes of `socket`, so nobody takes the lock for each datagram.
    changes: std::sync::atomic::AtomicU64,
    /// Who receives, to look again when `socket` changes.
    receiver: std::sync::Mutex<Option<std::task::Waker>>,
    /// The public addresses heard lately, and when on the endpoint's own socket and on the second.
    heard: std::sync::Mutex<Vec<(SocketAddr, [Option<Instant>; 2])>>,
}

impl Away {
    const HEARD_MAX: usize = 32;
    /// An address counts as heard this long: longer than the pauses of an open path.
    const HEARD_FOR: std::time::Duration = std::time::Duration::from_secs(30);

    /// A datagram from `from` came, `second`: on the second socket.
    pub(crate) fn note_heard(&self, from: SocketAddr, second: bool) {
        if self.changes() == 0 || !public_v4(from) {
            return;
        }
        let from = canonical(from);
        let mut heard = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        let place = heard.iter().position(|(address, _)| *address == from).unwrap_or_else(|| {
            if heard.len() >= Self::HEARD_MAX {
                heard.remove(0);
            }
            heard.push((from, [None; 2]));
            heard.len() - 1
        });
        if let Some((_, at)) = heard.get_mut(place) {
            at[usize::from(second)] = Some(Instant::now());
        }
    }

    /// Whether `to` came in on the endpoint's own socket lately, and not on the second.
    pub(crate) fn own_port_only(&self, to: SocketAddr) -> bool {
        let lately = |at: Option<Instant>| at.is_some_and(|at| at.elapsed() < Self::HEARD_FOR);
        let to = canonical(to);
        let heard = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        heard.iter().any(|(address, [own, second])| *address == to && lately(*own) && !lately(*second))
    }

    /// Whether nothing came from `to` lately, on either socket.
    pub(crate) fn unheard(&self, to: SocketAddr) -> bool {
        let lately = |at: &Option<Instant>| at.is_some_and(|at| at.elapsed() < Self::HEARD_FOR);
        let to = canonical(to);
        let heard = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        !heard.iter().any(|(address, at)| *address == to && at.iter().any(lately))
    }

    fn set(&self, socket: Option<Arc<UdpSocket>>) {
        self.outside.forget();
        // Nobody was heard on the new one yet.
        self.heard.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().for_each(|(_, at)| at[1] = None);
        let before = std::mem::replace(&mut *self.socket.lock().unwrap_or_else(|e| e.into_inner()), socket);
        self.changes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drop(before);
        if let Some(waker) = self.receiver.lock().unwrap_or_else(|e| e.into_inner()).take() {
            waker.wake();
        }
    }

    /// Opens a socket on another port in place of the last one. Its port.
    pub(crate) fn open(&self) -> io::Result<u16> {
        let socket = UdpSocket::bind_full(SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, 0)))?;
        let port = socket.local_addr()?.port();
        self.set(Some(Arc::new(socket)));
        Ok(port)
    }

    pub(crate) fn close(&self) {
        if self.changes() != 0 {
            self.set(None);
        }
    }

    pub(crate) fn changes(&self) -> u64 {
        self.changes.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn socket(&self) -> Option<Arc<UdpSocket>> {
        self.socket.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Wakes `cx` when the socket changes; at once if it has since `seen`.
    pub(crate) fn wake_on_change(&self, cx: &Context, seen: u64) {
        *self.receiver.lock().unwrap_or_else(|e| e.into_inner()) = Some(cx.waker().clone());
        if self.changes() != seen {
            cx.waker().wake_by_ref();
        }
    }
}

/// How long a name may take before the address known from before is used (change 16).
pub(crate) const NAME_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);
static KEPT_RELAY_ADDRESS: OnceLock<fn(&str) -> Option<IpAddr>> = OnceLock::new();

/// Change 16: who knows where a relay was last reached, by its host name.
pub fn set_kept_relay_address(known: fn(&str) -> Option<IpAddr>) {
    KEPT_RELAY_ADDRESS.set(known).ok();
}

pub(crate) fn kept_relay_address(host: &str) -> Option<IpAddr> {
    KEPT_RELAY_ADDRESS.get().and_then(|known| known(host))
}

static OUTSIDE_SERVERS: std::sync::Mutex<Vec<SocketAddr>> = std::sync::Mutex::new(Vec::new());

/// Change 16: the STUN servers asked for the outside address while the relay does not say it.
pub fn set_outside_servers(servers: Vec<SocketAddr>) {
    *OUTSIDE_SERVERS.lock().unwrap_or_else(|e| e.into_inner()) = servers;
}

/// Change 16: those servers, as last set.
pub fn outside_servers() -> Vec<SocketAddr> {
    OUTSIDE_SERVERS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Change 16: a STUN binding request.
pub fn outside_question(id: &[u8; 12]) -> [u8; 20] {
    let mut question = [0u8; 20];
    question[1] = 1;
    question[4..8].copy_from_slice(&Outside::COOKIE);
    question[8..].copy_from_slice(id);
    question
}

/// Change 16: an IPv4 socket's outside address, as the application's servers see it.
#[derive(Debug, Default)]
pub(crate) struct Outside {
    state: std::sync::Mutex<OutsideState>,
    news: tokio::sync::Notify,
}

#[derive(Debug, Default)]
struct OutsideState {
    /// The questions still open, the last ones only.
    asked: std::collections::VecDeque<[u8; 12]>,
    heard: Option<(SocketAddr, Instant)>,
}

impl Outside {
    /// An answer counts this long: two rounds of questions.
    const GOOD_FOR: std::time::Duration = std::time::Duration::from_secs(60);
    const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];

    fn state(&self) -> std::sync::MutexGuard<'_, OutsideState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn forget(&self) {
        *self.state() = OutsideState::default();
    }

    pub(crate) fn address(&self) -> Option<SocketAddr> {
        self.state().heard.filter(|(_, at)| at.elapsed() < Self::GOOD_FOR).map(|(address, _)| address)
    }

    pub(crate) fn ask(&self, socket: &UdpSocket) {
        let servers = outside_servers();
        for server in servers.into_iter().filter(SocketAddr::is_ipv4).take(2) {
            let id: [u8; 12] = rand::random();
            let question = outside_question(&id);
            {
                let mut state = self.state();
                state.asked.push_back(id);
                if state.asked.len() > 4 {
                    state.asked.pop_front();
                }
            }
            let transmit = noq_udp::Transmit { destination: server, ecn: None, contents: &question, segment_size: None, src_ip: None };
            if let Err(err) = socket.try_send_noq(&transmit) {
                tracing::debug!("no question for the outside address: {err:#}");
            }
        }
    }

    /// Takes the answer to a question of ours; anything else is none of its business. noq drops it: not QUIC.
    pub(crate) fn hear(&self, datagram: &[u8]) {
        let ([1, 1, high, low, ..], true) = (datagram, datagram.len() >= 20) else { return };
        let length = usize::from(u16::from_be_bytes([*high, *low]));
        if datagram[4..8] != Self::COOKIE || datagram.len() != 20 + length {
            return;
        }
        let mut state = self.state();
        let Some(at) = state.asked.iter().position(|id| *id == datagram[8..20]) else { return };
        state.asked.remove(at);
        let mut rest = &datagram[20..];
        while let [k0, k1, l0, l1, more @ ..] = rest {
            let length = usize::from(u16::from_be_bytes([*l0, *l1]));
            let Some(value) = more.get(..length) else { return };
            // XOR-MAPPED-ADDRESS, IPv4.
            if let ([0, 0x20], [_, 1, p0, p1, a, b, c, d]) = ([*k0, *k1], value) {
                let [x0, x1, x2, x3] = Self::COOKIE;
                let ip = std::net::Ipv4Addr::new(a ^ x0, b ^ x1, c ^ x2, d ^ x3);
                let address = SocketAddr::from((ip, u16::from_be_bytes([p0 ^ x0, p1 ^ x1])));
                let known = state.heard.replace((address, Instant::now())).map(|(known, _)| known);
                if known != Some(address) {
                    self.news.notify_one();
                }
                return;
            }
            rest = more.get((length + 3) & !3..).unwrap_or_default();
        }
    }
}

pub(crate) async fn outside_news(outside: Option<&Outside>) {
    match outside {
        Some(outside) => outside.news.notified().await,
        None => std::future::pending().await,
    }
}

// Change 17: the remotes something that takes the whole line moves to or from.
static MOVING: std::sync::Mutex<Option<std::collections::HashSet<crate::EndpointId>>> = std::sync::Mutex::new(None);

/// Whether something that takes the whole line moves between us and `remote`.
pub fn set_moving(remote: crate::EndpointId, moving: bool) {
    let mut all = MOVING.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(Default::default);
    if if moving { all.insert(remote) } else { all.remove(&remote) } {
        punch_pace_news().send_modify(|n| *n += 1);
    }
}

pub(crate) fn moving(remote: &crate::EndpointId) -> bool {
    MOVING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|all| all.contains(remote))
}

/// Whether `addr` is reached over the Internet, not on a local network or an overlay one.
pub(crate) fn over_the_internet(addr: SocketAddr) -> bool {
    match addr.ip().to_canonical() {
        IpAddr::V4(_) => public_v4(addr),
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 == 0x2000,
    }
}

/// Change 17: what one kind of path has carried from here, over all connections to a remote.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Brought {
    carried: u64,
    full: bool,
    pub(crate) near: bool,
}

impl Brought {
    pub(crate) fn add(&mut self, stats: &noq::PathStats) {
        self.carried += stats.udp_tx.bytes.saturating_sub(stats.lost_bytes);
        self.full |= stats.szf_full;
        // A neighbour by its public address.
        self.near |= stats.rtt < std::time::Duration::from_millis(8);
    }
}

type Moment = n0_future::time::Instant;

/// Change 17: whether the relay carries beside a remote's direct paths, measured again and again.
#[derive(Debug, Default)]
pub(crate) struct Mix {
    direct_since: Option<Moment>,
    /// The relay helps since then.
    helps: Option<Moment>,
    /// It was sent away then: too slow.
    left: Option<Moment>,
    last: Option<(Moment, u64, u64)>,
    looked: Option<Moment>,
    /// What the relay brought when it last carried (bytes a second), and when that was.
    relay: Option<(Moment, u64)>,
    /// Looks in a row at which the direct path was full and too slow, and at which the relay brought too little.
    full: u32,
    poor: u32,
}

impl Mix {
    /// A direct path is new for so long.
    const NEW: std::time::Duration = std::time::Duration::from_secs(3);
    /// The relay has so long to show what it brings: its congestion control starts from nothing.
    const TRIAL: std::time::Duration = std::time::Duration::from_secs(3);
    /// And, sent away, comes again after this at the earliest.
    const REST: std::time::Duration = std::time::Duration::from_secs(15);
    const LOOK: std::time::Duration = std::time::Duration::from_secs(1);
    /// So many looks in a row decide.
    const LOOKS: u32 = 2;
    /// The relay is the last resort: it helps only a direct path that brings less than one part in so many of what the
    /// relay does. It is never tried just to see.
    const SLOWER: u64 = 3;
    /// What the relay brought says something for this long.
    const KNOWN_FOR: std::time::Duration = std::time::Duration::from_secs(600);

    /// When to look again, if at all: nothing is measured while nothing moves.
    pub(crate) fn look_at(&self, moving: bool) -> Option<Moment> {
        let now = Moment::now();
        if moving {
            return Some(self.looked.map_or(now, |at| at + Self::LOOK));
        }
        let since = self.direct_since?;
        (self.last.is_some() || self.helps.is_some())
            .then_some(now)
            .or(Some(since + Self::NEW).filter(|until| *until > now))
    }

    /// `possible`: there are direct paths, and a path over the relay.
    pub(crate) fn beside(&mut self, now: Moment, possible: bool, moving: bool, direct: Brought, relay: Brought) -> bool {
        self.looked = Some(now);
        let carried = !possible || self.helps.is_some();
        // What each brought since the last look, a second.
        let mut brought = None;
        match self.last.filter(|_| moving) {
            Some((at, ..)) if now.duration_since(at) < Self::LOOK => {}
            last => {
                brought = last.map(|(at, direct_before, relay_before)| {
                    let a_second = |bytes: u64| (bytes as f64 / now.duration_since(at).as_secs_f64()) as u64;
                    (
                        a_second(direct.carried.saturating_sub(direct_before)),
                        a_second(relay.carried.saturating_sub(relay_before)),
                    )
                });
                self.last = moving.then_some((now, direct.carried, relay.carried));
            }
        }
        if let Some((_, relayed)) = brought.filter(|(_, relayed)| carried && *relayed > 0) {
            // A moment with little to send says little: down slowly, up at once.
            let known = self.relay.map_or(0, |(_, known)| known);
            self.relay = Some((now, relayed.max((known * 3 + relayed) / 4)));
        }
        if !possible || direct.near {
            self.direct_since = possible.then(|| self.direct_since.unwrap_or(now));
            (self.helps, self.full, self.poor) = (None, 0, 0);
            return false;
        }
        let new = now.duration_since(*self.direct_since.get_or_insert(now)) < Self::NEW;
        if !moving {
            (self.helps, self.full, self.poor) = (None, 0, 0);
            return new;
        }
        if new && self.helps.is_none() {
            self.helps = Some(now);
        }
        let Some((direct_brought, relay_brought)) = brought else { return self.helps.is_some() };
        let slower = |relay: u64| direct_brought.saturating_mul(Self::SLOWER) < relay;
        match self.helps {
            None => {
                let known = self.relay.filter(|(at, _)| now.duration_since(*at) < Self::KNOWN_FOR);
                self.full = if direct.full && known.is_some_and(|(_, known)| slower(known)) { self.full + 1 } else { 0 };
                let rested = self.left.is_none_or(|left| now.duration_since(left) >= Self::REST);
                if self.full >= Self::LOOKS && rested {
                    (self.helps, self.poor) = (Some(now), 0);
                }
            }
            Some(since) if now.duration_since(since) >= Self::TRIAL => {
                self.poor = if slower(relay_brought) { 0 } else { self.poor + 1 };
                if self.poor >= Self::LOOKS {
                    (self.helps, self.left, self.full) = (None, Some(now), 0);
                }
            }
            Some(_) => {}
        }
        self.helps.is_some()
    }
}

static SHAPER: OnceLock<Arc<dyn IpShaper>> = OnceLock::new();

/// Installs the shaper every IP datagram is judged by from now on (once per process, before the endpoint binds).
pub fn install_ip_shaper(shaper: Arc<dyn IpShaper>) {
    let _ = SHAPER.set(shaper);
}

pub(crate) fn shaper() -> Option<&'static Arc<dyn IpShaper>> {
    SHAPER.get()
}

// The IP shaper's working parts (change 2): datagrams held on the way out wait on one line, sent by a task when due;
// held on the way in, they wait in the transport's arrivals until due.

use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    io::{self, IoSliceMut},
    pin::Pin,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use netwatch::UdpSocket;

/// How often the sending line looks again while datagrams wait (tokio's timers count milliseconds).
const LINE_TICK: Duration = Duration::from_millis(1);
/// How long an idle line waits before looking again.
const LINE_IDLE: Duration = Duration::from_secs(1);
/// At most this many reads from the socket per poll before the due datagrams are handed on.
const READS_PER_POLL: usize = 16;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// The address as the shaper knows its peer: canonical (an IPv4-mapped IPv6 address is its IPv4 address).
pub(crate) fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

struct Outgoing {
    at: Instant,
    seq: u64,
    socket: Arc<UdpSocket>,
    destination: SocketAddr,
    src_ip: Option<IpAddr>,
    ecn: Option<noq_udp::EcnCodepoint>,
    bytes: Vec<u8>,
}

impl PartialEq for Outgoing {
    fn eq(&self, other: &Self) -> bool {
        (self.at, self.seq) == (other.at, other.seq)
    }
}
impl Eq for Outgoing {}
impl PartialOrd for Outgoing {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Outgoing {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.at, self.seq).cmp(&(other.at, other.seq))
    }
}

#[derive(Default)]
struct Line {
    queue: Mutex<BinaryHeap<Reverse<Outgoing>>>,
    wake: tokio::sync::Notify,
    started: AtomicBool,
}

static LINE: OnceLock<Arc<Line>> = OnceLock::new();

/// Sends one datagram on `socket` once `at` comes.
pub(crate) fn send_later(
    at: Instant,
    socket: &Arc<UdpSocket>,
    destination: SocketAddr,
    src_ip: Option<IpAddr>,
    ecn: Option<noq_udp::EcnCodepoint>,
    bytes: &[u8],
) {
    let line = LINE.get_or_init(Arc::default);
    let held = Outgoing {
        at,
        seq: next_seq(),
        socket: socket.clone(),
        destination,
        src_ip,
        ecn,
        bytes: bytes.to_vec(),
    };
    line.queue
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Reverse(held));
    line.wake.notify_one();
    if !line.started.swap(true, Ordering::SeqCst) {
        tokio::spawn(run_line(line.clone()));
    }
}

async fn run_line(line: Arc<Line>) {
    loop {
        let wait = {
            let mut queue = line.queue.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            while queue.peek().is_some_and(|Reverse(held)| held.at <= now) {
                let Some(Reverse(held)) = queue.pop() else {
                    break;
                };
                // A full socket buffer loses the datagram, as a full queue would.
                let _ = held.socket.try_send_noq(&noq_udp::Transmit {
                    destination: held.destination,
                    ecn: held.ecn,
                    contents: &held.bytes,
                    segment_size: None,
                    src_ip: held.src_ip,
                });
            }
            match queue.peek() {
                Some(Reverse(held)) => held
                    .at
                    .saturating_duration_since(now)
                    .clamp(LINE_TICK, LINE_IDLE),
                None => LINE_IDLE,
            }
        };
        let _ = tokio::time::timeout(wait, line.wake.notified()).await;
    }
}

struct Incoming {
    at: Instant,
    seq: u64,
    meta: noq_udp::RecvMeta,
    bytes: Vec<u8>,
}

impl PartialEq for Incoming {
    fn eq(&self, other: &Self) -> bool {
        (self.at, self.seq) == (other.at, other.seq)
    }
}
impl Eq for Incoming {}
impl PartialOrd for Incoming {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Incoming {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.at, self.seq).cmp(&(other.at, other.seq))
    }
}

/// One IP transport's received datagrams waiting for their time, and the timer that wakes it for the next.
#[derive(Default)]
pub(crate) struct Arrivals {
    queue: BinaryHeap<Reverse<Incoming>>,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl std::fmt::Debug for Arrivals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Arrivals({})", self.queue.len())
    }
}

/// Receives through the shaper: every datagram the socket holds is judged into the arrivals, and those due are
/// handed on, one per buffer.
pub(crate) fn poll_recv(
    shaper: &Arc<dyn IpShaper>,
    arrivals: &mut Arrivals,
    socket: &UdpSocket,
    cx: &mut Context,
    bufs: &mut [IoSliceMut<'_>],
    metas: &mut [noq_udp::RecvMeta],
) -> Poll<io::Result<usize>> {
    if !shaper.active() && arrivals.queue.is_empty() {
        let polled = socket.poll_recv_noq(cx, bufs, metas);
        if let Poll::Ready(Ok(n)) = polled {
            for meta in &metas[..n] {
                shaper.passed(canonical(meta.addr), false, meta.len);
            }
        }
        return polled;
    }
    let mut drained = false;
    for _ in 0..READS_PER_POLL {
        let n = match socket.poll_recv_noq(cx, bufs, metas) {
            Poll::Pending => {
                drained = true;
                break;
            }
            Poll::Ready(Err(error)) if arrivals.queue.is_empty() => return Poll::Ready(Err(error)),
            Poll::Ready(Err(_)) => break,
            Poll::Ready(Ok(n)) => n,
        };
        let now = Instant::now();
        for (buf, meta) in bufs.iter().zip(metas.iter()).take(n) {
            let peer = canonical(meta.addr);
            for datagram in buf[..meta.len].chunks(meta.stride.max(1)) {
                let at = match shaper.datagram(peer, false, datagram.len()) {
                    Verdict::Drop => continue,
                    Verdict::At(at) => at,
                    Verdict::Pass => now,
                };
                let mut one = *meta;
                (one.len, one.stride) = (datagram.len(), datagram.len());
                arrivals.queue.push(Reverse(Incoming {
                    at,
                    seq: next_seq(),
                    meta: one,
                    bytes: datagram.to_vec(),
                }));
            }
        }
    }
    deliver(arrivals, cx, bufs, metas, drained)
}

/// Hands on the held datagrams that are due; otherwise sets the timer for the next one. `drained`: the socket said
/// it has nothing more (so its waker is registered); else the caller is asked to poll again.
fn deliver(
    arrivals: &mut Arrivals,
    cx: &mut Context,
    bufs: &mut [IoSliceMut<'_>],
    metas: &mut [noq_udp::RecvMeta],
    drained: bool,
) -> Poll<io::Result<usize>> {
    let now = Instant::now();
    let mut count = 0;
    while count < bufs.len().min(metas.len()) {
        if arrivals
            .queue
            .peek()
            .is_none_or(|Reverse(held)| held.at > now)
        {
            break;
        }
        let Some(Reverse(held)) = arrivals.queue.pop() else {
            break;
        };
        let len = held.bytes.len().min(bufs[count].len());
        bufs[count][..len].copy_from_slice(&held.bytes[..len]);
        let mut meta = held.meta;
        (meta.len, meta.stride) = (len, len);
        metas[count] = meta;
        count += 1;
    }
    if count > 0 {
        return Poll::Ready(Ok(count));
    }
    if !drained {
        cx.waker().wake_by_ref();
        return Poll::Pending;
    }
    if let Some(at) = arrivals.queue.peek().map(|Reverse(held)| held.at) {
        let deadline = tokio::time::Instant::from_std(at);
        let timer = arrivals
            .timer
            .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
        timer.as_mut().reset(deadline);
        if timer.as_mut().poll(cx).is_ready() {
            cx.waker().wake_by_ref();
        }
    }
    Poll::Pending
}

/// The keys for stateless resets and for connection IDs, the same in every run with this secret key.
pub(crate) fn restart_keys(secret: &crate::SecretKey) -> (crate::tls::misc::Blake3HmacKey, u64) {
    let secret = secret.to_bytes();
    let reset = blake3::derive_key("shenzhen-friends iroh stateless reset 1", &secret);
    let cid = blake3::derive_key("shenzhen-friends iroh connection id 1", &secret);
    let mut key = [0; 8];
    key.copy_from_slice(&cid[..8]);
    (crate::tls::misc::Blake3HmacKey::from_bytes(reset), u64::from_le_bytes(key))
}
