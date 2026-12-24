//! What a session carries for the person (sessions.rs): the outbox delivered when they are reachable, their messages
//! received, and the acknowledgements both ways.

use super::*;
use szfriends_core::store::changes::Change;
use szfriends_core::store::{linked, quotes};

impl State {
    pub fn deliver_pending(&mut self, id: u64) {
        let Some(conversation) = self.conversation_of(id) else { return };
        // Our traffic goes on the session carrying the conversation; one standing by with another of the person's
        // devices carries only the answers to what that device offered (ADR 0016).
        let carrying = self.sessions.live_for(&conversation) == Some(id);
        if !carrying && !self.sessions.open_for(&conversation).contains(&id) {
            return;
        }
        let Some(person) = self.store.person_with_conversation(&conversation).ok().flatten() else { return };
        if carrying {
            // Files asked again of this friend start copying (again.rs).
            self.again_start(id, &conversation);
            // A request accepted on this session: the friend gets our chain now (nearby/chain.rs).
            self.send_chain_to_friend(id);
            // Shared-folder requests that waited for this session go now, not at the next tick (shares.rs).
            self.shares_send_waiting();
        }
        let busy: HashSet<String> = self.sessions.map.values().flat_map(|s| s.in_flight.iter().cloned()).collect();
        let mut pending = self.store.pending_outbox(&conversation).unwrap_or_default();
        if person.callback_token.is_some() {
            // Until our acceptance reaches an Add by ID requester, they know us only by its token and keep nothing else
            // we send: it goes first. A friend who removed us and asked again by ID finds what we wrote meanwhile
            // queued ahead of it (PROTOCOL.md remove_friend).
            szfriends_core::wire::order::sort_by_key(&mut pending, |e| {
                !(is_request_answer(e) && answer_kind(e) == "accept")
            });
        }
        self.note_changes(id);
        let mut needs_group_link = false;
        let mut groups_sent = 0;
        for entry in pending {
            if busy.contains(&entry.entry_id) || !deliverable(&entry, &person) {
                continue;
            }
            let target = match answer_transfer(&entry) {
                Some(transfer) => self.sessions.for_transfer(&conversation, &transfer),
                None => self.sessions.live_for(&conversation),
            };
            if target != Some(id) {
                continue;
            }
            let message = matches!(entry.kind, OutboxKind::Message | OutboxKind::Group | OutboxKind::Change);
            let small = message || entry.kind == OutboxKind::Offer;
            let path = if message {
                let Some(path) = self.message_path(id, entry.kind == OutboxKind::Group, &[]) else {
                    needs_group_link |= entry.kind == OutboxKind::Group;
                    continue;
                };
                path
            } else {
                id
            };
            // Only the relay carries, and direct routes are still tried: these wait for one, in order (ADR 0032).
            if small && self.hold_for_direct(&conversation, id) {
                continue;
            }
            if entry.kind == OutboxKind::Group && groups_sent >= 4 {
                self.queue_group_link(id);
                continue;
            }
            // A request or an answer may be the first they hear of us: our chain goes first (nearby/chain.rs).
            if matches!(entry.kind, OutboxKind::Request | OutboxKind::Answer) {
                self.send_first_contact_chain(id);
            }
            let Some((wire, frame)) = self.frame_for_entry(path, &entry, &person) else { continue };
            // Written is committed before the frame goes, so Cancel never reads a message that left as unsent.
            if self.store.apply_outbox_event(&entry.entry_id, OutboxEvent::Written).is_err() {
                continue;
            }
            if !self.send_on(path, &frame) {
                let _ = self.store.apply_outbox_event(&entry.entry_id, OutboxEvent::SessionLost);
                continue;
            }
            let session = self.sessions.map.get_mut(&id).expect("live");
            session.in_flight.insert(entry.entry_id.clone());
            let owner = entry.kind == OutboxKind::Group && crate::service::groups::owner_frame(&frame);
            if entry.kind == OutboxKind::Group { groups_sent += 1; }
            let token = if owner { format!("owner:{}", entry.entry_id) } else { entry.entry_id.clone() };
            if message {
                session.receipts.insert(wire.clone(), paths::Receipt::new(path));
            }
            session.expecting.insert(wire, token);
            self.changed();
        }
        if needs_group_link {
            self.prepare_group_link(id);
        }
        // Each preview after its offer (thumbnails.rs).
        if carrying {
            self.send_thumbnails(id, &conversation);
        }
    }

    pub(in crate::service) fn frame_for_entry(
        &mut self,
        id: u64,
        entry: &OutboxEntry,
        person: &Person,
    ) -> Option<(String, Frame)> {
        let entry_wire = unhex(&entry.entry_id).filter(|w| w.len() == 16);
        match entry.kind {
            OutboxKind::Message => {
                let item =
                    crate::service::facts::item_row(&self.store, &entry.conversation_id, entry.item_id.as_deref()?)?;
                if item.cancelled {
                    return None;
                }
                let wire = unhex(&item.item_id)?;
                let millis = (item.sent_at * 1000.0).max(0.0) as u64;
                let mut frame = Frame::new(FrameType::Message)
                    .with(tag::ID, wire)
                    .with(tag::SENT_AT, millis.to_be_bytes())
                    .with(tag::TEXT, item.body.unwrap_or_default().into_bytes());
                if let Some(quoted) = quotes::of(self.store.connection(), &item.item_id).and_then(|q| unhex(&q)) {
                    frame = frame.with(tag::QUOTE, quoted);
                }
                Some((item.item_id, frame))
            }
            OutboxKind::Group => {
                if !self.sessions.map.get(&id)?.channel.groups() {
                    return None;
                }
                let frame = self.store.group_frame(entry).ok()?;
                if crate::service::groups::owner_frame(&frame) && !self.sessions.map.get(&id)?.channel.owner_groups() {
                    return None;
                }
                Some((entry.item_id.clone()?, frame))
            }
            OutboxKind::Change => {
                // To a device that does not know the field it would be a message like any other.
                if id != 0 && !self.sessions.map.get(&id)?.channel.changes() {
                    return None;
                }
                let change = self.store.queued_change(entry)?;
                let frame = Frame::new(FrameType::Message)
                    .with(tag::ID, entry_wire?)
                    .with(tag::SENT_AT, (change.at as u64).to_be_bytes())
                    .with(tag::CHANGE, change.head()?)
                    .with(tag::TEXT, change.text.into_bytes());
                Some((entry.entry_id.clone(), frame))
            }
            OutboxKind::Offer => self.offer_frame(entry),
            OutboxKind::Answer => self.answer_frame(id, entry),
            OutboxKind::Request => {
                let millis = (entry.created_at * 1000.0).max(0.0) as u64;
                let frame =
                    Frame::new(FrameType::Request).with(tag::ID, entry_wire?).with(tag::SENT_AT, millis.to_be_bytes());
                Some((entry.entry_id.clone(), frame))
            }
            OutboxKind::PresenceSecret => {
                // Only to someone who is a friend now, and our current secret, so a later rotation is never undone.
                if person.relation != Relation::Friend {
                    let _ = self.store.apply_outbox_event(&entry.entry_id, OutboxEvent::Refused);
                    return None;
                }
                let secret = self.store.own_presence_secret()?;
                let frame = Frame::new(FrameType::PresenceSecret).with(tag::ID, entry_wire?).with(tag::SECRET, secret);
                Some((entry.entry_id.clone(), frame))
            }
        }
    }

    /// A friend's message: committed, then acknowledged; a repeat is acknowledged again and kept once.
    pub(in crate::service) fn message(&mut self, id: u64, frame: &Frame, conversation: &str, wire: String) {
        if frame.get(tag::GROUP).is_some() {
            self.receive_group(id, conversation, frame);
            return;
        }
        if frame.get(tag::CHANGE).is_some() {
            if self.receive_change(conversation, frame) {
                self.send_ack(id, &unhex(&wire).unwrap_or_default());
            }
            return;
        }
        let sent_at = frame.integer(tag::SENT_AT).map_or_else(unix_now, |ms| ms as f64 / 1000.0);
        let item = Item {
            item_id: wire.clone(),
            conversation_id: conversation.to_owned(),
            kind: ItemKind::Message,
            direction: Direction::Incoming,
            text: Some(frame.text(tag::TEXT).unwrap_or_default().to_owned()),
            transfer_id: None,
            sent_at,
            received_at: unix_now(),
            via_assistant: frame.integer(tag::VIA_ASSISTANT) == Some(1),
        };
        if let Some(quoted) = frame.get(tag::QUOTE) {
            let _ = quotes::set(self.store.connection(), &wire, &hex::encode(quoted));
        }
        if let Ok(fresh)=self.store.insert_item(&item) {
            if fresh {self.live_path(id,conversation,&wire);}
            self.send_ack(id, &unhex(&wire).unwrap_or_default());
            self.changed();
        }
    }

    /// Whether this device of a friend takes changes, remembered for when it sleeps.
    fn note_changes(&mut self, id: u64) {
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        if session.meta.changes_noted || !session.channel.changes() {
            return;
        }
        session.meta.changes_noted = true;
        if let Some(device) = session.channel.remote_identity().copied() {
            if linked::note_changes(self.store.connection(), &device).unwrap_or(false) {
                self.changed();
            }
        }
    }

    /// A friend's reaction, edit or taking back. False: not kept, so they send it again.
    pub(in crate::service) fn receive_change(&mut self, conversation: &str, frame: &Frame) -> bool {
        let head = frame.get(tag::CHANGE).unwrap_or_default();
        // One this version cannot read is acknowledged: it will never be able to.
        let Some(change) = Change::read(head, frame.text(tag::TEXT).unwrap_or_default()) else { return true };
        match self.store.changed_by_friend(conversation, &change) {
            Ok(news) => {
                if news {
                    self.notify_revised(conversation, &change);
                    self.changed();
                }
                true
            }
            Err(_) => false,
        }
    }

    pub(in crate::service) fn send_ack(&mut self, id: u64, wire: &[u8]) {
        self.send_on(id, &Frame::new(FrameType::Ack).with(tag::ID, wire.to_vec()));
    }

    /// The ACK for something this session sent. `verified`: it says a file of ours arrived (VERIFIED).
    pub(in crate::service) fn acknowledged(&mut self, id: u64, carrier: u64, conversation: &str, wire: String, verified: bool, owner_ack: bool) {
        use szfriends_core::store::TransferState::{Offered, Sending};
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        if owner_ack != session.expecting.get(&wire).is_some_and(|s| s.starts_with("owner:"))
            || owner_ack && verified {
            return;
        }
        // A preview's ACK after its offer's (they share the id, and come in the order their frames went). It comes
        // before the file's own, also when the offer was accepted so fast that the file is already on its way: taken
        // for the file's, it would call a file delivered that they do not have.
        let offer_waits = session.expecting.get(&wire).is_some_and(|token| !token.starts_with("done:"));
        if !verified && !offer_waits && session.thumbnails_sent.remove(&wire) {
            return self.thumbnail_acknowledged(conversation, &wire);
        }
        let Some(token) = session.expecting.get(&wire).cloned() else {
            // The ACK of a file received by blocks, on a later session than the one that carried its last block; or
            // one their device sends again on a new session for a file of ours it holds, however it came (VERIFIED).
            let record = self.store.transfer(&wire).ok().flatten();
            let ours = record.filter(|r| r.outgoing && r.conversation_id == conversation);
            let settles = ours.is_some_and(|r| match r.state {
                Sending => verified || self.store.sender_tree_path(&wire).exists(),
                Offered => verified,
                _ => false,
            });
            if settles {
                self.transfer_acknowledged(id, &wire, conversation);
            }
            return;
        };
        if let Some(transfer) = token.strip_prefix("done:") {
            session.expecting.remove(&wire);
            self.transfer_acknowledged(id, transfer, conversation);
            return;
        }
        let token=token.strip_prefix("owner:").unwrap_or(&token).to_owned();
        let entry = self.store.outbox_entry(&token).ok().flatten();
        if self.store.apply_outbox_event_from(&token, OutboxEvent::Acknowledged, conversation).is_err() {
            return;
        }
        session.in_flight.remove(&token);
        session.expecting.remove(&wire);
        session.receipts.remove(&wire);
        let Some(entry) = entry else { return };
        if matches!(entry.kind, OutboxKind::Message | OutboxKind::Offer | OutboxKind::Group) {
            if let Some(path) = self.session_path(carrier) {
                self.record_sent_path(&entry, path);
            }
        }
        if entry.kind == OutboxKind::Offer {
            if let Some(transfer) = &entry.item_id {
                let _ = self.store.mark_offer_delivered(transfer, conversation);
            }
        }
        let mut person = self.store.person_with_conversation(conversation).ok().flatten();
        let accepted = entry.kind == OutboxKind::Answer && is_request_answer(&entry) && answer_kind(&entry) == "accept";
        if let Some(p) =
            person.as_mut().filter(|p| accepted && (p.callback_token.is_some() || p.callback_secret.is_some()))
        {
            // The requester knows our key now: the Add by ID token and its callback tags are spent.
            p.callback_token = None;
            p.callback_secret = None;
            if self.store.save_person(p).is_ok() {
                self.rebuild_matcher();
            }
        }
        // A removed person's session stays only to deliver the answer they are waiting for.
        if let Some(p) = person.filter(|p| p.relation == Relation::Removed) {
            let waiting =
                self.store.pending_outbox(conversation).unwrap_or_default().iter().any(|e| deliverable(e, &p));
            let in_flight = self.sessions.map.get(&id).is_some_and(|s| !s.in_flight.is_empty());
            if !waiting && !in_flight {
                self.close(id, CloseReason::Normal);
            }
        }
        self.changed();
    }
}
