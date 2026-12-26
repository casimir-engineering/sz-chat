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
//!    application asks for that remote (Friends: every second while data moves, every 5 s while the conversation is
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

pub(crate) fn holepunch_pace(remote: &crate::EndpointId) -> Option<std::time::Duration> {
    PUNCH_PACE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(remote).copied()
}

pub(crate) fn holepunch_pace_news() -> tokio::sync::watch::Receiver<u64> {
    punch_pace_news().subscribe()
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
