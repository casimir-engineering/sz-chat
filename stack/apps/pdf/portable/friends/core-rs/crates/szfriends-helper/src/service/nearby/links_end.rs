//! A link that ends (links.rs): what its session had in flight goes back, failures count against the person's backoff,
//! and sessions closed when their people left or at a set time.

use super::*;
use crate::log;

impl State {
    /// A session ended: what it had in flight goes back to Queued; failures count against the person's backoff.
    pub(crate) fn closed(&mut self, id: u64, error: Option<SessionError>) {
        let _ = self.store.flush_progress();
        if let (Some(SessionError::PeerClosed(_)), Some(session)) = (&error, self.sessions.map.get_mut(&id)) {
            // What was asked for on it is forgotten there: whatever goes on instead asks again (`promote_lane`).
            session.meta.peer_left = true;
        }
        self.note_list_refused(id, error.as_ref());
        self.lane_closed(id);
        self.nearby.admission.lock().unwrap_or_else(|e| e.into_inner()).release(id);
        self.nearby.policy.lock().unwrap_or_else(|e| e.into_inner()).strangers.remove(&id);
        self.session_closed_elsewhere(id);
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        let lost = std::mem::take(&mut session.in_flight);
        let _ = self.store.apply_outbox_events(&lost, OutboxEvent::SessionLost);
        if let (true, Some(conversation)) = (session.meta.more_waits, session.conversation.clone()) {
            // What had not gone yet says Connecting until the next session, or no longer than a dial takes.
            self.nearby.connecting.entry(conversation).or_insert(unix_now() + szfriends_core::nearby::limits::CONNECTING_TIMEOUT_SECONDS);
        }
        session.senders.clear();
        session.receivers.clear();
        session.block_senders.clear();
        let receiving: Vec<String> = session.block_receivers.drain().collect();
        self.store.blocks_session_ended(&receiving);
        let meta = session.meta.clone();
        let conversation = session.conversation.clone();
        let (initiator, was_adopted) = (session.channel.is_initiator(), session.meta.adopted);
        session.meta.adopted = false;
        if let Some(key) = &meta.dial_key {
            self.nearby.dialing.remove(key);
        }
        if !meta.probe {
            self.trace_transfers(id);
            self.trace_end(id, &meta, conversation.as_deref(), error.as_ref());
        }
        if meta.purpose == Purpose::Browse {
            let fields = self.nearby.browsed.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            let session = &self.sessions.map[&id];
            let (key, static_key) =
                (session.channel.remote_identity().copied(), session.channel.remote_static().copied());
            match (fields, key, &meta.endpoint) {
                (Some(fields), Some(key), Some((method, endpoint))) => {
                    self.browsed_profile(*method, endpoint, key, static_key, fields);
                }
                (_, _, Some((_, endpoint))) => self.browse_failed(endpoint),
                _ => {}
            }
        }
        if meta.purpose == Purpose::ById && !meta.by_id_answered {
            if let Some(key) = &meta.attempt_key {
                self.by_id_attempt_failed(key);
            }
        }
        if initiator && matches!(meta.purpose, Purpose::Friend | Purpose::OwnDevice) && !meta.live && error.is_some() {
            if let (Some((method, endpoint)), Some(name)) =
                (&meta.endpoint, conversation.as_ref().or(meta.race_name.as_ref()))
            {
                self.nearby.racer.note_failed(endpoint, *method, name, unix_now());
                if let Some(end) = self.nearby.racer.next_backoff_end(unix_now()) {
                    self.schedule_reconsider_after(end - unix_now());
                }
            }
        }
        if matches!(&error, Some(SessionError::PeerClosed(reason)) if *reason == CloseReason::Resting as u8) {
            if let Some(device) = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied()) {
                self.peer_rests(device);
            }
        }
        if let Some(conversation) = &conversation {
            self.known_session_ended(conversation, meta.live_at);
            if !meta.probe
                && !meta.superseded
                && !meta.rule_closed
                && end_counts(error.as_ref())
                && (meta.live || initiator)
            {
                self.note_failure(conversation, meta.live_at);
            }
            if was_adopted {
                // A standby session (the responder's copy of a double dial) takes over at once.
                let standby = self.sessions.map.iter().find(|(other, s)| {
                    **other != id
                        && s.meta.live
                        && !s.meta.superseded
                        && !s.channel.is_closed()
                        && s.conversation.as_deref() == Some(conversation)
                });
                if let Some((other, _)) = standby {
                    let other = *other;
                    self.adopt(other);
                }
            }
            // What it was receiving goes on at once on the session left with the device that offered it: one that
            // stood by beside another of the person's devices (ADR 0016) hands nothing over above, and the rest
            // waited for a new session while a live Bluetooth one sat idle for 53 s (2026-12-05).
            for other in self.sessions.open_for(conversation) {
                if other != id {
                    self.resume_incoming(other, conversation);
                }
            }
            // The friend superseded this session and nothing here replaces it: it kept one with another of our devices.
            // So did they when it never carried the conversation here: a session with another of their devices does
            // (a phone of theirs over Bluetooth), and this one reached a device of theirs that keeps its own with us.
            // Dialing again at once was closed again at once, some twenty times a second.
            // A dial they refused as one too many beside a session they keep with this device (RepeatedDial, "they back
            // off") is the same: our session's adoption had just cleared the failure backoff, so a phone redialled a
            // friend's tablet over Bluetooth every 5 to 10 s for half an hour (2026-12-04), each dial a new link on the
            // radio a Bluetooth copy to the Mac was using.
            let superseded_by_peer = matches!(&error, Some(SessionError::PeerClosed(reason))
                if *reason == CloseReason::Superseded as u8 || *reason == CloseReason::RepeatedDial as u8);
            // A duplicate on a route of the group they keep with this device (every route at once), closed as
            // superseded, is no session kept elsewhere either: the group with this very device goes on. (Refused as a
            // repeated dial still backs off.)
            let duplicate = matches!(&error, Some(SessionError::PeerClosed(reason))
                if *reason == CloseReason::Superseded as u8);
            let device = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
            let same_device = self.sessions.open_for(conversation).into_iter().any(|other| {
                other != id
                    && self.sessions.map.get(&other).and_then(|s| s.channel.remote_identity().copied()) == device
            });
            let replaced =
                (self.sessions.live_for(conversation).is_some() && was_adopted) || (duplicate && same_device);
            if superseded_by_peer && meta.live && !meta.probe && !replaced {
                self.note_session_kept_elsewhere(conversation);
            }
            self.deliver_to(conversation);
        }
        if initiator && meta.purpose == Purpose::OwnDevice && meta.live && !meta.probe {
            if let Some(name) = meta.race_name.as_deref() {
                self.own_device_dial_ended(name, meta.live_at, error.as_ref());
            }
        }
        self.schedule_reconsider();
        self.changed();
    }

    /// Sessions with people who are now blocked, gone, or removed with nothing left to deliver, end; and at once, with
    /// everything beside them, those with a device its owner removed: it may be the one that carries the conversation,
    /// and nothing more goes to it.
    pub(crate) fn close_links_people_left(&mut self) {
        let conn = self.store.connection();
        let removed = |s: &crate::service::sessions::Session| {
            let device = s.channel.remote_identity().filter(|_| !s.channel.is_closed());
            device.is_some_and(|d| {
                szfriends_core::store::devices::is_revoked_device(conn, d).unwrap_or(false)
                    && !self.is_own_removed_device(d) // told so first (removed.rs)
            })
        };
        let removed: Vec<u64> = self.sessions.map.iter().filter(|(_, s)| removed(s)).map(|(id, _)| *id).collect();
        for id in removed {
            log!("closed a session with a device its owner removed");
            if let Some(s) = self.sessions.map.get_mut(&id) {
                s.meta.superseded = true; // nothing chooses it any more
            }
            self.close(id, CloseReason::Normal);
        }
        let links: Vec<(u64, String)> =
            self.sessions.map.iter().filter_map(|(id, s)| Some((*id, s.conversation.clone()?))).collect();
        for (id, conversation) in links {
            let person = self.store.person_with_conversation(&conversation).ok().flatten();
            let done = match &person {
                None => true,
                Some(p) if p.relation == Relation::Blocked => true,
                Some(p) if p.relation == Relation::Removed => {
                    let waiting = self.store.pending_outbox(&conversation).unwrap_or_default();
                    let in_flight = self.sessions.map.get(&id).is_some_and(|s| !s.in_flight.is_empty());
                    !waiting.iter().any(|e| crate::service::sessions::deliverable(e, p)) && !in_flight
                }
                _ => false,
            };
            if done {
                self.close(id, CloseReason::Normal);
            }
        }
    }

    /// Closes the session at a later time unless it closed meanwhile.
    pub(crate) fn close_after(&mut self, id: u64, seconds: f64) {
        if let Some(s) = self.sessions.map.get_mut(&id) {
            let at = unix_now() + seconds;
            s.meta.close_at = Some(s.meta.close_at.map_or(at, |due| due.min(at)));
        }
    }
}
