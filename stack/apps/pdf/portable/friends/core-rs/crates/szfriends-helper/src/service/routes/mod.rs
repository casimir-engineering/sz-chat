//! The route planner in the helper (ADR 0027 § 2): a pair record for every person and own device with a live
//! session, a sighting or an online attempt, its plan evaluated by `szfriends_core::routes::evaluate` (pure) every
//! 0.5 s while work moves, every second while their conversation is open, every 10 s otherwise, and at once when an
//! input changes (a STATUS, a sighting, a session or lane, an online try, the network). The plan is acted on in
//! `act.rs`; STATUS goes out and comes in in `status.rs`; this device's own status is gathered in `local.rs`; the
//! inputs each pair is evaluated on are `inputs.rs`'s. Runs from `service_sessions` after every input, so a busy loop
//! never starves it.

mod act;
mod bluetooth_wait;
mod inputs;
mod local;
mod relay_hold;
mod status;
pub(super) use relay_hold::phone;
pub(super) use status::{left_behind, oldest_friend};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use szfriends_core::routes::status::NetworkFacts;
use szfriends_core::routes::{evaluate, Plan, Work};
use szfriends_core::wire::status::Status;
use szfriends_core::wire::RouteMethod;

use super::State;

/// Pairs evaluated on an event are evaluated again no sooner than this.
const EVENT_SPACING: Duration = Duration::from_millis(100);
/// A try the plan asked for counts as running this long before a dial or online try shows for it.
const PENDING: Duration = Duration::from_millis(1000);
/// A pair with no session, sighting or online try left is forgotten after this.
const FORGET_AFTER: Duration = Duration::from_secs(60);
/// A pair's last peer STATUS still says what that device does for this long after its session ended.
const LAST_STATUS_FOR: Duration = Duration::from_secs(60);
/// How long the LAN is not dialed to a peer after a session dialed over it ran off the LAN (`local.rs`).
const LAN_LEFT_FOR: Duration = Duration::from_secs(300);

/// One route's tries for one pair: what [`szfriends_core::routes::TryState`] is made from.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Track {
    pending_until: Option<Instant>,
    trying: bool,
    /// The try really ran: the online driver or the nearby service said so. A try asked for that nothing took up (this
    /// side answers the online attempt and the other side tries; a dial already under way) ends with its pending time.
    ran: bool,
    ended_ms: Option<i64>,
    failures: u32,
    /// The inputs' fingerprint when the last try ended: another one now means they changed.
    inputs_at_end: u64,
}

/// What each route carried for the pair's transfers, sampled at each evaluation.
#[derive(Debug, Default)]
pub(crate) struct Rate {
    totals: HashMap<u8, u64>,
    at: Option<Instant>,
    /// Megabits per second, smoothed.
    pub mbit: HashMap<u8, f64>,
}

#[derive(Debug)]
pub(crate) struct Pair {
    tracks: BTreeMap<u8, Track>,
    next_eval: Instant,
    evaluated_at: Option<Instant>,
    pub plan: Option<Plan>,
    /// The plan as the log last said it.
    said: String,
    pub rate: Rate,
    alive_at: Instant,
    /// When the plan last asked the online driver to open the relay (rule 5); none while the plan does not want it.
    relay_asked_at: Option<Instant>,
    /// Bluetooth held back while it cannot work (`bluetooth_wait.rs`).
    bluetooth_wait: Option<bluetooth_wait::Wait>,
    /// A file moves with nothing faster than Bluetooth, so the relay may carry it (ADR 0032).
    pub(crate) heavy: bool,
}

impl Pair {
    fn new(now: Instant) -> Self {
        Self {
            tracks: BTreeMap::new(),
            next_eval: now,
            evaluated_at: None,
            plan: None,
            said: String::new(),
            rate: Rate::default(),
            alive_at: now,
            relay_asked_at: None,
            bluetooth_wait: None,
            heavy: false,
        }
    }
}

/// What the last STATUS on a session said, when it went, and when a change is due to go.
#[derive(Debug)]
pub(crate) struct Sent {
    facts: Status,
    at: Instant,
    due: Option<Instant>,
}

#[derive(Debug)]
pub(crate) struct RoutesArea {
    epoch: Instant,
    pub(crate) pairs: HashMap<String, Pair>,
    /// This device's status as last gathered, without the per-session hashes.
    pub(crate) local: Status,
    /// What friends are told of this person's devices and groups, and the store's version it was read at.
    pub(super) group_devices: (u64, Option<[u8; 8]>, Option<u8>),
    network: NetworkFacts,
    /// What the platform (or the desktop's own tables) said last.
    pub(crate) platform: crate::nearby::platform_status::PlatformStatus,
    /// On a computer, whether it is on a Wi-Fi network, as read with `platform` (`None` before the first read).
    pub(crate) wifi_standing: Option<Option<szfriends_core::nearby::WifiStanding>>,
    background: bool,
    /// Whether the platform said so yet.
    told: bool,
    gathered_at: Option<Instant>,
    /// Bumped by every network change: tries before it count as made on other inputs.
    network_generation: u64,
    network_dirty: bool,
    seq: u32,
    /// Inputs that change plans at once (STATUS in, this device's status, online tries).
    events: u64,
    signature: u64,
    received: HashMap<u64, Status>,
    sent: HashMap<u64, Sent>,
    status_checked_at: Option<Instant>,
    /// Device keys with a direct online try running (the online driver's word).
    online_trying: HashMap<[u8; 32], bool>,
    /// Each pair's newest peer STATUS and when the planner last read it: what the peer said survives its session for
    /// [`LAST_STATUS_FOR`], so the dial that replaces a dead session knows whether the peer will dial us itself.
    last_peer: HashMap<String, (Status, Instant)>,
    /// Pairs whose session dialed over the LAN ran off it, and when ([`LAN_LEFT_FOR`]).
    lan_left: HashMap<String, Instant>,
    /// When the system last said the network changed: a phone's own status sees the same move just after, and
    /// handles it only when no system event did (`local.rs`).
    pub(crate) system_network_at: Option<Instant>,
    /// When the reachability probes last started (`probe.rs`).
    pub(crate) probed_at: Option<Instant>,
    lan_refreshed_at: Option<Instant>,
    bluetooth_refreshed_at: Option<Instant>,
    next_due: Option<Instant>,
    /// What waits for a direct route while only the relay carries (`relay_hold.rs`).
    hold: relay_hold::RelayHold,
}

impl Default for RoutesArea {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            pairs: HashMap::new(),
            group_devices: (u64::MAX, None, None),
            local: Status::default(),
            network: NetworkFacts::default(),
            platform: Default::default(),
            wifi_standing: None,
            background: false,
            told: false,
            gathered_at: None,
            network_generation: 0,
            network_dirty: true,
            seq: 0,
            events: 0,
            signature: 0,
            received: HashMap::new(),
            sent: HashMap::new(),
            status_checked_at: None,
            online_trying: HashMap::new(),
            last_peer: HashMap::new(),
            lan_left: HashMap::new(),
            system_network_at: None,
            probed_at: None,
            lan_refreshed_at: None,
            bluetooth_refreshed_at: None,
            next_due: None,
            hold: relay_hold::RelayHold::default(),
        }
    }
}

impl RoutesArea {
    fn ms(&self, at: Instant) -> i64 {
        at.saturating_duration_since(self.epoch).as_millis() as i64
    }

    /// Which network this device is on, by count: every network change bumps it.
    pub(crate) fn generation(&self) -> u64 {
        self.network_generation
    }

    /// Whether the online driver says a direct try to any device runs now.
    pub(crate) fn trying_online(&self) -> bool {
        self.online_trying.values().any(|trying| *trying)
    }

    /// A call began or ended: the pace toward its person is set anew.
    pub(crate) fn call_changed(&mut self) {
        self.events += 1;
    }

    /// The network changed: this device's status is read again at once, and every route's inputs changed.
    pub(crate) fn network_changed(&mut self) {
        self.system_network_at = Some(Instant::now());
        super::path_log::network_changed();
        self.network_dirty = true;
        self.network_generation += 1;
        self.hold.restart();
        self.events += 1;
    }
}

/// Whether a device's VPN keeps its apps off the LAN, as its STATUS says.
fn keeps_off_lan(status: &Status) -> bool {
    use szfriends_core::wire::status::vpn_flag;
    let vpn = status.vpn();
    vpn.has(vpn_flag::LAN_BLOCKED) && !vpn.has(vpn_flag::EXCLUDED)
}

/// A device on no network the LAN could use: neither Wi-Fi nor a cable, and on cellular or without the Internet (a
/// device whose platform says nothing of its links still says Internet, so an unknown is never read as off).
pub(crate) fn off_lan(status: &Status) -> bool {
    use szfriends_core::wire::status::flag;
    !status.has(flag::WIFI)
        && !status.has(flag::ETHERNET)
        && (status.has(flag::CELLULAR) || !status.has(flag::INTERNET))
}

/// The pair key of one of our own devices, as the merger names it.
pub(crate) fn own_key(device: &[u8; 32]) -> String {
    format!("dev-{}", super::hex(device))
}

/// The device an own-device pair key names.
pub(crate) fn own_device(key: &str) -> Option<[u8; 32]> {
    super::unhex(key.strip_prefix("dev-")?)?.try_into().ok()
}

impl State {
    /// After every input: STATUS in and out, then every pair whose plan is due (or whose inputs changed).
    pub(crate) fn routes_pass(&mut self) {
        let now = Instant::now();
        self.take_peer_statuses();
        self.check_iroh_bindings();
        self.close_replaced();
        self.gather_local_status(now);
        if self.phone_in_background() {
            self.bitchat.stop();
        }
        self.mobile_data_pass(now);
        #[cfg(feature = "quic")]
        {
            self.follow_online_paths();
        }
        self.relay_hold_pass();
        self.send_statuses(now);
        self.presence_pass();
        self.compare_pass();
        let signature = self.routes_signature();
        let event = signature != self.routes.signature;
        self.routes.signature = signature;
        if !event && self.routes.next_due.is_some_and(|due| due > now) {
            return;
        }
        self.evaluate_pairs(now, event);
    }

    /// When a pair's plan or a STATUS is next due.
    pub(crate) fn routes_wakeup(&self) -> Option<Duration> {
        let now = Instant::now();
        let status = self.routes.sent.values().filter_map(|s| s.due).min();
        let hold = self.relay_hold_wakeup();
        let next = [self.routes.next_due, status].into_iter().flatten().min().map(|at| at.saturating_duration_since(now));
        next.into_iter().chain(hold).chain(self.presence_wakeup()).chain(self.compare_wakeup()).min()
    }

    /// What changes plans at once: sightings, sessions and lanes, STATUS, online tries, the host, the network.
    fn routes_signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.nearby.merger.generation().hash(&mut hasher);
        self.routes.events.hash(&mut hasher);
        self.online.as_ref().is_some_and(|o| o.is_available()).hash(&mut hasher);
        let mut live: Vec<(u64, u8, bool)> = self
            .sessions
            .map
            .iter()
            .filter(|(_, s)| s.channel.is_established() && !s.channel.is_closed() && !s.meta.superseded)
            .map(|(id, s)| (*id, s.meta.race_route(&s.channel) as u8, s.meta.adopted))
            .collect();
        live.sort_unstable();
        live.hash(&mut hasher);
        hasher.finish()
    }

    /// Every pair: persons and own devices with a live session, a sighting or an online try.
    fn pair_keys(&self) -> HashSet<String> {
        let mut keys = HashSet::new();
        for session in self.sessions.map.values() {
            if !session.meta.adopted || session.meta.superseded || !session.channel.is_established() {
                continue;
            }
            if let Some(conversation) = &session.conversation {
                keys.insert(conversation.clone());
            }
        }
        for device in self.devices.links.keys() {
            if self.own_device_live_link(device).is_some() {
                keys.insert(own_key(device));
            }
        }
        for candidate in self.nearby.merger.candidates() {
            if let Some(conversation) = &candidate.conversation_id {
                keys.insert(conversation.clone());
            }
        }
        for (device, trying) in &self.routes.online_trying {
            if !*trying {
                continue;
            }
            if self.is_own_device(device) {
                keys.insert(own_key(device));
            } else if let Some(person) = self.store.person_with_identity_key(device).ok().flatten() {
                keys.insert(person.conversation_id);
            }
        }
        keys.retain(|key| own_device(key).is_some() || self.is_friend_conversation(key));
        keys
    }

    fn is_friend_conversation(&self, key: &str) -> bool {
        let person = self.store.person_with_conversation(key).ok().flatten();
        person.is_some_and(|p| p.relation == szfriends_core::store::Relation::Friend)
    }

    fn evaluate_pairs(&mut self, now: Instant, event: bool) {
        let keys = self.pair_keys();
        for key in &keys {
            self.routes.pairs.entry(key.clone()).or_insert_with(|| Pair::new(now)).alive_at = now;
        }
        self.routes.pairs.retain(|key, pair| keys.contains(key) || now.duration_since(pair.alive_at) < FORGET_AFTER);
        let mut due: Vec<String> = self
            .routes
            .pairs
            .iter()
            .filter(|(key, pair)| {
                keys.contains(*key)
                    && (pair.next_eval <= now
                        || (event && pair.evaluated_at.is_none_or(|at| now.duration_since(at) >= EVENT_SPACING)))
            })
            .map(|(key, _)| key.clone())
            .collect();
        due.sort();
        for key in due {
            self.evaluate_pair(&key, now);
        }
        // Only the pairs evaluated above: one kept for FORGET_AFTER after its last session, sighting or try is never
        // evaluated, and its plan's time, long past, held the service's loop awake for that minute (79% of a core
        // after every online try that found no path).
        let live = self.routes.pairs.iter().filter(|(key, _)| keys.contains(*key));
        self.routes.next_due = live.map(|(_, p)| p.next_eval).min();
    }

    fn evaluate_pair(&mut self, key: &str, now: Instant) {
        let Some(context) = self.pair_context(key) else { return };
        self.sample_rate(key, &context, now);
        let work = self.pair_work(key, &context);
        self.pace_holepunching(key, &context, work);
        self.note_heavy(key, &context);
        let mut input = self.planner_input(key, &context, work, now);
        if let Some(peer) = &input.peer {
            self.routes.last_peer.retain(|_, (_, at)| now.duration_since(*at) < LAST_STATUS_FOR);
            self.routes.last_peer.insert(key.to_owned(), (peer.clone(), now));
        }
        let fingerprint = inputs::fingerprint(&input, self.routes.network_generation);
        self.update_tracks(key, &context, &input, fingerprint, now);
        self.hold_bluetooth(key, &mut input, now);
        input.tries = self.planner_tries(key, fingerprint);
        let plan = evaluate(&input);
        let next = now + Duration::from_millis(plan.next_eval_ms.max(100) as u64);
        if let Some(pair) = self.routes.pairs.get_mut(key) {
            pair.evaluated_at = Some(now);
            pair.next_eval = next;
        }
        self.act_on_plan(key, &context, &plan, work, now);
        // A try asked for now that nothing takes up ends when its pending time does, not at the next beat (10 s idle).
        if let Some(pair) = self.routes.pairs.get_mut(key) {
            let pending = pair.tracks.values().filter(|t| !t.ran).filter_map(|t| t.pending_until).min();
            if let Some(until) = pending.filter(|until| *until < pair.next_eval) {
                pair.next_eval = until.max(now + Duration::from_millis(100));
            }
        }
        self.say_plan(key, &plan);
        self.log_plan(key, &context, &input, &plan);
        if let Some(pair) = self.routes.pairs.get_mut(key) {
            pair.plan = Some(plan);
        }
    }

    /// Why the direct routes aren't tried now and when they are next, and the VPNs, for the log of connections.
    fn log_plan(
        &self,
        key: &str,
        context: &inputs::Context,
        input: &szfriends_core::routes::PlannerInput,
        plan: &Plan,
    ) {
        use super::path_log;
        use szfriends_core::routes::Path;
        if !path_log::on() {
            return;
        }
        path_log::keep_pairs(|pair| self.routes.pairs.contains_key(pair));
        for route in [RouteMethod::Lan, RouteMethod::Internet] {
            let tries = input.tries_of(route).copied().unwrap_or_default();
            if plan.try_now.contains(&route) || tries.trying {
                continue; // a line of its own
            }
            let (rest, why) = match plan.blocked_reason(route) {
                _ if plan.carried.contains(&route) => (None, "carries"),
                Some(why) => (None, why.name()),
                None if route == RouteMethod::Lan && !input.sightings.contains(&route) => (None, "not-seen"),
                None if tries.ended_ms.is_some() => (Some(input.retry_gap_ms(route)), "resting"),
                None => (None, "nothing-waiting"),
            };
            path_log::next_try(key, context.head, route, rest, why);
        }
        let there = input.peer.as_ref().map(|peer| peer.vpn().active());
        let here = self.routes.platform.vpn.is_some_and(|vpn| vpn.active());
        path_log::vpn(context.head, here, there, plan.path.map(|path| path == Path::Around));
    }

    /// iroh's hole punching toward the pair's devices while its relay alone carries them (`relay_hold.rs`).
    fn pace_holepunching(&mut self, key: &str, context: &inputs::Context, work: Work) {
        let sessions = self.pair_sessions(key, context);
        let called = self.calls.calling(key) || sessions.iter().any(|id| self.calls.runs_on(*id));
        let every = Some(self.punch_pace(key, if called { Work::Moving } else { work }));
        for id in &sessions {
            if let Some(peer) = self.sessions.map.get(id).and_then(|s| s.meta.iroh_peer) {
                crate::nearby::quic::set_holepunch_pace(&peer, every);
                crate::nearby::quic::set_moving(&peer, work == Work::Moving);
            }
        }
        self.try_elsewhere(key, &sessions, every.unwrap_or_default());
    }

    /// The online driver says a direct try toward `device` started or ended (ADR 0027: the Internet's try state).
    #[cfg_attr(not(feature = "online"), allow(dead_code))]
    pub(crate) fn routes_direct_try(&mut self, device: [u8; 32], trying: bool, direct: bool) {
        self.routes.online_trying.insert(device, trying);
        if trying {
            super::path_log::try_begins(&device, RouteMethod::Internet);
        } else {
            super::path_log::try_ends(&device, if direct { "ok" } else { "no-answer" });
        }
        self.routes.events += 1;
        if direct {
            let key = if self.is_own_device(&device) {
                Some(own_key(&device))
            } else {
                self.store.person_with_identity_key(&device).ok().flatten().map(|p| p.conversation_id)
            };
            let track =
                key.and_then(|k| self.routes.pairs.get_mut(&k)).map(|p| p.tracks.entry(RouteMethod::Internet as u8));
            if let Some(track) = track {
                track.or_default().failures = 0;
            }
        }
    }
}

impl State {
    /// Whether the pair's newest peer STATUS (its live session's, or the one its last session brought within a minute)
    /// says the peer will not dial us over Bluetooth now: it cannot scan, or it does not see us there (ADR 0027 rule 4,
    /// lane_dialer: then this side dials at once). `false` with no STATUS: a released helper keeps today's rule.
    pub(crate) fn peer_leaves_bluetooth_dial(&self, key: &str) -> bool {
        use szfriends_core::wire::status::flag;
        let Some((status, at)) = self.routes.last_peer.get(key) else { return false };
        Instant::now().duration_since(*at) < LAST_STATUS_FOR
            && !(status.has(flag::BT_SCAN) && status.has(flag::BT_SEES_YOU))
    }

    /// Whether a VPN keeps LAN and direct Wi-Fi dials for pair `key` off the LAN (ADR 0027 rule 1): this device's, or
    /// the peer's as its newest STATUS says (its live session's, or the last within [`LAST_STATUS_FOR`]), the
    /// planner's "blocked lan" either way. Such a dial goes into the tunnel and waits out its timeout, or over iroh
    /// reaches the peer's public address and passes for a LAN session (a phone behind its VPN once replaced its
    /// Internet session so, 2026-12-05). Nearby dialing skips them when it plans a dial, and again when the dial's
    /// stagger ends.
    pub(crate) fn lan_blocked_for(&self, key: Option<&str>) -> bool {
        let peer = key.and_then(|key| {
            let last = self.routes.last_peer.get(key).filter(|(_, at)| at.elapsed() < LAST_STATUS_FOR);
            self.peer_status(key).or(last.map(|(status, _)| status))
        });
        keeps_off_lan(&self.routes.local) || peer.is_some_and(keeps_off_lan)
    }

    /// The STATUS the peer of pair `key` sent last on its live session.
    fn peer_status(&self, key: &str) -> Option<&Status> {
        let context = self.pair_context(key)?;
        self.status_session(key, &context).and_then(|id| self.routes.received.get(&id))
    }

    /// Whether the LAN cannot reach the pair now: this device or the peer (its live session's STATUS) is on no
    /// network that could carry it. A LAN sighting of them is then a record of a network one of us left (a Bonjour
    /// entry outlives a phone's Wi-Fi), and dialing it only waits out a handshake every second while the file moves on
    /// another route. Back as soon as a STATUS says Wi-Fi or a cable again.
    pub(crate) fn lan_gone(&self, key: &str) -> bool {
        off_lan(&self.routes.local) || self.peer_status(key).is_some_and(off_lan)
    }

    /// The racer's attempts for `candidate`, without the routes a VPN on either side blocks, nor a LAN that cannot
    /// reach them now or that a session of theirs ran off lately, nor Bluetooth while it waits.
    pub(crate) fn usable_attempts(
        &mut self,
        candidate: &szfriends_core::nearby::merger::Candidate,
        now: f64,
    ) -> Vec<szfriends_core::nearby::racer::Attempt> {
        let blocked = self.lan_blocked_for(candidate.conversation_id.as_deref());
        let gone = candidate.conversation_id.as_deref().is_some_and(|key| {
            self.lan_gone(key) || self.routes.lan_left.get(key).is_some_and(|at| at.elapsed() < LAN_LEFT_FOR)
        });
        let mut attempts = self.nearby.racer.attempts(candidate, self.nearby.merger.matcher(), now);
        attempts.retain(|a| !(blocked && matches!(a.sighting.route, RouteMethod::Lan | RouteMethod::PeerToPeerWifi)));
        attempts.retain(|a| !(gone && a.sighting.route == RouteMethod::Lan));
        let waiting = candidate.conversation_id.as_deref().is_some_and(|key| self.bluetooth_waiting(key));
        attempts.retain(|a| !(waiting && a.sighting.route == RouteMethod::Bluetooth));
        attempts
    }
}
