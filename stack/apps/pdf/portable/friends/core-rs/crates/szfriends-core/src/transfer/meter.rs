//! What each route carried for each transfer, sans-IO (PROTOCOL.md § Fast transfers, Progress by route): the helper
//! counts the file bytes of every PART and CHUNK a session sends or receives, by the transfer they belong to and the
//! session's route, and the views draw the transfer's bar split by those counts, its routes in use right now, a speed
//! that does not jitter and a time left that counts down instead of jumping. The Objective-C helper's
//! `SZFriendsRouteMeter` is the same, rule for rule.
//!
//! Cheap: one map entry per transfer moving, a few adds per frame, and the speed and time left worked out only when a
//! snapshot asks (at most a few times a second).

use std::collections::HashMap;

use szfriends_wire::RouteMethod;

/// A route carried the transfer "right now" when its last bytes are this recent (seconds). Bluetooth's 16 KiB parts
/// come several times a second, the relay's every fraction of a second, so a route in use never blinks out.
pub const ACTIVE_SECONDS: f64 = 1.5;
/// A link to a person or device is drawn carrying (its icon in its route's colour, PROTOCOL.md § Shared objects, Route,
/// live_routes) while file bytes or their acknowledgements crossed it this recently (seconds); idle (grey) otherwise.
pub const CARRYING_SECONDS: f64 = 2.0;
/// The speed's smoothing: an exponential average over about this many seconds, so the figure moves calmly.
pub const RATE_SECONDS: f64 = 3.0;
/// Samples closer together than this are folded into the next one.
const SAMPLE_SECONDS: f64 = 0.25;
/// No speed is claimed before the first bytes are this old.
const FIRST_RATE_SECONDS: f64 = 1.0;
/// The time left keeps counting down from its last value while a new estimate stays within this share of it (or 2 s).
const LEFT_TOLERANCE: f64 = 0.25;
/// A transfer nothing was counted for in this long is forgotten.
const FORGET_SECONDS: f64 = 120.0;
/// Nothing counted for a transfer in this long: it is waiting (a route changing, a session starting again). It shows
/// no speed and no time left, and its speed starts afresh with its next bytes instead of decaying towards zero, which
/// gave hundreds of hours left (2026-12-04).
pub const WAITING_SECONDS: f64 = 3.0;
/// Below this speed no time left is worth showing: a trickle of a few hundred bytes a second gave tens of hours.
pub const TIMED_BYTES_PER_SECOND: f64 = 1000.0;

const ROUTES: [RouteMethod; 5] =
    [RouteMethod::Lan, RouteMethod::PeerToPeerWifi, RouteMethod::Internet, RouteMethod::Bluetooth, RouteMethod::Relay];

fn slot(route: RouteMethod) -> Option<usize> {
    ROUTES.iter().position(|r| *r == route)
}

#[derive(Clone, Debug, Default)]
struct Meter {
    bytes: [u64; 5],
    /// When each route's current run of bytes began, and when it last carried any.
    first: [f64; 5],
    last: [f64; 5],
    total: u64,
    began: f64,
    sample_at: f64,
    sample_total: u64,
    rate: f64,
    /// The time left last shown: when, and how many seconds it said then.
    left: Option<(f64, f64)>,
    touched: f64,
}

/// One transfer's counts as a snapshot shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// Moving, but nothing was counted for `WAITING_SECONDS`: no speed and no time left.
    pub waiting: bool,
    /// Bytes each route carried, in the routes' fixed order (same Wi-Fi, direct Wi-Fi, Internet, Bluetooth, relay);
    /// routes that carried nothing are left out.
    pub route_bytes: Vec<(RouteMethod, u64)>,
    /// The routes carrying it right now, in the same order.
    pub active: Vec<RouteMethod>,
    /// Smoothed; 0 until a second of bytes was counted.
    pub bytes_per_second: f64,
    /// Seconds left at that speed, counting down steadily; 0 when unknown, waiting or slower than
    /// `TIMED_BYTES_PER_SECOND`.
    pub seconds_left: f64,
}

/// When one session last carried file bytes each way, by route: what a person's or device's route icons colour.
#[derive(Clone, Copy, Debug, Default)]
struct Moved {
    sent: [f64; 5],
    received: [f64; 5],
    /// When acknowledgements of file bytes (HAVE, ACK) last came on it.
    acked: [f64; 5],
}

impl Moved {
    /// When this session last carried file bytes or their acknowledgements over route slot `i`.
    fn last_carried(&self, i: usize) -> f64 {
        self.sent[i].max(self.received[i]).max(self.acked[i])
    }
}

/// What a person's or device's sessions are moving right now (ADR 0027 § 4, PROTOCOL.md § Shared objects, Route,
/// moving): the routes that carried file bytes in the last `ACTIVE_SECONDS`, in the routes' fixed order, and which way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Moving {
    pub routes: Vec<RouteMethod>,
    pub sending: bool,
    pub receiving: bool,
}

/// Every transfer the helper is moving, by transfer id (the hex of the frames' ID), and when each session last
/// carried file bytes, by session.
#[derive(Debug, Default)]
pub struct RouteMeter {
    transfers: HashMap<String, Meter>,
    sessions: HashMap<u64, Moved>,
    /// The most of each of our files its receiver was known to have in this run of the helper. A new session's
    /// acknowledgements start again from nothing, and the sender's bar dropped to 0 when a route changed although the
    /// receiver kept what it had (2026-12-04).
    reached: HashMap<String, u64>,
}

impl RouteMeter {
    pub fn new() -> Self {
        Self::default()
    }

    /// `bytes` of `transfer`'s file went or came on a session over `route`.
    pub fn carried(&mut self, transfer: &str, route: RouteMethod, bytes: u64, now: f64) {
        let Some(i) = slot(route) else { return };
        if bytes == 0 {
            return;
        }
        if !self.transfers.contains_key(transfer) {
            self.transfers.retain(|_, m| now - m.touched < FORGET_SECONDS);
            self.transfers.insert(transfer.to_owned(), Meter { began: now, sample_at: now, ..Meter::default() });
        }
        let m = self.transfers.get_mut(transfer).expect("inserted");
        if m.total > 0 && now - m.touched > WAITING_SECONDS {
            // Moving again after waiting: the speed is measured afresh.
            (m.began, m.sample_at, m.sample_total, m.rate, m.left) = (now, now, m.total, 0.0, None);
        }
        if m.bytes[i] == 0 || now - m.last[i] > ACTIVE_SECONDS {
            m.first[i] = now;
        }
        m.bytes[i] += bytes;
        m.last[i] = now;
        m.total += bytes;
        m.touched = now;
    }

    /// File bytes went (`sent`) or came on `session` over `route`: its route icons show it moving for
    /// `ACTIVE_SECONDS`.
    pub fn session_carried(&mut self, session: u64, route: RouteMethod, sent: bool, now: f64) {
        let Some(i) = slot(route) else { return };
        self.forget_sessions(session, now);
        let moved = self.sessions.entry(session).or_default();
        if sent {
            moved.sent[i] = now;
        } else {
            moved.received[i] = now;
        }
    }

    /// Acknowledgements of file bytes (HAVE, ACK) came on `session` over `route`: its link shows carrying for
    /// `CARRYING_SECONDS`, though nothing of the file itself crossed it.
    pub fn session_acknowledged(&mut self, session: u64, route: RouteMethod, now: f64) {
        let Some(i) = slot(route) else { return };
        self.forget_sessions(session, now);
        self.sessions.entry(session).or_default().acked[i] = now;
    }

    /// Before a new session is counted: the sessions nothing was counted for in `FORGET_SECONDS` are forgotten.
    fn forget_sessions(&mut self, session: u64, now: f64) {
        if !self.sessions.contains_key(&session) {
            let recent =
                |m: &Moved| m.sent.iter().chain(&m.received).chain(&m.acked).any(|at| now - at < FORGET_SECONDS);
            self.sessions.retain(|_, m| recent(m));
        }
    }

    /// The routes among `sessions` (each with the route it runs on) that carried file bytes or their
    /// acknowledgements in the last `CARRYING_SECONDS`.
    pub fn carrying(&self, sessions: &[(u64, RouteMethod)], now: f64) -> Vec<RouteMethod> {
        let mut routes = Vec::new();
        for (session, route) in sessions {
            let (Some(i), Some(moved)) = (slot(*route), self.sessions.get(session)) else { continue };
            let last = moved.last_carried(i);
            if last > 0.0 && now - last <= CARRYING_SECONDS && !routes.contains(route) {
                routes.push(*route);
            }
        }
        routes
    }

    /// Every session that carried file bytes or acknowledgements in the last `CARRYING_SECONDS`, and on which route,
    /// sorted: when it changes, the links drawn carrying change (one turns grey `CARRYING_SECONDS` after its last).
    pub fn carrying_sessions(&self, now: f64) -> Vec<(u64, usize)> {
        let mut carrying = Vec::new();
        for (session, moved) in &self.sessions {
            for i in 0..ROUTES.len() {
                let last = moved.last_carried(i);
                if last > 0.0 && now - last <= CARRYING_SECONDS {
                    carrying.push((*session, i));
                }
            }
        }
        carrying.sort_unstable();
        carrying
    }

    /// What `sessions` (a person's or device's) moved in the last `ACTIVE_SECONDS`; nothing when idle.
    pub fn moving(&self, sessions: &[u64], now: f64) -> Moving {
        let recent = |at: f64| at > 0.0 && now - at <= ACTIVE_SECONDS;
        let mut moving = Moving::default();
        for (i, route) in ROUTES.iter().enumerate() {
            let mut used = false;
            for moved in sessions.iter().filter_map(|s| self.sessions.get(s)) {
                if recent(moved.sent[i]) {
                    used = true;
                    moving.sending = true;
                }
                if recent(moved.received[i]) {
                    used = true;
                    moving.receiving = true;
                }
            }
            if used {
                moving.routes.push(*route);
            }
        }
        moving
    }

    /// Every session moving now and on which route (its slot in the fixed order), sorted: when it changes, the icons
    /// that show it change (a route stops moving `ACTIVE_SECONDS` after its last bytes).
    pub fn moving_sessions(&self, now: f64) -> Vec<(u64, usize)> {
        let mut moving = Vec::new();
        for (session, moved) in &self.sessions {
            for i in 0..ROUTES.len() {
                let last = moved.sent[i].max(moved.received[i]);
                if last > 0.0 && now - last <= ACTIVE_SECONDS {
                    moving.push((*session, i));
                }
            }
        }
        moving.sort_unstable();
        moving
    }

    /// The transfers counted in this run that nothing was counted for in `WAITING_SECONDS`, sorted: when it changes,
    /// the cards that say "Waiting…" change.
    pub fn waiting(&self, now: f64) -> Vec<String> {
        let mut waiting: Vec<String> =
            self.transfers.iter().filter(|(_, m)| now - m.touched > WAITING_SECONDS).map(|(t, _)| t.clone()).collect();
        waiting.sort_unstable();
        waiting
    }

    /// Bytes each route carried for `transfer` in this run of the helper, in the routes' fixed order, without touching
    /// its speed; empty when nothing was counted for it.
    pub fn route_bytes(&self, transfer: &str) -> Vec<(RouteMethod, u64)> {
        let Some(m) = self.transfers.get(transfer) else { return Vec::new() };
        ROUTES.iter().zip(m.bytes).filter(|(_, b)| *b > 0).map(|(r, b)| (*r, b)).collect()
    }

    /// The transfer is over (saved, cancelled, failed): its counts go.
    pub fn forget(&mut self, transfer: &str) {
        self.transfers.remove(transfer);
        self.reached.remove(transfer);
    }

    /// The receiver of our `transfer` has `bytes` of it as far as this session knows; returns the most it was known
    /// to have, which a sender's progress never drops below.
    pub fn reach(&mut self, transfer: &str, bytes: u64) -> u64 {
        let reached = self.reached.entry(transfer.to_owned()).or_default();
        *reached = (*reached).max(bytes);
        *reached
    }

    /// The most the receiver of our `transfer` was known to have; 0 when nothing was acknowledged in this run.
    pub fn reached(&self, transfer: &str) -> u64 {
        self.reached.get(transfer).copied().unwrap_or(0)
    }

    /// The counts of `transfer`, with `remaining` bytes still to go; None when nothing was counted for it.
    pub fn reading(&mut self, transfer: &str, remaining: u64, now: f64) -> Option<Reading> {
        let m = self.transfers.get_mut(transfer)?;
        let waiting = now - m.touched > WAITING_SECONDS;
        if waiting {
            (m.rate, m.left) = (0.0, None);
        }
        let dt = now - m.sample_at;
        if !waiting && dt >= SAMPLE_SECONDS && now - m.began >= FIRST_RATE_SECONDS {
            let instant = (m.total - m.sample_total) as f64 / dt;
            if m.rate > 0.0 {
                m.rate += (1.0 - (-dt / RATE_SECONDS).exp()) * (instant - m.rate);
            } else {
                m.rate = instant;
            }
            m.sample_at = now;
            m.sample_total = m.total;
        }
        let mut reading = Reading { waiting, bytes_per_second: m.rate, ..Reading::default() };
        for (i, route) in ROUTES.iter().enumerate() {
            if m.bytes[i] == 0 {
                continue;
            }
            reading.route_bytes.push((*route, m.bytes[i]));
            // In use: carried something lately, and no other route took over since (a route that began after this
            // one's last bytes replaced it, as the direct route replaces the relay: the icons switch at once).
            let recent = now - m.last[i] <= ACTIVE_SECONDS;
            let replaced = (0..ROUTES.len()).any(|j| j != i && m.bytes[j] > 0 && m.first[j] > m.last[i]);
            if recent && !replaced {
                reading.active.push(*route);
            }
        }
        if m.rate >= TIMED_BYTES_PER_SECOND && remaining > 0 {
            let estimate = remaining as f64 / m.rate;
            let kept = m.left.map(|(at, said)| said - (now - at)).filter(|predicted| {
                *predicted > 0.0 && (estimate - predicted).abs() <= (predicted * LEFT_TOLERANCE).max(2.0)
            });
            if kept.is_none() {
                m.left = Some((now, estimate));
            }
            reading.seconds_left = kept.unwrap_or(estimate).max(1.0);
        } else {
            m.left = None;
        }
        Some(reading)
    }
}
