//! The inputs one pair's plan is evaluated on (ADR 0027 § 2, Inputs): both STATUS, fresh sightings, the session
//! carrying the pair and its lanes with their measured rates, each route's tries, the host, the work between the two.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use szfriends_core::routes::{Live, PlannerInput, TryState, Work};
use szfriends_core::store::{unix_now, Person, Relation};
use szfriends_core::wire::status::{flag, Status};
use szfriends_core::wire::RouteMethod;

use super::{own_device, Track};
use crate::service::State;

/// The routes a pair's tries are kept for.
const TRIED: [RouteMethod; 4] =
    [RouteMethod::Lan, RouteMethod::PeerToPeerWifi, RouteMethod::Internet, RouteMethod::Bluetooth];

/// The flags whose change is a change of a route's inputs (not power, screen or charging).
const ROUTE_FLAGS: u32 = flag::WIFI
    | flag::ETHERNET
    | flag::INTERNET
    | flag::BT_ON
    | flag::BT_ADV
    | flag::BT_SCAN
    | flag::CELLULAR
    | flag::DIRECT_WIFI;

/// Who a pair is, and the session carrying it.
#[derive(Debug)]
pub(crate) struct Context {
    pub own: bool,
    /// The device online reaches: the carrying session's, else the person's.
    pub device: Option<[u8; 32]>,
    pub head: Option<u64>,
    pub person: Option<Person>,
}

/// A fingerprint of what a route's try depends on: both STATUS' route facts, the sightings, the network.
pub(crate) fn fingerprint(input: &PlannerInput, network_generation: u64) -> u64 {
    let facts = |s: &Status| (s.flags & ROUTE_FLAGS, s.vpn, s.wifi, s.lan, s.lan6);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    facts(&input.local).hash(&mut hasher);
    input.peer.as_ref().map(facts).hash(&mut hasher);
    let mut sightings: Vec<u8> = input.sightings.iter().map(|r| *r as u8).collect();
    sightings.sort_unstable();
    sightings.hash(&mut hasher);
    network_generation.hash(&mut hasher);
    hasher.finish()
}

impl State {
    pub(crate) fn pair_context(&self, key: &str) -> Option<Context> {
        let open =
            |id: &u64| self.sessions.map.get(id).is_some_and(|s| s.channel.is_established() && !s.channel.is_closed());
        if let Some(device) = own_device(key) {
            let head = self.own_device_live_link(&device).filter(open);
            return Some(Context { own: true, device: Some(device), head, person: None });
        }
        let person =
            self.store.person_with_conversation(key).ok().flatten().filter(|p| p.relation == Relation::Friend)?;
        let head = self.sessions.live_for(key);
        let remote = head.and_then(|id| self.sessions.map.get(&id)).and_then(|s| s.channel.remote_identity().copied());
        Some(Context { own: false, device: remote.or(person.identity_key), head, person: Some(person) })
    }

    /// Every session of the pair: the one carrying it, its lanes, and (a friend's) those standing by.
    pub(super) fn pair_sessions(&self, key: &str, context: &Context) -> Vec<u64> {
        let mut ids: Vec<u64> = context.head.into_iter().collect();
        if let Some(group) = context.head.and_then(|h| self.sessions.groups.by_head.get(&h)) {
            ids.extend(group.lanes.live().map(|(lane, ..)| lane).filter(|lane| Some(*lane) != context.head));
        }
        if !context.own {
            ids.extend(self.sessions.open_for(key).into_iter().filter(|id| Some(*id) != context.head));
        }
        ids
    }

    pub(super) fn pair_work(&self, key: &str, context: &Context) -> Work {
        let ids = self.pair_sessions(key, context);
        let moving = ids.iter().any(|id| {
            self.sessions.map.get(id).is_some_and(|s| {
                !s.senders.is_empty()
                    || !s.receivers.is_empty()
                    || !s.block_senders.is_empty()
                    || !s.block_receivers.is_empty()
            })
        }) || self.pulls.holder_heads().iter().any(|(head, _)| ids.contains(head))
            || self.again.serving.keys().any(|(on, _)| ids.contains(on))
            || context.person.as_ref().is_some_and(|person| {
                self.has_deliverable(person)
                    || !self.store.unfinished_incoming_transfers(key).unwrap_or_default().is_empty()
            });
        if moving {
            return Work::Moving;
        }
        let open = self.clients.values().any(|client| {
            client.subscriptions.values().any(|s| {
                s.view == crate::service::views::ViewKind::Conversation && s.conversation_id.as_deref() == Some(key)
            })
        });
        if open {
            Work::Open
        } else {
            Work::Idle
        }
    }

    /// The session whose peer STATUS the pair uses: the carrying one, else another of the pair's with one.
    pub(super) fn status_session(&self, key: &str, context: &Context) -> Option<u64> {
        self.pair_sessions(key, context).into_iter().find(|id| self.routes.received.contains_key(id))
    }

    pub(crate) fn planner_input(&self, key: &str, context: &Context, work: Work, now: Instant) -> PlannerInput {
        let status_session = self.status_session(key, context);
        let peer = status_session.and_then(|id| self.routes.received.get(&id).cloned());
        let mut local = self.routes.local.clone();
        let hash = status_session.and_then(|id| self.sessions.map.get(&id)).and_then(|s| s.channel.handshake_hash());
        if let Some(h) = hash {
            (local.wifi, local.lan, local.lan6) = self.routes.network.hashed(h);
        }
        let mut sightings = Vec::new();
        let candidates = self.nearby.merger.candidates().iter().filter(|c| c.conversation_id.as_deref() == Some(key));
        for sighting in candidates.flat_map(|c| c.sightings.iter()) {
            let route = sighting.route;
            let nearby = matches!(route, RouteMethod::Lan | RouteMethod::PeerToPeerWifi | RouteMethod::Bluetooth);
            if nearby && !sightings.contains(&route) {
                sightings.push(route);
            }
        }
        // A LAN sighting of a peer on no network (or from this device on none) is stale: not a candidate.
        if (super::off_lan(&local) || peer.as_ref().is_some_and(super::off_lan))
            && sightings.contains(&RouteMethod::Lan)
        {
            sightings.retain(|r| *r != RouteMethod::Lan);
        }
        let pair = self.routes.pairs.get(key);
        let mbit = |route: RouteMethod| pair.and_then(|p| p.rate.mbit.get(&(route as u8)).copied());
        let mut live = Live::default();
        if let Some(session) = context.head.and_then(|id| self.sessions.map.get(&id)) {
            let route = session.meta.race_route(&session.channel);
            live.route = Some(route);
            live.mbit = mbit(route);
        }
        live.through_our_vpn = context.head.and_then(|id| self.path_through_our_vpn(id));
        let group = context.head.and_then(|h| self.sessions.groups.by_head.get(&h));
        if let Some(group) = group {
            for (lane, _, route) in group.lanes.live() {
                if Some(lane) != context.head {
                    live.lanes.push((route, mbit(route)));
                }
            }
        }
        let now_ms = self.routes.ms(now);
        let bluetooth_lane_ended_ms = group
            .filter(|g| !g.lanes.has_route(RouteMethod::Bluetooth))
            .and_then(|g| g.dialed.get(&RouteMethod::Bluetooth))
            .map(|at| now_ms - ((unix_now() - at).max(0.0) * 1000.0) as i64);
        PlannerInput {
            now_ms,
            local,
            peer,
            sightings,
            work,
            live,
            tries: BTreeMap::new(),
            host: self.online.as_ref().is_some_and(|o| o.is_available()),
            bluetooth_lane_ended_ms,
            lane_wanted: false,
            mobile_data_off: self.mobile_data_off(),
        }
    }

    /// A dial for the pair on `route` runs (staggered, or waiting for its stream); lanes aside.
    fn nearby_dialing(&self, key: &str, route: RouteMethod) -> bool {
        let staged = self.nearby.staged.iter().map(|(_, plan)| plan);
        staged
            .chain(self.nearby.dials.values())
            .any(|plan| plan.lane.is_none() && plan.route == route && plan.conversation.as_deref() == Some(key))
    }

    /// Each route's try state from what runs now: a try that stopped running ended now, and failed unless its
    /// route carries the pair.
    pub(super) fn update_tracks(
        &mut self,
        key: &str,
        context: &Context,
        input: &PlannerInput,
        fingerprint: u64,
        now: Instant,
    ) {
        let now_ms = self.routes.ms(now);
        let running: Vec<(RouteMethod, bool)> = TRIED
            .iter()
            .map(|&route| {
                let real = match route {
                    RouteMethod::Internet => {
                        context.device.is_some_and(|d| self.routes.online_trying.get(&d).copied().unwrap_or(false))
                    }
                    _ => self.nearby_dialing(key, route),
                };
                (route, real)
            })
            .collect();
        // Going around this side's VPN works while any session's direct Internet path runs there now.
        let direct_now = self.sessions.map.values().any(|s| {
            s.channel.is_established() && !s.channel.is_closed() && s.channel.initiator_route() == RouteMethod::Internet
        });
        let Some(pair) = self.routes.pairs.get_mut(key) else { return };
        let mut bluetooth_ended = None;
        for (route, real) in running {
            let track = pair.tracks.entry(route as u8).or_default();
            let trying = real || track.pending_until.is_some_and(|until| until > now);
            if trying && !track.trying {
                track.relayed_at_start = input.live.route == Some(RouteMethod::Relay);
            }
            track.ran |= real;
            if track.trying && !trying {
                track.ended_ms = Some(now_ms);
                // Worked when the route carries now: the session's, or a lane's or member's of its group.
                let failed = input.live.route != Some(route) && !input.live.lanes.iter().any(|(r, _)| *r == route);
                track.failures = if failed { track.failures + 1 } else { 0 };
                // Rule 6: a direct Internet try kept around this side's VPN that did not connect, or did. A failure
                // counts against going around only when the direct path is what failed: the relay carried the device
                // when the try started and still does (one not reached at all may be off; one on the LAN may not do
                // the Internet route at all; a try that ended as the relay connected gave the direct path no time),
                // and no other device's direct path works around the VPN right now.
                // A try nothing took up (this side answers and the other side tries) says nothing about the path.
                let relayed = track.relayed_at_start && input.live.route == Some(RouteMethod::Relay);
                let ran = std::mem::take(&mut track.ran);
                if route == RouteMethod::Internet && (!failed || (ran && relayed && !direct_now)) {
                    crate::nearby::around::note_around_try(!failed);
                }
                if route == RouteMethod::Bluetooth {
                    bluetooth_ended = Some(failed);
                }
                track.inputs_at_end = fingerprint;
                track.pending_until = None;
            }
            track.trying = trying;
        }
        match bluetooth_ended {
            Some(true) => self.bluetooth_failed(key, now),
            Some(false) => self.bluetooth_worked(key),
            None => {}
        }
    }

    /// The tries as the planner reads them: a route never tried is absent; the Internet's with the direct QUIC paths
    /// kept around this side's VPN that failed.
    pub(super) fn planner_tries(&self, key: &str, fingerprint: u64) -> BTreeMap<u8, TryState> {
        let Some(pair) = self.routes.pairs.get(key) else { return BTreeMap::new() };
        pair.tracks
            .iter()
            .filter(|(_, t)| t.trying || t.ended_ms.is_some())
            .map(|(route, t): (&u8, &Track)| {
                let changed = t.ended_ms.is_some() && t.inputs_at_end != fingerprint;
                let state = TryState {
                    trying: t.trying,
                    ended_ms: t.ended_ms,
                    failures: t.failures,
                    changed,
                    around_failures: if *route == RouteMethod::Internet as u8 { around_failures() } else { 0 },
                };
                (*route, state)
            })
            .collect()
    }

    /// What each route carried for the pair's transfers since the last sample, in Mbit/s.
    pub(super) fn sample_rate(&mut self, key: &str, context: &Context, now: Instant) {
        let ids = self.pair_sessions(key, context);
        let mut transfers: Vec<String> = Vec::new();
        for s in ids.iter().filter_map(|id| self.sessions.map.get(id)) {
            transfers.extend(s.senders.keys().cloned());
            transfers.extend(s.receivers.keys().cloned());
            transfers.extend(s.block_senders.keys().cloned());
            transfers.extend(s.block_receivers.iter().cloned());
        }
        transfers.extend(self.again.serving.keys().filter(|(on, _)| ids.contains(on)).map(|(_, t)| t.clone()));
        transfers.sort();
        transfers.dedup();
        let mut totals: std::collections::HashMap<u8, u64> = Default::default();
        {
            let meter = self.meter.borrow();
            for transfer in &transfers {
                for (route, bytes) in meter.route_bytes(transfer) {
                    *totals.entry(route as u8).or_default() += bytes;
                }
            }
        }
        let Some(pair) = self.routes.pairs.get_mut(key) else { return };
        let rate = &mut pair.rate;
        let elapsed = rate.at.map(|at| now.duration_since(at).as_secs_f64());
        if transfers.is_empty() {
            *rate = super::Rate::default();
            return;
        }
        if elapsed.is_some_and(|e| e < 0.4) {
            return;
        }
        if let Some(elapsed) = elapsed {
            for (route, total) in &totals {
                let before = rate.totals.get(route).copied().unwrap_or(*total);
                let mbit = total.saturating_sub(before) as f64 * 8.0 / 1e6 / elapsed;
                let smoothed = rate.mbit.get(route).map_or(mbit, |old| (old + mbit) / 2.0);
                rate.mbit.insert(*route, smoothed);
            }
        }
        rate.totals = totals;
        rate.at = Some(now);
    }
}

/// Tries kept around this side's VPN (direct Internet tries, relay connections) that did not connect since the
/// planner's inputs changed.
fn around_failures() -> u32 {
    crate::nearby::around::around_failures()
}
