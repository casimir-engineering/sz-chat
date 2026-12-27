//! A pull's holders answering (pulls.rs): their trees and refusals, the parts they send, a pull that completes or
//! gives up, and what the rows show meanwhile.

use super::*;

impl PullArea {
    /// Whether `id` is a holder of the pull running now that may still serve it.
    pub(crate) fn holds(&self, id: u64) -> bool {
        self.current.as_ref().is_some_and(|c| c.holders.get(&id).is_some_and(|h| !h.out))
    }

    /// Whether `frame` (HASHES or a PART) is for the pull running now and `id` is one of its holders, out or not.
    pub(crate) fn sent_by_holder(&self, id: u64, frame: &Frame) -> bool {
        let transfer = frame.get(tag::ID).map(hex);
        self.current.as_ref().is_some_and(|c| Some(&c.transfer_id) == transfer.as_ref() && c.holders.contains_key(&id))
    }

    /// The sessions of the devices that hold the file being pulled (not their lanes), and whether each is one of the
    /// person's own.
    pub(crate) fn holder_heads(&self) -> Vec<(u64, bool)> {
        let Some(current) = self.current.as_ref() else { return Vec::new() };
        current.holders.iter().filter(|(id, h)| h.head == **id).map(|(id, h)| (*id, h.via == Via::Sync)).collect()
    }

    /// The first session `old` of a holder's group ended and `new` carries the group now (`lanes_members.rs`): the
    /// holders that were its lanes or members are `new`'s.
    pub(crate) fn head_moved(&mut self, old: u64, new: u64) {
        let Some(current) = self.current.as_mut() else { return };
        for holder in current.holders.values_mut().filter(|h| h.head == old) {
            holder.head = new;
        }
        if current.dropped.remove(&old) {
            current.dropped.insert(new);
        }
    }
}

impl State {
    /// AGAIN or SYNC messages for the file being pulled: BLOCKS FOLLOW (a holder's tree) or NONE (it cannot serve).
    /// `true` when it was one.
    pub(crate) fn pull_message(&mut self, id: u64, transfer: &str, answer: PullAnswer) -> bool {
        let Some(current) = self.pulls.current.as_mut().filter(|c| c.transfer_id == transfer) else { return false };
        let Some(holder) = current.holders.get_mut(&id) else { return false };
        current.heard_at = std::time::Instant::now();
        let now = monotonic_now();
        let follow = match answer {
            PullAnswer::Follow(root, shift) => Some((root, shift)),
            PullAnswer::Gone | PullAnswer::NotNow => None,
        };
        match follow {
            None => {
                holder.out = true;
                let (via, head) = (holder.via, holder.head);
                let asks = current.of_group().filter(|_| answer == PullAnswer::Gone).cloned();
                if current.group.is_some() && via == Via::Again {
                    self.group_files.refused(head, transfer, answer == PullAnswer::Gone);
                }
                if via == Via::Again {
                    current.said_gone |= answer == PullAnswer::Gone;
                    current.said_not_now |= answer == PullAnswer::NotNow;
                }
                if let Some(pull) = current.pull.as_mut() {
                    pull.source_down(id, now);
                }
                if current.holders.values().all(|h| h.out) {
                    // The friend no longer has it: Get again ends. One of their devices saying so is not enough while
                    // another still serves it (a phone of theirs never had the file the Mac sent).
                    let gone = current.said_gone && !current.said_not_now;
                    if gone && matches!(current.origin, Origin::Again(_)) {
                        let _ = szfriends_core::sync::set_again_state(
                            &self.store,
                            transfer,
                            szfriends_core::presentation::AgainState::Gone,
                        );
                        if let Some(current) = self.pulls.current.take() {
                            current.copy.discard();
                        }
                        self.changed();
                        self.reconsider_pulls();
                        return true;
                    }
                    self.pull_gives_up(answer == PullAnswer::Gone);
                    return true;
                }
                if let Some(file) = asks {
                    self.group_creator_gets(head, &file);
                }
                let Some(current) = self.pulls.current.as_ref() else { return true };
                if via == Via::Again && answer == PullAnswer::Gone {
                    crate::log!(
                        "pull {}: #{id} does not have it; {} other holders left",
                        &transfer[..transfer.len().min(8)],
                        current.holders.values().filter(|h| !h.out).count()
                    );
                }
            }
            Some((root, shift)) => {
                // A friend gives a group's file by the tree its author signed alone.
                let by_friend = current.group.as_ref().filter(|_| holder.via == Via::Again);
                let signed = by_friend.is_none_or(|file| file.root == root);
                if signed && current.root.is_none() && current.copy.follow(root, shift) {
                    current.root = Some((root, shift));
                }
                if signed && current.root == Some((root, shift)) {
                    holder.up = true;
                    let (route, probe, piece_asks) = (holder.route, holder.probe, holder.piece_asks);
                    if let Some(pull) = current.pull.as_mut() {
                        pull.source_up_asked(id, route, piece_asks, probe, now);
                    }
                } else {
                    holder.out = true; // another tree: not this file
                    if by_friend.is_some() {
                        self.group_files.refused(holder.head, transfer, true);
                    }
                    if current.holders.values().all(|h| h.out) {
                        self.pull_gives_up(false);
                        return true;
                    }
                }
            }
        }
        self.pull_progressed();
        true
    }

    /// HASHES and PART frames for the file being pulled; `true` when they were.
    pub(crate) fn pull_frame(&mut self, id: u64, frame: &Frame) -> bool {
        let Some(transfer) = frame.get(tag::ID).map(hex) else { return false };
        let Some(current) = self.pulls.current.as_mut().filter(|c| c.transfer_id == transfer) else { return false };
        if !current.holders.get(&id).is_some_and(|h| h.up && !h.out) {
            let state = current.holders.get(&id).map(|h| (h.up, h.out));
            crate::log!(
                "pull {}: {:?} from #{id} left aside (holder up/out {state:?})",
                &transfer[..transfer.len().min(8)],
                frame.frame_type
            );
            return false;
        }
        current.heard_at = std::time::Instant::now();
        let now = monotonic_now();
        if let Some(pull) = current.pull.as_mut() {
            pull.heard(id, now);
        }
        match frame.frame_type {
            FrameType::Hashes => {
                let (index, hashes) = (frame.integer(tag::INDEX).unwrap_or(0) as u32, frame.get(tag::HASHES));
                match current.copy.hashes(index, hashes.unwrap_or_default()) {
                    // Not the tree it named (or one that came mixed with another holder's): only this lane leaves.
                    None => {
                        self.pull_drops(|lane, _| lane == id);
                        return true;
                    }
                    // Done now, or known already: a resumed copy's map holds its leaves, so its HASHES add nothing
                    // and answer "not done", and without this its pull never got a planner and asked one block at a
                    // time, a probe each, for ever (the own-device copy stall, 2026-11-28).
                    Some(done) if current.pull.is_none() && (done || current.copy.leaves_known()) => {
                        // The tree is known: the planner starts with what is missing and every holder that serves it.
                        let (_, shift) = current.root.expect("followed");
                        let Some(geometry) = Geometry::new(current.copy_size(), shift) else { return true };
                        let missing = current.copy.missing();
                        let mut pull = Pull::new(geometry, &missing, Config::default(), now);
                        let mut serving = 0;
                        for (holder, state) in current.holders.iter().filter(|(_, h)| h.up && !h.out) {
                            pull.source_up_asked(*holder, state.route, state.piece_asks, state.probe, now);
                            serving += 1;
                        }
                        crate::log!(
                            "pull {}: tree known, {} blocks missing, {serving} holders serving",
                            &current.transfer_id[..current.transfer_id.len().min(8)],
                            missing.iter().map(|r| u64::from(r.1)).sum::<u64>()
                        );
                        current.pull = Some(pull);
                        if current.copy.is_complete() {
                            // Every block was here already (a resumed copy): nothing will arrive to complete it.
                            let wire = frame.get(tag::ID).unwrap_or_default().to_vec();
                            return self.pull_complete(id, &wire);
                        }
                    }
                    Some(_) => {}
                }
            }
            FrameType::Part => {
                let (offset, data) =
                    (frame.integer(tag::OFFSET).unwrap_or(0), frame.get(tag::DATA).unwrap_or_default());
                if let Some(pull) = current.pull.as_mut().filter(|_| !data.is_empty()) {
                    if !pull.takes(id, offset, data.len() as u64) {
                        pull.part_arrived(id, data.len() as u64, true, now);
                        self.pull_progressed();
                        return true;
                    }
                }
                let part = current.copy.part(offset, data);
                // The slices whose pieces are all here now are credited to this holder.
                let pieces = current.copy.take_arrived_pieces();
                if let Some(pull) = current.pull.as_mut().filter(|_| !pieces.is_empty()) {
                    pull.pieces_arrived(id, &pieces, now);
                }
                if matches!(part, CopyPart::Pending | CopyPart::Written(_) | CopyPart::Complete) {
                    current.holders.get_mut(&id).expect("checked").bytes += data.len() as u64;
                }
                if matches!(part, CopyPart::Pending | CopyPart::Written(_) | CopyPart::Complete | CopyPart::Late) {
                    // The receiver's write completion: the holder is moving, and its rate shows within a second. A
                    // part of a block that arrived from elsewhere meanwhile counts too: its route still carries what
                    // it was given, and without it a holder draining such parts stayed silent while they arrived.
                    if let Some(pull) = current.pull.as_mut() {
                        pull.part_arrived(id, data.len() as u64, part == CopyPart::Late, now);
                    }
                }
                let since = current.logged.0.elapsed().as_secs_f64();
                if since >= 2.0 {
                    let received = current.copy.received_bytes();
                    crate::log!(
                        "pull {} after {:.1} s: {:.1} MB of {:.1} MB here ({:.2} MB/s lately), {} WANTs for {} blocks; {}",
                        &current.transfer_id[..current.transfer_id.len().min(8)],
                        current.started.elapsed().as_secs_f64(),
                        received as f64 / 1e6,
                        current.copy.size() as f64 / 1e6,
                        received.saturating_sub(current.logged.1) as f64 / 1e6 / since,
                        current.wants,
                        current.asked_blocks,
                        current.holder_lines(),
                    );
                    current.logged = (std::time::Instant::now(), received);
                }
                match part {
                    CopyPart::Written(block) => {
                        current.holders.get_mut(&id).expect("checked").delivered += 1;
                        if let Some(pull) = current.pull.as_mut() {
                            pull.arrived(id, block, now);
                        }
                        // The holder's own window moves on its HAVE.
                        for frame in frames::have(frame.get(tag::ID).unwrap_or_default(), &[(block, 1)], &[]) {
                            self.send_on(id, &frame);
                        }
                    }
                    CopyPart::Corrupt(block) => {
                        let holders = &current.holders;
                        let device_of = |source| holders.get(&source).map_or(source, |h| h.head);
                        let rubbish = current.pull.as_mut().and_then(|pull| pull.failed(block, device_of, now));
                        crate::log!(
                            "pull {}: block {block} failed its check; {}",
                            &transfer[..transfer.len().min(8)],
                            rubbish
                                .map_or("asked of one holder".to_owned(), |device| format!("#{device} sent rubbish"))
                        );
                        if let Some(device) = rubbish {
                            current.dropped.insert(device);
                            self.pull_drops(|lane, head| lane == device || head == device);
                            return true;
                        }
                    }
                    CopyPart::Complete => {
                        current.holders.get_mut(&id).expect("checked").delivered += 1;
                        let wire = frame.get(tag::ID).unwrap_or_default().to_vec();
                        return self.pull_complete(id, &wire);
                    }
                    CopyPart::Pending | CopyPart::Late | CopyPart::Refused => {}
                }
            }
            _ => return false,
        }
        self.pull_progressed();
        true
    }

    /// The holders `which` names (by their lane and their device's session) sent what is not the file: they hear to
    /// stop and are asked nothing more in this pull; their blocks go to the others. With none left the pull ends, and
    /// is tried again only after a good while.
    fn pull_drops(&mut self, which: impl Fn(u64, u64) -> bool) {
        let Some(current) = self.pulls.current.as_mut() else { return };
        let (transfer, now) = (current.transfer_id.clone(), monotonic_now());
        let blocks = Geometry::new(current.copy_size(), current.copy.shift()).map_or(1, |g| g.blocks);
        let mut stop = Vec::new();
        for (id, holder) in current.holders.iter_mut().filter(|(id, h)| which(**id, h.head) && !h.out) {
            if holder.serves_stop(*id) {
                stop.push(*id);
            }
            holder.out = true;
            if let Some(pull) = current.pull.as_mut() {
                pull.source_down(*id, now);
            }
        }
        let left = current.holders.values().filter(|h| !h.out).count();
        crate::log!("pull {}: {} lanes dropped, {left} left", &transfer[..transfer.len().min(8)], stop.len());
        let wire = super::super::unhex(&transfer).unwrap_or_default();
        for id in stop {
            for frame in frames::have(&wire, &[(0, blocks)], &[]) {
                self.send_on(id, &frame);
            }
        }
        if left == 0 {
            self.pull_gives_up(false);
            self.pulls.not_before.insert(transfer, std::time::Instant::now() + RUBBISH_LATER);
            return;
        }
        self.pull_progressed();
    }

    pub(super) fn pull_progressed(&mut self) {
        self.drive_pull();
        self.changed();
    }

    /// Every block is here: the whole file checked against its digest, then kept; every holder hears to stop.
    pub(super) fn pull_complete(&mut self, id: u64, wire: &[u8]) -> bool {
        let Some(current) = self.pulls.current.take() else { return true };
        let blocks = current.pull.as_ref().map_or(1, |p| p.geometry().blocks);
        for (holder, state) in &current.holders {
            if state.serves_stop(*holder) {
                for frame in frames::have(wire, &[(0, blocks)], &[]) {
                    self.send_on(*holder, &frame);
                }
            }
        }
        let _ = id;
        let transfer = current.transfer_id.clone();
        let shares: Vec<String> = current
            .holders
            .values()
            .map(|h| {
                format!(
                    "{} on {} {}{}",
                    if h.via == Via::Again { "friend" } else { "own device" },
                    h.route,
                    h.delivered,
                    if h.out { " (out)" } else { "" }
                )
            })
            .collect();
        let seconds = current.started.elapsed().as_secs_f64().max(0.001);
        let megabytes = current.copy.size() as f64 / 1e6;
        crate::log!(
            "pulled a file from {} holders, blocks each: {}; {megabytes:.1} MB in {seconds:.1} s, {:.2} MB/s",
            current.holders.len(),
            shares.join(", "),
            megabytes / seconds
        );
        let kept = match current.copy.finish() {
            Some(path) => {
                let adopted = match &current.origin {
                    Origin::Again(file) => self.devices.engine.adopt_again_file(&self.store, file, &path).is_ok(),
                    Origin::Own(_) => self.devices.engine.adopt_copied_file(&self.store, &transfer, &path).is_ok(),
                    Origin::Group(file) => self.group_file_pulled(file, &path),
                };
                if !adopted {
                    crate::log!("a file pulled from its holders could not be kept");
                }
                adopted
            }
            None => {
                crate::log!("a file pulled from its holders did not check");
                false
            }
        };
        if !kept {
            // Else it would be copied again at once, for as long as the disk is full.
            self.pull_later(&transfer, true);
            if matches!(current.origin, Origin::Group(_)) {
                // Its author named a tree that is not the file's, or it cannot be kept: whole from the creator then.
                self.pulls.not_before.insert(transfer.clone(), std::time::Instant::now() + UNKEPT_LATER);
            }
        }
        // A copy of the same file by one holder (a session without fast transfers) has nothing left to do.
        for requester in self.again.requesters.values_mut() {
            requester.stop_copy(&transfer);
        }
        for exchange in self.devices.exchanges.values_mut() {
            exchange.stop_copy(&transfer);
        }
        self.pump_sync();
        self.changed();
        self.reconsider_pulls();
        true
    }

    /// A session ended: a holder of the pull leaves, and its blocks go to the others.
    pub(crate) fn pull_session_closed(&mut self, id: u64) {
        let Some(current) = self.pulls.current.as_mut() else { return };
        if let Some(holder) = current.holders.remove(&id) {
            if holder.head != id {
                let who = if holder.via == Via::Again { "friend" } else { "own device" };
                crate::log!("pull: the {} lane #{id} of {who} #{} left the pull", holder.route, holder.head);
            }
            if let Some(pull) = current.pull.as_mut() {
                pull.source_down(id, monotonic_now());
            }
            if current.holders.values().all(|h| h.out) {
                // No holder right now: the next session with one starts the copy again at once (the tick, or the
                // session coming up). Waiting NOT_NOW here held it 5 s after every change of route, though nobody
                // had refused it.
                self.stop_pull();
                return;
            }
        }
        self.drive_pull();
    }

    /// Tries this one again after a while. A sticker, which nobody pressed Get for, waits longer when trying again soon
    /// is no use (`lasting`): it cannot be kept here, or the other device does not have it.
    fn pull_later(&mut self, transfer: &str, lasting: bool) {
        let sticker = lasting && szfriends_core::store::stickers::get(self.store.connection(), transfer).is_some();
        let wait = if sticker { STICKER_LATER } else { NOT_NOW };
        self.pulls.not_before.insert(transfer.to_owned(), std::time::Instant::now() + wait);
    }

    /// Nobody left to ask: what arrived waits in its map, and the file is tried again later.
    pub(super) fn pull_gives_up(&mut self, gone: bool) {
        if let Some(current) = self.pulls.current.take() {
            self.pull_later(&current.transfer_id, gone);
            if let Some(file) = current.of_group() {
                self.group_files.stands_still(&file.copy, current.copy.arrived_bytes());
            }
            current.copy.pause();
        }
        self.changed();
    }

    /// A pull none of whose holders sent anything for a while (a serve that ended on the other side, a tree that never
    /// came): the copy stays as it is and each holder still in it is asked again for one missing block, which brings
    /// its tree back and restarts a serve that ended, after 10, 20 and 40 s of silence. Reopening the copy instead
    /// re-read its blocks from disk and left the holders' serves running unannounced. Silent through all three, the
    /// pull steps aside as Cancel stops it (its holders hear a HAVE of every block) and is tried again later, so a
    /// copy behind it is not held up for ever.
    pub(super) fn unstick_pull(&mut self) {
        let Some(current) = self.pulls.current.as_mut() else { return };
        if current.asked_again_at.is_some_and(|at| current.heard_at > at) {
            current.stalls = 0; // heard since the last round
        }
        let since = current.asked_again_at.map_or(current.heard_at, |at| at.max(current.heard_at));
        let wait = STALL_AFTER * 2u32.pow(current.stalls.min(STALL_ROUNDS - 1));
        if since.elapsed() < wait {
            return;
        }
        let transfer = current.transfer_id.clone();
        let here = current.copy.received_bytes() as f64 / 1e6;
        if current.stalls >= STALL_ROUNDS {
            crate::log!(
                "pull {}: nothing from its holders after {STALL_ROUNDS} asks, {here:.1} MB here; steps aside",
                &transfer[..transfer.len().min(8)]
            );
            self.pull_later(&transfer, false);
            self.stop_pull();
            return;
        }
        current.stalls += 1;
        current.asked_again_at = Some(std::time::Instant::now());
        let (shift, missing) = (current.copy.shift(), current.copy.missing());
        let mut asks = Vec::new();
        for (id, holder) in current.holders.iter().filter(|(_, h)| !h.out) {
            asks.push((*id, holder.via, nth_block(&missing, current.probes).unwrap_or(0)));
            current.probes += 1;
        }
        crate::log!(
            "pull {}: nothing from its holders for {} s, {here:.1} MB here; {} asked again",
            &transfer[..transfer.len().min(8)],
            wait.as_secs(),
            asks.len()
        );
        for (id, via, block) in asks {
            self.ask_holder(id, via, &transfer, shift, vec![(block, 1)]);
        }
    }

    /// Session `id` is a holder of the pull running now that owes it blocks: watched for silence like a session that
    /// carries a transfer, so one whose route died closes and the pull goes on with whoever serves next.
    pub(crate) fn pull_awaits(&self, id: u64) -> bool {
        let Some(current) = self.pulls.current.as_ref() else { return false };
        current.holders.get(&id).is_some_and(|h| h.up && !h.out)
            && current.pull.as_ref().is_some_and(|pull| pull.awaits(id))
    }

    /// Bytes arrived on session `id`: when it is a holder of the pull running now, it is moving (a slow route's
    /// parts take seconds each to arrive whole).
    pub(crate) fn pull_bytes_from(&mut self, id: u64) {
        let Some(current) = self.pulls.current.as_mut() else { return };
        if !current.holders.get(&id).is_some_and(|h| h.up && !h.out) {
            return;
        }
        let recovered = current.pull.as_mut().is_some_and(|pull| pull.bytes_from(id, monotonic_now()));
        if recovered {
            self.drive_pull();
        }
    }

    /// The pull's timers (silent holders, the endgame).
    pub(crate) fn pull_due(&self) -> Option<Duration> {
        self.pulls.current.as_ref()?.pull.as_ref()?.next_timer()
    }

    /// What a group's file shows while the pull runs: its bytes here, and how many come in a second.
    pub(crate) fn pull_progress(&self, transfer: &str) -> Option<(u64, f64)> {
        let current = self.pulls.current.as_ref().filter(|c| c.transfer_id == transfer)?;
        let (here, seconds) = (current.copy.arrived_bytes(), current.started.elapsed().as_secs_f64());
        let came: u64 = current.holders.values().map(|h| h.bytes).sum();
        Some((here, if seconds >= 1.0 && came > 0 { came as f64 / seconds } else { 0.0 }))
    }

    /// What the item shows while the pull runs.
    pub(crate) fn pull_fraction(&self, transfer: &str) -> Option<f64> {
        let current = self.pulls.current.as_ref().filter(|c| c.transfer_id == transfer)?;
        let size = current.copy_size();
        Some(if size > 0 { current.copy.arrived_bytes() as f64 / size as f64 } else { 0.0 })
    }
}

impl PullCopy {
    /// Each holder's share so far for the progress line: who, on which route, and how much.
    fn holder_lines(&self) -> String {
        let lines: Vec<String> = self
            .holders
            .iter()
            .map(|(id, h)| {
                let who = match (h.via, h.head == *id) {
                    (Via::Again, true) => format!("friend #{id}"),
                    (Via::Again, false) => format!("friend #{} lane #{id}", h.head),
                    (Via::Sync, true) => format!("own device #{id}"),
                    (Via::Sync, false) => format!("own device #{} lane #{id}", h.head),
                };
                let state = if h.out {
                    " (out)"
                } else if !h.up {
                    " (asked)"
                } else {
                    ""
                };
                let planner = self.pull.as_ref().map(|p| format!(" ({})", p.describe_source(*id))).unwrap_or_default();
                format!("{who} on {} {:.2} MB{state}{planner}", h.route, h.bytes as f64 / 1e6)
            })
            .collect();
        lines.join(", ")
    }
}
