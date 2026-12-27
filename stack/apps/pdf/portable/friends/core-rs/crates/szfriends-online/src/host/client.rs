//! The check-in client (ADR 0005 § Check-in; `SZFriendsCheckInClient.m`, `+Reservation.m`): one connection to the
//! highest-priority reachable rendezvous host, a signed check-in that reserves the Friends ID, collision renames,
//! host-list updates and reconnection with jittered backoff. Every answer that changes the Friends ID must carry the
//! host's signature over this connection's challenge. The online side (records, lookups, sids, relay credentials,
//! links) is in `online.rs`. Everything runs on the owner's thread; a generation counter discards what a socket the
//! client gave up on still reports.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use szfriends_identity::Identity;

use super::codec::{self, checkin_message, protocol_for_challenge, reply_verifies, welcome_body, CHECKIN_DOMAIN};
use super::list::{HostEntry, HostList};
use super::online::OnlineState;
use super::reservation::{CheckedInFor, Membership};
use super::websocket::{Endpoint, Roots, Socket, SocketEvent};
use crate::b64;

/// The host pings every 25 s; so does the client, and a pong missing for 15 s means the connection is gone.
pub(super) const PING_INTERVAL: f64 = 25.0;
const PONG_TIMEOUT: f64 = 15.0;
/// After a network change, a connection that does not answer a ping within this is taken as gone with the old network.
const NETWORK_PROBE_TIMEOUT: f64 = 3.0;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The waits between tries double up to about 15 seconds. In a phone app in the background they go on to 5 minutes.
const DOUBLINGS: u32 = 4;
/// A host that starts again is not called by everyone in the same second.
const SPREAD: f64 = 2.0;
/// The longest wait after a try that the host's answer to a probe began, and that failed all the same. In a phone app
/// in the background as long as without that answer.
const ANSWERED_MOST: f64 = 30.0;
const ANSWERED_MOST_BACKGROUND: f64 = 300.0;
/// The person does something, or what they sent stays without an answer: the host has so long for a word, then another
/// connection is opened beside this one. One that failed is tried again after as long.
const CHECK_WITHIN: f64 = 2.0;
/// Nothing is asked so soon after the host said something.
const CHECK_HEARD: f64 = 1.0;
/// The longest pause after a host that takes no more connections for now.
const REFUSED_MOST: f64 = 60.0;
pub(super) const RESERVES_PER_CONNECTION: u32 = 20;

/// What the socket's threads report, back on the owner's thread.
#[derive(Debug)]
pub enum HostInput {
    Connected(u64, Option<Socket>),
    /// None came up, and the host said that it takes no more for now.
    Refused(u64),
    Socket(u64, SocketEvent),
    /// The connection that comes next goes around this side's VPN.
    Around(u64),
    /// One of those is not needed any more: the VPN's way works again.
    ThroughWorks(u64),
}

/// Where the reader and connector threads report.
pub type HostSink = Arc<dyn Fn(HostInput) + Send + Sync>;

pub use super::outcome::{HostOutcome, Via};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Idle,
    Opening,
    /// Releasing the ID from before joining a profile, before checking in (`release.rs`).
    Releasing,
    CheckingIn,
    CheckedIn,
}

/// Draws a Friends ID: the one the store believes reserved first, then fresh ones after collisions.
pub type IdProvider = Box<dyn FnMut(u32) -> String + Send>;

pub struct HostClient {
    pub(super) identity: Arc<Identity>,
    app_version: String,
    pub(super) list: HostList,
    pinned: Vec<[u8; 32]>,
    pub(super) sink: HostSink,
    pub(super) id_provider: IdProvider,
    pub reserved: bool,
    pub(super) running: bool,
    pub(super) phase: Phase,
    mailbox: bool,
    mailbox_delivery: Option<(String, String)>,
    pub(super) generation: u64,
    /// The highest number given to a connection so far.
    generations: u64,
    /// The host was asked whether it is still there: when a connection is opened beside this one, and the number of the
    /// one being opened. The first word on this one ends both ([`Self::answered_check`]).
    beside_at: f64,
    beside: Option<u64>,
    beside_around: bool,
    /// It took no more: none is opened again until this connection speaks, or ends.
    beside_refused: bool,
    /// When a connection that goes around this side's VPN looks for the way through it again (`around.rs`).
    pub(super) look: super::around::Look,
    pub(super) socket: Option<Socket>,
    candidates: Vec<(HostEntry, String)>,
    index: usize,
    pub(super) attempt: u32,
    pub(super) retry_at: f64,
    /// When the last try failed or the connection ended, and how many tries in a row the host's answer to a probe began.
    failed_at: f64,
    answered: u32,
    /// Tries in a row the host refused for now, and until when nothing makes this device call again.
    refusals: u32,
    pub(super) not_before: f64,
    /// Each pause may be broken once (`once_early`): whether it was, and when it is over all the same.
    early: bool,
    resumes: f64,
    /// Since this try began, a probe found the way closed: when the next one is answered, the way has opened since.
    closed_since: bool,
    connect_deadline: f64,
    pub(super) challenge: Option<Vec<u8>>,
    pub(super) pending_id: String,
    pub(super) collisions: u32,
    pub(super) reserves: u32,
    /// When the ID the host would not reserve is asked for again.
    pub(super) reserve_at: f64,
    /// Tries for an ID in a row that got none, across connections: each waits longer than the one before.
    pub(super) reserve_waits: u32,
    /// Who this computer checks in for (reservation.rs); its records are filed under `person_key`.
    pub membership: Option<Membership>,
    pub(super) person_key: [u8; 32],
    pub(super) checked_in_for: Option<CheckedInFor>,
    /// Whether a release of the ID from before joining is owed (`release.rs`); none never releases.
    pub release_owed: Option<super::release::ReleaseOwed>,
    pub(super) release_tried: bool,
    pub(super) releasing: bool,
    /// Reset Friends' release (`release.rs`): its deadline and who hears whether the host confirmed it.
    pub(super) reset: Option<(f64, std::sync::mpsc::Sender<bool>)>,
    pub(super) next_ping: f64,
    pong_due: f64,
    pub(super) rest: super::rest::Rest,
    pub(super) skew: f64,
    pub(super) online: OnlineState,
    pub(super) outcomes: Vec<HostOutcome>,
    pub(super) clock: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// What a `wss://` host's certificate must chain to: the system's roots, or a test's own CA.
    pub tls_roots: Roots,
}

impl std::fmt::Debug for HostClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostClient").field("phase", &self.phase).field("generation", &self.generation).finish()
    }
}

pub(super) fn jitter() -> f64 {
    let mut bytes = [0u8; 4];
    szfriends_crypto::random_bytes(&mut bytes);
    f64::from(u32::from_be_bytes(bytes)) / 4_294_967_296.0
}

/// `1 + jitter × (min(300, 2^attempt) − 1)` seconds.
pub fn backoff(attempt: u32, jitter: f64) -> f64 {
    let cap = if attempt >= 9 { 300.0 } else { f64::from(1u32 << attempt).min(300.0) };
    1.0 + jitter.clamp(0.0, 1.0) * (cap - 1.0)
}

impl HostClient {
    pub fn new(
        identity: Arc<Identity>,
        app_version: &str,
        list: HostList,
        pinned: Vec<[u8; 32]>,
        sink: HostSink,
        id_provider: IdProvider,
        clock: Arc<dyn Fn() -> f64 + Send + Sync>,
    ) -> Self {
        let person_key = identity.public_key();
        Self {
            identity,
            app_version: app_version.to_owned(),
            list,
            pinned,
            sink,
            id_provider,
            reserved: false,
            running: false,
            phase: Phase::Idle,
            mailbox: false,
            mailbox_delivery: None,
            generation: 0,
            generations: 0,
            beside_at: f64::INFINITY,
            beside: None,
            beside_around: false,
            beside_refused: false,
            look: super::around::Look::default(),
            socket: None,
            candidates: Vec::new(),
            index: 0,
            attempt: 0,
            retry_at: f64::INFINITY,
            failed_at: 0.0,
            answered: 0,
            refusals: 0,
            not_before: 0.0,
            early: false,
            resumes: 0.0,
            closed_since: false,
            connect_deadline: f64::INFINITY,
            challenge: None,
            pending_id: String::new(),
            collisions: 0,
            reserves: 0,
            reserve_at: f64::INFINITY,
            reserve_waits: 0,
            membership: None,
            person_key,
            checked_in_for: None,
            release_owed: None,
            release_tried: false,
            releasing: false,
            reset: None,
            next_ping: f64::INFINITY,
            pong_due: f64::INFINITY,
            rest: Default::default(),
            skew: 0.0,
            online: OnlineState::default(),
            outcomes: Vec::new(),
            clock,
            tls_roots: Roots::System,
        }
    }

    pub(super) fn now(&self) -> f64 {
        (self.clock)()
    }

    pub fn take_outcomes(&mut self) -> Vec<HostOutcome> {
        std::mem::take(&mut self.outcomes)
    }

    pub fn start(&mut self) {
        if self.running {
            return;
        }
        self.running = true;
        self.attempt = 0;
        self.begin_round();
    }

    pub fn stop(&mut self) {
        self.running = false;
        self.close_socket();
        self.retry_at = f64::INFINITY;
    }

    pub(super) fn is_running(&self) -> bool {
        self.running
    }

    /// Checks in again from the start (another person or chain to check in for).
    pub(super) fn restart(&mut self) {
        self.close_socket();
        self.attempt = 0;
        self.retry_at = f64::INFINITY;
        self.begin_round();
    }

    /// A network change: reconnect at once if waiting to retry; a connection that is up may have left with the old
    /// network (a socket on a Wi-Fi that went away can stay silent until the next ping), so it is pinged now and
    /// replaced if no pong comes back soon.
    pub fn network_changed(&mut self) {
        if !self.running {
            return;
        }
        self.once_early();
        if self.retry_at.is_finite() {
            self.attempt = 0;
            self.retry_at = f64::INFINITY;
            self.begin_round();
        } else if matches!(self.phase, Phase::Opening | Phase::CheckingIn)
            && self.connect_deadline - self.now() < CONNECT_TIMEOUT.as_secs_f64() - 1.0
        {
            // This try began on the network that is gone.
            self.restart();
        } else {
            // What is found now is the new network's doing.
            self.rest_answered();
            self.ping_now(NETWORK_PROBE_TIMEOUT);
        }
    }

    /// What a probe that began `ago` seconds ago found (the helper sends them while there is no connection). The host
    /// answered: the way is open, so the next try comes now and not when its wait is over. A host that answers and
    /// takes nobody is not called in a loop.
    pub fn probed(&mut self, answered: bool, ago: f64) {
        if !self.running {
            return;
        }
        let trying = self.phase == Phase::Opening;
        let try_began = self.connect_deadline - CONNECT_TIMEOUT.as_secs_f64();
        if !answered {
            self.closed_since |= trying && self.now() - ago >= try_began;
            return;
        }
        if trying && self.closed_since {
            // What this try sent is lost, and it does not notice that the way has opened. One that is only slow goes on.
            self.close_socket();
            self.retry_at = self.now() + SPREAD * jitter();
            return;
        }
        if !self.retry_at.is_finite() {
            return;
        }
        let most = if self.rest.in_background() { ANSWERED_MOST_BACKGROUND } else { ANSWERED_MOST };
        let gap = f64::from(1u32 << self.answered.min(9)).min(most);
        let at = (self.failed_at + gap).max(self.now()) + SPREAD * jitter();
        if at < self.retry_at {
            self.retry_at = at;
            self.answered += 1;
        }
    }

    /// The person does something, or what they sent stays without an answer: is this connection still there? Without a
    /// word soon another one is opened beside it, and the first of the two that speaks is kept. This one is not closed
    /// for being slow. No connection at all: the next try does not wait.
    pub fn check(&mut self) {
        let now = self.now();
        if self.phase != Phase::CheckedIn {
            // Once for each wait: a host that takes nobody is not called at every word the person sends.
            if self.retry_at.is_finite() && self.running && !self.refused() && now - self.failed_at >= CHECK_WITHIN {
                self.retry_at = now;
            }
            return;
        }
        if self.beside_at.is_finite() || self.beside.is_some() || self.beside_refused || self.just_heard(CHECK_HEARD) {
            return;
        }
        self.beside_at = now + CHECK_WITHIN;
        self.ping_now(PONG_TIMEOUT);
    }

    /// The host spoke on the connection in use: nothing is opened beside it.
    fn answered_check(&mut self) {
        self.beside_at = f64::INFINITY;
        // One that comes up all the same finds its number gone and closes.
        self.beside = None;
        self.beside_around = false;
        self.beside_refused = false;
    }

    /// The host was asked and said nothing.
    fn open_beside(&mut self) {
        self.beside_at = f64::INFINITY;
        let Some(url) = self.connected_url().map(str::to_owned) else { return };
        self.generations += 1;
        self.beside = Some(self.generations);
        self.beside_around = false;
        self.connect_to(url, self.generations);
    }

    /// The connection beside the silent one is up: it takes over, and checks in.
    fn take_beside(&mut self, generation: u64, socket: Socket) {
        let around = self.beside_around;
        self.rest_lost();
        self.close_socket();
        self.generation = generation;
        self.phase = Phase::Opening;
        self.connect_deadline = self.now() + CONNECT_TIMEOUT.as_secs_f64();
        self.closed_since = false;
        self.socket = Some(socket);
        self.next_ping = self.now() + PING_INTERVAL;
        if around {
            self.went_around();
        }
    }

    /// The app is in front again: no long wait from the background goes on.
    pub(super) fn retry_soon(&mut self) {
        self.once_early();
        if self.retry_at.is_finite() {
            self.attempt = 0;
            self.retry_at = self.retry_at.min(self.now() + jitter());
        }
    }

    /// The app stood still while its connection died: no silence of the network's.
    pub fn woke(&mut self) {
        if self.running {
            self.rest_answered();
            self.restart();
        }
    }

    pub(super) fn ping_now(&mut self, answer_within: f64) {
        if let Some(socket) = &self.socket {
            socket.ping();
            self.pong_due = self.pong_due.min((self.clock)() + answer_within);
        }
    }

    /// Whether the host asked for a pause that isn't over: whatever suggests another try, it waits until then.
    pub fn refused(&self) -> bool {
        self.now() < self.not_before
    }

    /// Somebody opened the app, or the network is another one: the next try doesn't wait for the end of the pause, once in
    /// each. Refused again, the pause goes on where it was.
    fn once_early(&mut self) {
        if self.refused() && !std::mem::replace(&mut self.early, true) {
            self.resumes = std::mem::take(&mut self.not_before);
        }
    }

    /// The host takes no more connections from here for now: each refusal in a row makes the pause longer, and chance
    /// in it keeps many devices behind one address from calling together again.
    fn host_refused(&mut self) {
        let resumes = std::mem::take(&mut self.resumes);
        if resumes > self.now() {
            self.not_before = resumes;
        } else {
            let most = (4.0 * f64::from(1u32 << self.refusals.min(4))).min(REFUSED_MOST);
            self.refusals += 1;
            self.not_before = self.now() + most * (0.5 + jitter() / 2.0);
            self.early = false;
        }
        // Its other addresses lead to the same host.
        let host = self.candidates.get(self.index).map(|(entry, _)| entry.id.clone());
        while self.candidates.get(self.index + 1).is_some_and(|(entry, _)| Some(&entry.id) == host.as_ref()) {
            self.index += 1;
        }
        self.candidate_failed();
    }

    pub(super) fn begin_round(&mut self) {
        // Reset Friends is told once, by the person, and has little time.
        if self.refused() && self.reset.is_none() {
            self.retry_at = self.not_before;
            return;
        }
        self.releasing = self.reset.is_some() || self.release_due();
        self.candidates = self
            .list
            .entries
            .iter()
            .filter(|e| e.rendezvous)
            .flat_map(|e| e.urls.iter().map(move |u| (e.clone(), u.clone())))
            .collect();
        self.index = 0;
        self.connect_candidate();
    }

    fn connect_candidate(&mut self) {
        if self.index >= self.candidates.len() && self.reset.is_some() {
            return self.finish_release(None);
        }
        if self.index >= self.candidates.len() {
            // Every host failed: stay quiet and try again later. Nearby is unaffected.
            self.schedule_retry();
            return;
        }
        self.close_socket();
        let url = self.candidates[self.index].1.clone();
        self.phase = Phase::Opening;
        self.connect_deadline = self.now() + CONNECT_TIMEOUT.as_secs_f64();
        self.closed_since = false;
        self.connect_to(url, self.generation);
    }

    fn connect_to(&mut self, url: String, generation: u64) {
        let (sink, roots, may_go_around) = (self.sink.clone(), self.tls_roots.clone(), self.may_go_around());
        std::thread::spawn(move || {
            match Endpoint::parse(&url) {
                Some(endpoint) => {
                    let error = super::around::connect(&endpoint, &roots, CONNECT_TIMEOUT, generation, may_go_around, &sink);
                    note_unreachable(error.as_ref());
                }
                None => sink(HostInput::Connected(generation, None)),
            }
        });
    }

    pub(super) fn candidate_failed(&mut self) {
        self.close_socket();
        self.index += 1;
        self.connect_candidate();
    }

    fn schedule_retry(&mut self) {
        let doublings = if self.rest.in_background() { self.attempt } else { self.attempt.min(DOUBLINGS) };
        self.failed_at = self.now();
        self.retry_at = (self.failed_at + backoff(doublings, jitter()) + SPREAD * jitter()).max(self.not_before);
        self.attempt += 1;
    }

    pub(super) fn close_socket(&mut self) {
        self.mailbox_delivery = None;
        if std::mem::take(&mut self.mailbox) {
            self.outcomes.push(HostOutcome::Mailbox(None));
        }
        self.generations += 1;
        self.generation = self.generations;
        self.answered_check();
        if let Some(socket) = self.socket.take() {
            socket.close();
        }
        self.phase = Phase::Idle;
        self.challenge = None;
        self.connect_deadline = f64::INFINITY;
        self.next_ping = f64::INFINITY;
        self.pong_due = f64::INFINITY;
        self.look.at = f64::INFINITY;
        self.rest_closed();
        self.connection_closed_online();
    }

    pub(super) fn send(&self, kind: &str, fields: Map<String, Value>) -> bool {
        self.socket.as_ref().is_some_and(|socket| socket.send_text(&codec::encode(kind, fields)))
    }

    /// What a socket's threads reported.
    pub fn input(&mut self, input: HostInput) {
        match input {
            HostInput::Connected(generation, socket) if generation == self.generation => match socket {
                Some(socket) => {
                    self.socket = Some(socket);
                    self.next_ping = self.now() + PING_INTERVAL;
                }
                None => self.candidate_failed(),
            },
            HostInput::Connected(generation, socket) if self.beside == Some(generation) => match socket {
                Some(socket) => self.take_beside(generation, socket),
                None => {
                    self.beside = None;
                    self.beside_at = self.now() + CHECK_WITHIN;
                }
            },
            HostInput::Connected(_, Some(late)) => late.close(),
            HostInput::Around(generation) if self.beside == Some(generation) => self.beside_around = true,
            // It takes no more for now; the connection in use may still work.
            HostInput::Refused(generation) if self.beside == Some(generation) => {
                self.beside = None;
                self.beside_refused = true;
            }
            HostInput::Refused(generation) if generation == self.generation => self.host_refused(),
            HostInput::Socket(generation, event) if generation == self.generation => match event {
                SocketEvent::Text(text) => {
                    self.answered_check();
                    self.heard();
                    self.receive(&text);
                }
                SocketEvent::Ping => {
                    self.answered_check();
                    self.heard();
                    self.host_pinged();
                    // The host tells a device at rest that something waits for it; any other one it pings.
                    if self.mailbox && !self.resting() {
                        self.outcomes.push(HostOutcome::Mailbox(Some(json!({"op":"look"}))));
                    }
                }
                SocketEvent::Pong => {
                    self.answered_check();
                    self.heard();
                    self.rest_answered();
                    self.pong_due = f64::INFINITY;
                }
                SocketEvent::Closed(Some(super::reservation::CLOSE_DEVICE_REVOKED)) => self.device_revoked(),
                SocketEvent::Closed(_) => self.socket_closed(),
            },
            HostInput::Around(generation) if generation == self.generation => self.went_around(),
            HostInput::ThroughWorks(generation) if generation == self.generation => self.through_works(),
            _ => {}
        }
    }

    fn socket_closed(&mut self) {
        if self.phase == Phase::Releasing && self.reset.is_none() {
            return self.finish_release(None);
        }
        let checked_in = self.phase == Phase::CheckedIn;
        self.rest_lost();
        self.close_socket();
        if !checked_in {
            // Before a welcome, a close means this host did not work out: try the next one.
            self.index += 1;
            self.connect_candidate();
            return;
        }
        if self.running {
            self.schedule_retry();
        }
    }

    pub fn next_deadline(&self) -> f64 {
        let mut next = self.retry_at.min(self.connect_deadline).min(self.next_ping).min(self.pong_due).min(self.look.at);
        next = next.min(self.beside_at);
        next = next.min(self.reserve_at).min(self.online.next_deadline()).min(self.reset.as_ref().map_or(f64::INFINITY, |r| r.0));
        next
    }

    pub fn tick(&mut self) {
        let now = self.now();
        if self.retry_at <= now {
            self.retry_at = f64::INFINITY;
            if self.running {
                self.begin_round();
            }
        }
        // Reset Friends' release ends at its own deadline; the one from before joining, at the connection's.
        let release_over = match &self.reset {
            Some((deadline, _)) => *deadline <= now,
            None => self.connect_deadline <= now && self.phase == Phase::Releasing,
        };
        if release_over {
            self.finish_release(None);
        } else if self.connect_deadline <= now && self.phase != Phase::CheckedIn {
            self.candidate_failed();
        }
        if self.pong_due <= now {
            self.socket_closed();
        }
        if self.beside_at <= now {
            self.open_beside();
        }
        if self.next_ping <= now || self.rest_overdue() {
            self.rest_asks();
            if let Some(socket) = &self.socket {
                socket.ping();
                if !self.pong_due.is_finite() {
                    self.pong_due = now + PONG_TIMEOUT;
                }
            }
            self.next_ping = now + PING_INTERVAL;
        }
        self.look_through(now);
        self.reserve_again(now);
        self.tick_online(now);
    }

    fn receive(&mut self, text: &str) {
        let Ok(message) = serde_json::from_str::<Value>(text) else { return };
        let Some(kind) = message.get("type").and_then(Value::as_str).map(str::to_owned) else { return };
        match kind.as_str() {
            "challenge" => self.receive_challenge(&message),
            "welcome" if self.phase == Phase::CheckingIn => self.receive_welcome(&message),
            "released" if self.phase == Phase::Releasing => self.finish_release(Some(&message)),
            "mailbox_new" if self.mailbox => {
                let own = message["own"] == true;
                self.outcomes.push(HostOutcome::Mailbox(Some(json!({"op":"new","own":own}))));
            }
            "mailbox_result" if self.mailbox => {
                let mut result = message;
                if result["delivered"] == true || result["error"] == "declined" {
                    let Some((person, id)) = self.mailbox_delivery.as_ref() else {
                        return;
                    };
                    let body = if result["error"] == "declined" {
                        if result["delivered"] == true {
                            return;
                        }
                        vec!["mailbox_declined".to_owned(), person.clone(), id.clone()]
                    } else {
                        let Some(offset) = result["offset"].as_u64() else {
                            return;
                        };
                        vec!["mailbox_delivered".to_owned(), person.clone(), id.clone(), offset.to_string()]
                    };
                    if !self.verifies(&result, &body) {
                        return;
                    }
                    result["recipient"] = Value::String(person.clone());
                    result["id"] = Value::String(id.clone());
                }
                self.outcomes.push(HostOutcome::Mailbox(Some(result)));
            }
            "reserve_result" if self.phase == Phase::CheckedIn => {
                let body = codec::reserve_result_body(&self.pending_id, &message);
                let verified = self.verifies(&message, &body);
                let result = if verified { message.get("reservation").and_then(Value::as_str) } else { None };
                let (id, proof) = (message.get("friends_id"), message.get("attestation"));
                self.handle_reservation(result.unwrap_or("unavailable"), id, false, proof);
            }
            "host_list" => {
                self.offer_list(message.get("host_list"));
            }
            "error" if message.get("code").and_then(Value::as_str) == Some("device_revoked") => self.device_revoked(),
            _ if self.phase == Phase::CheckedIn => self.receive_online(&kind, &message),
            _ => {}
        }
    }

    /// The host this connection reached, as the signed list describes it.
    pub(super) fn connected_entry(&self) -> Option<&HostEntry> {
        self.candidates.get(self.index).map(|(entry, _)| entry)
    }

    /// Its address.
    pub(super) fn connected_url(&self) -> Option<&str> {
        self.candidates.get(self.index).map(|(_, url)| url.as_str())
    }

    fn receive_challenge(&mut self, message: &Value) {
        if self.phase != Phase::Opening {
            return;
        }
        let Some(entry) = self.connected_entry().cloned() else { return };
        let nonce = b64::decode_value(message.get("nonce"), 32);
        // The signature names the host id from the signed list; a host answering under another name gets nothing.
        let Some(nonce) = nonce.filter(|_| message.get("host_id").and_then(Value::as_str) == Some(entry.id.as_str()))
        else {
            self.candidate_failed();
            return;
        };
        self.challenge = Some(nonce.clone());
        if self.releasing {
            self.phase = Phase::Releasing;
            return self.send_release(&entry.id, &nonce);
        }
        self.online_challenge(message);
        let friends_id = (self.id_provider)(0);
        self.pending_id = friends_id.clone();
        self.collisions = 0;
        self.reserves = 0;
        self.reserve_at = f64::INFINITY;
        let protocol = protocol_for_challenge(message);
        let (root, chain) = self.person_for(protocol);
        self.checking_in_for(protocol, root, chain.as_deref());
        let signed = checkin_message(
            &entry.id,
            &nonce,
            &self.identity.public_key(),
            &friends_id,
            self.reserved,
            &self.app_version,
            protocol,
            self.list.version,
            Some(&root),
            chain.as_deref(),
        );
        let signature = self.identity.sign(&signed, CHECKIN_DOMAIN);
        self.phase = Phase::CheckingIn;
        let mut fields = json!({
            "identity_key": b64::encode_url(&self.identity.public_key()),
            "friends_id": friends_id,
            "reserved": self.reserved,
            "app_version": self.app_version,
            "protocol": protocol,
            "list_version": self.list.version,
            "sig": b64::encode_url(&signature),
        });
        if protocol >= codec::DEVICES_PROTOCOL {
            fields["root_key"] = Value::String(b64::encode_url(&root));
            if let Some(chain) = &chain {
                fields["chain"] = Value::String(b64::encode_url(chain));
            }
        }
        if let Value::Object(fields) = fields {
            self.send("checkin", fields);
        }
    }

    pub(super) fn verifies(&self, message: &Value, body: &[String]) -> bool {
        match (self.connected_entry(), &self.challenge) {
            (Some(entry), Some(challenge)) => reply_verifies(message, body, challenge, &entry.public_key),
            _ => false,
        }
    }

    fn receive_welcome(&mut self, message: &Value) {
        self.connect_deadline = f64::INFINITY;
        self.phase = Phase::CheckedIn;
        self.answered = 0;
        self.refusals = 0;
        (self.not_before, self.resumes) = (0.0, 0.0);
        let verified = self.verifies(message, &welcome_body(&self.pending_id, message));
        if verified {
            self.outcomes.push(HostOutcome::UpdateRequired(message["update_required"] == true));
        }
        // A list carries its own signature, so it is offered whether or not the welcome verified.
        if self.offer_list(message.get("host_list")) {
            return;
        }
        let result = if verified { message.get("reservation").and_then(Value::as_str) } else { None };
        self.handle_reservation(
            result.unwrap_or("unavailable"),
            message.get("friends_id"),
            true,
            message.get("attestation"),
        );
        if verified
            && self.checked_in_for.is_some()
            && message["mailbox"] == 1
            && message["online"] == true
            && self.verifies(&json!({"host_sig":message.get("mailbox_sig")}), &["mailbox".into(), "1".into()])
        {
            self.mailbox = true;
            let rests = message["rest"] == 1
                && self.verifies(&json!({"host_sig":message.get("rest_sig")}), &["rest".into(), "1".into()]);
            self.rest_connected(rests);
            // How many mailbox chunks this host takes at once.
            let window = message["mailbox_window"].as_u64().filter(|n| {
                let fields = ["mailbox_window".into(), n.to_string()];
                self.verifies(&json!({"host_sig":message.get("mailbox_window_sig")}), &fields)
            });
            // The key an Android app registers with Google for, signed so nobody else can receive its registration.
            let wake_key = message["wake_key"].as_str().filter(|k| {
                self.verifies(&json!({"host_sig":message.get("wake_key_sig")}), &["wake_key".into(), (*k).into()])
            });
            self.outcomes.push(HostOutcome::Mailbox(Some(
                json!({"op":"ready","wake": message["wake"] == 1 &&
                    self.verifies(&json!({"host_sig":message.get("wake_sig")}), &["wake".into(),"1".into()]),
                    "wake_own": message["wake_own"] == 1 &&
                    self.verifies(&json!({"host_sig":message.get("wake_own_sig")}), &["wake_own".into(),"1".into()]),
                    "wake_alert": message["wake_alert"] == 1 &&
                    self.verifies(&json!({"host_sig":message.get("wake_alert_sig")}), &["wake_alert".into(),"1".into()]),
                    "wake_channel": message["wake_channel"] == 1 &&
                    self.verifies(&json!({"host_sig":message.get("wake_channel_sig")}), &["wake_channel".into(),"1".into()]),
                    "wake_mail": message["wake_mail"] == 1 &&
                    self.verifies(&json!({"host_sig":message.get("wake_mail_sig")}), &["wake_mail".into(),"1".into()]),
                    "mail_url": self.connected_entry().and_then(|e| e.urls.first())
                        .and_then(|url| url.strip_prefix("ws")).map(|rest| format!("http{rest}")),
                    "rest": rests, "wake_key":wake_key, "window":window,
                    "host":self.connected_entry().map(|e| &e.id), "generation":self.generation}),
            )));
        }
        if self.phase == Phase::CheckedIn && message.get("online") == Some(&Value::Bool(true)) {
            self.online_checked_in();
        }
    }

    /// `true` when the new list moved the preferred host elsewhere and the client is reconnecting to it.
    fn offer_list(&mut self, envelope: Option<&Value>) -> bool {
        let Some(envelope) = envelope.filter(|e| e.is_object()) else { return false };
        let Some(list) = HostList::from_signed(envelope.to_string().as_bytes(), &self.pinned) else { return false };
        if list.version <= self.list.version {
            return false;
        }
        self.list = list;
        self.outcomes.push(HostOutcome::ListChanged(self.list.clone()));
        if !self.running || self.phase != Phase::CheckedIn {
            return false;
        }
        let first = self.list.entries.iter().filter(|e| e.rendezvous).flat_map(|e| e.urls.first()).next().cloned();
        let same_host = self.connected_entry().is_some_and(|old| {
            self.list
                .entries
                .iter()
                .find(|e| e.rendezvous)
                .is_some_and(|new| new.id == old.id && new.public_key == old.public_key)
        });
        if same_host && first.as_deref() == self.candidates.get(self.index).map(|(_, url)| url.as_str()) {
            return false;
        }
        self.close_socket();
        self.attempt = 0;
        self.begin_round();
        true
    }

    /// The signed list this client goes by now (a newer one replaces it at a check-in).
    pub fn list(&self) -> &HostList {
        &self.list
    }

    /// The signature is tied to a challenge on this exact authenticated connection.
    pub fn send_mailbox(&mut self, generation: u64, mut fields: Value) -> bool {
        if !self.mailbox || generation != self.generation {
            return false;
        }
        let Some(kind) = fields["type"].take().as_str().map(str::to_owned) else { return false };
        if !kind.starts_with("mailbox_") {
            return false;
        }
        self.mailbox_delivery = match (fields["recipient"].as_str(), fields["id"].as_str()) {
            (Some(person), Some(id)) => Some((person.into(), id.into())),
            _ => None,
        };
        if matches!(kind.as_str(), "mailbox_ack" | "mailbox_decline" | "mailbox_grant") {
            let Some(nonce) = self.challenge.as_ref() else {
                return false;
            };
            let Some(sender) = fields["sender"].as_str() else { return false };
            let tail = if kind != "mailbox_grant" {
                fields["id"].as_str().unwrap_or("")
            } else if fields["allow"] == true {
                "1"
            } else {
                "0"
            };
            let text = format!("{}\n{kind}\n{sender}\n{tail}", hex::encode(nonce));
            fields["sig"] =
                Value::String(b64::encode_url(&self.identity.sign(text.as_bytes(), "SZFriends mailbox v1\n")));
        }
        if let Value::Object(map) = fields {
            self.send(&kind, map)
        } else {
            false
        }
    }

    // Wake calls never touch the active mailbox upload's receipt binding.
    pub fn send_wake(&self, generation: u64, mut fields: Value) {
        if !self.mailbox || generation != self.generation {return}
        let kind = match fields["type"].as_str() {
            Some("mailbox_wake_call") => "mailbox_wake_call",
            Some("mailbox_wake_own") => "mailbox_wake_own",
            _ => return,
        };
        if let Some(map)=fields.as_object_mut() {
            map.remove("type");
            self.send(kind, std::mem::take(map));
        }
    }

    pub fn retry_mailbox(&mut self, generation: u64) {
        if self.mailbox && generation == self.generation {
            // At rest, the request may have found the connection gone before a ping did.
            self.rest_lost();
            self.restart();
        }
    }

    pub fn is_checked_in(&self) -> bool {
        self.phase == Phase::CheckedIn
    }
}

/// Why the host could not be reached, logged once per reason until a connection opens (`SZFriendsHostCheckIn.m`'s
/// -checkInCouldNotReachHost:). Without it an expired certificate on the host (2026-12-02) left only "checking in"
/// and silence: no signalling, so no Internet route, on any device.
fn note_unreachable(error: Option<&std::io::Error>) {
    static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let reason = error.map(ToString::to_string);
    if let Some(reason) = reason.as_ref().filter(|r| last.as_ref() != Some(*r)) {
        crate::transport::log_line(&format!("online: could not reach the Friends host: {reason}"));
    }
    *last = reason;
}
