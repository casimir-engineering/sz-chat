//! Lanes in the Rust helper (ADR 0018 § 6): more sessions with a friend's device, bound to the first by its handshake
//! hash, so a file goes over the local network, direct Wi-Fi and Bluetooth at once. A first session that negotiated
//! fast transfers forms a group when it is adopted; while it sends files by blocks, a scheduler (WP2,
//! `transfer::scheduler`) hears the group's lanes, the WANTs, HAVEs, writes and bytes heard, gives each block to a
//! lane and asks for lanes, which this side dials on the friend's routes; the other side admits a lane whose token names a free index of the group, or closes it with CLOSE
//! `LaneRefused`. Lanes never race, never carry a conversation of their own and never count against the person's
//! backoff: every frame on a lane is handled as if it came on the group's first session. `blocks.rs` spreads whole
//! blocks over the group's live lanes.
//!
//! Every route at once (the owner's rule, capability bit 11 on both sides): a session of its own with the same device
//! that comes up beside the first (a crossed dial, the Internet's beside a nearby one, a phone's Bluetooth dial) joins
//! the group as a member instead of racing it (`join_group`): it carries no conversation of its own, its frames are the
//! first session's, and the scheduler stripes blocks over it like any lane. Nothing is closed because another route is
//! faster. When the first session ends (its link dead, its network gone), the group goes on: the live lane or member
//! with the lowest index carries the conversation, the files moving by blocks, the ACKs awaited and what was queued
//! (`promote_lane`); the dead session's blocks go back to the others at once, and nothing starts again. Both sides
//! pick the same one: a token lane's index is its token's, a member's is 16 + its route's rank (`LaneGroup::join`).
//!
//! Lanes the scheduler asks for open one per route the friend's device is seen on, never the relay (the scheduler's
//! rules: every live route carries at once, each by its rate, so Bluetooth is asked for beside any lane while a file
//! moves; direct Wi-Fi only where it keeps the device on its network). A lane stays until it is dead (the scheduler
//! closes one silent 10 s) or its session ends. Another lane on the same route is never opened here: the helper
//! decrypts on one thread, so it would add no core, and nothing reports `cpu_bound`.
//!
//! The sync session with another of the person's own devices forms a group too (`own_lanes.rs`): every route at once,
//! it takes members and outlives its first session as a friend's does, and the next link carries the sync; with a
//! peer that races, its lanes (Bluetooth only, dialed by either side for a copy) end with the sync session.

use std::collections::HashMap;

use szfriends_core::nearby::Method;
use szfriends_core::session::lanes::{LaneEvent, LaneGroup, LaneId};
use szfriends_core::store::unix_now;
use szfriends_core::transfer::copies::lane_token;
use szfriends_core::transfer::scheduler::{Config, Scheduler, TransferKey};
use szfriends_core::wire::{CloseReason, RouteMethod};

use super::nearby::{DialPlan, Purpose};
use super::State;
use crate::log;

/// How long after a route's lane failed or closed it is dialed again while still wanted (ADR 0027 rule 4): 2 s for
/// Bluetooth, whose link setup holds the radio, 1 s for the others.
pub(crate) fn redial_seconds(route: RouteMethod) -> f64 {
    if route == RouteMethod::Bluetooth {
        2.0
    } else {
        1.0
    }
}

/// A first session that heard nothing this long while a file moves is on its way out (ADR 0027 rule 5): a fast route
/// hears parts, HAVEs or a PING every second, so half a second of silence is a route gone, or going. No lane is dialed
/// beside it (the peer may have ended it already and would refuse the lane's token), and a session the peer dials
/// meanwhile joins its group (or, with a peer that races, wins the race against it: `nearby/links.rs`).
pub(crate) const QUIET: std::time::Duration = std::time::Duration::from_millis(500);

/// One group's scheduler (or the first session's alone), and the transfers it knows by key.
pub struct Schedule {
    pub scheduler: Scheduler,
    keys: HashMap<String, TransferKey>,
    next: TransferKey,
}

impl Schedule {
    /// The key a transfer is known by (given the first time it is asked for).
    pub fn key(&mut self, transfer: &str) -> TransferKey {
        if let Some(key) = self.keys.get(transfer) {
            return *key;
        }
        self.next += 1;
        self.keys.insert(transfer.to_owned(), self.next);
        self.next
    }

    pub fn name(&self, key: TransferKey) -> Option<String> {
        self.keys.iter().find(|(_, k)| **k == key).map(|(name, _)| name.clone())
    }

    /// Transfers that ended (acknowledged, cancelled, failed) leave the scheduler.
    pub fn retain(&mut self, live: &[String]) {
        let gone: Vec<String> = self.keys.keys().filter(|k| !live.contains(k)).cloned().collect();
        for name in gone {
            if let Some(key) = self.keys.remove(&name) {
                self.scheduler.remove_transfer(key);
            }
        }
    }
}

/// One group: the core's bookkeeping, and when each route was last dialed.
pub struct Group {
    pub lanes: LaneGroup,
    pub(crate) dialed: HashMap<RouteMethod, f64>,
    /// A group with another of the person's own devices (`own_lanes.rs`): that device's key.
    pub device: Option<[u8; 32]>,
    /// Own-device groups: when a pull or a serve last used each lane this side dialed.
    pub(crate) used_at: HashMap<u64, std::time::Instant>,
    /// A friend's group: the lanes this side dialed for a pull (`own_lanes.rs` closes them once unused).
    pub(crate) copy_lanes: std::collections::HashSet<u64>,
}

#[derive(Default)]
pub struct Groups {
    /// By the first session's id.
    pub by_head: HashMap<u64, Group>,
    /// The scheduler of each first session sending files by blocks.
    pub schedules: HashMap<u64, Schedule>,
    /// Receiving: bytes of parts since the last HAVE naming pieces, by transfer (§ 3).
    pub piece_bytes: HashMap<String, usize>,
    /// Receiving: pieces not yet reported go by this time anyway (the group's first session and the lane they came
    /// on): re-sent pieces after a cut may never add up to 256 KiB (WP4's third stall).
    pub piece_due: HashMap<String, (std::time::Instant, u64, u64)>,
    /// Receiving: (lane, transfer, block) whose late part was answered with a HAVE (§ 3: once per block per lane).
    pub late_answered: std::collections::HashSet<(u64, String, u32)>,
    /// Each lane's first session (dialing lanes under a provisional id until their session exists).
    pub head_of: HashMap<u64, u64>,
    next_provisional: u64,
    /// When `own_lanes.rs` last looked at the own-device groups.
    pub(crate) own_checked: Option<std::time::Instant>,
}

impl Groups {
    pub(crate) fn provisional(&mut self) -> u64 {
        self.next_provisional += 1;
        u64::MAX - self.next_provisional
    }

    /// The route of one of a first session's lanes (the first session's own when it has no group).
    pub fn route_of(&self, head: u64, lane: u64) -> Option<RouteMethod> {
        self.by_head.get(&head).and_then(|g| g.lanes.route_of(lane))
    }

    /// The lanes to spread parts over: the group's live ones, or the session alone.
    pub fn live_lanes(&self, head: u64, route: RouteMethod) -> Vec<(LaneId, RouteMethod)> {
        match self.by_head.get(&head) {
            Some(group) => group.lanes.live().map(|(id, _, route)| (id, route)).collect(),
            None => vec![(head, route)],
        }
    }
}

/// Parts of a block cut for this route's lane: 4 KiB on Bluetooth, so a message queued behind file data there waits
/// for 45 ms of the radio at most per part (a piece, 16 KiB, is four of them, and its HAVE paces the link).
pub fn part_bytes(route: RouteMethod) -> usize {
    if route == RouteMethod::Bluetooth {
        4 * 1024
    } else {
        szfriends_core::session::chunk_bytes_for_route(route)
    }
}

fn method_for(route: RouteMethod) -> Option<Method> {
    match route {
        RouteMethod::Lan | RouteMethod::PeerToPeerWifi => Some(Method::Network),
        RouteMethod::Bluetooth => Some(Method::Bluetooth),
        _ => None,
    }
}

impl State {
    /// A session's group head: itself unless it is a lane.
    pub(crate) fn head_of(&self, id: u64) -> u64 {
        self.sessions.groups.head_of.get(&id).copied().unwrap_or(id)
    }

    /// A first session just adopted, or standing by with another of the person's computers: a group, when it
    /// negotiated fast transfers.
    pub(crate) fn form_group(&mut self, id: u64) {
        self.form_group_with(id, None);
    }

    /// The same for a friend's session, or for the sync session with another of the person's own devices (`device`,
    /// `own_lanes.rs`), whose lanes either side may open.
    pub(crate) fn form_group_with(&mut self, id: u64, device: Option<[u8; 32]>) {
        if !self.lanes || self.sessions.groups.by_head.contains_key(&id) {
            return;
        }
        let Some(session) = self.sessions.map.get(&id) else { return };
        let channel = &session.channel;
        let (Some(h), Some(identity)) = (channel.handshake_hash().copied(), channel.remote_identity().copied()) else {
            return;
        };
        if !channel.fast_transfers() || (session.conversation.is_none() && device.is_none()) {
            return;
        }
        let route = session.meta.race_route(channel);
        let mut lanes = LaneGroup::new(id, identity, channel.is_initiator(), route, |i| lane_token(&h, i));
        // Two phones open their Bluetooth lane at the same moment. Each refused the other's for its own on the way, so
        // neither stood, and with links that take seconds to open it went on so (2026-12-27). Now both are taken and
        // the one of `crossed_lane` closes.
        lanes.admit_crossed_lanes();
        let group =
            Group { lanes, dialed: HashMap::new(), device, used_at: HashMap::new(), copy_lanes: Default::default() };
        self.sessions.groups.by_head.insert(id, group);
    }

    /// The first session ended with no live lane or member left, or lost the race (a peer that races): its lanes close.
    pub(crate) fn end_group(&mut self, head: u64) {
        self.boost_group_ended(head);
        self.sessions.groups.schedules.remove(&head);
        let Some(group) = self.sessions.groups.by_head.remove(&head) else { return };
        for lane in group.lanes.lanes_only() {
            self.sessions.groups.head_of.remove(&lane);
            self.close(lane, CloseReason::Normal);
        }
    }

    /// A session went live: `true` when it is a lane, admitted into its group (or refused and closing).
    pub(crate) fn lane_went_live(&mut self, id: u64) -> bool {
        let Some(session) = self.sessions.map.get(&id) else { return false };
        if session.channel.is_initiator() {
            if session.meta.purpose != Purpose::Lane {
                return false;
            }
            let head = self.head_of(id);
            let fast = session.channel.fast_transfers();
            let route = session.meta.race_route(&session.channel);
            // A member came up on a one-lane route (Bluetooth) while this lane was dialed: the older live one stays.
            let taken = |group: &Group| {
                szfriends_core::session::lanes::one_lane_only(route)
                    && (group.lanes.live_on(route, id))
                        .is_some_and(|other| group.device.is_some() || group.lanes.is_own_link(other))
            };
            match self.sessions.groups.by_head.get_mut(&head) {
                Some(group) if fast && !taken(group) => {
                    group.lanes.lane_up(id);
                    self.crossed_lane(head, route);
                }
                Some(_) if fast => {
                    log!("lane #{id} closes: #{head}'s group already has a live {route} link");
                    self.close(id, CloseReason::Normal);
                }
                _ => self.close(id, CloseReason::Normal),
            }
            return true;
        }
        let Some(token) = session.channel.presented_lane().copied() else { return false };
        let (identity, static_key) =
            (session.channel.remote_identity().copied(), session.channel.remote_static().copied());
        let (fast, route) = (session.channel.fast_transfers(), session.channel.initiator_route());
        let head = self.sessions.groups.by_head.iter().find(|(head, group)| {
            Some(*group.lanes.identity()) == identity
                && self.sessions.map.get(head).and_then(|s| s.channel.remote_static().copied()) == static_key
        });
        // An AES-GCM lane only into a group whose first session agreed to them (both set bit 1).
        let aes = session.channel.cipher() == szfriends_core::wire::NoiseCipher::AesGcm;
        let cipher_ok = |head: &u64| !aes || self.sessions.map.get(head).is_some_and(|s| s.channel.aes_lanes());
        let admitted = match head {
            Some((head, _)) if fast && self.lanes && cipher_ok(head) => {
                let head = *head;
                let group = self.sessions.groups.by_head.get_mut(&head).expect("found");
                group.lanes.admit(id, &token, route).map(|index| (head, index))
            }
            _ => Err(szfriends_core::session::lanes::LaneRefusal::Token),
        };
        match admitted {
            Ok((head, _)) => {
                self.sessions.groups.head_of.insert(id, head);
                if let Some(group) = self.sessions.groups.by_head.get_mut(&head) {
                    group.lanes.lane_up(id);
                }
                self.crossed_lane(head, route);
            }
            Err(refusal) => {
                log!("lane refused: {refusal:?}");
                self.close(id, CloseReason::LaneRefused);
            }
        }
        true
    }

    /// Both sides opened a lane on a one-lane route at once and both are live here: the side with the higher identity
    /// key closes its own, so both keep the same one. A peer from before refused ours already, and theirs stands.
    fn crossed_lane(&mut self, head: u64, route: RouteMethod) {
        let Some(group) = self.sessions.groups.by_head.get(&head).filter(|g| g.device.is_none()) else { return };
        let Some((ours, theirs)) = group.lanes.crossed_on(route) else { return };
        if self.identity.public_key() > *group.lanes.identity() {
            log!("lanes #{ours} and #{theirs} on {route} were opened at once: ours closes");
            self.close(ours, CloseReason::Normal);
        }
    }

    /// A session ended: a lane or member leaves its group and its blocks go back to the others; a first session hands
    /// the group to its first live lane or member, and ends it only when none is left.
    pub(crate) fn lane_closed(&mut self, id: u64) {
        if self.sessions.groups.by_head.contains_key(&id) {
            let superseded = self.sessions.map.get(&id).is_none_or(|s| s.meta.superseded);
            // An own-device group with a peer that races ends with its sync session: its lanes carry copies only.
            // Every route at once, it goes on as a friend's does, and the next link carries the sync.
            let own = self.sessions.groups.by_head.get(&id).is_some_and(|g| g.device.is_some());
            if superseded || (own && !self.runs_all_routes(id)) || !self.promote_lane(id) {
                self.end_group(id);
            }
            return;
        }
        let Some(head) = self.sessions.groups.head_of.remove(&id) else { return };
        if let Some(group) = self.sessions.groups.by_head.get_mut(&head) {
            let route = group.lanes.route_of(id);
            group.lanes.lane_down(id);
            group.used_at.remove(&id);
            group.copy_lanes.remove(&id);
            if let Some(route) = route {
                group.dialed.insert(route, unix_now());
            }
        }
        self.lane_lost(head, id);
    }

    /// A lane's dial did not connect.
    pub(crate) fn lane_dial_failed(&mut self, plan: &DialPlan) {
        let Some((head, provisional)) = plan.lane else { return };
        if plan.route == RouteMethod::Lan {
            self.boost_network_dial_failed(head);
        }
        self.sessions.groups.head_of.remove(&provisional);
        if let Some(group) = self.sessions.groups.by_head.get_mut(&head) {
            group.lanes.lane_down(provisional);
            group.copy_lanes.remove(&provisional);
            // The redial gap counts from the failure (ADR 0027 rule 4).
            group.dialed.insert(plan.route, unix_now());
        }
    }

    /// A lane's stream arrived: the provisional id becomes the session's.
    pub(crate) fn lane_dialed(&mut self, plan: &DialPlan, id: u64) {
        let Some((head, provisional)) = plan.lane else { return };
        self.sessions.groups.head_of.remove(&provisional);
        match self.sessions.groups.by_head.get_mut(&head) {
            Some(group) => {
                group.lanes.rename(provisional, id);
                if group.copy_lanes.remove(&provisional) {
                    group.copy_lanes.insert(id);
                }
                self.sessions.groups.head_of.insert(id, head);
            }
            None => self.close(id, CloseReason::Normal),
        }
    }

    /// The scheduler of a first session sending by blocks, made the first time, with what its group did since.
    pub(crate) fn schedule(&mut self, head: u64, route: RouteMethod) -> &mut Schedule {
        let now = szfriends_core::session::monotonic_now();
        let direct_wifi = self.direct_wifi_with(head);
        let groups = &mut self.sessions.groups;
        if !groups.schedules.contains_key(&head) {
            let config = Config {
                phone: cfg!(any(target_os = "android", target_os = "ios")),
                // The owner's rule for this friend (ADR 0022), kept up to date by direct_wifi_tick.
                direct_wifi,
            };
            let mut scheduler = Scheduler::new(config);
            // The lanes live now; what the group reports after this goes to the scheduler as it happens.
            match groups.by_head.get_mut(&head) {
                Some(group) => {
                    group.lanes.take_events();
                    for (lane, index, route) in group.lanes.live() {
                        scheduler.lane_event(LaneEvent::Up { lane, index, route }, now);
                    }
                }
                None => scheduler.lane_event(LaneEvent::Up { lane: head, index: 0, route }, now),
            }
            groups.schedules.insert(head, Schedule { scheduler, keys: HashMap::new(), next: 0 });
        }
        let schedule = groups.schedules.get_mut(&head).expect("made above");
        if let Some(group) = groups.by_head.get_mut(&head) {
            for event in group.lanes.take_events() {
                schedule.scheduler.lane_event(event, now);
            }
        }
        schedule
    }

    /// A write on a session's link completed, or bytes arrived from its peer: the scheduler of its group hears it.
    pub(crate) fn lane_written(&mut self, id: u64, heard: bool) {
        if heard {
            self.pull_bytes_from(id);
        }
        let head = self.head_of(id);
        // A write counts as the lane moving only while it carries parts: a PING's (sent every second while a file
        // moves) would keep a lane whose route went silent looking alive until the session's own 8 or 12 s.
        let carrying = self.sessions.map.get(&id).is_some_and(|s| s.channel.queued_frames().1 > 0)
            || self.sessions.map.get(&head).is_some_and(|s| {
                s.block_senders.values().any(|send| send.lanes.get(&id).is_some_and(|q| !q.is_empty()))
            });
        if !heard && !carrying {
            return;
        }
        let Some(schedule) = self.sessions.groups.schedules.get_mut(&head) else { return };
        let now = szfriends_core::session::monotonic_now();
        if heard {
            schedule.scheduler.heard(id, now);
        } else {
            schedule.scheduler.written(id, now);
        }
    }

    /// The scheduler asked for a lane on `route`: dialed to where the friend's device is seen on it, if anywhere; false
    /// when none was dialed.
    pub(crate) fn open_lane(&mut self, head: u64, route: RouteMethod) -> bool {
        self.open_lane_id(head, route).is_some()
    }

    /// The same, with the id the lane is known by while it is dialed (`lane_dialed` renames it).
    pub(crate) fn open_lane_id(&mut self, head: u64, route: RouteMethod) -> Option<u64> {
        if !self.lanes || matches!(route, RouteMethod::Relay | RouteMethod::Internet | RouteMethod::None) {
            return None; // online lanes are data channels in the peer connection: not built yet
        }
        let session = self.sessions.map.get(&head)?;
        if self.head_quiet(head, QUIET) {
            return None;
        }
        let (Some(conversation), Some(remote_static)) =
            (session.conversation.clone(), session.channel.remote_static().copied())
        else {
            return None;
        };
        if route == RouteMethod::Bluetooth && self.bluetooth_waiting(&conversation) {
            return None;
        }
        let group = self.sessions.groups.by_head.get(&head)?;
        let identity = *group.lanes.identity();
        let now = unix_now();
        if group.dialed.get(&route).is_some_and(|at| now - at < redial_seconds(route)) {
            return None;
        }
        let person = self.store.person_with_conversation(&conversation).ok().flatten()?;
        // The same computer as the first session: a lane to another of the person's computers fails its handshake
        // (the first session's static key is not theirs) and was dialed again at every redial.
        let computer = self.friend_computer_name(&person, &identity);
        let sighting = self
            .nearby
            .merger
            .candidates()
            .iter()
            .filter(|c| c.conversation_id.as_deref() == Some(computer.as_str()))
            .flat_map(|c| c.sightings.iter())
            .find(|s| s.route == route && method_for(route) == Some(s.method))
            .map(|s| (s.endpoint.clone(), s.method));
        let (endpoint, method) = sighting?;
        let provisional = self.sessions.groups.provisional();
        let group = self.sessions.groups.by_head.get_mut(&head).expect("looked up");
        group.dialed.insert(route, now);
        let (_, token) = group.lanes.reserve(provisional, route)?;
        let mut options = self.ik_options(&person, route);
        options.remote_static = Some(remote_static);
        options.expected_identity = Some(identity);
        options.request_token = None;
        options.lane = Some(token);
        // ADR 0018 § 9.2: AES-256-GCM when both first handshakes said hardware AES; ChaChaPoly otherwise.
        if self.sessions.map.get(&head).is_some_and(|s| s.channel.aes_lanes()) {
            options.cipher = szfriends_core::wire::NoiseCipher::AesGcm;
        }
        let plan = DialPlan {
            method,
            endpoint: endpoint.clone(),
            route,
            purpose: Purpose::Lane,
            options,
            conversation: None,
            probe: false,
            request_token: None,
            attempt_key: None,
            dial_key: format!("lane|{head}|{}|{endpoint}", route as u8),
            lane: Some((head, provisional)),
        };
        self.sessions.groups.head_of.insert(provisional, head);
        if !self.dial(plan.clone(), 0.0) {
            self.lane_dial_failed(&plan);
            return None;
        }
        Some(provisional)
    }

    /// Whether session `id` heard nothing for `limit` while a file moves on it.
    pub(crate) fn head_quiet(&self, id: u64, limit: std::time::Duration) -> bool {
        let now = szfriends_core::session::monotonic_now();
        self.sessions.map.get(&id).and_then(|s| s.channel.silent_for(now)).is_some_and(|quiet| quiet >= limit)
    }

    /// Whether a file moves by blocks within this session's group, and whether the peer owes us something: the
    /// liveness a fast session or lane asks of its channel (both sides ping on fast sessions, so watching is safe).
    /// Every route at once, a link a copy runs on is both (`own_lanes.rs`).
    pub(crate) fn block_liveness(&self, id: u64) -> (bool, bool) {
        if self.copy_link_watched(id) {
            return (true, true);
        }
        let head = self.head_of(id);
        let Some(session) = self.sessions.map.get(&head) else { return (false, false) };
        let mut moving = session.block_senders.iter().filter(|(t, _)| self.still_moving(t)).peekable();
        let sending = moving.peek().is_some();
        let receiving = !session.block_receivers.is_empty();
        let owed = moving.any(|(_, s)| !s.serve.all_acknowledged())
            || session.block_receivers.iter().any(|t| !self.store.blocks_all_durable(t));
        (sending || receiving, owed)
    }
}

#[path = "lanes_members.rs"]
mod members;
