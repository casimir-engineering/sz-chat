//! A small log of connections for a helper that runs unattended on a computer and keeps no other log (the one that
//! links an app). It answers one question: why something went over the relay and not directly. It writes only if
//! `paths.log` already stands in the state folder: nothing here and no app creates that file. Numbers and fixed words
//! only, by the types below: no name, ID, address, port, network, text or file can get into a line.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use szfriends_core::wire::RouteMethod;

/// Then it moves to `paths.log.1`; the one before that goes.
const MOST: u64 = 256 * 1024;
/// The chosen path is said at most this often, and without any change this often.
const CHOSEN_EVERY: Duration = Duration::from_secs(10);
const STILL_EVERY: Duration = Duration::from_secs(300);
/// Lines in a minute on tries, hole punching and VPNs; what is above that is only counted. What became of connections and
/// their paths is always written ([`Sink::must`]).
const A_MINUTE: u32 = 60;
/// So many tries of a route that end alike are written one by one; from then on they are counted, once a minute.
const ALIKE: u32 = 3;
/// Hole punching toward one friend is said at most this often, and when nothing about it changes this often.
const PUNCHES_EVERY: Duration = Duration::from_secs(5);
const SAME_PUNCHES_EVERY: Duration = Duration::from_secs(60);
/// Friends whose hole punching waits to be said.
const PUNCHED: usize = 64;
/// Tries whose end nobody told.
const FORGET: Duration = Duration::from_secs(600);

static ON: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Option<Sink>> = Mutex::new(None);
/// Apart from the log, so that a connection's task never waits for the disk.
static PUNCHES: Mutex<Vec<([u8; 32], Punched)>> = Mutex::new(Vec::new());

/// How a hole punching ended, and how many addresses each side had.
type Punch = (&'static str, Option<(usize, usize)>);

/// What was tried toward one friend, whose key is never written.
struct Punched {
    last: Punch,
    times: u32,
    /// What was last said, how often in a row, and when.
    said: Option<(Punch, u32, Instant)>,
}

/// One path of a connection, as it is now. `at` tells paths apart and is never written.
pub(crate) struct Quality {
    pub at: Option<SocketAddr>,
    pub route: RouteMethod,
    pub rtt: Duration,
    pub sent: u64,
    pub lost: u64,
    pub chosen: bool,
}

struct Known {
    at: Option<SocketAddr>,
    route: RouteMethod,
    number: u32,
    /// Packets sent and lost when it was last written.
    said: (u64, u64),
}

struct Connection {
    number: u32,
    route: RouteMethod,
    since: Instant,
    paths: Vec<Known>,
    made: u32,
    chosen: Option<u32>,
    said: Option<(Option<u32>, Instant)>,
    changes: u32,
    vpn: Option<(bool, Option<bool>, Option<bool>)>,
}

struct Sink {
    file: File,
    path: PathBuf,
    written: u64,
    minute: (Instant, u32, u32),
    connections: HashMap<u64, Connection>,
    made: u32,
    /// What runs, by a key that is never written.
    tries: HashMap<Vec<u8>, (RouteMethod, Instant)>,
    /// How a route's tries ended last, how many in a row, and how many of them wait to be said since when.
    ends: HashMap<u8, (&'static str, u32, u32, Instant)>,
    /// What was last said of a pair's route: the reason, and how long it rests.
    next: HashMap<(String, u8), (&'static str, Option<i64>)>,
    network: Option<Instant>,
}

fn kind(route: RouteMethod) -> &'static str {
    match route {
        RouteMethod::Lan => "lan",
        RouteMethod::PeerToPeerWifi => "wifi-direct",
        RouteMethod::Internet => "internet",
        RouteMethod::Bluetooth => "bluetooth",
        RouteMethod::Relay => "relay",
        RouteMethod::None => "none",
    }
}

fn yes(on: bool) -> &'static str {
    if on {
        "yes"
    } else {
        "no"
    }
}

fn stamp() -> String {
    let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let (seconds, ms) = (at.as_secs(), at.subsec_millis());
    let (year, month, day) = szfriends_core::presentation::time::civil_from_days((seconds / 86_400) as i64);
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

fn open_there(path: &Path, create: bool) -> Option<File> {
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let file = options.open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600)).ok()?;
    }
    Some(file)
}

/// At the helper's start.
pub(crate) fn open(state_dir: &Path) {
    let path = state_dir.join("paths.log");
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return;
    }
    let Some(file) = open_there(&path, false) else { return };
    let written = file.metadata().map_or(0, |m| m.len());
    let mut sink = Sink {
        file,
        path,
        written,
        minute: (Instant::now(), 0, 0),
        connections: HashMap::new(),
        made: 0,
        tries: HashMap::new(),
        ends: HashMap::new(),
        next: HashMap::new(),
        network: None,
    };
    sink.must(format_args!("- began"));
    crate::nearby::quic::log_holepunches();
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    ON.store(true, Ordering::Release);
}

pub(crate) fn on() -> bool {
    ON.load(Ordering::Acquire)
}

fn with(work: impl FnOnce(&mut Sink)) {
    if !on() {
        return;
    }
    if let Some(sink) = LOG.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        work(sink);
    }
}

impl Sink {
    fn say(&mut self, line: std::fmt::Arguments<'_>) {
        if self.minute.0.elapsed() >= Duration::from_secs(60) {
            let left = std::mem::replace(&mut self.minute, (Instant::now(), 0, 0)).2;
            if left > 0 {
                self.write(format_args!("- left-out {left}"));
            }
        }
        if self.minute.1 >= A_MINUTE {
            self.minute.2 += 1;
            return;
        }
        self.minute.1 += 1;
        self.write(line);
    }

    /// As [`Self::say`], and never left out.
    fn must(&mut self, line: std::fmt::Arguments<'_>) {
        self.write(line);
    }

    fn write(&mut self, line: std::fmt::Arguments<'_>) {
        let line = format!("{} {line}\n", stamp());
        if self.written + line.len() as u64 > MOST {
            // Whoever took the file away has switched this off.
            let moved = std::fs::rename(&self.path, self.path.with_extension("log.1")).is_ok();
            let Some(file) = moved.then(|| open_there(&self.path, true)).flatten() else {
                return ON.store(false, Ordering::Release);
            };
            (self.file, self.written) = (file, 0);
        }
        if self.file.write_all(line.as_bytes()).is_ok() {
            self.written += line.len() as u64;
        }
    }

    /// The number of the connection that session `id` is, or `-`.
    fn number(&self, id: Option<u64>) -> String {
        id.and_then(|id| self.connections.get(&id)).map_or("-".to_owned(), |c| c.number.to_string())
    }
}

/// A session went live.
pub(crate) fn up(id: u64, route: RouteMethod) {
    with(|sink| {
        sink.made += 1;
        let number = sink.made;
        let connection = Connection {
            number,
            route,
            since: Instant::now(),
            paths: vec![],
            made: 0,
            chosen: None,
            said: None,
            changes: 0,
            vpn: None,
        };
        sink.connections.insert(id, connection);
        sink.must(format_args!("{number} up {}", kind(route)));
    });
}

/// A session ended: `theirs` and `ours` are the reasons' codes on the wire.
pub(crate) fn down(id: u64, how: &'static str, theirs: Option<u8>, ours: Option<u8>) {
    with(|sink| {
        let Some(c) = sink.connections.remove(&id) else { return };
        let code = |code: Option<u8>| code.map_or("-".to_owned(), |code| code.to_string());
        let lived = c.since.elapsed().as_secs();
        sink.must(format_args!("{} down {} {how} {} {} {lived}s", c.number, kind(c.route), code(theirs), code(ours)));
    });
}

/// Every path session `id` has now, about once a second.
pub(crate) fn paths(id: u64, now: Vec<Quality>) {
    with(|sink| {
        let Some(mut c) = sink.connections.remove(&id) else { return };
        let n = c.number;
        c.paths.retain(|old| {
            let stays = now.iter().any(|q| q.at == old.at && q.route == old.route);
            if !stays {
                sink.must(format_args!("{n} path p{} {} closed", old.number, kind(old.route)));
            }
            stays
        });
        for q in &now {
            if !c.paths.iter().any(|old| old.at == q.at && old.route == q.route) {
                c.made += 1;
                sink.must(format_args!("{n} path p{} {} opened", c.made, kind(q.route)));
                c.paths.push(Known { at: q.at, route: q.route, number: c.made, said: (q.sent, q.lost) });
            }
        }
        let known = |q: &Quality| c.paths.iter().position(|old| old.at == q.at && old.route == q.route);
        let chosen = now.iter().find(|q| q.chosen).and_then(|q| Some((known(q)?, q)));
        let number = chosen.map(|(at, _)| c.paths[at].number);
        if number != c.chosen {
            c.chosen = number;
            c.changes += 1;
        }
        let ago = c.said.map(|(_, at)| at.elapsed());
        let changed = c.said.is_none_or(|(said, _)| said != number) || c.changes > 1;
        let due = ago.is_none_or(|ago| changed && ago >= CHOSEN_EVERY || ago >= STILL_EVERY);
        if let Some((at, q)) = chosen.filter(|_| due) {
            let direct = |q: &&Quality| matches!(q.route, RouteMethod::Lan | RouteMethod::Internet | RouteMethod::PeerToPeerWifi);
            let best = now.iter().filter(|o| !o.chosen).filter(direct).min_by_key(|o| o.rtt);
            let best = best.and_then(|q| Some((known(q)?, q)));
            let mut measured = |at: usize, q: &Quality| {
                let (sent, lost) = std::mem::replace(&mut c.paths[at].said, (q.sent, q.lost));
                let (sent, lost) = (q.sent.saturating_sub(sent), q.lost.saturating_sub(lost));
                let share = if sent == 0 { "-".to_owned() } else { format!("{:.1}%", lost as f64 * 100.0 / sent as f64) };
                format!("{}ms {share}", q.rtt.as_millis())
            };
            let of = measured(at, q);
            let beside = best.map(|(at, q)| (at, measured(at, q)));
            let beside = beside.map_or("-".to_owned(), |(at, of)| format!("p{} {} {of}", c.paths[at].number, kind(c.paths[at].route)));
            let word = if changed { "chosen" } else { "still" };
            sink.must(format_args!("{n} {word} p{} {} {of} best-direct {beside} changes {}", c.paths[at].number, kind(q.route), c.changes));
            (c.said, c.changes) = (Some((number, Instant::now())), 0);
        }
        sink.connections.insert(id, c);
    });
}

/// A try to connect begins. `key` tells tries apart and is never written.
pub(crate) fn try_begins(key: &[u8], route: RouteMethod) {
    with(|sink| {
        sink.tries.retain(|_, (_, at)| at.elapsed() < FORGET);
        let alike = sink.ends.get(&(route as u8)).is_some_and(|(_, row, ..)| *row >= ALIKE);
        if sink.tries.insert(key.to_vec(), (route, Instant::now())).is_none() && !alike {
            sink.say(format_args!("- try {} start", kind(route)));
        }
    });
}

/// It ended: `ok`, `no-answer`, `refused` or `given-up`.
pub(crate) fn try_ends(key: &[u8], how: &'static str) {
    with(|sink| {
        let Some((route, at)) = sink.tries.remove(key) else { return };
        let (last, row, more, since) = sink.ends.remove(&(route as u8)).unwrap_or((how, 0, 0, Instant::now()));
        if last == how && row >= ALIKE {
            let (more, due) = (more + 1, since.elapsed() >= Duration::from_secs(60));
            if due {
                sink.say(format_args!("- try {} {how} {more} more in {}s", kind(route), since.elapsed().as_secs()));
            }
            let (more, since) = if due { (0, Instant::now()) } else { (more, since) };
            sink.ends.insert(route as u8, (how, row, more, since));
            return;
        }
        if more > 0 {
            sink.say(format_args!("- try {} {last} {more} more in {}s", kind(route), since.elapsed().as_secs()));
        }
        let row = if last == how { row + 1 } else { 1 };
        sink.ends.insert(route as u8, (how, row, 0, Instant::now()));
        sink.say(format_args!("- try {} {how} {}ms", kind(route), at.elapsed().as_millis()));
    });
}

/// What a whole online try used: the numbers of its first and last technique, all it used as bits, how often it tried
/// directly again, and its end.
pub(crate) fn techniques(first: u8, last: u8, used: u32, again: u32, relay: bool, end: u8) {
    with(|sink| {
        let relay = yes(relay);
        sink.say(format_args!("- tried internet techniques {used:#x} first {first} last {last} again {again} relay-needed {relay} end {end}"));
    });
}

/// Why a route of a pair isn't tried now, and how long it rests between two tries (ms). Said only when it changes.
pub(crate) fn next_try(pair: &str, session: Option<u64>, route: RouteMethod, rest: Option<i64>, why: &'static str) {
    with(|sink| {
        let said = sink.next.insert((pair.to_owned(), route as u8), (why, rest));
        if said != Some((why, rest)) {
            let rest = rest.map_or("-".to_owned(), |ms| format!("{}s", ms / 1000));
            sink.say(format_args!("{} next-try {} {rest} {why}", sink.number(session), kind(route)));
        }
    });
}

/// A hole punching toward `peer`, from the connection's own task: only counted here.
#[cfg_attr(not(feature = "quic"), allow(dead_code))]
pub(crate) fn punched(peer: [u8; 32], how: &'static str, addresses: Option<(usize, usize)>) {
    if !on() {
        return;
    }
    let mut all = PUNCHES.lock().unwrap_or_else(|e| e.into_inner());
    let last = (how, addresses);
    if let Some((_, one)) = all.iter_mut().find(|(of, _)| *of == peer) {
        (one.last, one.times) = (last, one.times + 1);
        return;
    }
    if all.len() == PUNCHED {
        all.remove(0);
    }
    all.push((peer, Punched { last, times: 1, said: None }));
}

/// Says what was counted since: about once a second. `session` gives a friend's session.
pub(crate) fn punches(session: impl Fn(&[u8; 32]) -> Option<u64>) {
    with(|sink| {
        for (peer, one) in PUNCHES.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
            let row = one.said.map_or(0, |(said, row, _)| if said == one.last { row } else { 0 });
            let every = if row >= ALIKE { SAME_PUNCHES_EVERY } else { PUNCHES_EVERY };
            if one.times == 0 || one.said.is_some_and(|(.., at)| at.elapsed() < every) {
                continue;
            }
            let (n, times) = (sink.number(session(peer)), std::mem::take(&mut one.times));
            match one.last {
                (_, Some((ours, theirs))) => sink.say(format_args!("{n} punch ours {ours} theirs {theirs} times {times}")),
                (how, None) => sink.say(format_args!("{n} punch not-sent {how} times {times}")),
            }
            one.said = Some((one.last, row + 1, Instant::now()));
        }
    });
}

/// The next direct tries go out from another port.
pub(crate) fn other_port() {
    with(|sink| sink.say(format_args!("- punch other-port")));
}

/// Forgets what was said of pairs that are gone.
pub(crate) fn keep_pairs(there: impl Fn(&str) -> bool) {
    with(|sink| sink.next.retain(|(pair, _), _| there(pair)));
}

/// Whether a VPN is on, on this side and on theirs (`-` before they said so), and whether direct paths go around this side's.
pub(crate) fn vpn(session: Option<u64>, here: bool, there: Option<bool>, around: Option<bool>) {
    with(|sink| {
        let Some(c) = session.and_then(|id| sink.connections.get_mut(&id)) else { return };
        // Said only while a direct try or path is there: until then the last word holds.
        let around = around.or(c.vpn.and_then(|(.., last)| last)).filter(|_| here);
        if c.vpn.replace((here, there, around)) == Some((here, there, around)) {
            return;
        }
        let direct = around.map_or("-", |around| if around { "around" } else { "through" });
        let n = c.number;
        sink.say(format_args!("{n} vpn here {} there {} direct {direct}", yes(here), there.map_or("-", yes)));
    });
}

/// Something of ours stayed without a confirmation on session `id`, for `after`, and went over another line as well.
pub(crate) fn unanswered(id: u64, over: RouteMethod, then: RouteMethod, after: Duration) {
    with(|sink| {
        let n = sink.number(Some(id));
        sink.say(format_args!("{n} unanswered {} {}ms then {}", kind(over), after.as_millis(), kind(then)));
    });
}

/// This device changed the network.
pub(crate) fn network_changed() {
    with(|sink| {
        if sink.network.is_none_or(|at| at.elapsed() >= Duration::from_secs(2)) {
            sink.must(format_args!("- network changed"));
        }
        sink.network = Some(Instant::now());
    });
}
