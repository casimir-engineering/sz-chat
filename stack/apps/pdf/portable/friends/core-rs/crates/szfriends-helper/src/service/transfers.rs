//! Files between friends (`SZFriendsNearbyService+Transfers.m`, ADR 0001 § Files): our OFFER through the outbox,
//! acknowledged, then answered; their OFFER recorded and acknowledged, then answered by this person (or at once when
//! they accept this friend's files automatically), the answer going through the outbox too; CHUNKs inside the window,
//! PROGRESS once durable, DONE checked against the whole-file digest and acknowledged; and resume: on every new
//! session the recipient sends PROGRESS for each unfinished inbound transfer and the sender continues from it.

use std::time::{Duration, Instant};

use serde_json::json;
use szfriends_core::presentation::failure;
use szfriends_core::session::{monotonic_now, ChunkReceiver, ChunkSender};
use szfriends_core::store::disk::OutgoingFile;
use szfriends_core::store::{new_identifier, unix_now, OutboxEntry, OutboxKind, OutboxState, TransferRecord};
use szfriends_core::wire::{tag, CloseReason, Frame, FrameType};

use super::{captions, hex, unhex, State};

/// Chunks queued in the channel ahead of the link: enough to keep it busy, few enough that a message overtakes them.
const BULK_DEPTH: usize = 4;
/// When chunks pause, received bytes are made durable anyway this long after the first unreported one.
const FLUSH_DELAY: Duration = Duration::from_millis(500);
/// A new session confirms again the files that arrived from that friend this lately, at most this many.
const CONFIRM_WINDOW: Duration = Duration::from_secs(30 * 24 * 3600);
const CONFIRM_MAX: i64 = 64;
/// A file already here is checked and copied at once up to this size, and beside the service above it.
const QUICK_COPY: u64 = 16 << 20;
/// With a CANCEL (tag REASON, which older apps skip): nobody cancelled the file, but the sender's device calls it delivered,
/// or lost its copy.
pub(super) const LOST: u8 = 1;
/// The person cancelled it.
pub(super) const CANCELLED: u8 = 2;

pub struct Outgoing {
    pub sender: ChunkSender,
    pub record: TransferRecord,
    pub done_sent: bool,
    /// The session its DONE went on ended, and this one goes on in its place: the DONE may never have arrived.
    pub done_in_doubt: bool,
    /// The snapshot, opened at the first chunk and read at offsets into one buffer.
    file: Option<OutgoingFile>,
    buffer: Vec<u8>,
}

pub(super) fn id_frame(frame_type: FrameType, id: &[u8]) -> Frame {
    Frame::new(frame_type).with(tag::ID, id.to_vec())
}

impl State {
    /// Queues an answer for the friend (accepting or declining their offer, or cancelling a transfer).
    pub fn queue_answer(&mut self, conversation_id: &str, payload: serde_json::Value) -> bool {
        let entry = OutboxEntry {
            entry_id: new_identifier(),
            conversation_id: conversation_id.to_owned(),
            kind: OutboxKind::Answer,
            state: OutboxState::Queued,
            created_at: unix_now(),
            queued_at: unix_now(),
            attempts: 0,
            item_id: None,
            client_token: None,
            failure_reason: None,
            payload: Some(payload.to_string().into_bytes()),
        };
        let queued = self.store.enqueue(&entry, None).is_ok();
        self.deliver_to(conversation_id);
        queued
    }

    /// Hands the outbox to a live session with this friend, or dials them.
    pub fn deliver_to(&mut self, conversation_id: &str) {
        let open = self.sessions.open_for(conversation_id);
        // On a session, `late_messages` gives the host what it does not confirm.
        #[cfg(feature = "online")]
        if open.is_empty() {
            self.mailbox.written();
        } else {
            self.mailbox.prompt(2.1);
        }
        if open.is_empty() {
            return self.schedule_reconsider();
        }
        for id in open {
            self.deliver_pending(id);
        }
    }

    pub fn offer_frame(&mut self, entry: &OutboxEntry) -> Option<(String, Frame)> {
        use szfriends_core::store::TransferState::*;
        let record = self.store.transfer(entry.item_id.as_deref()?).ok().flatten()?;
        match record.state {
            Queued | Offered => {}
            Sending | Delivered => {
                // They answered it, so it arrived: the ACK was lost with an earlier session.
                let _ =
                    self.store.apply_outbox_event(&entry.entry_id, szfriends_core::store::OutboxEvent::Acknowledged);
                return None;
            }
            _ => {
                let _ = self.store.apply_outbox_event(&entry.entry_id, szfriends_core::store::OutboxEvent::Refused);
                return None;
            }
        }
        self.offer_of(&record)
    }

    /// The offer of one of our files, whatever became of an earlier one.
    pub(super) fn offer_of(&mut self, record: &szfriends_core::store::TransferRecord) -> Option<(String, Frame)> {
        let mut frame = id_frame(FrameType::Offer, &unhex(&record.transfer_id)?)
            .with(tag::NAME, record.file_name.as_bytes().to_vec())
            .with(tag::SIZE, record.size.to_be_bytes())
            .with(tag::DIGEST, record.digest);
        // A group's: only to who takes them there; until then it waits.
        if let Some(group) = self.store.group_file_field(&record.transfer_id).ok()? {
            frame = frame.with(tag::GROUP_FILE, group);
        }
        let kind = std::path::Path::new(&record.file_name).extension().and_then(|e| e.to_str()).unwrap_or_default();
        if !kind.is_empty() {
            frame = frame.with(tag::FILE_TYPE, kind.as_bytes().to_vec());
        }
        if let Some(id) = self.sessions.live_for(&record.conversation_id) {
            frame = self.with_tree(id, record, frame);
            // ADR 0029: a copy of a shared folder says which, to a helper that asked for it (bit 12) only.
            let share = self.shares.sent_field(&record.transfer_id).map(|f| f.as_bytes().to_vec());
            if let Some(share) = share.filter(|_| self.sessions.map[&id].channel.shared_folders()) {
                frame = frame.with(tag::SHARE, share);
            }
        }
        let frame = self.offer_with_words(record, frame);
        Some((record.transfer_id.clone(), frame))
    }

    /// Answers carry their verdict in the entry's payload.
    pub fn answer_frame(&mut self, id: u64, entry: &OutboxEntry) -> Option<(String, Frame)> {
        let payload: serde_json::Value = serde_json::from_slice(entry.payload.as_deref()?).ok()?;
        if payload.get("transfer_id").is_none() {
            // Answers about the friendship itself carry the entry's own id.
            let wire = unhex(&entry.entry_id)?;
            let frame_type = match payload["frame"].as_str()? {
                "accept" => FrameType::Accept,
                "decline" => FrameType::Decline,
                "cancel" => FrameType::Cancel,
                _ => {
                    let _ = self.store.apply_outbox_event(&entry.entry_id, szfriends_core::store::OutboxEvent::Refused);
                    return None;
                }
            };
            return Some((entry.entry_id.clone(), id_frame(frame_type, &wire)));
        }
        let transfer = payload["transfer_id"].as_str()?.to_owned();
        let wire = unhex(&transfer)?;
        let frame = match payload["frame"].as_str()? {
            "cancel" => id_frame(FrameType::Cancel, &wire).with(tag::REASON, [CANCELLED]),
            "offer_reply" if payload["accept"] == true => {
                let record = self.store.transfer(&transfer).ok().flatten()?;
                // Receiving on this session, the one with the device that offered it: the chunks that follow have
                // somewhere to go.
                if let Some(reply) = self.blocks_reply(id, &transfer, &entry.conversation_id) {
                    return Some((transfer, reply));
                }
                let route = self.chunk_route(id);
                let receiver = ChunkReceiver::for_route(&wire, record.size, record.verified_bytes, route)?;
                self.sessions.map.get_mut(&id)?.receivers.insert(transfer.clone(), receiver);
                id_frame(FrameType::OfferReply, &wire)
                    .with(tag::ACCEPT, [1])
                    .with(tag::OFFSET, record.verified_bytes.to_be_bytes())
            }
            "offer_reply" => id_frame(FrameType::OfferReply, &wire).with(tag::ACCEPT, [0]),
            _ => return None,
        };
        Some((transfer, frame))
    }

    /// Their offer: recorded and acknowledged; accepted at once only when they accept this friend's files.
    pub fn offer(&mut self, id: u64, carrier: u64, frame: &Frame, conversation: &str, wire: String) {
        let (Some(size), Some(digest), Some(name)) =
            (frame.integer(tag::SIZE), frame.get(tag::DIGEST), frame.text(tag::NAME))
        else {
            return;
        };
        let Ok(digest) = <[u8; 32]>::try_from(digest) else { return };
        let file_type = frame.text(tag::FILE_TYPE);
        let group = frame.get(tag::GROUP_FILE);
        let new = self.store.transfer(&wire).is_ok_and(|held| held.is_none());
        let conn = self.store.connection();
        if new && szfriends_core::store::sync_history::is_deleted(conn, &wire, conversation).unwrap_or(false) {
            let bytes = frame.get(tag::ID).unwrap_or_default();
            self.send_on(carrier, &id_frame(FrameType::Ack, bytes));
            self.send_on(id, &id_frame(FrameType::Cancel, bytes).with(tag::REASON, [CANCELLED]));
            return;
        }
        let recorded = match group {
            Some(group) => self.store.record_group_offer(&wire, conversation, name, file_type, size, &digest, group),
            None => {
                let sent_at = captions::offered_at(frame).unwrap_or_else(unix_now);
                self.store.record_incoming_offer(&wire, conversation, name, file_type, size, &digest, sent_at)
            }
        };
        if let Err(error) = &recorded {
            if error.not_written() {
                return crate::log!("an offer could not be kept, so nothing is answered: {error}");
            }
        }
        if recorded.is_ok() {
            if group.is_none() && !captions::keep(&mut self.store, conversation, &wire, frame) {
                return;
            }
            self.live_path(carrier, conversation, &wire);
            self.offered_tree(id, frame, conversation, &wire);
            // Which of their devices offered it: the answer and the file go on the session with that one (ADR 0016).
            if let Some(device) = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied()) {
                self.sessions.offer_devices.insert(wire.clone(), device);
            }
        }
        let bytes = frame.get(tag::ID).unwrap_or_default().to_vec();
        // An offer goes over the first line and only then over another: is that one still there? Our answer goes over it.
        let device = self.sessions.map.get(&id).filter(|_| carrier != id).and_then(|s| s.channel.remote_identity().copied());
        if let Some(device) = device {
            self.probe_device(&device, Some(carrier));
        }
        // Offered again while the file comes: acknowledged after it. Up to library 74 a sender whose connection was
        // taken over takes the second ACK for the file's, and lets go of a file that is still on its way.
        let coming = |r: &szfriends_core::store::TransferRecord| r.state == szfriends_core::store::TransferState::Receiving;
        if !new && recorded.as_ref().is_ok_and(coming) {
            self.sessions.offer_acks.insert(wire.clone());
        } else {
            self.send_on(carrier, &id_frame(FrameType::Ack, &bytes));
        }
        let Ok(record) = recorded else {
            self.send_on(id, &id_frame(FrameType::OfferReply, &bytes).with(tag::ACCEPT, [0]));
            return;
        };
        if group.is_some() {
            return self.group_files_pass(); // it belongs to a message of the group, not to this chat
        }
        let mut automatic =
            self.store.person_with_conversation(conversation).ok().flatten().is_some_and(|p| p.auto_accept);
        // ADR 0029: a copy we asked this friend for is taken whatever automatic acceptance says.
        if let Some(share) = frame.get(tag::SHARE) {
            automatic |= self.share_offer(conversation, &record.transfer_id, share);
        }
        if automatic && record.state == szfriends_core::store::TransferState::WaitingForYou {
            self.accept_offer(&record.transfer_id, true);
        } else if new {
            self.come_by_itself(&record);
        }
        self.changed();
    }

    /// The person takes an offer. A large file that is here already is read and copied beside the service; the offer
    /// stands until the copy is there, so nothing is lost if the app ends meanwhile, and its row says it is coming.
    pub fn accept_offer_aside(&mut self, transfer_id: &str) -> bool {
        if self.accepting.contains(transfer_id) {
            return true;
        }
        let Some(held) = self.store.held_file(transfer_id).filter(|held| held.size() > QUICK_COPY) else {
            return self.accept_offer(transfer_id, false);
        };
        let (input, id) = (self.input.clone(), transfer_id.to_owned());
        let spawned = std::thread::Builder::new().name("szfriends-held".into()).spawn(move || {
            let copy = held.run();
            let _ = input.send(super::Input::Deferred(Box::new(move |state: &mut State| {
                if state.accepting.remove(&id) {
                    state.take_offer(&id, false, Some(copy));
                } // else the person thought better of it
                state.changed();
            })));
        });
        if spawned.is_err() {
            return self.accept_offer(transfer_id, false);
        }
        self.accepting.insert(transfer_id.to_owned());
        self.changed();
        true
    }

    /// This person (or their auto-accept) takes a friend's offer.
    pub fn accept_offer(&mut self, transfer_id: &str, automatically: bool) -> bool {
        self.take_offer(transfer_id, automatically, None)
    }

    /// `held`: whether a file already here was looked for before, and its copy.
    fn take_offer(
        &mut self,
        transfer_id: &str,
        automatically: bool,
        held: Option<Option<szfriends_core::store::HeldCopy>>,
    ) -> bool {
        // An offer that reached another of our computers shows here through sync with the same Accept; taken here,
        // it becomes this computer's offer and the friend sends the file to this one.
        let record = match self.store.transfer(transfer_id) {
            Ok(Some(record)) => Some(record),
            Ok(None) => self.store.adopt_synced_offer(transfer_id).ok(),
            Err(_) => None,
        };
        let Some(record) = record else { return false };
        let accepted = match held {
            Some(held) => self.store.accept_transfer_with(transfer_id, held),
            None => self.store.accept_transfer(transfer_id),
        };
        if accepted.is_err() {
            return false;
        }
        #[cfg(feature = "online")]
        self.mailbox.prompt(0.0);
        if automatically {
            let _ = self
                .store
                .connection()
                .execute("UPDATE transfers SET accepted_automatically = 1 WHERE transfer_id = ?1", [transfer_id]);
        }
        let queued = self.queue_answer(
            &record.conversation_id,
            json!({"frame": "offer_reply", "transfer_id": transfer_id, "accept": true}),
        );
        // Without a session with that device nothing else says so, and the offer would stay on the page.
        self.changed();
        // The answer first, then where the download stands: a sender starts on the PROGRESS that follows (the
        // Objective-C helper's does), whatever the answer itself says.
        if let Some(id) = self.sessions.for_transfer(&record.conversation_id, transfer_id) {
            let now = monotonic_now();
            if let Some(session) = self.sessions.map.get_mut(&id) {
                if let Some(receiver) = session.receivers.get(transfer_id) {
                    let progress = receiver.resume_progress_frame();
                    session.channel.send_frame(&progress, now);
                }
            }
        }
        queued
    }

    fn start_sending(&mut self, id: u64, offer: &str, accepted: bool, offset: u64) -> bool {
        let Some(conversation) = self.conversation_of(id) else { return false };
        match self.store.peer_answered_transfer(offer, accepted, offset, &conversation) {
            Ok(record) if accepted => {
                let route = self.chunk_route(id);
                let Some(sender) =
                    ChunkSender::for_route(&unhex(offer).unwrap_or_default(), record.size, offset, route)
                else {
                    return false;
                };
                let session = self.sessions.map.get_mut(&id).expect("live");
                session.senders.insert(
                    offer.to_owned(),
                    Outgoing { sender, record, done_sent: false, done_in_doubt: false, file: None, buffer: Vec::new() },
                );
                true
            }
            Ok(_) => true,
            Err(_) => false,
        }
    }

    pub fn offer_reply(&mut self, id: u64, frame: &Frame, offer: String) {
        let accepted = frame.integer(tag::ACCEPT) == Some(1);
        let offset = frame.integer(tag::OFFSET).unwrap_or(0);
        if accepted && szfriends_core::transfer::frames::takes_blocks(frame) && self.offer_taken_by_blocks(id, &offer) {
            if let Some(wire) = unhex(&offer) {
                self.send_ack(id, &wire);
            }
            return self.changed();
        }
        // A late or replayed answer (the receiver's outbox sends it again on a new session until we acknowledge it)
        // is stale and changes nothing; it is acknowledged all the same, as the Objective-C helper does, or every new
        // session would carry it again.
        if !self.start_sending(id, &offer, accepted, offset) {
            if let Some(session) = self.sessions.map.get_mut(&id) {
                session.senders.remove(&offer);
            }
            if let Some(conversation) = self.conversation_of(id).filter(|_| accepted) {
                self.not_sent(id, &offer, &conversation);
            }
            // The answer could not be kept here: without a receipt they say it again.
            let open = |r: &TransferRecord| r.outgoing && r.state == szfriends_core::store::TransferState::Offered;
            if self.store.transfer(&offer).map_or(true, |r| r.as_ref().is_some_and(open)) {
                return self.changed();
            }
        }
        if let Some(wire) = unhex(&offer) {
            self.send_ack(id, &wire);
        }
        self.changed();
    }

    pub fn progress(&mut self, id: u64, frame: &Frame, offer: String) {
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        if let Some(outgoing) = session.senders.get_mut(&offer) {
            if outgoing.sender.handle_progress(frame).is_err() {
                self.close(id, CloseReason::ProtocolError);
            } else if outgoing.done_in_doubt && outgoing.sender.acknowledged() {
                // They have every byte and still say so: without another DONE both sides would wait.
                (outgoing.done_sent, outgoing.done_in_doubt) = (false, false);
            }
            self.changed();
            return;
        }
        // Not an offer of ours: one another of our devices made, its PROGRESS sent on the session with this one (a
        // released helper resumes on any of its sessions with the person). Nothing here to answer, as the
        // Objective-C helper has it.
        if !self.store.transfer(&offer).ok().flatten().is_some_and(|r| r.outgoing) {
            return;
        }
        // A new session resuming: the sender continues from the recipient's durable count, if the offer still holds.
        let offset = frame.integer(tag::OFFSET).unwrap_or(0);
        if !self.start_sending(id, &offer, true, offset) {
            if let Some(conversation) = self.conversation_of(id) {
                self.not_sent(id, &offer, &conversation);
            }
            self.changed();
        }
    }

    pub fn chunk(&mut self, id: u64, frame: &Frame, conversation: &str, offer: String) {
        let now = monotonic_now();
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        let Some(receiver) = session.receivers.get_mut(&offer) else {
            // The host brought it meanwhile (small_files.rs): what was on its way here still comes.
            #[cfg(feature = "online")]
            if self.comes_by_host(&offer, conversation) {
                return;
            }
            // Unsolicited: no CHUNK moves before acceptance.
            return self.close(id, CloseReason::ProtocolError);
        };
        let offset = receiver.received_offset();
        let Ok(data) = receiver.accept_chunk(frame) else { return self.close(id, CloseReason::ProtocolError) };
        match self.store.append_chunk(&offer, offset, data, conversation) {
            Ok(durable) => {
                let session = self.sessions.map.get_mut(&id).expect("live");
                session.flush_due.get_or_insert(Instant::now() + FLUSH_DELAY);
                let receiver = session.receivers.get_mut(&offer).expect("checked");
                if durable > receiver.reported_offset() {
                    if let Some(progress) = receiver.progress_frame(durable) {
                        session.channel.send_frame(&progress, now);
                        self.changed();
                    }
                }
            }
            Err(_) => self.close(id, CloseReason::ProtocolError),
        }
    }

    pub fn done(&mut self, id: u64, frame: &Frame, conversation: &str, offer: String) {
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        let Some(digest) = session.receivers.get(&offer).and_then(|r| r.accept_done(frame).ok()) else {
            // Said twice, once on each side of a takeover: the file is here, and they may not know.
            let here = |r: &TransferRecord| {
                !r.outgoing && r.conversation_id == conversation && r.state == szfriends_core::store::TransferState::Received
            };
            if self.store.transfer(&offer).ok().flatten().is_some_and(|r| here(&r)) {
                return self.send_file_ack(id, frame.get(tag::ID).unwrap_or_default());
            }
            return self.close(id, CloseReason::ProtocolError);
        };
        session.receivers.remove(&offer);
        let wire = frame.get(tag::ID).unwrap_or_default().to_vec();
        // Published at once, or at the end of the store batch, which acknowledges it then.
        if self.store.finish_transfer(&offer, &digest, conversation).is_ok_and(|path| !path.as_os_str().is_empty()) {
            self.send_file_ack(id, &wire);
        }
        self.changed();
    }

    /// False: the store could not write it, so it is not confirmed and comes again.
    pub fn cancelled(&mut self, conversation: &str, offer: &str, reason: Option<u8>) -> bool {
        let failure = match reason {
            Some(CANCELLED) => None,
            Some(LOST) => Some(failure::NOT_WHOLE),
            _ => Some(failure::NOT_ARRIVED),
        };
        let ended = self.store.peer_cancelled_transfer(offer, conversation, failure);
        if ended.is_ok() {
            self.sessions.stored_there.remove(offer);
            self.sessions.preview_acks.remove(offer);
            self.sessions.offer_acks.remove(offer);
            for session in self.sessions.map.values_mut() {
                session.senders.remove(offer);
                session.receivers.remove(offer);
                session.block_senders.remove(offer);
                session.block_receivers.remove(offer);
            }
            self.changed();
        }
        !ended.is_err_and(|e| e.not_written())
    }

    /// The ACK that says a file arrived whole, marked as such: the offer's and its preview's carry the same id.
    pub(super) fn send_file_ack(&mut self, id: u64, wire: &[u8]) {
        self.send_on(id, &id_frame(FrameType::Ack, wire).with(tag::VERIFIED, [1]));
        let file = hex(wire);
        for late in [self.sessions.preview_acks.remove(&file), self.sessions.offer_acks.remove(&file)] {
            if late {
                self.send_ack(id, wire);
            }
        }
    }

    /// The ACK after our DONE: their device verified the file.
    pub fn transfer_acknowledged(&mut self, id: u64, offer: &str, conversation: &str) {
        if self.store.peer_verified_transfer(offer, conversation).is_ok() {
            self.sessions.stored_there.remove(offer);
            if let Some(session) = self.sessions.map.get_mut(&id) {
                if session.expecting.get(offer).is_some_and(|token| token.starts_with("done:")) {
                    session.expecting.remove(offer);
                }
                session.senders.remove(offer);
                session.block_senders.remove(offer);
            }
            let _ = std::fs::remove_file(self.store.sender_tree_path(offer));
            self.changed();
        }
    }

    /// The route a session's chunk sizes and window follow, as both sides read it (Bluetooth's are
    /// smaller, and a receiver refuses a chunk larger than its route allows).
    fn chunk_route(&self, id: u64) -> szfriends_core::wire::RouteMethod {
        self.sessions.map.get(&id).map_or(szfriends_core::wire::RouteMethod::Lan, |s| s.meta.race_route(&s.channel))
    }

    /// On a new session: PROGRESS for every inbound transfer still Receiving, so the sender continues.
    pub fn resume_incoming(&mut self, id: u64, conversation: &str) {
        let now = monotonic_now();
        let route = self.chunk_route(id);
        for record in self.store.unfinished_incoming_transfers(conversation).unwrap_or_default() {
            // Each from the device that offered it (ADR 0016).
            if self.sessions.for_transfer(conversation, &record.transfer_id) != Some(id) {
                continue;
            }
            // Already resumed here (a session that took over is asked again when the one it replaced ends).
            let receiving = self.sessions.map.get(&id).is_some_and(|s| {
                s.receivers.contains_key(&record.transfer_id) || s.block_receivers.contains(&record.transfer_id)
            });
            if receiving || self.finishing.contains_key(&record.transfer_id) || self.resume_blocks(id, &record) {
                continue;
            }
            let offer = unhex(&record.transfer_id).unwrap_or_default();
            let Some(receiver) = ChunkReceiver::for_route(&offer, record.size, record.verified_bytes, route) else {
                continue;
            };
            let Some(session) = self.sessions.map.get_mut(&id) else { return };
            session.channel.send_frame(&receiver.resume_progress_frame(), now);
            session.receivers.insert(record.transfer_id.clone(), receiver);
        }
        self.confirm_received(id, conversation);
    }

    /// On a new session: the files this friend sent that arrived here lately, acknowledged again with VERIFIED. The
    /// ACK that said so goes once, and when the session drops at that moment nothing else tells their device, which
    /// then shows the file as still sending for good. A sender that already knows ignores it, as a released one does.
    fn confirm_received(&mut self, id: u64, conversation: &str) {
        let since = unix_now() - CONFIRM_WINDOW.as_secs_f64();
        let Ok(received) = self.store.recently_received_incoming(conversation, since, CONFIRM_MAX) else { return };
        let device = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
        for record in received {
            // To the device that offered it when this run knows which (ADR 0016), else to each of theirs.
            if self.sessions.offer_devices.get(&record.transfer_id).is_some_and(|from| Some(*from) != device) {
                continue;
            }
            let Some(wire) = unhex(&record.transfer_id) else { continue };
            self.send_on(id, &id_frame(FrameType::Ack, &wire).with(tag::VERIFIED, [1]));
        }
    }

    /// Makes received bytes durable once a flush came due, and reports them in PROGRESS.
    pub fn flush_if_due(&mut self, id: u64) {
        let now = monotonic_now();
        let due = self.sessions.map.get(&id).and_then(|s| s.flush_due).is_some_and(|at| Instant::now() >= at);
        if !due {
            return;
        }
        let _ = self.store.flush_progress();
        let session = self.sessions.map.get_mut(&id).expect("live");
        session.flush_due = None;
        let offers: Vec<String> = session.receivers.keys().cloned().collect();
        for offer in offers {
            let durable = self.store.transfer(&offer).ok().flatten().map_or(0, |r| r.verified_bytes);
            let session = self.sessions.map.get_mut(&id).expect("live");
            let receiver = session.receivers.get_mut(&offer).expect("listed");
            if durable > receiver.reported_offset() {
                if let Some(progress) = receiver.progress_frame(durable) {
                    session.channel.send_frame(&progress, now);
                }
            }
        }
        self.changed();
    }

    /// The next chunks of every transfer this session sends, while the channel's bulk queue is shallow, then DONE.
    pub fn pump(&mut self, id: u64) {
        let now = monotonic_now();
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        if !session.channel.is_established() {
            return;
        }
        let offers: Vec<String> = session.senders.keys().cloned().collect();
        for offer in offers {
            loop {
                let session = self.sessions.map.get_mut(&id).expect("live");
                if session.channel.queued_frames().1 >= BULK_DEPTH {
                    return;
                }
                let outgoing = session.senders.get_mut(&offer).expect("listed");
                if let Some((offset, length)) = outgoing.sender.next_chunk() {
                    if outgoing.file.is_none() {
                        outgoing.file = self.store.open_outgoing(&outgoing.record).ok();
                    }
                    let Some(file) = &outgoing.file else { return };
                    outgoing.buffer.resize(length, 0);
                    if file.read_at(offset, &mut outgoing.buffer).is_err() {
                        return;
                    }
                    let Some(frame) = outgoing.sender.chunk_frame(&outgoing.buffer) else { return };
                    super::meter::count(&self.meter, &frame, session.meta.race_route(&session.channel), id, true);
                    session.channel.send_frame(&frame, now);
                    continue;
                }
                if outgoing.sender.all_sent() && !outgoing.done_sent {
                    outgoing.done_sent = true;
                    let wire = outgoing.sender.offer_id().to_vec();
                    let done = id_frame(FrameType::Done, &wire).with(tag::DIGEST, outgoing.record.digest);
                    session.channel.send_frame(&done, now);
                    self.offer_answered(id, &offer);
                    let session = self.sessions.map.get_mut(&id).expect("live");
                    session.expecting.insert(hex(&wire), format!("done:{offer}"));
                }
                break;
            }
        }
    }
}
