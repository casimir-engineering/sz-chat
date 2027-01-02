//! One file pulled from every device that holds it at once (ADR 0018 § 9.6), in the Rust helper: Get again from a
//! friend's devices (AGAIN 4 and 5), and a copy from the person's own devices (SYNC 7 and 8) together with the friend
//! who sent the file. WP6's planner (`transfer::pull`) gives each holder 256 KiB slices by its measured speed; this
//! file asks for them (by pieces of a holder that sets capability bit 9, by whole blocks of one without), takes what
//! arrives into one copy by blocks (`transfer::block_copy`, which resumes from its map after a cut or a restart), and
//! drops a holder that leaves, whose slices the others then serve.
//!
//! Holders must hold the same file: each serves only after checking its bytes against the file's digest (a stale
//! version is answered NONE), and one whose tree differs from the copy's is not asked again. Only on sessions that
//! negotiated fast transfers, and only while copies go by blocks (`State::copies_by_blocks`); otherwise the
//! requesters of `again.rs` and the sync exchange copy as before, from one holder.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use szfriends_core::session::monotonic_now;
use szfriends_core::store::sync_files::SyncFile;
use szfriends_core::sync::{AgainFile, AgainMessage};
use szfriends_core::transfer::block_copy::{map_of, BlockCopy, CopyPart};
use szfriends_core::store::{groups::files::Shared, sync_files};
use szfriends_core::transfer::copies::CopyMessage;
use szfriends_core::transfer::pull::{Pull, PullAction};
use szfriends_core::transfer::scheduler::Config;
use szfriends_core::transfer::{frames, Geometry};
use szfriends_core::wire::{tag, Frame, FrameType, RouteMethod};

use super::{hex, State};

/// What a pull copies: a file a friend sent (Get again), or one of the person's files another device holds.
#[derive(Debug, Clone)]
pub enum Origin {
    Again(AgainFile),
    Own(SyncFile),
    /// A file of a group, from its creator and friends who have it (`group_pulls.rs`).
    Group(Shared),
}

/// How a holder is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Via {
    Again,
    Sync,
}

#[derive(Debug)]
struct Holder {
    via: Via,
    route: RouteMethod,
    /// The device's session: itself, or the one whose group this lane is of (own_lanes.rs).
    head: u64,
    /// Bytes of its parts written to the copy, for the log.
    bytes: u64,
    /// Its BLOCKS FOLLOW named the copy's tree: it serves.
    up: bool,
    /// It answered NONE, its tree is not the copy's, or it sent rubbish: not asked again in this pull.
    out: bool,
    /// Blocks it completed.
    delivered: u32,
    /// The block it was first asked for (which brings its tree), and when: the planner counts it as asked.
    probe: Option<(u32, Duration)>,
    /// Its session set capability bit 9: it may be asked for pieces (a slice at a time) rather than whole blocks.
    piece_asks: bool,
}

impl Holder {
    /// Whether it hears the HAVE that stops a pull: not when out, nor a lane that never served (a released helper
    /// answers a lane's ask on its session, and the Mac's took a HAVE on a lane it serves nothing on for an error).
    pub(crate) fn serves_stop(&self, id: u64) -> bool {
        !self.out && (self.up || self.head == id)
    }
}

/// How long a pull waits on silent holders before it asks them again (unstick_pull), doubled for each round nobody
/// answers: 10, 20 then 40 s.
const STALL_AFTER: std::time::Duration = std::time::Duration::from_secs(10);
const STALL_ROUNDS: u32 = 3;

#[derive(Debug)]
pub struct PullCopy {
    pub transfer_id: String,
    origin: Origin,
    /// What the group knows of it, when it is a file of one: friends there may give it as well.
    group: Option<Shared>,
    copy: BlockCopy,
    pull: Option<Pull>,
    root: Option<([u8; 32], u8)>,
    holders: BTreeMap<u64, Holder>,
    /// The sessions of devices that sent rubbish: a lane opened to one later does not join either.
    dropped: BTreeSet<u64>,
    /// Blocks asked of a holder before the planner knew the tree, one each, so every holder sends its tree.
    probes: u32,
    /// When the pull started, for the log's rate.
    pub(crate) started: std::time::Instant,
    /// For the log's progress lines: WANTs sent, blocks asked in them, the last line's time and bytes.
    pub(crate) wants: u32,
    pub(crate) asked_blocks: u64,
    pub(crate) logged: (std::time::Instant, u64),
    /// When a holder last sent anything for this pull (its tree, HASHES, a PART), for the stall watchdog.
    pub(crate) heard_at: std::time::Instant,
    /// The watchdog's rounds since a holder last sent anything, and when it last asked them again.
    stalls: u32,
    asked_again_at: Option<std::time::Instant>,
    /// What the friend's devices answered that could not serve it: one said it no longer has the file, one said not
    /// now. Get again ends as gone only once every holder is out, none said not now, and one said gone.
    pub(crate) said_gone: bool,
    pub(crate) said_not_now: bool,
}

/// The pull running now (one file at a time, as the requesters copy).
#[derive(Debug, Default)]
pub struct PullArea {
    pub current: Option<PullCopy>,
    /// Files no holder could give just now, and when they may be tried again.
    not_before: BTreeMap<String, std::time::Instant>,
    /// When a running background copy last looked for a Get again waiting behind it.
    checked_at: Option<std::time::Instant>,
}

impl PullArea {
    /// When the first file no holder could give may be tried again.
    pub(crate) fn next_try(&self) -> Option<std::time::Instant> {
        self.not_before.values().min().copied()
    }

    /// Someone is looking at it now: it does not wait any longer.
    pub(crate) fn try_now(&mut self, transfer: &str) {
        self.not_before.remove(transfer);
    }

    /// Tried again later only.
    pub(crate) fn waits(&self, transfer: &str) -> bool {
        self.not_before.contains_key(transfer)
    }

    /// The devices (their sessions) that serve `transfer` in the pull running now.
    pub(crate) fn serving(&self, transfer: &str) -> Vec<u64> {
        let current = self.current.iter().filter(|c| c.transfer_id == transfer);
        current.flat_map(|c| c.holders.values()).filter(|h| h.up && !h.out).map(|h| h.head).collect()
    }

    /// Something for the pull running now came within `time`.
    pub(crate) fn heard_within(&self, time: std::time::Duration) -> bool {
        self.current.as_ref().is_some_and(|c| c.heard_at.elapsed() < time)
    }

    /// How many devices serve `transfer` in the pull running now, and how many of them are the person's own
    /// computers ("From 2 of your computers").
    pub(crate) fn holders(&self, transfer: &str) -> (u32, u32) {
        self.current.as_ref().filter(|c| c.transfer_id == transfer).map_or((0, 0), |c| {
            // A device serving on its session and a lane counts once.
            let serving: BTreeMap<u64, Via> =
                c.holders.values().filter(|h| h.up && !h.out).map(|h| (h.head, h.via)).collect();
            serving.values().fold((0, 0), |(all, own), via| (all + 1, own + u32::from(*via == Via::Sync)))
        })
    }
}

/// How often a copy running by itself looks for a Get again the person asked for meanwhile.
const PREEMPT_CHECK: Duration = Duration::from_millis(250);

/// What runs now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Running {
    /// Get again, or a copy the person asked for with Get.
    Asked,
    /// One of many the person asked for together.
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Keep,
    /// The background copy steps aside for a Get again the person asked for.
    Preempt,
    StartAgain,
    StartOwn,
}

/// The order people wait in: a Get again they asked for first, then copies from their own devices (one asked for by
/// itself before those asked for together, which `files_wanted` already orders); what they ask for by itself
/// pre-empts one of many. `own` is `Some(by itself)` when an own-device copy waits.
fn decide(running: Option<Running>, again_waiting: bool, own: Option<bool>) -> Decision {
    match running {
        Some(Running::Background) if again_waiting || own == Some(true) => Decision::Preempt,
        Some(_) => Decision::Keep,
        None if again_waiting => Decision::StartAgain,
        None if own.is_some() => Decision::StartOwn,
        None => Decision::Keep,
    }
}

/// A file no holder could give is tried again after this long.
const NOT_NOW: Duration = Duration::from_secs(5);
const STICKER_LATER: Duration = Duration::from_secs(300);
/// ... and after this long when what the last holder sent was rubbish.
const RUBBISH_LATER: Duration = Duration::from_secs(300);
/// ... and after this long when it all came, and was not the file or could not be kept.
const UNKEPT_LATER: Duration = Duration::from_secs(3600);
/// A copy from the person's own devices asks the friend who sent the file too from this size: every file, now that
/// both helpers free a friend's one-file-at-a-time slot as soon as a copy by blocks is acknowledged (WP4).
const FRIEND_HELPS_FROM: u64 = 0;

impl Origin {
    fn transfer_id(&self) -> &str {
        match self {
            Self::Again(f) => &f.transfer_id,
            Self::Own(f) => &f.transfer_id,
            Self::Group(f) => &f.copy,
        }
    }

    fn size_digest(&self) -> (u64, Option<[u8; 32]>) {
        match self {
            Self::Again(f) => (f.size, f.digest.clone().try_into().ok()),
            Self::Own(f) => (f.size, f.digest.clone().try_into().ok()),
            Self::Group(f) => (f.size, Some(f.digest)),
        }
    }

    /// The friend who sent it, when they can give it again (a file the person received, not one they sent; for a
    /// copy from the person's own devices, only a large one).
    fn friend_conversation(&self) -> Option<&str> {
        match self {
            Self::Again(f) => Some(&f.conversation_id),
            Self::Own(f) => (!f.outgoing && f.size >= FRIEND_HELPS_FROM).then_some(f.conversation_id.as_str()),
            Self::Group(_) => None,
        }
    }
}

impl State {
    /// Whether copies on this session are the pull's to make (fast transfers and copies by blocks).
    pub(crate) fn pulls_copies(&self, id: u64) -> bool {
        self.copies_by_blocks && self.fast_session(id)
    }

    /// Starts the next pull when none runs, and asks every holder that can serve it now.
    pub(crate) fn reconsider_pulls(&mut self) {
        if !self.copies_by_blocks {
            return;
        }
        self.preempt_for_asked();
        self.unstick_pull();
        if self.pulls.current.is_none() {
            self.start_pull();
        }
        self.attach_holders();
        self.drive_pull();
    }

    /// What could be pulled now, by who waits on it: a Get again the person asked a friend for, and the first copy
    /// from the person's own devices (asked for with Get, or copying by itself).
    fn candidates(&mut self) -> (Option<AgainFile>, Option<(SyncFile, bool)>) {
        let now = std::time::Instant::now();
        self.pulls.not_before.retain(|_, at| *at > now);
        let waiting = |id: &str| self.pulls.not_before.contains_key(id);
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        let again = ids.into_iter().filter(|id| self.pulls_copies(*id)).find_map(|id| {
            let conversation = self.again_session_conversation(id)?;
            AgainFile::asked(&self.store, &conversation).into_iter().find(|f| !waiting(&f.transfer_id))
        });
        // Without a fast own-device exchange no file in the catalogue can be fetched.
        if !self.devices.exchanges.keys().any(|&id| self.pulls_copies(id)) {
            return (again, None);
        }
        let own = self.devices.engine.files_wanted(&self.store).into_iter().find(|file| {
            !waiting(&file.transfer_id)
                && self
                    .devices
                    .exchanges
                    .iter()
                    .any(|(id, e)| self.pulls_copies(*id) && file.holders.contains(e.peer_key()))
        });
        let own = own.map(|file| {
            let with_others = self.devices.engine.is_file_requested_with_others(&self.store, &file.transfer_id);
            (file, !with_others)
        });
        (again, own)
    }

    /// A Get again the person asked for, waiting behind a copy that runs by itself: the copy steps aside (what
    /// arrived stays in its map, its holders stop) and is pulled again afterwards. Looked at four times a second.
    fn preempt_for_asked(&mut self) {
        let Some(current) = self.pulls.current.as_ref() else { return };
        let running = match &current.origin {
            Origin::Own(file)
                if self.devices.engine.is_file_requested_with_others(&self.store, &file.transfer_id) =>
            {
                Running::Background
            }
            _ => Running::Asked,
        };
        let now = std::time::Instant::now();
        // Only a copy running by itself can step aside; the lookup it needs runs at most four times a second.
        if running == Running::Asked || self.pulls.checked_at.is_some_and(|at| now.duration_since(at) < PREEMPT_CHECK) {
            return;
        }
        self.pulls.checked_at = Some(now);
        let (again, own) = self.candidates();
        if decide(Some(running), again.is_some(), own.map(|(_, by_itself)| by_itself)) != Decision::Preempt {
            return;
        }
        self.stop_pull();
    }

    /// The running pull stops: what arrived stays in its map, and its holders hear to stop (a HAVE of every block,
    /// so their serves end and their You rows stop saying the file is being copied).
    pub(super) fn stop_pull(&mut self) {
        let Some(current) = self.pulls.current.take() else { return };
        if let Some(wire) = super::unhex(&current.transfer_id) {
            let blocks = Geometry::new(current.copy_size(), current.copy.shift()).map_or(1, |g| g.blocks);
            for (holder, state) in &current.holders {
                if state.serves_stop(*holder) {
                    for frame in frames::have(&wire, &[(0, blocks)], &[]) {
                        self.send_on(*holder, &frame);
                    }
                }
            }
        }
        if let Some(file) = current.of_group() {
            self.group_files.stands_still(&file.copy, current.copy.arrived_bytes());
        }
        current.copy.pause();
        self.changed();
    }

    /// Cancel: the pull of a file nobody waits on anymore stops (a copy that runs by itself goes on).
    pub(crate) fn pull_not_wanted(&mut self, transfer_id: &str) {
        let Some(current) = self.pulls.current.as_ref().filter(|c| c.transfer_id == transfer_id) else { return };
        let wanted = match &current.origin {
            Origin::Again(_) => false,
            Origin::Own(_) => {
                self.devices.engine.files_wanted(&self.store).iter().any(|f| f.transfer_id == transfer_id)
            }
            Origin::Group(file) => self.store.group_file_awaited(&file.fid),
        };
        if !wanted {
            self.stop_pull();
            self.reconsider_pulls();
        }
    }

    /// Where what arrived of a pulled file waits.
    pub(super) fn pull_path(&self, transfer: &str) -> Option<std::path::PathBuf> {
        let partial = self.devices.engine.again_partial_path(transfer).parent()?.to_path_buf();
        Some(partial.join(format!("pull-{transfer}")))
    }

    fn start_pull(&mut self) {
        let (again, own) = self.candidates();
        let asked_own = own.as_ref().map(|(_, asked)| *asked);
        let origin = match decide(None, again.is_some(), asked_own) {
            Decision::StartAgain => again.map(Origin::Again),
            Decision::StartOwn => own.map(|(file, _)| Origin::Own(file)),
            Decision::Keep | Decision::Preempt => None,
        };
        let Some(origin) = origin.or_else(|| self.next_group_pull().map(Origin::Group)) else { return };
        let group = match &origin {
            Origin::Group(file) => Some(file.clone()),
            Origin::Own(file) => self.store.shared_group_file(&file.transfer_id),
            Origin::Again(_) => None,
        };
        let (size, Some(digest)) = origin.size_digest() else { return };
        let Some(path) = self.pull_path(origin.transfer_id()) else { return };
        if path.parent().is_none_or(|partial| std::fs::create_dir_all(partial).is_err()) {
            return;
        }
        let Ok(mut copy) = BlockCopy::open(size, digest, path.clone(), map_of(&path)) else { return };
        // The author signed the tree of a group's file: whoever names another one does not have it. Not so among the
        // person's own devices: what they have was checked by its digest, whatever tree the author named.
        let shift = copy.shift();
        let signed = group.as_ref().filter(|_| matches!(origin, Origin::Group(_))).map(|file| file.root);
        let root = signed.filter(|root| copy.follow(*root, shift)).map(|root| (root, shift));
        self.pulls.current = Some(PullCopy {
            transfer_id: origin.transfer_id().to_owned(),
            origin,
            group,
            copy,
            pull: None,
            root,
            holders: BTreeMap::new(),
            dropped: BTreeSet::new(),
            probes: 0,
            started: std::time::Instant::now(),
            wants: 0,
            asked_blocks: 0,
            logged: (std::time::Instant::now(), 0),
            heard_at: std::time::Instant::now(),
            stalls: 0,
            asked_again_at: None,
            said_gone: false,
            said_not_now: false,
        });
        // A copy resumed whole (its map holds every block): nobody needs asking, and nobody would answer with the
        // PART that completes it, so without this it waited on its holders for ever.
        if self.pulls.current.as_ref().is_some_and(|c| c.copy.is_complete()) {
            let wire = self.pulls.current.as_ref().and_then(|c| super::unhex(&c.transfer_id)).unwrap_or_default();
            self.pull_complete(0, &wire);
        }
    }

    /// Every live session that can serve the file and is not asked yet gets its first WANT BLOCKS: one block, so it
    /// answers with its tree.
    fn attach_holders(&mut self) {
        let Some(current) = self.pulls.current.as_ref() else { return };
        let mut found: Vec<(u64, Via, u64)> = Vec::new();
        let own_holders = match &current.origin {
            Origin::Own(file) => file.holders.clone(),
            Origin::Group(file) => {
                let record = sync_files::sync_file(self.store.connection(), &file.copy).ok().flatten();
                record.map(|file| file.holders).unwrap_or_default()
            }
            Origin::Again(_) => Vec::new(),
        };
        if !own_holders.is_empty() {
            for (id, exchange) in &self.devices.exchanges {
                if self.pulls_copies(*id) && own_holders.contains(exchange.peer_key()) {
                    found.push((*id, Via::Sync, *id));
                    // Its live lanes (own_lanes.rs: Bluetooth beside a slow route) serve as holders of their own.
                    let group = self.sessions.groups.by_head.get(id).filter(|g| g.device.is_some());
                    for (lane, ..) in group.into_iter().flat_map(|g| g.lanes.live()).filter(|(lane, ..)| lane != id) {
                        found.push((lane, Via::Sync, *id));
                    }
                }
            }
        }
        let mut friends: Vec<u64> = current.group.as_ref().map(|file| self.group_givers(file)).unwrap_or_default();
        if let Some(friend) = current.origin.friend_conversation().filter(|_| current.group.is_none()) {
            let gives = |id: &u64| {
                self.pulls_copies(*id) && self.again_session_conversation(*id).as_deref() == Some(friend)
            };
            friends.extend(self.sessions.map.keys().copied().filter(gives));
        }
        for id in friends {
            found.push((id, Via::Again, id));
            // Its group's live lanes (own_lanes.rs: one the pull asked for, or one a transfer opened) serve as
            // holders of their own; a released helper answers on the session instead.
            let group = self.sessions.groups.by_head.get(&id).filter(|g| g.device.is_none());
            for (lane, ..) in group.into_iter().flat_map(|g| g.lanes.live()).filter(|(lane, ..)| *lane != id) {
                found.push((lane, Via::Again, id));
            }
        }
        for (id, via, head) in found {
            let Some(current) = self.pulls.current.as_mut() else { return };
            if current.holders.contains_key(&id) || current.dropped.contains(&head) {
                continue;
            }
            let route = self.sessions.map.get(&id).map_or(RouteMethod::Lan, |s| s.meta.race_route(&s.channel));
            let piece_asks = self.sessions.map.get(&id).is_some_and(|s| s.channel.piece_asks());
            let missing = current.copy.missing();
            let probe = nth_block(&missing, current.probes).unwrap_or(0);
            current.probes += 1;
            let probe = Some((probe, monotonic_now()));
            current.holders.insert(
                id,
                Holder { via, route, head, bytes: 0, up: false, out: false, delivered: 0, probe, piece_asks },
            );
            let shift = current.copy.shift();
            let transfer = current.transfer_id.clone();
            let block = probe.map_or(0, |(block, _)| block);
            self.ask_holder(id, via, &transfer, shift, vec![(block, 1)]);
            if head != id {
                self.trace_copy_lane(id, "joins the pull as a holder, asked for one block");
            }
        }
    }

    fn ask_holder(&mut self, id: u64, via: Via, transfer: &str, shift: u8, ranges: Vec<(u32, u32)>) {
        if let Some(current) = self.pulls.current.as_mut() {
            current.wants += 1;
            current.asked_blocks += ranges.iter().map(|r| u64::from(r.1)).sum::<u64>();
        }
        let message = CopyMessage::WantBlocks { id: transfer.to_owned(), shift, ranges };
        let frame = match via {
            Via::Again => message.encode_again().map(|m| Frame::new(FrameType::Again).with(tag::AGAIN, m)),
            Via::Sync => message.encode_sync().map(|m| Frame::new(FrameType::Sync).with(tag::SYNC, m)),
        };
        if let Some(frame) = frame {
            self.send_on(id, &frame);
        }
    }

    /// The planner's decisions, sent: WANT BLOCKS to the holders it gave blocks, HAVE to those it took them from.
    fn drive_pull(&mut self) {
        let now = monotonic_now();
        let Some(current) = self.pulls.current.as_mut() else { return };
        let Some(pull) = current.pull.as_mut() else { return };
        pull.tick(now);
        let actions = pull.take_actions();
        let (transfer, shift) = (current.transfer_id.clone(), current.copy.shift());
        if !actions.is_empty() {
            let (mut blocks, mut pieces) = (0u64, 0u64);
            for action in &actions {
                if let PullAction::Want { ranges, pieces: asked, .. } = action {
                    blocks += ranges.iter().map(|r| u64::from(r.1)).sum::<u64>();
                    pieces += asked.iter().map(|r| u64::from(r.1)).sum::<u64>();
                }
            }
            crate::log!(
                "pull {}: planner asks {blocks} blocks and {pieces} pieces in {} actions",
                &transfer[..transfer.len().min(8)],
                actions.len()
            );
        }
        let wire = super::unhex(&transfer).unwrap_or_default();
        for action in actions {
            match action {
                PullAction::Want { source, ranges, pieces } => {
                    let holder = self.pulls.current.as_ref().and_then(|c| c.holders.get(&source));
                    let Some((via, piece_asks)) = holder.map(|h| (h.via, h.piece_asks)) else { continue };
                    if !ranges.is_empty() {
                        self.ask_holder(source, via, &transfer, shift, ranges);
                    }
                    // A slice's pieces, asked on the session or lane that serves the file (capability bit 9).
                    if piece_asks && !pieces.is_empty() && wire.len() == 16 {
                        if let Some(current) = self.pulls.current.as_mut() {
                            current.wants += 1;
                        }
                        for frame in frames::want_with_pieces(&wire, &[], &pieces) {
                            self.send_on(source, &frame);
                        }
                    }
                }
                PullAction::Have { source, ranges, pieces } => {
                    let piece_asks =
                        self.pulls.current.as_ref().and_then(|c| c.holders.get(&source)).is_some_and(|h| h.piece_asks);
                    let pieces = if piece_asks { pieces } else { Vec::new() };
                    if wire.len() == 16 {
                        for frame in frames::have_with_pieces(&wire, &ranges, &[], &pieces) {
                            self.send_on(source, &frame);
                        }
                    }
                }
                PullAction::OpenLane { route } => self.pull_wants_lane(route),
            }
        }
    }
}

impl PullCopy {
    /// The group's file this is, when friends give it.
    pub(super) fn of_group(&self) -> Option<&Shared> {
        match &self.origin {
            Origin::Group(file) => Some(file),
            Origin::Again(_) | Origin::Own(_) => None,
        }
    }

    fn copy_size(&self) -> u64 {
        self.origin.size_digest().0
    }
}

/// The `n`th block of `ranges` (wrapping), so each holder's first ask is a different block.
fn nth_block(ranges: &[(u32, u32)], n: u32) -> Option<u32> {
    let total: u64 = ranges.iter().map(|(_, c)| u64::from(*c)).sum();
    if total == 0 {
        return None;
    }
    let mut left = u64::from(n) % total;
    for &(first, count) in ranges {
        if left < u64::from(count) {
            return Some(first + left as u32);
        }
        left -= u64::from(count);
    }
    None
}

/// A holder's answer to a pull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PullAnswer {
    /// BLOCKS FOLLOW: its tree.
    Follow([u8; 32], u8),
    /// NONE: it does not have the file (or not this version of it).
    Gone,
    /// NONE "not now".
    NotNow,
}

/// AGAIN messages of a pull.
pub(crate) fn again_pull_message(message: &AgainMessage) -> Option<(String, PullAnswer)> {
    match message {
        AgainMessage::BlocksFollow { id, root, shift } => Some((id.clone(), PullAnswer::Follow(*root, *shift))),
        AgainMessage::None { id, reason: 0 } => Some((id.clone(), PullAnswer::Gone)),
        AgainMessage::None { id, .. } => Some((id.clone(), PullAnswer::NotNow)),
        _ => None,
    }
}

/// SYNC messages of a pull: BLOCKS FOLLOW (8) or NONE (6).
pub(crate) fn sync_pull_message(message: &[u8]) -> Option<(String, PullAnswer)> {
    if let Some(CopyMessage::BlocksFollow { id, root, shift }) = CopyMessage::decode_sync(message) {
        return Some((id, PullAnswer::Follow(root, shift)));
    }
    let (&kind, rest) = message.split_first()?;
    let (&length, rest) = rest.split_first()?;
    (kind == 6 && rest.len() == usize::from(length))
        .then(|| (String::from_utf8_lossy(rest).into_owned(), PullAnswer::Gone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_get_again_the_person_asked_for_goes_before_copies_waiting_in_line() {
        // A copy between own devices waits in line, then the person asks a friend for a file again: Get again starts.
        assert_eq!(decide(None, true, Some(false)), Decision::StartAgain);
        assert_eq!(decide(None, true, Some(true)), Decision::StartAgain);
        assert_eq!(decide(None, false, Some(false)), Decision::StartOwn);
        // A copy running by itself steps aside for it; one the person asked for (Get) or a Get again runs on.
        assert_eq!(decide(Some(Running::Background), true, Some(false)), Decision::Preempt);
        assert_eq!(decide(Some(Running::Asked), true, Some(false)), Decision::Keep);
        assert_eq!(decide(Some(Running::Background), false, Some(false)), Decision::Keep);
        assert_eq!(decide(None, false, None), Decision::Keep);
    }
}

#[path = "pulls_answers.rs"]
mod answers;
