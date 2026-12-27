//! One session's stream as blocking halves for the link's two threads: the reader takes what arrived in order, the
//! writer waits while QUIC's flow and congestion control hold its bytes. Finishing sends everything, waits (a short
//! while) for the peer to acknowledge it and to end its side, then closes the connection, as a TCP link sends FIN
//! and reads on for two seconds.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use iroh::endpoint::{Connection, PathId, RecvStream, SendStream, VarInt, WriteError};
use iroh::TransportAddr;
use tokio::runtime::Handle;

use crate::EndpointId;

/// Which path a connection's datagrams take now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// Straight to the peer's address (a LAN, direct Wi-Fi, or a hole punched through the Internet).
    Direct(SocketAddr),
    /// Through a relay server.
    Relay,
}

/// A session's stream over an iroh connection, both directions.
pub struct QuicStream {
    handle: Handle,
    connection: Connection,
    send: SendStream,
    recv: RecvStream,
    /// What the peer sent together with its opening byte ([`Self::peer_spoke`]).
    head: Vec<u8>,
    /// This side's opening byte still to go, with its first bytes.
    opening: Option<u8>,
}

impl std::fmt::Debug for QuicStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuicStream")
    }
}

/// The addresses the connection's data takes now (`select.rs`), iroh's selected one first: every direct path that
/// answers, else the relay, else whatever is open.
fn carrying(connection: &Connection) -> Vec<TransportAddr> {
    let paths = connection.paths();
    let mut open: Vec<_> = paths
        .iter()
        .filter(|path| matches!(path.remote_addr(), TransportAddr::Ip(_) | TransportAddr::Relay(_)))
        .map(|path| {
            let (relay, quiet) = (path.is_relay(), path.stats().szf_quiet);
            let rank = if relay { 1 } else if quiet { 2 } else { 0 };
            (rank, !path.is_selected(), path.remote_addr().clone())
        })
        .collect();
    open.sort_by_key(|(rank, unselected, _)| (*rank, *unselected));
    let Some(best) = open.first().map(|(rank, ..)| *rank) else { return Vec::new() };
    open.into_iter().filter(|(rank, ..)| *rank == best).map(|(.., address)| address).collect()
}

/// The path the connection's data takes now, the first when it takes several.
pub(crate) fn via_of(connection: &Connection) -> Option<Via> {
    match carrying(connection).first()? {
        TransportAddr::Ip(address) => Some(Via::Direct(*address)),
        _ => Some(Via::Relay),
    }
}

impl QuicStream {
    pub(crate) fn new(handle: Handle, connection: Connection, send: SendStream, recv: RecvStream) -> Self {
        Self { handle, connection, send, recv, head: Vec::new(), opening: None }
    }

    /// The peer's first bytes, read with its opening.
    pub(crate) fn with_head(self, head: Vec<u8>) -> Self {
        Self { head, ..self }
    }

    /// The opening byte goes with this side's first bytes, in one packet.
    pub(crate) fn with_opening(self, opening: u8) -> Self {
        Self { opening: Some(opening), ..self }
    }

    /// Whether the peer spoke first, in the packet that opened its stream: a dial of its own to an address it knew
    /// (`connect_direct`), never the connection an online attempt of ours as the initiator waits for.
    pub(crate) fn peer_spoke(&self) -> bool {
        !self.head.is_empty()
    }

    /// The peer's iroh endpoint id, which iroh's handshake proved.
    pub fn remote_id(&self) -> EndpointId {
        *self.connection.remote_id().as_bytes()
    }

    /// The path the connection takes now.
    pub fn via(&self) -> Option<Via> {
        via_of(&self.connection)
    }

    /// The peer's address on the direct path the connection takes now; the unspecified address over a relay.
    pub fn remote_address(&self) -> SocketAddr {
        match self.via() {
            Some(Via::Direct(address)) => address,
            _ => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
        }
    }

    /// What closes the connection at once (a route that went away, a binding that does not hold).
    pub fn closer(&self) -> impl Fn() + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || connection.close(VarInt::from_u32(0), b"")
    }

    /// What reads the path the connection takes now, while the halves run.
    pub fn watcher(&self) -> impl Fn() -> Option<Via> + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || via_of(&connection)
    }

    /// The transports that carry at the time a frame arrives. Several are
    /// parallel alternatives, so they must never be counted as serial hops.
    pub fn selected_destinations(&self) -> impl Fn() -> Vec<(bool,String)> + Send + Sync + 'static {
        let connection=self.connection.clone();
        move || {
            carrying(&connection).iter().filter_map(|address| match address {
                TransportAddr::Ip(addr)=>Some((false,addr.to_string())),
                TransportAddr::Relay(url)=>Some((true,url.to_string())),
                _=>None
            }).collect()
        }
    }

    /// What reads every path the connection has now: the peer's address on it (`None` on the relay) and the bytes it
    /// carried both ways so far (several carry at once, ADR 0028 § 2).
    pub fn paths_watcher(&self) -> impl Fn() -> Vec<(Option<SocketAddr>, u64)> + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || {
            let paths = connection.paths();
            let mut out = Vec::new();
            for path in paths.iter() {
                let at = match path.remote_addr() {
                    TransportAddr::Ip(address) => Some(*address),
                    TransportAddr::Relay(_) => None,
                    _ => continue,
                };
                let stats = path.stats();
                out.push((at, stats.udp_tx.bytes + stats.udp_rx.bytes));
            }
            out
        }
    }

    /// What reads how good every path is: the peer's address on it (`None` on the relay), the round trip, the packets
    /// sent and lost so far, and whether it is the chosen one.
    pub fn quality_watcher(
        &self,
    ) -> impl Fn() -> Vec<(Option<SocketAddr>, Duration, u64, u64, bool)> + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || {
            let paths = connection.paths();
            let mut out = Vec::new();
            for path in paths.iter() {
                let at = match path.remote_addr() {
                    TransportAddr::Ip(address) => Some(*address),
                    TransportAddr::Relay(_) => None,
                    _ => continue,
                };
                let stats = path.stats();
                out.push((at, stats.rtt, stats.sent_packets, stats.lost_packets, path.is_selected()));
            }
            out
        }
    }

    /// What counts the datagrams the connection has received so far: a live peer acknowledges whatever we send
    /// within a round trip, so a count that stands still after we sent something means the peer is gone.
    pub fn received(&self) -> impl Fn() -> u64 + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || connection.stats().udp_rx.datagrams
    }

    /// Unordered, unrepeated packets beside the stream, for a call's media.
    pub fn datagrams(&self) -> Datagrams {
        Datagrams(self.connection.clone())
    }

    /// Calls `ended` (on the runtime's thread, so it must return at once) when the connection ends, whatever ends it.
    pub fn when_closed(&self, ended: impl FnOnce() + Send + 'static) {
        let connection = self.connection.clone();
        self.handle.spawn(async move {
            connection.closed().await;
            ended();
        });
    }

    /// The reading and writing halves, for a thread each.
    pub fn split(self) -> (QuicReader, QuicWriter) {
        let ended = Arc::new(AtomicBool::new(false));
        let reader = QuicReader {
            handle: self.handle.clone(),
            recv: self.recv,
            ended: ended.clone(),
            buffer: vec![0; READ_MAX],
            head: self.head,
        };
        let writer =
            QuicWriter {
                handle: self.handle,
                connection: self.connection,
                send: self.send,
                peer_ended: ended,
                opening: self.opening,
                rate: Rate::default(),
                beside: None,
            };
        (reader, writer)
    }
}

/// A connection's datagrams (RFC 9221). Neither call waits.
#[derive(Clone, Debug)]
pub struct Datagrams(Connection);

impl Datagrams {
    /// Whether it went out: not when the peer takes none, or `data` is over what the path carries in one packet.
    pub fn send(&self, data: &[u8]) -> bool {
        self.0.max_datagram_size().is_some_and(|max| data.len() <= max)
            && self.0.send_datagram(data.to_vec().into()).is_ok()
    }

    /// So many bytes wait here for the line.
    pub fn waiting(&self) -> usize {
        crate::config::DATAGRAMS.saturating_sub(self.0.datagram_send_buffer_space())
    }

    /// The name of the path they take now.
    pub fn way(&self) -> Option<String> {
        self.0.paths().iter().find(|path| path.is_selected()).map(|path| path.id().to_string())
    }

    /// The next one that has arrived.
    pub fn receive(&self) -> Option<Vec<u8>> {
        let mut next = std::pin::pin!(self.0.read_datagram());
        match next.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(Ok(data)) => Some(data.to_vec()),
            _ => None,
        }
    }
}

/// At most this much per read, as a TCP link reads: everything that has arrived goes up in one piece, never one QUIC
/// packet's chunk at a time (each read is a trip into the runtime and an event for the helper's one thread).
const READ_MAX: usize = 262_144;

/// The reading half.
pub struct QuicReader {
    handle: Handle,
    recv: RecvStream,
    ended: Arc<AtomicBool>,
    buffer: Vec<u8>,
    head: Vec<u8>,
}

impl std::fmt::Debug for QuicReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuicReader")
    }
}

impl QuicReader {
    /// The next bytes in order, as they arrived; `None` once the peer finished, reset the stream, or the connection
    /// ended (closed, timed out, lost).
    pub fn read(&mut self) -> Option<Vec<u8>> {
        if !self.head.is_empty() {
            return Some(std::mem::take(&mut self.head));
        }
        match self.handle.block_on(self.recv.read(&mut self.buffer)) {
            Ok(Some(n)) if n > 0 => Some(self.buffer[..n].to_vec()),
            _ => {
                self.ended.store(true, Ordering::SeqCst);
                None
            }
        }
    }
}

impl Drop for QuicReader {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
    }
}

/// The writing half; finishing it (or dropping it) ends the connection.
pub struct QuicWriter {
    handle: Handle,
    connection: Connection,
    send: SendStream,
    peer_ended: Arc<AtomicBool>,
    opening: Option<u8>,
    rate: Rate,
    beside: Option<Beside>,
}

impl std::fmt::Debug for QuicWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuicWriter")
    }
}

/// Written in one go at most, and what may always be written ahead.
const PIECE: usize = 16 * 1024;
/// The same while the rate is not known yet, and the most then.
const FIRST: u64 = 256 * 1024;
const MOST_FIRST: u64 = 1024 * 1024;
/// What is written ahead of what the paths carry in a round trip: this much of their time.
const AHEAD: Duration = Duration::from_millis(50);
/// The rate is the highest of this long; a shortest round trip counts this long.
const RATE_WINDOW: Duration = Duration::from_secs(3);
const TRIP_WINDOW: Duration = Duration::from_secs(10);
/// On a new path what the first pieces took counts this long, so that a photo is through before anything is looked for;
/// before the first of them came, this is taken for it.
const TRIP_FIRST: Duration = Duration::from_secs(2);
const UNKNOWN: Duration = Duration::from_millis(400);
/// So many pieces tell the round trip of a line on which nothing waits: one may have been lost and sent again.
const TELLING: u8 = 3;

/// How fast the peer has confirmed what was written, lately, and how soon where nothing waited before it.
#[derive(Debug, Default)]
struct Rate {
    from: Option<(Instant, u64)>,
    /// When, how fast, and whether there was more to write all the while: only such a one tells what the line carries.
    samples: VecDeque<(Instant, u64, bool)>,
    /// The rate of this path when it was last known.
    learned: Option<u64>,
    /// Something had to wait since the last sample.
    held: bool,
    /// What was written up to a point, and when.
    marks: VecDeque<(u64, Instant)>,
    shortest: Duration,
    /// The last piece took hardly longer than that: nothing waits.
    clear: bool,
    /// Until when `shortest` counts.
    until: Option<Instant>,
    /// It was seen with nothing waiting: on a new path it is only the shortest so far.
    sure: bool,
    /// While the shortest one is looked for: since when next to nothing is under way, and what the pieces since took.
    empty: Option<(Instant, u8, Duration)>,
    /// The path in use, and what is known of the others.
    on: Option<PathId>,
    paths: Vec<(PathId, Duration)>,
    /// All that was written, by the last look.
    written: u64,
}

impl Rate {
    /// Bytes a second, `confirmed` being what the peer has of all that was written.
    fn heard(&mut self, now: Instant, confirmed: u64) -> u64 {
        while let Some((_, at)) = self.marks.front().filter(|(upto, _)| *upto <= confirmed).copied() {
            self.marks.pop_front();
            self.took(now, at);
        }
        let (since, had) = *self.from.get_or_insert((now, confirmed));
        let took = now.duration_since(since);
        if took >= self.shortest.max(Duration::from_millis(50)) {
            self.from = Some((now, confirmed));
            let rate = (u128::from(confirmed.saturating_sub(had)) * 1000 / took.as_millis().max(1)) as u64;
            self.samples.push_back((now, rate, std::mem::take(&mut self.held)));
        }
        while self.samples.front().is_some_and(|(at, _, _)| now.duration_since(*at) > RATE_WINDOW) {
            self.samples.pop_front();
        }
        self.samples.iter().map(|(_, rate, _)| *rate).max().unwrap_or(0)
    }

    /// The peer confirmed a piece written `at`.
    fn took(&mut self, now: Instant, at: Instant) {
        let trip = now.duration_since(at);
        self.clear = trip <= self.shortest * 5 / 4 + Duration::from_millis(10);
        if let Some((since, pieces, least)) = self.empty.filter(|(since, _, _)| at >= *since) {
            let least = if pieces == 0 { trip } else { least.min(trip) };
            self.empty = Some((since, pieces + 1, least));
            if pieces + 1 >= TELLING {
                (self.empty, self.shortest, self.until, self.sure) = (None, least, Some(now + TRIP_WINDOW), true);
            }
        } else {
            if self.sure && self.clear {
                self.until = Some(now + TRIP_WINDOW);
            }
            self.shortest = self.shortest.min(trip);
        }
    }

    /// Whether to write next to nothing for a moment: what is written ahead makes every round trip longer, so one as
    /// short as the shortest has to be seen now and then.
    fn looks(&mut self, now: Instant, on: Option<PathId>, under_way: u64) -> bool {
        if on.is_some() && on != self.on {
            let before = std::mem::replace(&mut self.on, on);
            if let Some(before) = before.filter(|_| self.sure) {
                self.paths.retain(|(path, _)| *path != before);
                self.paths.truncate(15);
                self.paths.insert(0, (before, self.shortest));
            }
            let known = self.paths.iter().find(|(path, _)| Some(*path) == on).map(|(_, shortest)| *shortest);
            self.shortest = known.unwrap_or(UNKNOWN);
            self.until = Some(now + if known.is_some() { TRIP_WINDOW } else { TRIP_FIRST });
            (self.sure, self.empty, self.learned) = (known.is_some(), None, None);
            self.samples.clear();
            // What the other path still confirms says nothing about this one.
            (self.from, self.held) = (None, false);
        }
        if self.until.is_none_or(|until| now <= until) {
            return false;
        }
        if self.empty.is_none() && under_way <= PIECE as u64 {
            self.empty = Some((now, 0, Duration::ZERO));
        }
        true
    }
}

/// Whether a call runs on this device: then files give way to it on every connection.
static BESIDE_CALL: AtomicBool = AtomicBool::new(false);

/// A call began or ended.
pub fn set_beside_call(call: bool) {
    BESIDE_CALL.store(call, Ordering::Relaxed);
}

/// A call runs.
pub fn beside_call() -> bool {
    BESIDE_CALL.load(Ordering::Relaxed)
}

/// How much of a file may be under way beside a call. The round trip grows as soon as more is sent than the line
/// carries, by whomever: the file then gives way, and takes what is left once it is short again (as LEDBAT, RFC 6817,
/// does for downloads in the background). Sound and pictures do not ask.
#[derive(Debug)]
struct Beside {
    ahead: f64,
    /// Nothing waited yet: twice as much every round trip.
    rising: bool,
    trips: Vec<Trips>,
    span: Instant,
    turn: Instant,
    /// The longest round trip of the paths that carry.
    trip: Duration,
    /// All that was allowed was under way since the last turn.
    full: bool,
}

/// One path's round trips.
#[derive(Debug)]
struct Trips {
    on: PathId,
    /// The shortest of this span and the one before.
    shortest: (Duration, Duration),
    /// What had gone over it at the last turn, and whether anything did in the turn before: only then is its round trip
    /// today's.
    sent: u64,
    carries: bool,
}

impl Beside {
    const LEAST: f64 = 4096.0;
    const FIRST: f64 = 16_384.0;
    const MOST: f64 = 4_194_304.0;
    const SPAN: Duration = Duration::from_secs(10);

    fn new(now: Instant) -> Self {
        let trip = Duration::from_millis(100);
        Self { ahead: Self::FIRST, rising: true, trips: Vec::new(), span: now, turn: now, trip, full: false }
    }

    /// Whether the file's next part may go. `paths`: each one's round trip and what went over it so far.
    fn room(&mut self, now: Instant, paths: &[(PathId, Duration, u64)], under_way: u64) -> bool {
        // Every span begins with a rest: with the file always under way, its own wait would pass for the line's.
        if now.duration_since(self.span) < self.trip * 3 / 2 && !self.rising {
            for (on, trip, _) in paths {
                if let Some(known) = self.trips.iter_mut().find(|known| known.on == *on && known.carries) {
                    known.shortest.1 = known.shortest.1.min(*trip);
                }
            }
            return false;
        }
        // Rising takes two: what it changed must be heard before it goes on.
        if now.duration_since(self.turn) >= if self.rising { self.trip * 2 } else { self.trip } {
            self.turn(now, paths);
        }
        let room = under_way as f64 <= self.ahead;
        self.full |= !room;
        room
    }

    fn turn(&mut self, now: Instant, paths: &[(PathId, Duration, u64)]) {
        self.trips.retain(|known| paths.iter().any(|(on, _, _)| *on == known.on));
        let anew = now.duration_since(self.span) >= Self::SPAN;
        let before = self.trips.iter().any(|known| known.carries);
        let (mut stays, mut holds, mut longest) = (false, 1.0_f64, Duration::ZERO);
        let mut waits_little = true;
        for (on, trip, sent) in paths {
            let at = self.trips.iter().position(|known| known.on == *on).unwrap_or_else(|| {
                self.trips.push(Trips { on: *on, shortest: (*trip, *trip), sent: *sent, carries: false });
                self.trips.len() - 1
            });
            let known = &mut self.trips[at];
            let carries = sent.saturating_sub(known.sent) >= 1200;
            stays |= carries && known.carries;
            (known.sent, known.carries) = (*sent, carries);
            if !carries {
                continue;
            }
            if anew {
                known.shortest = (known.shortest.1, *trip);
            }
            known.shortest.1 = known.shortest.1.min(*trip);
            let shortest = known.shortest.0.min(known.shortest.1);
            let (waits, bearable) = (*trip - shortest, Duration::from_millis(20) + shortest / 5);
            if waits > bearable {
                // What the line holds is what was under way less what waited; a little may wait, so it never runs dry.
                holds = holds.min((shortest + bearable / 2).as_secs_f64() / trip.as_secs_f64());
            }
            waits_little &= waits < bearable / 2;
            longest = longest.max(*trip);
        }
        if longest > Duration::ZERO {
            self.trip = longest;
        }
        if before && !stays && longest > Duration::ZERO {
            // Everything goes another way now, which may be far slower.
            (self.ahead, self.rising) = (self.ahead.min(Self::FIRST), true);
        } else if holds < 1.0 {
            self.ahead *= holds.clamp(0.5, 0.9);
            self.rising = false;
        } else if self.full {
            self.ahead *= match self.rising {
                true => 2.0,
                false if waits_little => 1.25,
                false => 1.05,
            };
        }
        self.ahead = self.ahead.clamp(Self::LEAST, Self::MOST);
        if anew {
            self.span = now;
        }
        (self.turn, self.full) = (now, false);
    }
}

impl QuicWriter {
    /// Whether a file's next part may go: at once without a call, beside one while the line has room for it.
    pub fn room_beside_call(&mut self) -> bool {
        if !beside_call() || self.connection.close_reason().is_some() {
            self.beside = None;
            return true;
        }
        let now = Instant::now();
        let (mut paths, mut windows, mut under_way) = (Vec::with_capacity(8), Vec::with_capacity(8), 0);
        for path in self.connection.paths().iter() {
            let stats = path.stats();
            paths.push((path.id(), stats.rtt, stats.udp_tx.bytes));
            windows.push((path.id(), stats.cwnd));
            under_way = stats.szf_unacked;
        }
        let beside = self.beside.get_or_insert_with(|| Beside::new(now));
        // What waits for QUIC's own window keeps sound and pictures waiting there too.
        let room = beside.room(now, &paths, under_way);
        let carries = |on: &PathId| beside.trips.iter().any(|known| known.on == *on && known.carries);
        let window = windows.iter().filter(|(on, _)| carries(on)).map(|(_, window)| *window).max();
        room && window.is_none_or(|window| under_way <= window * 3 / 4)
    }

    /// Waits until the connection holds little more than its paths carry, and says how much was written so far. QUIC
    /// would take megabytes at once, and what it took goes out in order: a message, a call's sign of life or its
    /// picture written after a photo waited for all of that, many seconds on a slow line. What waits in the session's
    /// own queues instead is overtaken there.
    async fn room(&mut self) -> u64 {
        loop {
            let (mut written, mut under_way, mut on) = (None, 0, None);
            let mut window = 0;
            for path in self.connection.paths().iter() {
                let stats = path.stats();
                (written, under_way) = (Some(stats.szf_written), stats.szf_unacked);
                if path.is_selected() {
                    (on, window) = (Some(path.id()), stats.cwnd);
                }
            }
            // No path for a moment: nothing says what was confirmed.
            let Some(written) = written else { return self.rate.written };
            let now = Instant::now();
            let rate = self.rate.heard(now, written.saturating_sub(under_way));
            // Beside a call nothing is held back to find the shortest round trip: a call's sound or pictures in this stream
            // stood still for that long, and the picture took it for a full line. Files give way there by themselves
            // ([`Beside`]), and what a call writes is little enough to tell the round trip as it goes.
            let looks = self.rate.looks(now, on, under_way) && !beside_call();
            let shortest = self.rate.shortest;
            // More than what was carried lately, so that a path that carries more is found out: twice that while nothing
            // waits, else a quarter more.
            let more = if self.rate.clear { 8 } else { 5 };
            let carried = u128::from(rate) * (shortest + AHEAD).as_millis() / 1000;
            // Until the rate is known (again), what it was on this path, or enough for a small photo not to be held up by
            // finding it out; if nothing waits, twice what QUIC itself would have under way, so that its window grows as
            // without this.
            let known = self.rate.samples.iter().filter(|(_, _, held)| *held).count() >= 3;
            if known {
                self.rate.learned = Some(rate);
            }
            let least = match self.rate.learned {
                _ if known || looks => PIECE as u64,
                Some(learned) => (u128::from(learned) * (shortest + AHEAD).as_millis() / 500) as u64,
                None => FIRST.max(2 * window),
            };
            let least = if self.rate.clear && !known && !looks { least.max(2 * window) } else { least };
            let least = least.clamp(PIECE as u64, MOST_FIRST);
            let most = if looks { least } else { least.max(carried as u64 * more / 4 + PIECE as u64) };
            if under_way <= most || self.connection.close_reason().is_some() {
                return written;
            }
            self.rate.held = true;
            let wait = if shortest.is_zero() { UNKNOWN } else { shortest } / 8;
            tokio::time::sleep(wait.clamp(Duration::from_millis(1), Duration::from_millis(10))).await;
        }
    }

    /// Writes all of `bytes`, waiting while flow or congestion control hold them.
    pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let opened = self.opening.take().map(|opening| [&[opening], bytes].concat());
        let bytes = opened.as_deref().unwrap_or(bytes);
        let handle = self.handle.clone();
        let written = handle.block_on(async {
            for piece in bytes.chunks(PIECE) {
                let (written, now) = (self.room().await, Instant::now());
                self.send.write_all(piece).await?;
                self.rate.written = written + piece.len() as u64;
                self.rate.marks.push_back((self.rate.written, now));
            }
            Ok(())
        });
        written.map_err(|error| match error {
            WriteError::ConnectionLost(why) => io::Error::other(format!("connection lost: {why}")),
            other => io::Error::other(other.to_string()),
        })
    }

    /// The smoothed round trip of the path the connection sends on now.
    pub fn rtt(&self) -> Duration {
        let paths = self.connection.paths();
        let selected = paths.iter().find(|p| p.is_selected()).map(|p| p.rtt());
        selected.or_else(|| paths.iter().map(|p| p.rtt()).min()).unwrap_or(Duration::ZERO)
    }

    /// Everything written goes out, then the end of the stream; waits up to `linger` for the peer to acknowledge it,
    /// and up to `linger` more for the peer to end its side, then closes the connection.
    pub fn finish(mut self, linger: Duration) {
        if self.send.finish().is_ok() {
            let stopped = self.send.stopped();
            let _ = self.handle.block_on(async { tokio::time::timeout(linger, stopped).await });
        }
        let deadline = Instant::now() + linger;
        while !self.peer_ended.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.connection.close(VarInt::from_u32(0), b"");
    }
}
