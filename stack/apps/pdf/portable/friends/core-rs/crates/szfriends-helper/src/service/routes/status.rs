//! STATUS on PING (ADR 0027 § 1): sent on a person's or own device's first session (never on lanes) once it is
//! adopted, again whenever a field changes (coalesced over 250 ms), and with fresh measurements at most once a second
//! while a transfer moves; the network names and subnets only as hashes keyed by that session's handshake hash; the
//! public address, battery and VPN interfaces only to the person's own devices; each measured route's round trip as the
//! sending scheduler measured it. The newest STATUS a session brought is kept by `seq` until the session ends. A
//! released peer reads a plain PING.

use std::time::{Duration, Instant};

use szfriends_core::session::monotonic_now;
use szfriends_core::wire::status::{flag, vpn_flag, Measured, Status};
use szfriends_core::wire::{Pattern, RouteMethod};

use super::{own_key, Sent};
use crate::log;
use crate::service::State;

/// A change goes out after this, so a burst of changes is one STATUS.
const COALESCE: Duration = Duration::from_millis(250);
/// Measurements go out at most this often while a transfer moves.
const MEASURED_EVERY: Duration = Duration::from_secs(1);
/// How long a device with another iroh endpoint than the one bound to it has to name the new one.
const NAME_WITHIN: Duration = Duration::from_secs(10);
/// How often, at most, the sessions are looked at for a STATUS due.
const CHECK_EVERY: Duration = Duration::from_millis(100);

// The first Android and Mac versions that carry this library. A friend's app looks for an update when it reads a higher
// number than its own, at most once a minute, so the two should become public close together. No URL, credential, contact identifier
// or device platform is transmitted. Unverified remote numbers are never forwarded.
const SZCHAT_RELEASE: [u32; 2] = [125, 134];

/// The oldest release of a friend's app that can read what this one sends (the Android number); 0: every one can. Compared
/// with the number they SAY, `SZCHAT_RELEASE` of their library, which later versions on the same library say too: so it is
/// that of the first library that reads it, and has to be above that of the last one that does not.
const OLDEST_FRIEND: u32 = 0;

pub(in crate::service) fn oldest_friend() -> u32 {
    #[cfg(feature = "netsim")]
    if let Some(oldest) = std::env::var("SZFRIENDS_TEST_OLDEST_FRIEND").ok().and_then(|n| n.parse().ok()) {
        return oldest;
    }
    OLDEST_FRIEND
}

/// Whether none of that friend's devices reads an app as old as this one any more.
pub(in crate::service) fn left_behind(c: &rusqlite::Connection, conversation: &str) -> bool {
    szfriends_core::store::releases::left_behind(c, conversation, SZCHAT_RELEASE[0])
}

impl super::RoutesArea {
    /// Whether the app at the other end of session `id` shows `what` (`status::shows`).
    pub(in crate::service) fn shows(&self, id: u64, what: u32) -> bool {
        self.received.get(&id).is_some_and(|status| status.shows & what != 0)
    }

    /// Whether that app is a phone's in the background.
    pub(in crate::service) fn asleep(&self, id: u64) -> bool {
        let background = szfriends_core::wire::status::flag::BACKGROUND;
        self.received.get(&id).is_some_and(|status| status.flags & background != 0)
    }
}

impl State {
    /// The STATUS each session brought since the last pass; the newest by `seq` is kept per session.
    pub(super) fn take_peer_statuses(&mut self) {
        let mut arrived = false;
        let mut update_changed = false;
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for id in ids {
            let Some(bytes) = self.sessions.map.get_mut(&id).and_then(|s| s.channel.take_peer_status()) else {
                continue;
            };
            match Status::decode(&bytes) {
                Ok(status) => {
                    self.learn_endpoint(id, &status);
                    if self.routes.received.get(&id).is_none_or(|old| status.seq > old.seq) {
                        update_changed |= self.routes.received.get(&id).and_then(|old| old.szchat_release)
                            != status.szchat_release;
                        self.routes.received.insert(id, status);
                        arrived = true;
                    }
                }
                Err(error) => log!("session {id}: a STATUS that does not decode ({error}), ignored"),
            }
        }
        let sessions = &self.sessions.map;
        self.routes.received.retain(|id, _| sessions.contains_key(id));
        self.routes.sent.retain(|id, _| sessions.contains_key(id));
        if update_changed {
            self.learn_releases();
        }
        if update_changed && self.clients.values().any(|c| c.audience.has("szchat.updates")) {
            self.changed();
        }
        if arrived {
            self.learn_captions();
            self.learn_ends();
            self.learn_apart();
            self.learn_compares();
            self.routes.events += 1;
            self.schedule_group_devices(); // who takes part in groups with several devices (groups.rs)
        }
    }

    /// Which release friends' devices are of: whom an invitation to a group cannot reach before they update.
    fn learn_releases(&mut self) {
        let said = |id: &u64| {
            let device = *self.sessions.map.get(id)?.channel.remote_identity()?;
            let status = self.routes.received.get(id)?;
            let [android, _] = status.szchat_release?;
            Some((device, android, status.szchat_reads_from)).filter(|_| !self.is_own_device(&device))
        };
        let all: Vec<([u8; 32], u32, u32)> = self.status_sessions().iter().filter_map(said).collect();
        let (oldest, mut updated) = (oldest_friend(), false);
        for (device, android, reads_from) in all {
            let waited = szfriends_core::store::releases::before(self.store.connection(), &device, oldest);
            if self.store.note_release(&device, android, reads_from).unwrap_or(false) {
                self.changed();
                updated |= waited && android >= oldest;
            }
            if self.store.friend_release(&device, android).unwrap_or(false) {
                self.changed();
            }
        }
        if updated {
            // They have updated: what waited for that goes now.
            for id in self.status_sessions() {
                self.deliver_pending(id);
            }
            #[cfg(feature = "online")]
            self.mailbox.prompt(0.0);
        }
    }

    /// Friends' and own devices whose app shows words with a file, and albums (`captions.rs`).
    fn learn_captions(&mut self) {
        let shows = |(id, status): (&u64, &Status)| {
            let shown = status.shows & szfriends_core::wire::status::shows::CAPTIONS != 0;
            shown.then(|| self.sessions.map.get(id)?.channel.remote_identity().copied()).flatten()
        };
        let devices: Vec<[u8; 32]> = self.routes.received.iter().filter_map(shows).collect();
        for device in devices {
            if szfriends_core::store::linked::note_captions(self.store.connection(), &device).unwrap_or(false) {
                self.changed();
            }
        }
    }

    /// Friends' devices whose app compares by scan and by three words (`compare.rs`).
    fn learn_compares(&mut self) {
        let does = |(id, status): (&u64, &Status)| {
            let does = status.shows & szfriends_core::wire::status::shows::COMPARE != 0;
            does.then(|| self.sessions.map.get(id)?.channel.remote_identity().copied()).flatten()
        };
        let devices: Vec<[u8; 32]> = self.routes.received.iter().filter_map(does).collect();
        for device in devices {
            if szfriends_core::store::linked::note_compares(self.store.connection(), &device).unwrap_or(false) {
                self.changed();
            }
        }
    }

    /// This device's app leaves out translation and voice to text where a linked app wants neither.
    pub(in crate::service) fn keeps_apart(&self) -> bool {
        self.clients.values().any(|c| c.audience.has(crate::service::plugins::AI))
    }

    /// Own devices that get such an app's messages (`store/apart.rs`), and friends' for an app that sends some.
    fn learn_apart(&mut self) {
        let does = |(id, status): (&u64, &Status)| {
            let does = status.shows & szfriends_core::wire::status::shows::APART != 0;
            does.then(|| self.sessions.map.get(id)?.channel.remote_identity().copied()).flatten()
        };
        let devices: Vec<[u8; 32]> = self.routes.received.iter().filter_map(does).collect();
        let mut news = false;
        for device in devices {
            news |= szfriends_core::store::apart::note(self.store.connection(), &device).unwrap_or(false);
        }
        if news {
            self.changed();
            self.pump_sync(); // what waited for this word
        }
    }

    /// Devices that take a linked app's messages away at their end. Noted for each, since a person's devices share all
    /// they get: one that does not would keep them (`plugins/ends.rs`).
    fn learn_ends(&mut self) {
        let takes = |(id, status): (&u64, &Status)| {
            let does = status.shows & szfriends_core::wire::status::shows::ENDS != 0;
            does.then(|| self.sessions.map.get(id)?.channel.remote_identity().copied()).flatten()
        };
        let devices: Vec<[u8; 32]> = self.routes.received.iter().filter_map(takes).collect();
        let mut news = false;
        for device in devices {
            news |= szfriends_core::store::linked::note_ends(self.store.connection(), &device).unwrap_or(false);
        }
        if news {
            self.pump_sync(); // what waited for this word
        }
    }

    /// What friends said of their devices and groups in this session.
    pub(in crate::service) fn said_group_devices(&self) -> Vec<(String, [u8; 8])> {
        let said = |(id, status): (&u64, &Status)| {
            let session = self.sessions.map.get(id)?;
            let device = session.channel.remote_identity()?;
            Some((session.conversation.clone()?, status.group_devices?)).filter(|_| !self.is_own_device(device))
        };
        self.routes.received.iter().filter_map(said).collect()
    }

    /// And what all of those take in groups.
    pub(in crate::service) fn said_group_levels(&self) -> Vec<(String, [u8; 8], u8)> {
        let said = |(id, status): (&u64, &Status)| {
            let session = self.sessions.map.get(id)?;
            let own = self.is_own_device(session.channel.remote_identity()?);
            Some((session.conversation.clone()?, status.group_devices?, status.group_level?)).filter(|_| !own)
        };
        self.routes.received.iter().filter_map(said).collect()
    }

    /// Friends whose device answered in a session in which this one said its own devices: they need not be asked for
    /// again ([`crate::service::State::groups_to_tell`]).
    pub(in crate::service) fn note_group_devices_told(&mut self) {
        let Some(mine) = self.store.group_devices() else { return };
        let level = self.store.group_level();
        let told = |id: &u64| {
            let session = self.sessions.map.get(id)?;
            let facts = &self.routes.sent.get(id)?.facts;
            let sent = facts.group_devices == Some(mine) && facts.group_level == level;
            session.conversation.clone().filter(|_| sent && self.routes.received.contains_key(id))
        };
        for conversation in self.status_sessions().iter().filter_map(told).collect::<Vec<_>>() {
            let _ = self.store.note_group_devices_told(&conversation, &mine);
        }
    }

    /// Friends protocol 3: the iroh endpoint a device said it has, in a session that authenticated it, goes to the
    /// book; a session over iroh whose peer is another endpoint than the one it says is its own is closed.
    fn learn_endpoint(&mut self, id: u64, status: &Status) {
        let Some(endpoint) = status.endpoint else { return };
        let Some(session) = self.sessions.map.get(&id) else { return };
        let Some(identity) = session.channel.remote_identity().copied() else { return };
        if session.meta.iroh_peer.is_some_and(|peer| peer != endpoint) {
            log!("session {id}: its iroh connection is not the endpoint its device names: closed");
            return self.close(id, szfriends_core::wire::CloseReason::Normal);
        }
        let addrs = status.endpoint_addrs.clone();
        crate::nearby::quic::book::learn(identity, crate::nearby::quic::book::Peer { id: endpoint, addrs });
    }

    /// Friends protocol 3: each session over iroh, once its handshake authenticated the peer, is checked against the
    /// endpoint bound to that identity in the book. A device set up again has another one, and says so only in its
    /// STATUS, a round trip later: `learn_endpoint` takes it, or closes the session if the device names another than
    /// this connection's. One that names none in time is closed here. Lanes are not checked: the group's token proves
    /// them, and one over mobile data comes from a second endpoint (`cellular.rs`).
    pub(super) fn check_iroh_bindings(&mut self) {
        let due: Vec<(u64, [u8; 32], [u8; 32])> = self
            .sessions
            .map
            .iter()
            // A lane proved itself with its group's token: one over mobile data comes from an endpoint of its own.
            .filter(|(_, s)| !s.meta.iroh_checked && s.channel.is_established() && s.channel.presented_lane().is_none())
            .filter(|(id, s)| !(s.meta.purpose == crate::service::nearby::Purpose::Lane && self.is_cellular_lane(**id)))
            .filter_map(|(id, s)| Some((*id, s.meta.iroh_peer?, *s.channel.remote_identity()?)))
            .collect();
        let now = monotonic_now();
        for (id, peer, identity) in due {
            let Some(session) = self.sessions.map.get_mut(&id) else { continue };
            let bound = crate::nearby::quic::book::get(&identity).map(|p| p.id);
            if bound.is_none_or(|bound| bound == peer) {
                session.meta.iroh_checked = true;
                continue;
            }
            if session.meta.iroh_unnamed.is_none() {
                log!("session {id}: its iroh peer is not the endpoint bound to the identity it proved: it has to name it");
            }
            if now.saturating_sub(*session.meta.iroh_unnamed.get_or_insert(now)) >= NAME_WITHIN {
                session.meta.iroh_checked = true;
                log!("session {id}: its device named no endpoint: closed");
                self.close(id, szfriends_core::wire::CloseReason::Normal);
            }
        }
    }

    /// The sessions that carry STATUS: live, not a lane, IK, carrying a friend's conversation or our sync with one of
    /// our devices.
    pub(in crate::service) fn status_sessions(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .sessions
            .map
            .iter()
            .filter(|(id, s)| {
                // A friend's session once the race adopted it; another of our devices' once it carries our sync
                // with it (own-device sessions are never "adopted": that is the conversation race's word).
                let carries = match s.channel.remote_identity() {
                    Some(r) if self.is_own_device(r) => self.own_device_live_link(r) == Some(**id),
                    _ => s.meta.adopted && s.conversation.is_some(),
                };
                s.channel.is_established()
                    && !s.channel.is_closed()
                    && carries
                    && !s.meta.superseded
                    && s.channel.pattern() == Pattern::IK
                    && self.head_of(**id) == **id
            })
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Only established IK head sessions of friends and linked devices may
    /// trigger a check. Hints are never used to select a download or install.
    pub(crate) fn szchat_update(&self) -> Option<[u32; 2]> {
        self.status_sessions().iter().filter_map(|id| self.routes.received.get(id)?.szchat_release)
            .reduce(|[a, b], [c, d]| [a.max(c), b.max(d)])
    }

    /// This side's STATUS for session `id`: the network hashes under its handshake hash, the own-device fields only to
    /// our own devices, the pair's measurements while it moves.
    fn status_for(&self, id: u64) -> Option<Status> {
        let session = self.sessions.map.get(&id)?;
        let remote = session.channel.remote_identity().copied();
        let own = remote.is_some_and(|r| self.is_own_device(&r));
        let mut status = self.routes.local.clone();
        status.group_devices = self.routes.group_devices.1.filter(|_| !own);
        status.group_level = self.routes.group_devices.2.filter(|_| status.group_devices.is_some());
        if self.clients.values().any(|c| c.audience.has("szchat.updates")) {
            status.szchat_release = Some(SZCHAT_RELEASE);
            status.szchat_reads_from = oldest_friend();
        }
        status.shows |= szfriends_core::wire::status::shows::ENDS;
        if self.keeps_apart() {
            status.shows |= szfriends_core::wire::status::shows::APART;
        }
        if self.shows_captions() {
            status.shows |= szfriends_core::wire::status::shows::CAPTIONS;
        }
        if self.shows_presence() {
            status.shows |= szfriends_core::wire::status::shows::PRESENCE;
        }
        if self.clients.values().any(|c| c.audience.has(crate::service::plugins::link::CAPABILITY)) {
            status.shows |= szfriends_core::wire::status::shows::NOTES;
        }
        if self.clients.values().any(|c| c.audience.has(szfriends_core::presentation::COMPARE)) {
            status.shows |= szfriends_core::wire::status::shows::COMPARE;
        }
        // Our path to them over the Internet leaves around our VPN: their view must not put it through it.
        if self.path_through_our_vpn(id) == Some(false) {
            if let Some(vpn) = status.vpn.as_mut() {
                vpn.flags |= vpn_flag::AROUND;
            }
        }
        if let Some(h) = session.channel.handshake_hash() {
            (status.wifi, status.lan, status.lan6) = self.routes.network.hashed(h);
        }
        let key = match (own, remote) {
            (true, Some(device)) => Some(own_key(&device)),
            _ => session.conversation.clone(),
        };
        // A device that dials Bluetooth lanes itself says whether it sees this one there now: while it does, the other
        // side leaves the lane's dial to it (ADR 0027 § 2, lane_dialer).
        if status.has(flag::BT_DIALS) {
            let sees = key.as_deref().is_some_and(|k| {
                self.nearby
                    .merger
                    .candidates()
                    .iter()
                    .filter(|c| c.conversation_id.as_deref() == Some(k))
                    .any(|c| c.sightings.iter().any(|s| s.route == RouteMethod::Bluetooth))
            });
            if sees {
                status.flags |= flag::BT_SEES_YOU;
            }
        }
        // A test build's flapping fact (`flap-status`): changed and changed back within the coalescing wait.
        #[cfg(feature = "netsim")]
        if crate::netsim::control::status_flap() {
            status.flags ^= flag::BT_SEES_YOU;
        }
        let sending = !session.senders.is_empty() || !session.block_senders.is_empty();
        // Each route's round trip as the sending scheduler measured it on its lanes (the shortest; 0 when no lane on
        // that route has measured itself yet, or nothing is sent from here by blocks).
        let head_route = session.meta.race_route(&session.channel);
        let groups = &self.sessions.groups;
        let rtt_ms = |route: RouteMethod| -> u16 {
            let Some(schedule) = groups.schedules.get(&id) else { return 0 };
            groups
                .live_lanes(id, head_route)
                .into_iter()
                .filter(|(_, r)| *r == route)
                .filter_map(|(lane, _)| schedule.scheduler.lane_stats(lane).filter(|l| l.measured))
                .map(|l| l.rtt.as_millis().clamp(1, u128::from(u16::MAX)) as u16)
                .min()
                .unwrap_or(0)
        };
        if let Some(pair) = key.as_deref().and_then(|k| self.routes.pairs.get(k)) {
            let mut routes: Vec<(&u8, &f64)> = pair.rate.mbit.iter().collect();
            routes.sort_by_key(|(route, _)| **route);
            for (route, mbit) in routes.into_iter().take(szfriends_core::wire::status::MEASURED_MAX) {
                let rate = (mbit * 1e6 / 8.0).min(f64::from(u32::MAX)) as u32;
                let (sent, received) = if sending { (rate, 0) } else { (0, rate) };
                let route = RouteMethod::from_byte(*route);
                status.measured.push(Measured {
                    route: route as u8,
                    sent_per_second: sent,
                    received_per_second: received,
                    rtt_ms: rtt_ms(route),
                });
            }
        }
        Some(if own { status } else { status.for_friend() })
    }

    /// Sends STATUS where one is due: a session adopted since, a change (after 250 ms), measurements (each second).
    pub(super) fn send_statuses(&mut self, now: Instant) {
        let ids = self.status_sessions();
        let new_session = ids.iter().any(|id| !self.routes.sent.contains_key(id));
        let checked = self.routes.status_checked_at.is_some_and(|at| now.duration_since(at) < CHECK_EVERY);
        let due_change = self.routes.sent.values().filter_map(|s| s.due).any(|due| due <= now);
        if checked && !new_session && !due_change {
            return;
        }
        self.routes.status_checked_at = Some(now);
        if self.routes.group_devices.0 != self.store.version() {
            self.routes.group_devices = (self.store.version(), self.store.group_devices(), self.store.group_level());
        }
        for &id in &ids {
            let Some(mut status) = self.status_for(id) else {
                // Nothing to say on it now: no change waits either, or its time, once past, would hold the loop awake.
                if let Some(sent) = self.routes.sent.get_mut(&id) {
                    sent.due = None;
                }
                continue;
            };
            let send = match self.routes.sent.get_mut(&id) {
                None => true,
                Some(sent) if !sent.facts.same_facts(&status) => *sent.due.get_or_insert(now + COALESCE) <= now,
                Some(sent) => {
                    // Back to what was sent before the change was due (a lane that came and went): nothing waits.
                    sent.due = None;
                    !status.measured.is_empty()
                        && status.measured != sent.facts.measured
                        && now.duration_since(sent.at) >= MEASURED_EVERY
                }
            };
            if !send {
                continue;
            }
            self.routes.seq = self.routes.seq.wrapping_add(1);
            status.seq = self.routes.seq;
            let Ok(bytes) = status.encode() else { continue };
            let sent = self.sessions.map.get_mut(&id).is_some_and(|s| s.channel.send_status(bytes, monotonic_now()));
            if sent {
                self.routes.sent.insert(id, Sent { facts: status, at: now, due: None });
                self.routes.events += 1;
                self.flush_writes(id);
            } else if let Some(sent) = self.routes.sent.get_mut(&id) {
                // Tried again after another wait, not on every pass of the loop.
                sent.due = Some(now + COALESCE);
            }
        }
        // A change due on a session that no longer carries STATUS (superseded, closing) is never sent: its time,
        // once past, would hold the loop awake.
        for (id, sent) in self.routes.sent.iter_mut() {
            if !ids.contains(id) {
                sent.due = None;
            }
        }
    }
}
