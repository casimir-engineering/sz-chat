//! A second session with the same device (links.rs, and own.rs for the person's own devices), where both sides run
//! every route at once (capability bit 11): it joins the group of the one it met (`lanes_members.rs`), and nothing is
//! replaced because it ranks lower.

use super::*;
use crate::service::sessions::Session;

impl State {
    /// Whether a new session `id` and `current`, with the same device, both run every route at once (bit 11).
    pub(in crate::service::nearby) fn all_routes_with(&self, id: u64, current: u64) -> bool {
        let head = self.head_of(current);
        let both = |s: u64| self.sessions.map.get(&s).is_some_and(|s| s.channel.all_routes());
        self.lanes && both(id) && both(head) && self.sessions.groups.by_head.contains_key(&head)
    }

    /// A new session beside `current` with the same device, both running every route at once: a member of its group
    /// (`lanes.rs`). A duplicate on a route the group already has live is settled as the race settles one route: one
    /// side dialed twice, so that initiator closes the newer and the other waits for its CLOSE; or both dialed at once,
    /// so both close the one whose initiator's key is higher (`session_a_wins` at equal rank), and both sides keep the
    /// same one. When that is the older, the newer joins first and the older closes as a member would: the group goes
    /// on, nothing restarts.
    pub(in crate::service::nearby) fn beside(&mut self, id: u64, current: u64) {
        let head = self.head_of(current);
        let route = self.sessions.map.get(&id).map(|s| s.meta.race_route(&s.channel)).unwrap_or(RouteMethod::None);
        let first = self.sessions.groups.by_head.get(&head).and_then(|g| g.lanes.live_on(route, id));
        let Some(first) = first else {
            self.trace_race(id, Some(current), "both stay: it joins the group (every route at once)");
            if !self.join_group(id, head) {
                self.trace_race(id, Some(current), "could not join the group: it stands by");
            }
            return;
        };
        let Some(existing) = self.settles_with(id, head, route, first) else {
            self.trace_race(id, Some(first), "both stay: only a lane that carries files is on this route");
            self.join_group_over(id, head, Some(first));
            return;
        };
        // They dialed a route ours to them already runs on, though they dial only a route their group has no link on:
        // theirs is gone. A TCP link they dropped stays open here behind a VPN's local stack, and while their other
        // links deliver, its silence never ends it (sessions.rs), so every dial of theirs on the route was refused as
        // a repeat and a Mac redialled a phone's LAN every second for hours (2026-12-07 and 08). Ours has said nothing
        // for a while: the new one takes its place, as when two dials cross.
        if self.stale_beside(id, existing) {
            self.trace_race(
                id,
                Some(existing),
                "they dialed again a route ours has heard nothing on: this one replaces it",
            );
            self.join_group_over(id, head, Some(first));
            self.close(existing, CloseReason::Superseded);
            return;
        }
        if self.iroh_beside(id, existing) {
            self.trace_race(id, Some(existing), "iroh beside a data channel: both stay, the data channel closes soon");
            self.join_group_over(id, head, Some(first));
            return;
        }
        match self.race(id, existing) {
            Some(true) => {
                self.trace_race(id, Some(existing), "both dialed this route: the other one closes, this one joins");
                // The newer joins before the older goes, so the group always has the route; the older's end hands its
                // blocks (or, the first session, the conversation) over as any end does (`lane_closed`).
                self.join_group_over(id, head, Some(first));
                self.close(existing, CloseReason::Superseded);
            }
            Some(false) | None if self.refuse_repeated_dial(id, existing) => {}
            Some(false) => {
                self.trace_race(id, Some(existing), "a duplicate on this route: the older one stays, this one closes");
                self.supersede(id);
            }
            None => self.trace_race(id, Some(existing), "a duplicate on this route: waits for the initiator's close"),
        }
    }

    /// Which session of the group a new one on the same route is settled against: `first`, or, where iroh and a data
    /// channel may stand beside each other, the one of its own kind before the other kind. `None` when all are lanes
    /// for files (mobile data opens one): those carry no conversation or call and close by themselves.
    fn settles_with(&self, id: u64, head: u64, route: RouteMethod, first: u64) -> Option<u64> {
        let of = |id: u64| self.sessions.map.get(&id);
        let iroh = |s: &Session| s.meta.transport == Some("iroh");
        let Some(new) = of(id).filter(|s| s.channel.iroh_first()) else { return Some(first) };
        (self.sessions.groups.by_head.get(&head)?.lanes.live())
            .filter(|(lane, _, on)| *lane != id && *on == route)
            .filter_map(|(lane, ..)| Some((lane, of(lane).filter(|s| !for_files(s))?)))
            .min_by_key(|(lane, s)| (iroh(s) != iroh(new), *lane))
            .map(|(lane, _)| lane)
    }

    /// One of the two runs over iroh and the other is a data channel, on the same route, and both sides let iroh take
    /// its place.
    fn iroh_beside(&self, a: u64, b: u64) -> bool {
        let (Some(a), Some(b)) = (self.sessions.map.get(&a), self.sessions.map.get(&b)) else { return false };
        let iroh = |s: &Session| s.meta.transport == Some("iroh");
        let route = |s: &Session| s.meta.race_route(&s.channel);
        [a, b].iter().all(|s| s.channel.iroh_first() && !for_files(s))
            && iroh(a) != iroh(b)
            && route(a) == route(b)
            && matches!(route(a), RouteMethod::Internet | RouteMethod::Relay)
    }

    /// The iroh connection that can take the place of data channel `id` now: up, and by the way it takes at this moment
    /// no worse. Iroh that fell back to the relay does not replace a data channel that is direct.
    fn replaces(&self, id: u64) -> Option<u64> {
        let up = |s: &Session| s.channel.is_established() && !s.channel.is_closed();
        let old = self.sessions.map.get(&id).filter(|s| up(s) && s.channel.iroh_first() && !self.group_call_on(id))?;
        (self.sessions.map.iter())
            .filter(|(&other, s)| s.meta.transport == Some("iroh") && up(s) && self.iroh_beside(id, other))
            .filter(|(&other, s)| {
                s.channel.remote_identity() == old.channel.remote_identity() && self.head_of(other) == self.head_of(id)
            })
            .map(|(&other, s)| (self.line_rank(s).0, other))
            .filter(|(rank, _)| *rank <= self.line_rank(old).0)
            .min()
            .map(|(_, other)| other)
    }

    /// The data channels an iroh connection could have replaced for a moment close, once iroh brought something in that
    /// time: one that went silent replaces nothing. A group's call cannot change its connection, so a data channel that
    /// carries one stays, and the moment begins when that call is over. Only the lower device closes, and the other
    /// hears its CLOSE: each side learns at another moment that a group's call begins or ends, and if both decided, each
    /// could close the other one. An invitation sent before iroh was there has arrived by then, and a later one goes
    /// over iroh.
    pub(in crate::service) fn close_replaced(&mut self) {
        let own = self.identity.public_key();
        let now = szfriends_core::session::monotonic_now();
        let channels: Vec<u64> = (self.sessions.map.iter())
            .filter(|(_, s)| s.meta.transport != Some("iroh") && s.channel.iroh_first())
            .filter(|(_, s)| s.channel.remote_identity().is_some_and(|theirs| own < *theirs))
            .map(|(&id, _)| id)
            .collect();
        for id in channels {
            let by = self.replaces(id).and_then(|other| Some((other, self.sessions.map.get(&other)?)));
            let received = |s: &Session| s.meta.iroh_rx.as_ref().map_or(0, |rx| (rx.0)());
            let was = self.sessions.map.get(&id).and_then(|s| s.meta.replaced);
            let (replaced, close) = match (by, was) {
                (None, _) => (None, false),
                (Some((other, s)), Some((before, since, bytes))) if before == other => (
                    was,
                    now.saturating_sub(since) >= BESIDE && (received(s) > bytes || s.channel.last_heard() > since),
                ),
                (Some((other, s)), _) => (Some((other, now, received(s))), false),
            };
            if let Some(s) = self.sessions.map.get_mut(&id) {
                s.meta.replaced = replaced;
            }
            if close {
                crate::log!("session #{id}: iroh stands beside this data channel, which closes");
                self.close(id, CloseReason::Superseded);
            }
        }
    }

    /// The first session with `device` is closed or closing and its end not handled yet, while others of its group live: one of
    /// those carries from now on, as at that end (`lane_closed`). A new session in between met no first one and became
    /// one itself, beside the group: what was written then went to neither.
    pub(in crate::service::nearby) fn hand_over_closed(&mut self, id: u64, device: &[u8; 32]) {
        let closed: Vec<u64> = (self.sessions.groups.by_head.iter())
            .filter(|(&head, group)| {
                head != id
                    && group.lanes.live().any(|(lane, ..)| {
                        lane != head && self.sessions.map.get(&lane).is_some_and(|s| s.channel.is_established())
                    })
                    && self.sessions.map.get(&head).is_some_and(|s| {
                        !s.channel.is_established() && s.channel.remote_identity() == Some(device)
                    })
            })
            .map(|(&head, _)| head)
            .collect();
        for head in closed {
            // Another that ended with it must not be the one to carry.
            let ended: Vec<u64> = (self.sessions.groups.by_head.get(&head).into_iter())
                .flat_map(|group| group.lanes.live().map(|(lane, ..)| lane))
                .filter(|lane| *lane != head && self.sessions.map.get(lane).is_none_or(|s| !s.channel.is_established()))
                .collect();
            for lane in ended {
                self.lane_closed(lane);
            }
            self.lane_closed(head);
        }
    }

    /// Whether `existing`, our link to them on the route of their new dial `id`, is one they left: they dialed it (we
    /// answer `id`), it has been up a while and has heard nothing from them for as long (crossing dials are seconds
    /// apart).
    fn stale_beside(&self, id: u64, existing: u64) -> bool {
        let answered = self.sessions.map.get(&id).is_some_and(|s| !s.channel.is_initiator());
        let Some(old) = self.sessions.map.get(&existing) else { return false };
        let now = szfriends_core::session::monotonic_now();
        let up_for = old.meta.live_at.map_or(0.0, |at| szfriends_core::store::unix_now() - at);
        self.call_lost_on(existing)
            || answered && self.call_dialed_over(existing)
            || answered
            && up_for >= STALE_SECONDS
            && now.saturating_sub(old.channel.last_heard()).as_secs_f64() >= STALE_SECONDS
    }
}

/// A link that has been up and heard nothing from them this long, when they dial its route again, is one they left.
const STALE_SECONDS: f64 = 10.0;

/// How long iroh could take the data channel's place before that closes.
const BESIDE: std::time::Duration = std::time::Duration::from_secs(2);

/// A lane opened for files, here or there.
fn for_files(s: &Session) -> bool {
    s.meta.purpose == Purpose::Lane || s.channel.presented_lane().is_some()
}
