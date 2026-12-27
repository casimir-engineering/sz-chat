//! Fast transfers in the Rust helper (ADR 0018, PROTOCOL.md § Fast transfers), on a session's group of lanes
//! (`lanes.rs`; the first session alone when there are none), blocks given to lanes by WP2's scheduler: on a session
//! that negotiated them, our OFFER announces the tree, the friend's helper takes the file by blocks (OFFER_REPLY with Blocks), we send the leaves (HASHES) and then the blocks it wants as PARTs, and it
//! answers with HAVE as blocks check and become durable, and with ACK once the whole file checked and was saved. On
//! every new session it asks for exactly what is still missing (WANT). With anyone else, nothing here runs and the
//! CHUNK flow of `transfers.rs` moves the file as before.

use std::collections::{hash_map::Entry, HashMap, VecDeque};
use std::time::Instant;

use szfriends_core::session::chunk_bytes_for_route;
use szfriends_core::session::lanes::LaneRequest;
use szfriends_core::store::{BlockPart, StoreError, TransferRecord};
use szfriends_core::transfer::scheduler::Action;
use szfriends_core::transfer::slices::SliceSend;
use szfriends_core::transfer::{compress, frames, BlockServe, BlockSet, ReadAhead, ServeError};
use szfriends_core::wire::{tag, CloseReason, Frame, FrameType, RouteMethod};

use super::{hex, unhex, State};

/// A check shorter than this shows nothing: the row goes from the last block straight to saved.
const FINISHING_AFTER: std::time::Duration = std::time::Duration::from_secs(1);
/// How long a session is not closed again for a file asked of us in vain.
const IN_VAIN: std::time::Duration = std::time::Duration::from_secs(600);
/// Parts queued in the channel ahead of the link, as for CHUNKs: a message still overtakes them.
const BULK_DEPTH: usize = 4;
/// Many small parts (small files) queue by bytes, up to this many frames: a burst fills the other side's reads.
const BULK_SMALL_FRAMES: usize = 64;

/// On a LAN or direct Wi-Fi link: parts queued ahead of the link. Four held a phone's sending near 20 MB/s, since the
/// service loop refills the queue once per pass; thirty-two (about 2 MB) are more than the link's 1 MiB in flight
/// (`sessions.rs`), so one pass leaves both full. A message never waits behind them: it goes ahead of the queue.
const BULK_DEPTH_FAST: usize = 32;

/// Room for another part: fewer than four frames queued (sixteen on a LAN or direct Wi-Fi link), or more but all of
/// them small. On Bluetooth small means within four of its parts: up to 60 KiB parts were queued there, seconds of
/// the radio that still went out after the other side stopped the copy (2026-12-04).
pub(crate) fn bulk_has_room(channel: &szfriends_core::session::SecureChannel, route: RouteMethod) -> bool {
    let depth =
        if matches!(route, RouteMethod::Lan | RouteMethod::PeerToPeerWifi) { BULK_DEPTH_FAST } else { BULK_DEPTH };
    let part = if route == RouteMethod::Bluetooth {
        super::lanes::part_bytes(route)
    } else {
        szfriends_core::wire::consts::PART_BYTES_MAX
    };
    let frames = channel.queued_frames().1;
    frames < depth || (frames < BULK_SMALL_FRAMES && channel.queued_bulk_bytes() < depth * part)
}
/// The serve's own window; the scheduler sizes what each lane holds (2 × rate × round trip), within § 3's limits.
const WINDOW_BYTES: u64 = 64 << 20;

/// One of our files going by blocks on one session's group.
#[derive(Debug)]
pub struct BlockSend {
    pub serve: BlockServe,
    /// Each lane's parts not yet handed to its channel: (block, part, the block's last part).
    pub lanes: HashMap<u64, VecDeque<(u32, Frame, bool)>>,
    /// The receiver has the leaves (a HAVE came back): parts may go on lanes, which could overtake HASHES on the
    /// lane that carried them.
    pub lanes_ok: bool,
    /// The lane the leaves went on, the group's best-ranked live one: until a HAVE, parts go only there, behind them
    /// on the same stream. Beside a direct lane that is never the relay (ADR 0020).
    pub leaves_lane: u64,
    /// Pieces acknowledged, and the checked blocks slices are cut from (ADR 0018 § 3; the scheduler's units are
    /// slices).
    pub slices: SliceSend,
    /// The blocks the scheduler places next, read and checked on a thread of their own (`blocks_parts.rs`).
    pub reader: ReadAhead,
}

/// One of our files going by blocks, for as long as it is not delivered, over all its sessions: the blocks the
/// receiver said are safely stored (DURABLE), so that they survive its app being ended.
#[derive(Debug)]
pub struct StoredThere {
    durable: BlockSet,
    /// An ACK came before the HAVE of the last blocks: they travel on lanes of their own.
    acknowledged: bool,
    /// When they last asked for or reported something.
    heard: Instant,
}

/// A file that waits only for a clear confirmation, this long after anything was heard about it, keeps no connection
/// awake: an older receiver that has it says nothing more on this one.
const NOTHING_MORE: std::time::Duration = std::time::Duration::from_secs(30);

/// A receiver reports the pieces that arrived at least every 256 KiB of parts (after every part on Bluetooth).
const PIECE_HAVE_BYTES: usize = 256 << 10;
/// ... and within this long of the first unreported one, however few: re-sent pieces after a cut may be fewer.
const PIECE_HAVE_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

impl State {
    /// Whether this session runs fast transfers (ADR 0018 § 1).
    pub(crate) fn fast_session(&self, id: u64) -> bool {
        self.sessions.map.get(&id).is_some_and(|s| s.channel.fast_transfers())
    }

    /// Our OFFER on a fast session announces the tree (computed once and kept beside the snapshot).
    pub(crate) fn with_tree(&mut self, id: u64, record: &TransferRecord, offer: Frame) -> Frame {
        if !self.fast_session(id) {
            return offer;
        }
        match self.store.sender_tree(record) {
            Ok(tree) => frames::offer_with_tree(offer, &tree.header.geometry, &tree.header.root),
            Err(_) => offer,
        }
    }

    /// Their OFFER announced a tree: kept for when the person accepts.
    pub(crate) fn offered_tree(&mut self, id: u64, frame: &Frame, conversation: &str, transfer: &str) {
        if !self.fast_session(id) {
            return;
        }
        if let Some((geometry, root)) = frames::offered_tree(frame) {
            let _ = self.store.record_offered_tree(transfer, conversation, geometry, root);
        }
    }

    /// Accepting on a fast session, for a file whose tree we have: the reply that takes it by blocks.
    pub(crate) fn blocks_reply(&mut self, id: u64, transfer: &str, conversation: &str) -> Option<Frame> {
        if !self.fast_session(id) {
            if self.store.offered_tree(transfer).is_some() {
                // Taken by CHUNK after all: the CHUNK flow resumes from the prefix, and the map would lie.
                self.store.drop_blocks(transfer);
            }
            return None;
        }
        // Filled locally from the same file held here (§ 9.5): the CHUNK reply at its full size, and only DONE follows.
        if self.store.whole_file_held(transfer) {
            self.store.drop_blocks(transfer);
            return None;
        }
        if !self.store.begin_blocks(transfer, conversation).ok()? {
            return None;
        }
        self.sessions.map.get_mut(&id)?.block_receivers.insert(transfer.to_owned());
        let wire = unhex(transfer)?;
        Some(Frame::new(FrameType::OfferReply).with(tag::ID, wire).with(tag::ACCEPT, [1]).with(tag::BLOCKS, [1]))
    }

    /// A new fast session: an unfinished download by blocks asks for what is missing. `false` when it goes by CHUNK.
    pub(crate) fn resume_blocks(&mut self, id: u64, record: &TransferRecord) -> bool {
        self.resume_blocks_via(id, id, record)
    }

    /// The same for session `id`'s download, its WANT written on `via`, a live link of its group.
    pub(crate) fn resume_blocks_via(&mut self, id: u64, via: u64, record: &TransferRecord) -> bool {
        if !self.fast_session(id) {
            if self.store.offered_tree(&record.transfer_id).is_some() {
                self.store.drop_blocks(&record.transfer_id);
            }
            return false;
        }
        if record.verified_bytes == record.size && !self.store.has_block_map(&record.transfer_id) {
            self.store.drop_blocks(&record.transfer_id);
            return false; // every byte is here already: PROGRESS at the full size, and DONE follows
        }
        if !self.store.begin_blocks(&record.transfer_id, &record.conversation_id).unwrap_or(false) {
            return false;
        }
        let Some(wire) = unhex(&record.transfer_id) else { return false };
        // Pieces only to a peer that has them (capability bit 3); to one without, partly received blocks go whole.
        let with_pieces = self.sessions.map.get(&id).is_some_and(|s| s.channel.pieces());
        let (missing, pieces) = if with_pieces {
            (self.store.block_missing(&record.transfer_id), self.store.block_missing_pieces(&record.transfer_id))
        } else {
            (self.store.block_missing_whole(&record.transfer_id), Vec::new())
        };
        if let Some(session) = self.sessions.map.get_mut(&id) {
            session.block_receivers.insert(record.transfer_id.clone());
        }
        for frame in frames::want_with_pieces(&wire, &missing, &pieces) {
            self.send_on(via, &frame);
        }
        if missing.is_empty() && pieces.is_empty() {
            // Every block arrived before the last session ended: the check and the ACK are all that is left.
            self.blocks_progressed(id, &record.transfer_id, &record.conversation_id);
        }
        true
    }

    /// Starts serving one of our files by blocks on this session, sending its leaves first.
    fn start_block_send(&mut self, id: u64, offer: &str, conversation: &str) -> Option<bool> {
        if self.sessions.map.get(&id)?.block_senders.contains_key(offer) {
            return Some(false);
        }
        let (record, first) = match self.store.peer_took_blocks(offer, conversation) {
            Ok(taken) => taken,
            Err(StoreError::FileMissing) => {
                self.changed();
                return None;
            }
            Err(_) => return None,
        };
        let tree = match self.store.sender_tree(&record) {
            Ok(tree) => tree,
            Err(error) => {
                if matches!(error, StoreError::FileMissing) {
                    let _ = self.store.copy_gone(offer);
                    self.changed();
                }
                return None;
            }
        };
        let route = self.sessions.map.get(&id).map(|s| s.meta.race_route(&s.channel))?;
        let wire = unhex(offer)?;
        let geometry = tree.header.geometry;
        let mut serve = BlockServe::new(&wire, geometry, tree.leaves, chunk_bytes_for_route(route), WINDOW_BYTES);
        if first {
            serve.want_all();
        }
        let now = szfriends_core::session::monotonic_now();
        let pieces = self.sessions.map.get(&id).is_some_and(|s| s.channel.pieces());
        let leaves_lane = self.leaves_lane(id);
        let schedule = self.schedule(id, route);
        let key = schedule.key(offer);
        let slice_send = SliceSend::new(&geometry, pieces);
        let slices = slice_send.units(&geometry);
        schedule.scheduler.add_transfer(key, slices);
        schedule.scheduler.first_on(key, leaves_lane);
        if first {
            let _ = schedule.scheduler.want(key, &[(0, slices.blocks)], now);
        }
        for frame in serve.hashes_frames() {
            self.send_on(leaves_lane, &frame);
        }
        self.offer_answered(id, offer);
        let session = self.sessions.map.get_mut(&id)?;
        session.expecting.insert(hex(&wire), format!("done:{offer}"));
        let reader = ReadAhead::new(record.staged_path.clone(), geometry);
        let send = BlockSend { serve, lanes: HashMap::new(), lanes_ok: false, leaves_lane, slices: slice_send, reader };
        session.block_senders.insert(offer.to_owned(), send);
        let none = || StoredThere { durable: BlockSet::new(geometry.blocks), acknowledged: false, heard: Instant::now() };
        if first {
            self.sessions.stored_there.insert(offer.to_owned(), none());
        } else {
            self.sessions.stored_there.entry(offer.to_owned()).or_insert_with(none);
        }
        Some(true)
    }

    /// OFFER_REPLY accepting with Blocks: the friend's helper takes our file by blocks.
    pub(crate) fn offer_taken_by_blocks(&mut self, id: u64, offer: &str) -> bool {
        let Some(conversation) = self.conversation_of(id) else { return false };
        if !self.fast_session(id) {
            return false;
        }
        self.start_block_send(id, offer, &conversation).is_some()
    }

    fn block_wire(frame: &Frame) -> Option<String> {
        frame.get(tag::ID).map(hex)
    }

    /// HASHES, WANT, PART and HAVE (minor 4; the channel lets them in only on a fast session).
    pub(crate) fn block_frame(&mut self, id: u64, frame: &Frame, conversation: &str) {
        if self.again_block_frame(id, frame) {
            return; // a Get again copy by blocks (again.rs)
        }
        let Some(transfer) = Self::block_wire(frame) else { return };
        match frame.frame_type {
            FrameType::Hashes => self.hashes(id, frame, conversation, &transfer),
            FrameType::Want => self.want(id, frame, conversation, &transfer),
            FrameType::Part => self.part(id, id, frame, conversation, &transfer),
            FrameType::Have => self.have(id, frame, &transfer),
            _ => {}
        }
    }

    /// They ask for a file that does not go to them. If it was ours and is over (its copy is gone, say), their download
    /// ends as well: `true`. Anything else is left alone: another of our devices may be the one that sends it, or this
    /// one is older than the offer, back from a backup.
    pub(super) fn not_sent(&mut self, id: u64, transfer: &str, conversation: &str) -> bool {
        use szfriends_core::store::TransferState::{Cancelled, Delivered, Failed, Offered, Queued, Sending};
        let record = self.store.transfer(transfer).ok().flatten();
        let ours = record.filter(|r| r.outgoing && r.staged_path.is_some() && r.conversation_id == conversation);
        // Whether somebody cancelled it: they are told so.
        let reason = ours.as_ref().and_then(|r| match r.state {
            Delivered | Failed => Some(super::transfers::LOST),
            Cancelled => Some(super::transfers::CANCELLED),
            _ => None,
        });
        let wire = ours.filter(|r| !matches!(r.state, Queued | Offered | Sending)).and_then(|_| unhex(transfer));
        let Some(wire) = wire else { return false };
        let mut frame = super::transfers::id_frame(FrameType::Cancel, &wire);
        if let Some(reason) = reason {
            frame = frame.with(tag::REASON, [reason]);
        }
        self.send_on(id, &frame)
    }

    /// As [`Self::not_sent`]. If their download did not end with it, this session does, so that they may ask another
    /// of our devices, or this one once more: but not again for the same file for a while. Closed each time, the two
    /// would never stay connected.
    fn asked_in_vain(&mut self, id: u64, transfer: &str, conversation: &str) {
        if self.not_sent(id, transfer, conversation) {
            return;
        }
        let device = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
        self.sessions.in_vain.retain(|_, closed| closed.elapsed() < IN_VAIN);
        let Some(device) = device else { return self.unsolicited(id) };
        if let Entry::Vacant(first) = self.sessions.in_vain.entry((device, transfer.to_owned())) {
            first.insert(Instant::now());
            self.unsolicited(id);
        }
    }

    /// A WANT, HAVE or PART that names something we are not doing with them: unsolicited, as ADR 0001 has it.
    fn unsolicited(&mut self, id: u64) {
        self.close(id, CloseReason::ProtocolError);
    }

    fn hashes(&mut self, id: u64, frame: &Frame, conversation: &str, transfer: &str) {
        let (Some(index), Some(hashes)) = (frame.integer(tag::INDEX), frame.get(tag::HASHES)) else { return };
        match self.store.block_hashes(transfer, conversation, index as u32, hashes) {
            Ok(_) => {
                if let Some(session) = self.sessions.map.get_mut(&id) {
                    session.block_receivers.insert(transfer.to_owned());
                }
                self.blocks_progressed(id, transfer, conversation);
            }
            Err(StoreError::Stale) => {} // cancelled or finished meanwhile
            Err(_) => self.unsolicited(id),
        }
    }

    fn want(&mut self, id: u64, frame: &Frame, conversation: &str, transfer: &str) {
        // Ranges (whole blocks), Pieces (in blocks partly received), or both; at least one (§ 3).
        let (Some(ranges), Some(pieces)) =
            (frames::ranges_of(frame, tag::RANGES), frames::ranges_of(frame, tag::PIECES))
        else {
            return self.unsolicited(id);
        };
        if ranges.is_empty() && pieces.is_empty() {
            return self.unsolicited(id);
        }
        // Only an offer this side made to that person, accepted (§ 8), is served. The WANT itself says they accepted:
        // their OFFER_REPLY may come after it, when the session that carried the reply died before we read it and the
        // next one resumes the download (WANT) before it delivers the outbox again (the reply). Then the WANT takes the
        // file by blocks as that reply would have (`peer_took_blocks`), instead of ending the session as unsolicited.
        let ours = self.store.transfer(transfer).ok().flatten().is_some_and(|r| {
            use szfriends_core::store::{TransferEvent, TransferState};
            let accepted = r.state == TransferState::Sending
                || TransferEvent::Accepted.next_state(true, r.state) == TransferState::Sending;
            r.outgoing && r.conversation_id == conversation && accepted
        });
        if !ours || self.start_block_send(id, transfer, conversation).is_none() {
            return self.asked_in_vain(id, transfer, conversation);
        }
        let Some(send) = self.sessions.map.get_mut(&id).and_then(|s| s.block_senders.get_mut(transfer)) else {
            return;
        };
        let geometry = *send.serve.geometry();
        let all_pieces = geometry.size.div_ceil(1 << szfriends_core::wire::consts::PIECE_SHIFT).max(1);
        let pieces_fit = pieces.iter().all(|&(f, c)| u64::from(f) + u64::from(c) <= all_pieces);
        if send.serve.want(&ranges).is_err() || !pieces_fit {
            return self.unsolicited(id);
        }
        // What they ask for is not stored there, whatever an earlier HAVE said.
        if let Some(there) = self.sessions.stored_there.get_mut(transfer) {
            there.heard = Instant::now();
            let of_pieces = pieces.iter().filter(|&&(_, count)| count > 0).map(|&(first, count)| {
                let block = |piece: u32| (u64::from(piece) << szfriends_core::wire::consts::PIECE_SHIFT) / geometry.block_bytes();
                (block(first) as u32, (block(first + count - 1) - block(first)) as u32 + 1)
            });
            for (first, count) in ranges.iter().copied().chain(of_pieces) {
                (first..first + count).for_each(|block| {
                    there.durable.remove(block);
                });
            }
        }
        // A WANT proves nothing about the leaves: the receiver sends one as it accepts, before HASHES arrive, so
        // lanes wait for a HAVE (a PART on a lane would otherwise overtake HASHES and end the session).
        send.slices.want(&geometry, &ranges, &pieces);
        let mut slices = send.slices.units_of_blocks(&geometry, &ranges);
        slices.extend(send.slices.units_of_pieces(&geometry, &pieces));
        slices.sort_unstable();
        // Copies of a slice wanted again are cancelled by the scheduler (it failed its check, or a lane lost it).
        let now = szfriends_core::session::monotonic_now();
        if let Some(schedule) = self.sessions.groups.schedules.get_mut(&id) {
            let key = schedule.key(transfer);
            if schedule.scheduler.want(key, &slices, now).is_err() {
                self.unsolicited(id);
            }
        }
    }

    /// The receiver has the whole file safely stored, as far as its HAVEs say.
    pub(super) fn whole_there(&self, transfer: &str) -> bool {
        self.sessions.stored_there.get(transfer).is_some_and(|there| there.durable.is_full())
    }

    /// An ACK that may be the file's came before the receiver said it has all of it: it counts with the last HAVE.
    pub(super) fn acknowledged_early(&mut self, transfer: &str) {
        if let Some(there) = self.sessions.stored_there.get_mut(transfer) {
            there.acknowledged = true;
            there.heard = Instant::now();
        }
    }

    /// One of our files by blocks is on its way, not only waiting for a clear confirmation.
    pub(super) fn still_moving(&self, transfer: &str) -> bool {
        let there = self.sessions.stored_there.get(transfer);
        !there.is_some_and(|there| there.acknowledged && there.heard.elapsed() >= NOTHING_MORE)
    }

    /// A HAVE's DURABLE. `true`: the file is delivered with it.
    fn stored(&mut self, frame: &Frame, transfer: &str) -> bool {
        let Some(durable) = frames::ranges_of(frame, tag::DURABLE) else { return false };
        let Some(there) = self.sessions.stored_there.get_mut(transfer) else { return false };
        there.heard = Instant::now();
        if !there.durable.fits(&durable) {
            return false;
        }
        for (first, count) in durable {
            there.durable.insert_range(first, count);
        }
        there.acknowledged && there.durable.is_full()
    }

    fn have(&mut self, id: u64, frame: &Frame, transfer: &str) {
        if let Some(conversation) = self.conversation_of(id) {
            let ours = |r: &TransferRecord| r.outgoing && r.conversation_id == conversation;
            if self.store.transfer(transfer).ok().flatten().is_some_and(|r| ours(&r)) && self.stored(frame, transfer) {
                return self.transfer_acknowledged(id, transfer, &conversation);
            }
        }
        let (Some(complete), Some(pieces)) =
            (frames::ranges_of(frame, tag::RANGES), frames::ranges_of(frame, tag::PIECES))
        else {
            return self.unsolicited(id);
        };
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        let Some(send) = session.block_senders.get_mut(transfer) else {
            // A HAVE for a transfer that ended here meanwhile is late; for anything else, unsolicited.
            let ours = self.store.transfer(transfer).ok().flatten().is_some_and(|r| r.outgoing);
            if !ours {
                self.unsolicited(id);
            }
            return;
        };
        if send.serve.have(&complete).is_err() {
            return self.unsolicited(id);
        }
        send.lanes_ok = true;
        let geometry = *send.serve.geometry();
        send.slices.have_blocks(&geometry, &complete);
        let mut done = send.slices.units_of_blocks(&geometry, &complete);
        done.extend(send.slices.have_pieces(&geometry, &pieces));
        done.sort_unstable();
        // What the receiver has, kept past this session: the next one's bar and log start from it.
        let acknowledged = super::meter::acknowledged_bytes(send, geometry.size);
        self.meter.borrow_mut().reach(transfer, acknowledged);
        let now = szfriends_core::session::monotonic_now();
        if let Some(schedule) = self.sessions.groups.schedules.get_mut(&id) {
            let key = schedule.key(transfer);
            let _ = schedule.scheduler.have(key, &done, now);
        }
        self.changed();
    }

    /// A lane closed: its parts not yet handed out are dropped (the scheduler hears the lane go down from the group
    /// and gives its blocks to the others).
    pub(crate) fn lane_lost(&mut self, head: u64, lane: u64) {
        if let Some(session) = self.sessions.map.get_mut(&head) {
            for send in session.block_senders.values_mut() {
                send.lanes.remove(&lane);
            }
        }
        self.sessions.groups.late_answered.retain(|(l, _, _)| *l != lane);
        self.leaves_again(head, lane);
    }

    /// The group's best-ranked live lane, where a transfer's leaves go (ADR 0020: a direct lane before the relay).
    pub(crate) fn leaves_lane(&self, head: u64) -> u64 {
        let rank = |route: szfriends_core::wire::RouteMethod| szfriends_core::wire::route::rank(route as u8) as usize;
        self.sessions.groups.by_head.get(&head).map_or(head, |g| g.lanes.control_lane(rank))
    }

    /// `gone` carried leaves no HAVE has answered yet: they go again on the best lane left.
    pub(crate) fn leaves_again(&mut self, head: u64, gone: u64) {
        let lane = self.leaves_lane(head);
        let mut frames = Vec::new();
        if let Some(session) = self.sessions.map.get_mut(&head) {
            for (offer, send) in &mut session.block_senders {
                if send.leaves_lane == gone && !send.lanes_ok {
                    send.leaves_lane = lane;
                    if let Some(schedule) = self.sessions.groups.schedules.get_mut(&head) {
                        let key = schedule.key(offer);
                        schedule.scheduler.first_on(key, lane);
                    }
                    frames.extend(send.serve.hashes_frames());
                }
            }
        }
        for frame in frames {
            self.send_on(lane, &frame);
        }
    }

    /// Every file this session's group sends by blocks: the scheduler (WP2) hears the lanes, the transfers and the
    /// time, and says which lane carries which block; each block is read through its leaf check and cut into its
    /// lane's parts (4 KiB on Bluetooth), which go out while the lane's queue is shallow. Lanes it asks for are dialed
    /// (`lanes.rs`), lanes it gives up on closed.
    pub(crate) fn pump_blocks(&mut self, head: u64) {
        let route = match self.sessions.map.get(&head) {
            Some(s) if s.channel.is_established() && !s.block_senders.is_empty() => s.meta.race_route(&s.channel),
            // Idle: the scheduler stays with its group (and its lanes' measured rates) until the group ends.
            _ => return,
        };
        let now = szfriends_core::session::monotonic_now();
        let offers: Vec<String> = self.sessions.map[&head].block_senders.keys().cloned().collect();
        let schedule = self.schedule(head, route);
        schedule.retain(&offers);
        schedule.scheduler.tick(now);
        let actions = schedule.scheduler.take_actions();
        for lane in schedule.scheduler.take_miscounts() {
            crate::log!("session #{lane}: more bytes came off its count than were on it (a fault in the block scheduler)");
        }
        for action in actions {
            match action {
                Action::Send { lane, transfer, block } => self.assign_block(head, lane, transfer, block),
                Action::Cancel { lane, transfer, block } => {
                    let Some(offer) = self.sessions.groups.schedules.get(&head).and_then(|s| s.name(transfer)) else {
                        continue;
                    };
                    let send = self.sessions.map.get_mut(&head).and_then(|s| s.block_senders.get_mut(&offer));
                    if let Some(queue) = send.and_then(|send| send.lanes.get_mut(&lane)) {
                        queue.retain(|(b, _, _)| *b != block);
                    }
                }
                // Another interface beside a degraded lane: this helper dials the route (its LAN adapter picks the
                // address); a second connection there still helps a lossy path.
                Action::Lane(LaneRequest::Open { route } | LaneRequest::OpenBeside { route, .. }) => {
                    if !self.open_lane(head, route) {
                        if let Some(schedule) = self.sessions.groups.schedules.get_mut(&head) {
                            schedule.scheduler.lane_refused(route); // a trial does not wait for it
                        }
                    }
                }
                Action::Lane(LaneRequest::Close { lane }) => {
                    if lane != head {
                        self.close(lane, CloseReason::Normal);
                    }
                }
            }
        }
        // Parts out, each lane while its queue is shallow; a block's last part tells the scheduler it was sent.
        let lanes: Vec<u64> = self.sessions.groups.live_lanes(head, route).into_iter().map(|(id, _)| id).collect();
        for offer in &offers {
            let key = self.sessions.groups.schedules.get_mut(&head).map(|s| s.key(offer));
            for &lane in &lanes {
                loop {
                    let room = self.sessions.map.get(&lane).is_some_and(|s| {
                        s.channel.is_established() && bulk_has_room(&s.channel, s.meta.race_route(&s.channel))
                    });
                    if !room {
                        break;
                    }
                    let Some(send) = self.sessions.map.get_mut(&head).and_then(|s| s.block_senders.get_mut(offer))
                    else {
                        break;
                    };
                    if lane != send.leaves_lane && !send.lanes_ok {
                        break;
                    }
                    let Some((block, part, last)) = send.lanes.get_mut(&lane).and_then(VecDeque::pop_front) else {
                        break;
                    };
                    if let Some(s) = self.sessions.map.get_mut(&lane) {
                        super::meter::count(&self.meter, &part, s.meta.race_route(&s.channel), lane, true);
                        s.channel.send_frame(&part, now);
                    }
                    if let (true, Some(key)) = (last, key) {
                        if let Some(schedule) = self.sessions.groups.schedules.get_mut(&head) {
                            schedule.scheduler.sent(lane, key, block, now);
                        }
                    }
                }
            }
        }
        for &lane in &lanes {
            self.flush_writes(lane);
        }
        self.read_ahead(head);
    }

    /// The scheduler gave `slice` of `transfer` to `lane`: its block read and checked against its leaf (once, kept for
    /// its other slices), the slice's pieces not yet acknowledged cut into the lane's parts. A block that fails its
    /// leaf means the snapshot changed: the transfer fails, as a missing source does.
    fn assign_block(&mut self, head: u64, lane: u64, transfer: u64, slice: u32) {
        let Some(offer) = self.sessions.groups.schedules.get(&head).and_then(|s| s.name(transfer)) else { return };
        // The lane's route; a session without a group is its own lane.
        let route = (self.sessions.groups.route_of(head, lane))
            .or_else(|| self.sessions.map.get(&lane).map(|s| s.meta.race_route(&s.channel)))
            .unwrap_or(RouteMethod::Lan);
        // Compressed on Bluetooth (and relay, zstd only) lanes in the codec both read, when the block's sample says
        // it pays (§ 9.4).
        let codec = self
            .sessions
            .map
            .get(&lane)
            .and_then(|s| s.channel.part_codec())
            .filter(|&c| compress::route_compresses(route, c));
        let beside_call = (self.sessions.map.get(&lane))
            .filter(|s| self.calls.using_media() && s.link.far())
            .map(|s| s.link.part_beside_call());
        let Some(send) = self.sessions.map.get_mut(&head).and_then(|s| s.block_senders.get_mut(&offer)) else { return };
        let geometry = *send.serve.geometry();
        let block = send.slices.block_of_unit(&geometry, slice);
        if send.slices.cached(block).is_none() {
            // Read and checked ahead on the reader's thread, as a rule; here when it was not asked for.
            let checked = match send.serve.leaf(block) {
                Some(leaf) => send.reader.take(block, &leaf),
                None => Err(ServeError::Changed),
            };
            let Ok(data) = checked else {
                if let Some(s) = self.sessions.map.get_mut(&head) {
                    s.block_senders.remove(&offer);
                }
                let _ = self.store.copy_gone(&offer);
                self.changed();
                if let Some(conversation) = self.conversation_of(head) {
                    self.asked_in_vain(head, &offer, &conversation);
                }
                return;
            };
            send.slices.keep(block, data);
        }
        let wire = unhex(&offer).unwrap_or_default();
        let parts = send.slices.parts(&wire, &geometry, slice, beside_call.unwrap_or(super::lanes::part_bytes(route)));
        let codec = codec.filter(|&c| send.slices.cached(block).is_some_and(|data| compress::worth(data, c)));
        let queue = send.lanes.entry(lane).or_default();
        let parts = parts.into_iter().map(|part| match codec {
            Some(c) => compress::compress_part(part, route, c),
            None => part,
        });
        queue.extend(parts.map(|part| (slice, part, false)));
        if let Some(last) = queue.back_mut() {
            last.2 = true;
        }
    }
}

#[path = "blocks_parts.rs"]
mod parts;
