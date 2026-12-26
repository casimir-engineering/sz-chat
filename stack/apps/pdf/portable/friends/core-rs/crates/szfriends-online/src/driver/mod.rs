//! The online driver (`SZFriendsOnlineDriver.m`): attempts toward friends, joining the host's connection setup, the
//! signalling, the order, the transport and the NAT techniques. Everything runs on one thread (the online thread, or a
//! test's): what the stack, the prober and the classifier report comes back to it as [`Input`]s, and the host's sids
//! are reached through [`SignalHost`].
//!
//! Pre-authentication, end to end: an attempt toward a friend creates its offer only to seal it into IK message 1 to
//! that friend's stored static key and applies nothing remote until IK message 2 authenticated the friend; an
//! incoming message 1 is decrypted, its certificate checked, the replay cache consulted, its clock checked and the
//! friend policy asked before any peer connection exists for it, and a refusal is silence.

pub mod attempt;
mod attempt_conn;
mod attempt_nat;
#[cfg(feature = "quic")]
mod attempt_quic;
#[cfg(not(feature = "quic"))]
#[path = "attempt_quic_off.rs"]
mod attempt_quic;
mod attempt_sid;
pub mod context;
mod direct;
mod events;

use std::collections::HashMap;
use std::sync::Arc;

use szfriends_identity::Identity;
use szfriends_wire::route::{rank, RouteMethod};
use szfriends_wire::types::Pattern;

pub use attempt::Attempt;
pub use context::{Context, DirectBlocked, Friends, OnlineFriend, Sink};
pub use events::{Ctx, DriverEvent, Input, Output, SignalHost};

use crate::order::{attempt_worth_starting, EndReason};
use crate::signal::{ReplayCache, SignalingSession};
use crate::transport::{RelayCredentials, Role, TransportConfig};

/// An offer whose sid gets no answer within this is given up: a friend who is not online stays silent.
pub const ANSWER_TIMEOUT: f64 = 15.0;
/// After an attempt that reached nobody or found no path, the next one waits the next of these (the last one again
/// after that), until the network changes or the friend shows signs of life.
pub const BACKOFF_STEPS: [f64; 5] = [60.0, 120.0, 300.0, 600.0, 1800.0];
/// The same where the friend answered and only no way was found: both are there, and each search goes out from another
/// port, or another way (`szfriends_iroh::search_failed`), so the next one may well find it.
pub const ANSWERED_STEPS: [f64; 7] = [2.0, 5.0, 15.0, 30.0, 60.0, 120.0, 300.0];
/// An attempt with no stream gives up this long after it started, or this long after it asked for the relay if later.
pub const ATTEMPT_LIMIT: f64 = 20.0;
pub const RELAY_LIMIT: f64 = 10.0;
/// How long a call looks for a connection (`calls/connect.rs`).
const CALL_SEARCH: f64 = 30.0;
/// Connection numbers are one byte in the signalling.
pub const CONNECTIONS_MAX: usize = 250;
/// How often the selected pair under an open stream is read again.
pub const ROUTE_INTERVAL: f64 = 2.0;
const REPLAY_CAPACITY: usize = 4096;

pub struct Driver {
    pub context: Context,
    friends: Box<dyn Friends>,
    attempts: HashMap<u64, Attempt>,
    next_attempt: u64,
    backoff_until: HashMap<[u8; 32], f64>,
    /// How many waits in a row each friend had: the index of their next one in [`BACKOFF_STEPS`].
    backoff_step: HashMap<[u8; 32], usize>,
    /// The nearby route each backed-off friend had when the wait began: a change ends it.
    backoff_nearby: HashMap<[u8; 32], RouteMethod>,
    /// Friends whose backoff is for nobody answering (presence, which the planner leaves alone), not for no path.
    backoff_nobody: std::collections::HashSet<[u8; 32]>,
    /// Friends whose connections are without iroh until then: a call looks for a data channel.
    without_iroh: HashMap<[u8; 32], f64>,
    /// What [`DriverEvent::DirectTry`] last said per friend.
    direct_trying: HashMap<[u8; 32], bool>,
    replay: ReplayCache,
    stopped: bool,
    events: Vec<DriverEvent>,
}

impl std::fmt::Debug for Driver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Driver").field("attempts", &self.attempts.len()).finish()
    }
}

impl Driver {
    pub fn new(
        identity: Arc<Identity>,
        transport: TransportConfig,
        loopback_only: bool,
        friends: Box<dyn Friends>,
        inbox: Sink,
    ) -> Self {
        Self {
            context: Context::new(identity, transport, loopback_only, inbox),
            friends,
            attempts: HashMap::new(),
            next_attempt: 1,
            backoff_until: HashMap::new(),
            backoff_step: HashMap::new(),
            backoff_nearby: HashMap::new(),
            backoff_nobody: Default::default(),
            without_iroh: HashMap::new(),
            direct_trying: HashMap::new(),
            replay: ReplayCache::new(REPLAY_CAPACITY),
            stopped: false,
            events: Vec::new(),
        }
    }

    /// Openings already answered are remembered in `file` over a restart.
    pub fn remember_openings(&mut self, file: std::path::PathBuf) {
        self.replay = ReplayCache::kept(REPLAY_CAPACITY, file);
    }

    /// What happened since the last call.
    pub fn take_events(&mut self) -> Vec<DriverEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn attempts(&self) -> impl Iterator<Item = &Attempt> {
        self.attempts.values()
    }

    /// The friend this identity key names now, as the helper last said.
    pub fn friend(&self, key: &[u8; 32]) -> Option<OnlineFriend> {
        self.friends.friend(key)
    }

    pub fn own_presence_secret(&self) -> Option<[u8; 32]> {
        self.friends.own_presence_secret()
    }

    pub fn has_attempt_for(&self, key: &[u8; 32]) -> bool {
        self.attempts.values().any(|a| a.peer() == *key)
    }

    /// Runs `step` on one attempt, then handles what it produced.
    fn with_attempt(&mut self, id: u64, host: &mut dyn SignalHost, step: impl FnOnce(&mut Attempt, &mut Ctx<'_>)) {
        let Some(mut attempt) = self.attempts.remove(&id) else { return };
        let mut out = Vec::new();
        {
            let mut ctx = Ctx { context: &mut self.context, host, out: &mut out };
            step(&mut attempt, &mut ctx);
            attempt.flush(&mut ctx);
        }
        let peer = attempt.peer();
        self.attempts.insert(id, attempt);
        for output in out {
            self.output(output, peer, host);
        }
        self.report_direct(peer);
    }

    fn output(&mut self, output: Output, peer: [u8; 32], host: &mut dyn SignalHost) {
        match output {
            Output::Stream { friend, stream, route, initiator, .. } => {
                self.end_backoff(&friend);
                self.events.push(DriverEvent::Stream { friend, stream, route, initiator });
                self.nearby_routes_changed(host);
            }
            Output::QuicStream { friend, stream, route, initiator, .. } => {
                self.end_backoff(&friend);
                self.events.push(DriverEvent::QuicStream { friend, stream, route, initiator });
                self.nearby_routes_changed(host);
            }
            Output::Ended(id) => {
                let Some(attempt) = self.attempts.remove(&id) else { return };
                self.context.connections.retain(|_, (owner, _)| *owner != id);
                let nobody = attempt.role() == Role::Offerer && !attempt.answered();
                // No path: the order ran out of ways or time, or the friend ended their side first. One closed here or
                // that lost its sid with a host connection waits for nothing.
                let unreachable = attempt.order.end_reason() == EndReason::Unreachable || attempt.friend_ended();
                if !self.stopped && !attempt.connected() && (nobody || unreachable) {
                    let step = self.backoff_step.get(&peer).copied().unwrap_or(0);
                    self.backoff_step.insert(peer, step + 1);
                    let steps: &[f64] = if nobody || !attempt.answered() { &BACKOFF_STEPS } else { &ANSWERED_STEPS };
                    let wait = steps[step.min(steps.len() - 1)];
                    self.backoff_until.insert(peer, self.context.now() + wait);
                    self.backoff_nearby.insert(peer, self.friends.nearby_route(&peer));
                    if nobody {
                        self.backoff_nobody.insert(peer);
                    } else {
                        self.backoff_nobody.remove(&peer);
                    }
                }
                let entry = attempt.order.log_entry();
                self.events.push(DriverEvent::AttemptEnded { friend: peer, role: attempt.role(), entry });
                self.events.push(DriverEvent::ReachChanged(peer));
                if !self.stopped {
                    self.nearby_routes_changed(host);
                }
            }
        }
    }

    fn start(&mut self, mut attempt: Attempt, host: &mut dyn SignalHost) {
        let (id, peer) = (attempt.id, attempt.peer());
        let now = self.context.now();
        self.without_iroh.retain(|_, until| *until > now);
        attempt.without_iroh = self.without_iroh.contains_key(&peer);
        self.attempts.insert(id, attempt);
        self.context.measure_nat_class();
        self.events.push(DriverEvent::ReachChanged(peer));
        self.with_attempt(id, host, Attempt::start);
        self.report_direct(peer);
        let other = self.other_route(&peer, Some(id));
        if self.attempts.get(&id).is_some_and(|a| !a.ended()) {
            self.with_attempt(id, host, |a, ctx| a.nearby_route_changed(ctx, other));
        }
    }

    /// The helper wants a session with this friend and no route ranking before Internet carries one.
    pub fn reach_friend(&mut self, key: &[u8; 32], host: &mut dyn SignalHost) {
        if self.stopped || self.has_attempt_for(key) {
            return;
        }
        if self.backoff_until.get(key).is_some_and(|until| *until > self.context.now()) {
            return;
        }
        let Some(friend) = self.friends.friend(key).filter(|f| f.identity_key == *key) else { return };
        if !attempt_worth_starting(self.other_route(key, None)) {
            return;
        }
        let id = self.next_attempt;
        self.next_attempt += 1;
        self.start(Attempt::offerer(id, friend), host);
    }

    /// A data channel in place of whatever connects us, for a call with an app that takes none on iroh.
    pub fn reach_for_call(&mut self, key: &[u8; 32], host: &mut dyn SignalHost) {
        self.without_iroh.insert(*key, self.context.now() + CALL_SEARCH);
        self.start_over(key, host);
    }

    /// It did not come: any connection again, unless one is there.
    pub fn reach_after_call(&mut self, key: &[u8; 32], host: &mut dyn SignalHost) {
        if self.without_iroh.remove(key).is_some() && !self.attempts.values().any(|a| a.peer() == *key && a.connected()) {
            self.start_over(key, host);
        }
    }

    fn start_over(&mut self, key: &[u8; 32], host: &mut dyn SignalHost) {
        let Some(friend) = self.friends.friend(key).filter(|f| f.identity_key == *key && !self.stopped) else { return };
        let ours: Vec<u64> = self.attempts.values().filter(|a| a.peer() == *key).map(|a| a.id).collect();
        for id in ours {
            self.with_attempt(id, host, |a, ctx| a.close(ctx));
        }
        self.end_backoff(key);
        let id = self.next_attempt;
        self.next_attempt += 1;
        self.start(Attempt::offerer(id, friend), host);
    }

    /// Ends the backoff of a friend whose record appeared (they came online) when it was for nobody answering: one
    /// who answered but could not be reached is still there, and their record says nothing new.
    pub fn friend_appeared(&mut self, key: &[u8; 32]) {
        if self.backoff_nobody.contains(key) {
            self.end_backoff(key);
        }
    }

    /// The friend showed signs of life, or a session formed: the next attempt goes at once, and waits start over.
    pub fn end_backoff(&mut self, key: &[u8; 32]) {
        self.end_wait(key);
        self.backoff_step.remove(key);
    }

    /// Ends the wait there is; the next one is as long as if it had run out.
    fn end_wait(&mut self, key: &[u8; 32]) {
        self.backoff_until.remove(key);
        self.backoff_nearby.remove(key);
        self.backoff_nobody.remove(key);
    }

    /// Whether the wait for this friend is for nobody having answered.
    pub fn nobody_answered(&self, key: &[u8; 32]) -> bool {
        self.backoff_nobody.contains(key)
    }

    /// Whether nobody answered this friend's offer so far, or the one before the wait there is.
    pub fn unanswered(&self, key: &[u8; 32]) -> bool {
        let mut open = self.attempts.values().filter(|a| a.peer() == *key).peekable();
        match open.peek() {
            Some(_) => open.all(|a| a.role() == Role::Offerer && !a.answered() && !a.connected()),
            None => self.nobody_answered(key),
        }
    }

    /// A new offer in place of an unanswered one, which may have gone out before their app was there.
    pub fn offer_again(&mut self, key: &[u8; 32], host: &mut dyn SignalHost) {
        let ours: Vec<u64> = self.attempts.values().filter(|a| a.peer() == *key).map(|a| a.id).collect();
        for id in ours {
            self.with_attempt(id, host, |a, ctx| a.close(ctx));
        }
        self.end_wait(key);
        self.reach_friend(key, host);
    }

    pub fn backed_off(&self, key: &[u8; 32]) -> bool {
        self.backoff_until.get(key).is_some_and(|until| *until > self.context.now())
    }

    /// The best route carrying a session with this friend outside `except`: nearby's, or another attempt's stream.
    fn other_route(&self, key: &[u8; 32], except: Option<u64>) -> RouteMethod {
        let mut best = self.friends.nearby_route(key);
        for attempt in self.attempts.values().filter(|a| Some(a.id) != except && a.peer() == *key) {
            let carried = attempt.carried_route();
            if carried != RouteMethod::None && rank(carried as u8) < rank(best as u8) {
                best = carried;
            }
        }
        best
    }

    pub fn nearby_routes_changed(&mut self, host: &mut dyn SignalHost) {
        // A friend seen nearby, or one whose nearby session ended, is tried again without waiting.
        let moved: Vec<[u8; 32]> = (self.backoff_nearby.iter())
            .filter(|(key, route)| self.friends.nearby_route(key) != **route)
            .map(|(key, _)| *key)
            .collect();
        for key in moved {
            self.end_wait(&key);
        }
        let ids: Vec<u64> = self.attempts.keys().copied().collect();
        for id in ids {
            let Some(peer) = self.attempts.get(&id).filter(|a| !a.ended()).map(Attempt::peer) else { continue };
            let other = self.other_route(&peer, Some(id));
            self.with_attempt(id, host, |a, ctx| a.nearby_route_changed(ctx, other));
        }
    }

    /// Someone opened a sid toward us by rendezvous key: only friends, by IK; a refusal is silence.
    pub fn incoming(&mut self, sid: String, payload: &[u8], host: &mut dyn SignalHost) {
        if self.stopped {
            host.close(&sid);
            return;
        }
        let (mut admitted, mut callback): (Option<OnlineFriend>, bool) = (None, false);
        let mut review = false;
        let friends = &self.friends;
        let mut policy = |key: Option<&[u8; 32]>, pattern: Pattern, token: Option<&[u8]>| {
            let key = key.filter(|_| pattern == Pattern::IK);
            admitted = key.and_then(|k| friends.friend(k));
            if admitted.is_none() {
                // Someone we asked by ID, calling back with our token.
                admitted = key.zip(token).and_then(|(k, t)| friends.answering(k, t).filter(|f| f.identity_key == *k));
                callback = admitted.is_some();
            }
            review = admitted.is_none() && key.is_some_and(|k| friends.in_review(k));
            admitted.is_some() || review
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        let identity = self.context.identity.clone();
        let result =
            SignalingSession::responder(payload, &identity, &[Pattern::IK], &mut self.replay, &mut policy, now);
        let Ok((session, items)) = result else {
            host.close(&sid);
            return;
        };
        // The friend must also present the static key we hold for them (a callback's is the one its certificate binds).
        if let (true, Some(friend), Some(static_key)) = (callback, admitted.as_mut(), session.remote_static) {
            friend.static_key = static_key;
        }
        let known = admitted.as_ref().map(|f| f.identity_key);
        let Some(friend) = admitted
            .filter(|f| session.remote_identity == Some(f.identity_key) && session.remote_static == Some(f.static_key))
        else {
            host.close(&sid);
            // The handshake checked that this identity certified the key and that the caller holds it.
            if let (Some(friend), Some(static_key)) = (session.remote_identity, session.remote_static) {
                if review || known == Some(friend) {
                    self.events.push(DriverEvent::KeyChanged { friend, static_key });
                }
            }
            return;
        };
        let key = friend.identity_key;
        let restarted: Vec<u64> =
            self.attempts.values().filter(|a| a.peer() == key && a.started_over_by(&items)).map(|a| a.id).collect();
        for id in restarted {
            crate::transport::log_line(&format!(
                "online: attempt {id} ends: the friend started over (a new offer on a new sid), so a new one answers it"
            ));
            self.with_attempt(id, host, |a, ctx| a.close(ctx));
        }
        let answering = self.attempts.values().find(|a| a.peer() == key && a.role() == Role::Answerer).map(|a| a.id);
        if let Some(id) = answering {
            // The friend's own attempt, on a new sid (the old one ran out): it carries on.
            self.with_attempt(id, host, |a, ctx| a.continue_with(ctx, session, sid, items));
            return;
        }
        let ours: Vec<u64> = self.attempts.values().filter(|a| a.peer() == key).map(|a| a.id).collect();
        for id in ours {
            // Both sides started at once: the side whose identity key sorts first offers. Ours goes unless it already
            // carries a stream, and goes again when nobody answered it yet: it may have gone out while they were away
            // and reached nobody, and their open shows they are here now (no wait noted for it).
            if self.attempts[&id].connected() || self.context.identity.public_key() < key {
                host.close(&sid);
                let ours = &self.attempts[&id];
                if !ours.connected() && !ours.answered() {
                    self.with_attempt(id, host, |a, ctx| a.close(ctx));
                    self.end_wait(&key);
                    self.reach_friend(&key, host);
                }
                return;
            }
            self.with_attempt(id, host, |a, ctx| a.close(ctx));
        }
        // The friend is dialling us: whatever we wait for them is over. How long the next wait is stays: two sides that
        // find no way would otherwise set each other back to the shortest one for ever.
        self.end_wait(&key);
        let id = self.next_attempt;
        self.next_attempt += 1;
        self.start(Attempt::answerer(id, friend, session, sid, items), host);
    }

    fn attempt_for_sid(&self, sid: &str) -> Option<u64> {
        self.attempts.values().find(|a| a.sid() == Some(sid)).map(|a| a.id)
    }

    pub fn sid_opened(&mut self, attempt: u64, sid: Option<String>, host: &mut dyn SignalHost) {
        if !self.attempts.contains_key(&attempt) {
            if let Some(sid) = sid {
                host.close(&sid);
            }
            return;
        }
        self.with_attempt(attempt, host, |a, ctx| a.sid_opened(ctx, sid));
    }

    pub fn sid_payload(&mut self, sid: &str, payload: &[u8], host: &mut dyn SignalHost) {
        if let Some(id) = self.attempt_for_sid(sid) {
            self.with_attempt(id, host, |a, ctx| a.receive_payload(ctx, payload));
        }
    }

    /// Checked in on a new host connection: everyone may be tried again (as the Mac helper's driver does). An offer
    /// cut off with the old connection counted as nobody answering, and its wait would otherwise hold the next one
    /// back (a check-in for the person after a device was renamed, a host restarting).
    pub fn host_available(&mut self) {
        let nobody = std::mem::take(&mut self.backoff_nobody);
        for key in &nobody {
            self.end_backoff(key);
        }
    }

    pub fn sid_ended(&mut self, sid: &str, host: &mut dyn SignalHost) {
        if let Some(id) = self.attempt_for_sid(sid) {
            self.with_attempt(id, host, Attempt::channel_ended);
        }
    }

    pub fn relay_credentials(
        &mut self,
        attempt: u64,
        credentials: Option<RelayCredentials>,
        host: &mut dyn SignalHost,
    ) {
        self.with_attempt(attempt, host, |a, ctx| a.relay_credentials(ctx, credentials));
    }

    /// One of the inputs the driver's own threads sent back.
    pub fn input(&mut self, input: Input, host: &mut dyn SignalHost) {
        match input {
            Input::Connection(id, event) => {
                if let Some(&(attempt, number)) = self.context.connections.get(&id) {
                    self.with_attempt(attempt, host, |a, ctx| a.connection_event(ctx, number, event));
                }
            }
            Input::StreamClosed(id) => {
                if let Some(&(attempt, number)) = self.context.connections.get(&id) {
                    self.with_attempt(attempt, host, |a, ctx| a.stream_closed(ctx, number));
                }
            }
            Input::Prober(attempt, event) => self.with_attempt(attempt, host, |a, ctx| a.prober_event(ctx, event)),
            #[cfg(feature = "quic")]
            Input::Quic(id, input) => {
                if let Some(&(attempt, _)) = self.context.connections.get(&id) {
                    self.with_attempt(attempt, host, |a, ctx| a.quic_input(ctx, id, input));
                }
            }
            Input::Classified(network, result) => {
                if self.context.classified(&network, result) {
                    let ids: Vec<u64> = self.attempts.keys().copied().collect();
                    for id in ids {
                        self.with_attempt(id, host, Attempt::local_nat_class_changed);
                    }
                }
            }
        }
    }

    /// When [`tick`](Self::tick) next has something to do, on the context's clock.
    pub fn next_deadline(&self) -> f64 {
        self.attempts.values().map(Attempt::next_deadline).fold(f64::INFINITY, f64::min)
    }

    pub fn tick(&mut self, host: &mut dyn SignalHost) {
        let now = self.context.now();
        let due: Vec<u64> = self.attempts.values().filter(|a| a.next_deadline() <= now).map(|a| a.id).collect();
        for id in due {
            self.with_attempt(id, host, Attempt::fire_timers);
        }
    }

    /// The default route changed: classes are measured again, backoffs end, and attempts try direct again.
    pub fn network_changed(&mut self, host: &mut dyn SignalHost) {
        if self.stopped {
            return;
        }
        self.context.network_changed();
        self.backoff_until.clear();
        self.backoff_step.clear();
        self.backoff_nearby.clear();
        self.backoff_nobody.clear();
        let ids: Vec<u64> = self.attempts.keys().copied().collect();
        for id in ids {
            self.with_attempt(id, host, Attempt::network_changed);
        }
        if !self.attempts.is_empty() {
            self.context.measure_nat_class();
        }
    }

    /// Exit, disable or Reset Friends: every attempt ends, and nothing is answered any more.
    pub fn stop(&mut self, host: &mut dyn SignalHost) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        let ids: Vec<u64> = self.attempts.keys().copied().collect();
        for id in ids {
            self.with_attempt(id, host, Attempt::close);
        }
        self.attempts.clear();
    }
}
