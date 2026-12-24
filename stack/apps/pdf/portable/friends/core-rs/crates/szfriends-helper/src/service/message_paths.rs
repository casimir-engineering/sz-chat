//! A conversation's outbox belongs to its head, but a token lane can
//! outrank every other link in a promotion even when it is a quiet radio.
//! Choose an authenticated path independently for each message. Only a
//! durable peer ACK clears the entry. Calls and file transfers are separate.
use super::*;
use std::time::Duration;
use szfriends_core::{nearby::rank, store::OutboxState, wire::Pattern};

/// A message not confirmed within this is sent again, on another path when there is one.
const CONFIRMED: Duration = Duration::from_secs(2);

pub(in crate::service) struct Receipt {
    deadline: Instant,
    paths: Vec<u64>,
}

impl Receipt {
    pub(super) fn new(path: u64) -> Self {
        Self { deadline: Instant::now() + CONFIRMED, paths: vec![path] }
    }
}

impl State {
    /// A message of ours on session `head` was sent twice, nothing confirmed it and nothing else was heard: the other
    /// side may be gone from where this session reaches it (an app a push starts again). A busy link still answers.
    pub(in crate::service) fn unanswered(&self, head: u64) -> bool {
        let now = szfriends_core::session::monotonic_now();
        self.sessions.map.get(&head).is_some_and(|s| {
            s.receipts.values().any(|r| r.paths.len() >= 2) && now.saturating_sub(s.channel.last_heard()) >= CONFIRMED
        })
    }

    /// Another link joined `head`'s group: what waits unconfirmed for a while on the others goes on it now.
    pub(in crate::service) fn retry_on_new_path(&mut self, head: u64) {
        let now = Instant::now();
        let Some(session) = self.sessions.map.get_mut(&head) else { return };
        for receipt in session.receipts.values_mut().filter(|r| r.paths.len() < 3) {
            if receipt.paths.len() == 2 || receipt.deadline <= now + CONFIRMED - Duration::from_millis(500) {
                receipt.deadline = now;
            }
        }
        self.retry_messages();
    }

    /// Only established links to the same verified device. A first-contact
    /// XX head remains valid for private messages, never for group traffic.
    pub(in crate::service) fn message_path(&self, head: u64, group: bool, tried: &[u64]) -> Option<u64> {
        let conversation = self.sessions.map.get(&head)?.conversation.as_deref()?;
        let other = self
            .sessions
            .groups
            .by_head
            .get(&head)
            .into_iter()
            .flat_map(|g| g.lanes.live().map(|(id, _, _)| id))
            .filter(|&id| id != head);
        std::iter::once(head)
            .chain(other)
            .filter_map(|id| {
                let session = self.sessions.map.get(&id)?;
                let channel = &session.channel;
                if session.meta.superseded
                    || !channel.is_established()
                    || channel.is_closed()
                    || (group && !channel.groups())
                    || (id != head
                        && (self.head_of(id) != head
                            || channel.pattern() != Pattern::IK
                            || session.meta.token_admitted
                            || self.carrier_conversation(id) != Some(conversation)))
                {
                    return None;
                }
                let uses = tried.iter().filter(|&&path| path == id).count();
                let route = session.meta.race_route(channel);
                Some((group && !channel.owner_groups(), uses, rank(route), id != head, id))
            })
            .min()
            .map(|(_, _, _, _, id)| id)
    }

    /// No radio write failure is needed. One-way loss can leave a live
    /// session receiving other traffic without a single receipt coming back.
    pub(in crate::service) fn retry_messages(&mut self) {
        let now = Instant::now();
        let due: Vec<_> = self
            .sessions
            .map
            .iter()
            .flat_map(|(&head, s)| {
                s.receipts
                    .iter()
                    .filter_map(move |(wire, receipt)| (receipt.deadline <= now).then(|| (head, wire.clone())))
            })
            .take(16)
            .collect();
        for (head, wire) in due {
            let Some(s) = self.sessions.map.get_mut(&head) else { continue };
            let Some(mut receipt) = s.receipts.remove(&wire) else { continue };
            let Some(token) = s.expecting.get(&wire) else { continue };
            let token = token.strip_prefix("owner:").unwrap_or(token).to_owned();
            if !s.in_flight.contains(&token) || !s.meta.adopted || s.meta.superseded || s.channel.is_closed() {
                continue;
            }
            // Bounded retries, then refresh a stalled session once. A call
            // or an active file transfer owns its link until it finishes.
            let Some(conv) = s.conversation.clone() else { continue };
            let entry = match self.store.outbox_entry(&token) {
                Ok(Some(e)) if e.state == OutboxState::Sending && e.conversation_id == conv => e,
                Ok(_) => {
                    s.in_flight.remove(&token);
                    s.expecting.remove(&wire);
                    continue;
                }
                Err(_) => {
                    receipt.deadline = now + Duration::from_secs(3);
                    s.receipts.insert(wire, receipt);
                    continue;
                }
            };
            if receipt.paths.len() >= 3 {
                if self.calls.using_media() || self.sessions.moving() {
                    receipt.deadline = now + Duration::from_secs(3);
                } else if entry.attempts <= 3 {
                    self.close(head, CloseReason::Expired);
                    continue;
                } else {
                    // Already reconnected once. Do not churn the session.
                    // Wait for a new carrier before another delivery pass.
                    let fresh = self
                        .message_path(head, entry.kind == OutboxKind::Group, &receipt.paths)
                        .is_some_and(|id| !receipt.paths.contains(&id));
                    if fresh {
                        receipt.paths.clear();
                    }
                    receipt.deadline = now + Duration::from_secs(if fresh { 1 } else { 20 });
                }
            } else {
                receipt.deadline = now + Duration::from_secs(2 << receipt.paths.len());
                if let Some(path) = self.retry_message(head, &entry, &wire, &receipt.paths) {
                    receipt.paths.push(path);
                    self.last_known_soon();
                }
            }
            self.sessions.map.get_mut(&head).unwrap().receipts.insert(wire, receipt);
        }
    }

    fn retry_message(&mut self, head: u64, entry: &OutboxEntry, wire: &str, tried: &[u64]) -> Option<u64> {
        let person = self.store.person_with_conversation(&entry.conversation_id).ok()??;
        if person.relation != Relation::Friend || person.key_change_pending {
            return None;
        }
        let path = self.message_path(head, entry.kind == OutboxKind::Group, tried)?;
        let (original, frame) = self.frame_for_entry(path, entry, &person)?;
        if original != wire {
            return None;
        }
        self.store.apply_outbox_event(&entry.entry_id, OutboxEvent::Written).ok()?;
        self.send_on(path, &frame);
        Some(path)
    }
}
