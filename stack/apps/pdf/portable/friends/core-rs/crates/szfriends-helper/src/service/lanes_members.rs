//! A group that outlives its first session (`lanes.rs`): who carries the conversation (or, with another of the
//! person's own devices, the sync) when the first session ends, and members (every route at once: capability bit 11
//! on both sides): a session of its own with the same device that came up beside the group's first session joins it
//! instead of racing it, a friend's or one of the person's own devices alike. And which routes a group runs on, so
//! every route with no link of the group opens beside it and none in its place.

use super::*;

impl State {
    /// The first session's route went (cut, silent, its network removed) while lanes or members live (ADR 0018 § 6:
    /// the group goes on with the rest): the live one with the lowest index ([`LaneGroup::first`], the same on both
    /// sides) carries the conversation from now on, with its files by blocks, the schedule and the ACKs they await; the
    /// dead session's blocks go back to the scheduler at once, and what was written on it and not acknowledged goes
    /// again. Transfers go on where they are. `false` when nothing is live, and the group ends.
    pub(super) fn promote_lane(&mut self, id: u64) -> bool {
        let Some(mut group) = self.sessions.groups.by_head.remove(&id) else { return false };
        let own = group.device.is_some();
        if group.lanes.lane_down(id) {
            self.sessions.groups.by_head.insert(id, group);
            return false;
        }
        let head = group.lanes.first();
        let Some(old) = self.sessions.map.get_mut(&id) else { return false };
        let conversation = old.conversation.take();
        let adopted = std::mem::take(&mut old.meta.adopted);
        let mut other_acks = std::mem::take(&mut old.other_acks);
        other_acks.extend(old.expecting.keys().chain(old.senders.keys()).cloned());
        other_acks.extend(old.thumbnails_sent.iter().cloned());
        let carried = (
            std::mem::take(&mut old.block_senders),
            std::mem::take(&mut old.block_receivers),
            std::mem::take(&mut old.expecting),
            std::mem::take(&mut old.senders),
            std::mem::take(&mut old.receivers),
        );
        let peer_left = old.meta.peer_left;
        let lost = std::mem::take(&mut old.in_flight);
        let _ = self.store.apply_outbox_events(&lost, szfriends_core::store::OutboxEvent::SessionLost);
        let Some(new) = self.sessions.map.get_mut(&head) else { return false };
        if let (true, Some(h)) = (group.lanes.is_member(head), new.channel.handshake_hash().copied()) {
            group.lanes.led_by_member(new.channel.is_initiator(), |i| lane_token(&h, i));
        }
        new.conversation = conversation.clone();
        new.meta.adopted = adopted;
        new.other_acks.extend(other_acks);
        (new.block_senders, new.block_receivers, new.expecting, new.senders, new.receivers) = carried;
        for send in new.block_senders.values_mut() {
            send.lanes.remove(&id);
        }
        for outgoing in new.senders.values_mut() {
            outgoing.done_in_doubt = outgoing.done_sent;
        }
        self.sessions.groups.head_of.remove(&head);
        // This group's lanes only: `head_of` holds every group's.
        for first in self.sessions.groups.head_of.values_mut().filter(|first| **first == id) {
            *first = head;
        }
        self.sessions.groups.by_head.insert(head, group);
        if let Some(schedule) = self.sessions.groups.schedules.remove(&id) {
            self.sessions.groups.schedules.insert(head, schedule);
        }
        // Before its blocks go back, so that a first one goes where the leaves went.
        self.leaves_again(head, id);
        // The dead session's blocks go back to the others now, not at the next pass.
        let now = szfriends_core::session::monotonic_now();
        let events = self.sessions.groups.by_head.get_mut(&head).map(|g| g.lanes.take_events()).unwrap_or_default();
        if let Some(schedule) = self.sessions.groups.schedules.get_mut(&head) {
            for event in events {
                schedule.scheduler.lane_event(event, now);
            }
        }
        for (_, first, _) in self.sessions.groups.piece_due.values_mut() {
            if *first == id {
                *first = head;
            }
        }
        self.pulls.head_moved(id, head);
        self.boost_group_moved(id, head);
        self.sessions.groups.late_answered.retain(|(lane, _, _)| *lane != id);
        if own {
            log!("#{id} ended: #{head} carries the sync with our device now, copies continue");
            self.own_sync_moved(id, head);
        } else {
            log!("#{id} ended: #{head} carries the conversation now, transfers continue");
        }
        if let (true, Some(conversation)) = (peer_left, conversation.as_deref()) {
            // The peer left that session (a restart): what we receive is asked for again from where it stands.
            if let Some(new) = self.sessions.map.get_mut(&head) {
                new.receivers.clear();
                let receiving: Vec<String> = new.block_receivers.drain().collect();
                self.store.blocks_session_ended(&receiving);
            }
            self.resume_incoming(head, conversation);
        }
        if conversation.is_some() {
            self.deliver_pending(head);
        }
        self.changed();
        true
    }

    /// A session of its own with the same device as `head`'s group came up beside it (every route at once, both
    /// sides set bit 11): it joins the group as a member and carries no conversation of its own. `false` when it cannot
    /// (no group, a peer that races, or a live link of the group on its route already: the caller settles that one).
    pub(crate) fn join_group(&mut self, id: u64, head: u64) -> bool {
        self.join_group_over(id, head, None)
    }

    /// The same, while `over`, the group's live link on the same route, is about to close (a crossed dial it lost).
    pub(crate) fn join_group_over(&mut self, id: u64, head: u64, over: Option<u64>) -> bool {
        let both = |state: &State, s: u64| state.sessions.map.get(&s).is_some_and(|s| s.channel.all_routes());
        if !self.lanes || !both(self, id) || !both(self, head) {
            return false;
        }
        let Some(session) = self.sessions.map.get(&id) else { return false };
        let route = session.meta.race_route(&session.channel);
        let hash = session.channel.handshake_hash().copied();
        let Some(group) = self.sessions.groups.by_head.get_mut(&head) else { return false };
        if group.lanes.live_on(route, id).is_some_and(|l| Some(l) != over) {
            return false;
        }
        // The peer's group may have this session as its first (crossed dials): its lanes carry this one's tokens.
        let tokens = hash.map(|h| move |i| lane_token(&h, i));
        let Some(index) = group.lanes.join_with_tokens(id, route, tokens) else { return false };
        self.sessions.groups.head_of.insert(id, head);
        if let Some(s) = self.sessions.map.get_mut(&id) {
            // Its frames are the first session's; the conversation (or the sync), its outbox and its files stay there.
            s.conversation = None;
            s.meta.adopted = false;
        }
        if self.sessions.map.get(&head).is_some_and(|s| s.meta.group_upgrade) {
            self.queue_group_link(head);
        }
        log!("session #{id} joins #{head}'s group as {route} (index {index})");
        self.retry_on_new_path(head);
        self.changed();
        true
    }

    /// PROFILE came on member `id` of `head`'s group: a side sends it once on each session it adopts, so the peer
    /// carries the conversation on that one, a first session of its own: its own first session ended there before
    /// this side noticed, and with it what it was sending us by blocks. What this side receives by blocks is asked for
    /// again, from where it stands, on that member (the first session here may be the dead one); nothing else changes,
    /// and the transfers stay where they are. Lanes (with a token) and members the peer did not adopt never bring it.
    pub(crate) fn member_profile(&mut self, head: u64, id: u64) {
        let lane = self.sessions.map.get(&id).is_none_or(|s| {
            s.meta.purpose == Purpose::Lane || s.channel.presented_lane().is_some() || s.conversation.is_some()
        });
        if lane || head == id || !self.sessions.groups.by_head.contains_key(&head) {
            return;
        }
        let Some(conversation) = self.sessions.map.get(&head).and_then(|s| s.conversation.clone()) else { return };
        let receiving: Vec<String> =
            self.sessions.map.get_mut(&head).map(|s| s.block_receivers.drain().collect()).unwrap_or_default();
        if receiving.is_empty() {
            return;
        }
        log!("session #{id}: they carry #{head}'s conversation on it; what we receive by blocks is asked for again");
        self.store.blocks_session_ended(&receiving);
        for record in self.store.unfinished_incoming_transfers(&conversation).unwrap_or_default() {
            if receiving.contains(&record.transfer_id) && !self.resume_blocks_via(head, id, &record) {
                // Not by blocks any more: the session resumes it as any new one would.
                self.resume_incoming(head, &conversation);
            }
        }
    }

    /// Whether the session carrying a device (`head`, or any of its group; a friend's or another of the person's own)
    /// runs every route at once: bit 11 on both sides, and a group to join. Then every route with no link of the group is opened beside it, none in its place.
    pub(crate) fn runs_all_routes(&self, id: u64) -> bool {
        let head = self.head_of(id);
        self.lanes
            && self.sessions.groups.by_head.contains_key(&head)
            && self.sessions.map.get(&head).is_some_and(|s| s.channel.all_routes())
    }

    /// Whether the group of session `id` has a link on `route`, live or being dialed (the first session included).
    pub(crate) fn group_has_route(&self, id: u64, route: RouteMethod) -> bool {
        let head = self.head_of(id);
        let first = self.sessions.map.get(&head).is_some_and(|s| s.meta.race_route(&s.channel) == route);
        first || self.sessions.groups.by_head.get(&head).is_some_and(|g| g.lanes.has_route(route))
    }
}
