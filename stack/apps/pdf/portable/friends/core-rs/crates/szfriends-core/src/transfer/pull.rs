//! Fetching one file's blocks from several sources at once (ADR 0018 § 9.6, WP6), sans-IO: the same file (the same
//! tree root) held by several devices, the friend's or this person's own, asked for in parts so that each part
//! crosses one route about once and every holder serves at its own speed. It applies where the receiver asks for
//! blocks itself: Get again (AGAIN 4 and 5), copies between one person's devices (SYNC 7 and 8), and the person's other
//! devices filling from the one that accepted a friend's file and from the friend.
//!
//! The receiver drives WP2's scheduler with each source as a lane, in 256 KiB slices (`slices.rs`), so what a slow
//! source is given is sized to its rate: a Bluetooth lane at 90 KB/s takes a slice in about 3 s, where a 1 MiB block
//! took 12. A slice the scheduler gives a source that takes piece asks (capability bit 9) is asked as that slice's
//! pieces (a WANT with Pieces); one given a source without them is asked as its whole block (WANT BLOCKS), and the
//! block's other slices go to that source with it, as it sends them anyway. A source's first ask (one block, which
//! brings its tree) counts as asked; of a source that takes piece asks only its first slice is kept, and the rest of the
//! block is dropped there by a HAVE's Pieces. A slice is credited to the source whose part completed it, once every one
//! of its pieces arrived (from any source); blocks are still checked whole against their leaves, and a block that
//! fails is wanted again whole. A copy the scheduler cancels (it arrived from elsewhere) is reported to its source as a
//! HAVE (its pieces, or its whole block once none of that block is asked there), so the source stops. A source that
//! closes or falls silent gives its slices back to the others, and the endgame asks a second source for a slice only
//! when it would finish it sooner. Every part written to the copy is reported too ([`Pull::part_arrived`]): it keeps a
//! slow source from looking silent, and measures it within a second. The scheduler's request for a Bluetooth lane
//! reaches the driver ([`PullAction::OpenLane`]), which may dial one to a holder; the lane then joins the pull as a
//! source of its own. A source that sends rubbish is found out ([`Pull::failed`]) and dropped by the driver. Nothing
//! here is on the wire: WANT BLOCKS, WANT, HAVE and PART are the ADR's.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::time::Duration;

use szfriends_wire::consts::PIECE_SHIFT;
use szfriends_wire::RouteMethod;

use super::geometry::Geometry;
use super::scheduler::{Action, Config, Scheduler};
use super::slices::{unit_geometry, SLICE_SHIFT};
use crate::session::lanes::{LaneEvent, LaneRequest};

/// A source: a session with a device that holds the file, as the driver names it.
pub type SourceId = u64;

const KEY: u64 = 0;

/// How long a block that failed its check stays with one source.
const SINGLE_FOR: Duration = Duration::from_secs(10);
/// A block that failed this often, each time with parts of several devices, costs one of them its place.
const MIXED_FAILURES: u32 = 3;

/// What to tell a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullAction {
    /// Ask for these blocks whole (WANT BLOCKS, or on a session that already serves the file, more of it) and these
    /// pieces (a WANT with Pieces: only of a source that takes piece asks).
    Want { source: SourceId, ranges: Vec<(u32, u32)>, pieces: Vec<(u32, u32)> },
    /// These blocks (Ranges) and pieces (Pieces, only to a source that takes piece asks) are here or come from
    /// elsewhere: a HAVE, so the source drops what it has not sent of them.
    Have { source: SourceId, ranges: Vec<(u32, u32)>, pieces: Vec<(u32, u32)> },
    /// The scheduler asks for a lane on this route (Bluetooth beside slow sources): the driver may open one to a
    /// holder it can reach there, and adds it as a source once it serves.
    OpenLane { route: RouteMethod },
}

#[derive(Debug)]
pub struct Pull {
    scheduler: Scheduler,
    geometry: Geometry,
    /// The scheduler's units: 256 KiB slices of the file.
    units: Geometry,
    /// The slices each source was asked for and has not delivered or been told about.
    asked: BTreeMap<SourceId, BTreeSet<u32>>,
    /// Sources that take piece asks (capability bit 9).
    piece_asks: BTreeSet<SourceId>,
    /// Blocks asked whole of each source without piece asks, while any of their slices is asked there.
    whole: BTreeMap<SourceId, BTreeSet<u32>>,
    /// When each slice was asked of each source: its arrival then measures that source's round trip, asking included.
    /// Credited at arrival alone, every round trip read 0 and the lane stayed at its floor; by slice alone, a slice asked
    /// again of a second source (the endgame) credited the first with the second's time.
    asked_at: BTreeMap<(u32, SourceId), Duration>,
    /// Pieces that arrived of slices still wanted, one bit each.
    arrived: HashMap<u32, u64>,
    now: Duration,
    next_index: u8,
    /// The blocks to fetch, wanted of the scheduler once the first source is up: wanted with no lane at all, the
    /// scheduler would ask for Bluetooth at once (nothing measured, so nothing beside it is fast).
    pending: Option<Vec<(u32, u32)>>,
    /// A source's first block that nobody wants from it any more: it hears so in a HAVE.
    not_wanted: Vec<(SourceId, u32)>,
    /// Slices of a source's first block that are not its to send (a source with piece asks keeps its first slice):
    /// it hears so in a HAVE's Pieces.
    trimmed: Vec<(SourceId, u32)>,
    /// When each source last completed a slice: a slice asked meanwhile waited behind it there.
    done_at: BTreeMap<SourceId, Duration>,
    /// Who sent parts of each block not complete yet.
    from: BTreeMap<u32, BTreeSet<SourceId>>,
    /// Blocks that failed their check, and how often. Once one did, every source is given whole blocks and its parts
    /// count only in what it is asked for ([`Pull::takes`]), so the next failure has one sender.
    failures: BTreeMap<u32, u32>,
    /// Good blocks each source completed.
    good: BTreeMap<SourceId, u32>,
    /// Blocks that failed while a source asked for whole ones was still asked for them: it hears to stop sending one
    /// before it may be asked again, or it would go on with its remaining parts only.
    spoilt: Vec<(SourceId, u32)>,
}

fn ranges(units: &BTreeSet<u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &unit in units {
        match out.last_mut() {
            Some((first, count)) if *first + *count == unit => *count += 1,
            _ => out.push((unit, 1)),
        }
    }
    out
}

fn merge(out: &mut Vec<(u32, u32)>, (first, count): (u32, u32)) {
    match out.last_mut() {
        Some((f, c)) if *f + *c == first => *c += count,
        _ => out.push((first, count)),
    }
}

impl Pull {
    /// A pull of the blocks `missing` names (all of them for a new copy; what the map lacks when resuming).
    pub fn new(geometry: Geometry, missing: &[(u32, u32)], config: Config, now: Duration) -> Self {
        let units = unit_geometry(&geometry, SLICE_SHIFT.min(geometry.shift));
        let mut scheduler = Scheduler::new(config).receives();
        scheduler.add_transfer(KEY, units);
        Self {
            scheduler,
            geometry,
            units,
            asked: BTreeMap::new(),
            piece_asks: BTreeSet::new(),
            whole: BTreeMap::new(),
            asked_at: BTreeMap::new(),
            arrived: HashMap::new(),
            now,
            next_index: 0,
            pending: Some(missing.to_vec()),
            not_wanted: Vec::new(),
            trimmed: Vec::new(),
            done_at: BTreeMap::new(),
            from: BTreeMap::new(),
            failures: BTreeMap::new(),
            good: BTreeMap::new(),
            spoilt: Vec::new(),
        }
    }

    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// The slices of `block`.
    fn slices_of(&self, block: u32) -> Range<u32> {
        let per = 1u32 << (self.geometry.shift - self.units.shift);
        (block * per).min(self.units.blocks)..((block + 1) * per).min(self.units.blocks)
    }

    fn slices_per_block(&self) -> u32 {
        1 << (self.geometry.shift - self.units.shift)
    }

    fn block_of(&self, slice: u32) -> u32 {
        slice >> (self.geometry.shift - self.units.shift)
    }

    /// Blocks as slice ranges.
    fn slice_ranges(&self, blocks: &[(u32, u32)]) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for &(first, count) in blocks.iter().filter(|r| r.1 > 0) {
            let (start, end) = (self.slices_of(first).start, self.slices_of(first + count - 1).end);
            if end > start {
                merge(&mut out, (start, end - start));
            }
        }
        out
    }

    /// The pieces of `slice`, as (first, count).
    fn pieces_of(&self, slice: u32) -> (u32, u32) {
        let per = 1u32 << (self.units.shift - PIECE_SHIFT);
        let all = self.geometry.size.div_ceil(1 << PIECE_SHIFT).max(1) as u32;
        let first = (slice * per).min(all);
        (first, ((slice + 1) * per).min(all) - first)
    }

    /// A source is ready to serve (its BLOCKS FOLLOW arrived, and its leaves checked against the root), asked for whole
    /// blocks.
    pub fn source_up(&mut self, source: SourceId, route: RouteMethod, now: Duration) {
        self.source_up_asked(source, route, false, None, now);
    }

    /// The same for a source that takes piece asks (`piece_asks`) or not, already asked for one block (`asked`: the
    /// block and when), the ask that brought its tree: it holds that block first, and it is not asked for it again
    /// (asked twice, a holder sends it twice, the second time from its start: dec2's slow first block, asked again
    /// while it still arrived at 25 KB/s). A source with piece asks keeps that block's first slice (and any other the
    /// scheduler gives it) and hears that the rest is not its to send; when nobody wants that block any more, the source
    /// hears so.
    pub fn source_up_asked(
        &mut self,
        source: SourceId,
        route: RouteMethod,
        piece_asks: bool,
        asked: Option<(u32, Duration)>,
        now: Duration,
    ) {
        if self.asked.contains_key(&source) {
            return;
        }
        if piece_asks {
            self.piece_asks.insert(source);
        }
        let asked = asked.filter(|(block, _)| *block < self.geometry.blocks);
        self.asked.insert(source, BTreeSet::new());
        let index = self.next_index;
        self.next_index = self.next_index.saturating_add(1);
        let slices = asked.map_or(0..0, |(block, _)| self.slices_of(block));
        if !piece_asks || !self.failures.is_empty() {
            // Asked for whole blocks, it takes every slice of one together.
            self.scheduler.set_lane_group(source, self.slices_per_block());
        }
        match self.pending.take() {
            Some(missing) => {
                self.scheduler.lane_event(LaneEvent::Up { lane: source, index, route }, now);
                // That block first, so it is the lane's oldest, then the rest.
                let first =
                    asked.map(|(block, _)| block).filter(|b| missing.iter().any(|&(f, c)| (f..f + c).contains(b)));
                if let Some(block) = first {
                    let _ = self.scheduler.want(KEY, &self.slice_ranges(&[(block, 1)]), now);
                    let mut rest = Vec::new();
                    for &(f, c) in &missing {
                        if (f..f + c).contains(&block) {
                            for part in [(f, block - f), (block + 1, f + c - block - 1)] {
                                if part.1 > 0 {
                                    rest.push(part);
                                }
                            }
                        } else {
                            rest.push((f, c));
                        }
                    }
                    let _ = self.scheduler.want(KEY, &self.slice_ranges(&rest), now);
                } else {
                    let _ = self.scheduler.want(KEY, &self.slice_ranges(&missing), now);
                }
            }
            None => {
                let first: Vec<u32> =
                    if piece_asks { slices.clone().take(1).collect() } else { slices.clone().collect() };
                self.scheduler.lane_up_asked(source, index, route, KEY, &first, now);
            }
        }
        let Some((block, at)) = asked else { return };
        if !self.scheduler.holds(source, KEY, slices.start) {
            self.not_wanted.push((source, block));
            return;
        }
        for slice in slices {
            if self.scheduler.holds(source, KEY, slice) {
                self.asked.get_mut(&source).expect("inserted").insert(slice);
                self.asked_at.insert((slice, source), at);
            } else if piece_asks {
                self.trimmed.push((source, slice));
            }
        }
        if !piece_asks {
            self.whole.entry(source).or_default().insert(block);
        }
    }

    /// A source's session ended: what it was asked for and did not deliver goes to the others.
    pub fn source_down(&mut self, source: SourceId, now: Duration) {
        if self.asked.remove(&source).is_some() {
            self.scheduler.lane_event(LaneEvent::Down { lane: source }, now);
        }
        self.whole.remove(&source);
        self.piece_asks.remove(&source);
        self.asked_at.retain(|(_, asked_of), _| *asked_of != source);
        self.done_at.remove(&source);
        self.good.remove(&source);
    }

    /// Something arrived from a source (any part, any frame): it is alive.
    pub fn heard(&mut self, source: SourceId, now: Duration) {
        self.now = now;
        self.scheduler.heard(source, now);
    }

    /// Whether `source` was asked for slices that have not arrived: its session is watched for silence.
    pub fn awaits(&self, source: SourceId) -> bool {
        self.asked.get(&source).is_some_and(|asked| !asked.is_empty())
    }

    /// Bytes from `source` reached this side (any, before a part is whole): it is alive and moving, see
    /// [`Scheduler::moving`]. `true` when it was silent (the planner may have something to ask).
    pub fn bytes_from(&mut self, source: SourceId, now: Duration) -> bool {
        self.now = now;
        self.scheduler.moving(source, now)
    }

    /// Whether a PART from `source` belongs in the copy, asked before it is written there. It always does until a block
    /// failed its check; from then on only where the source is asked for something the part brings, or one source could
    /// spoil the blocks asked of the others and never be found out.
    pub fn takes(&mut self, source: SourceId, offset: u64, bytes: u64) -> bool {
        let end = offset.saturating_add(bytes);
        if bytes == 0 || end > self.geometry.size {
            return true; // the copy refuses it
        }
        let slices = self.units.block_of(offset)..=self.units.block_of(end - 1);
        if !self.failures.is_empty()
            && !self.asked.get(&source).is_some_and(|asked| asked.range(slices).next().is_some())
        {
            return false;
        }
        self.from.entry(self.geometry.block_of(offset)).or_default().insert(source);
        true
    }

    /// `bytes` of a PART from `source` were written to the copy (the receiver's write completion), or arrived for a
    /// block already complete (`late`): see [`Scheduler::arrived`].
    pub fn part_arrived(&mut self, source: SourceId, bytes: u64, late: bool, now: Duration) {
        self.now = now;
        self.scheduler.arrived(source, bytes, !late, now);
    }

    /// Whole pieces that a PART from `source` brought, in blocks not yet complete (the copy's arrived pieces): a slice
    /// all of whose pieces are here is credited to `source`.
    pub fn pieces_arrived(&mut self, source: SourceId, pieces: &[(u32, u32)], now: Duration) {
        self.now = now;
        let shift = self.units.shift - PIECE_SHIFT;
        for &(first, count) in pieces {
            for piece in first..first.saturating_add(count) {
                let slice = piece >> shift;
                if slice >= self.units.blocks || !self.scheduler.is_wanted(KEY, slice) {
                    continue;
                }
                let (start, n) = self.pieces_of(slice);
                let mask = self.arrived.entry(slice).or_insert(0);
                *mask |= 1 << (piece - start);
                if *mask == (1u64 << n) - 1 {
                    self.credit(source, slice, now);
                }
            }
        }
    }

    /// A block completed, checked and written; the part that completed it came from `source`: its slices not credited
    /// yet are.
    pub fn arrived(&mut self, source: SourceId, block: u32, now: Duration) {
        if block >= self.geometry.blocks {
            return;
        }
        self.now = now;
        self.from.remove(&block);
        *self.good.entry(source).or_default() += 1;
        for slice in self.slices_of(block) {
            self.credit(source, slice, now);
        }
    }

    /// A slice arrived whole, from `source` last.
    fn credit(&mut self, source: SourceId, slice: u32, now: Duration) {
        if self.scheduler.is_done(KEY) || !self.scheduler.is_wanted(KEY, slice) {
            return;
        }
        self.arrived.remove(&slice);
        if let Some(asked) = self.asked.get_mut(&source) {
            asked.remove(&slice);
        }
        self.settle(source, self.block_of(slice));
        // Credited to that source as a copy sent whole: its rate and round trip are measured this way. The round trip
        // is from the ask (or the source's previous slice, which it waited behind) to the slice, less the slice's own
        // time on the route at the source's rate: at 25 KB/s a 1 MiB block took 40 s, and Bluetooth's second block
        // waited 13 s behind its first; counted as round trip, they doubled that source's expected time per block.
        let asked_at = self.asked_at.remove(&(slice, source)).unwrap_or(now);
        let started = self.done_at.insert(source, now).map_or(asked_at, |done| asked_at.max(done));
        let rate = self.scheduler.lane_stats(source).map_or(f64::INFINITY, |l| l.rate);
        let carried = Duration::from_secs_f64((self.units.span(slice).1 as f64 / rate).min(1e6));
        let sent = (started + carried).min(now);
        self.forget_asked(slice);
        self.scheduler.sent_at(source, KEY, slice, sent, now);
        let _ = self.scheduler.have(KEY, &[(slice, 1)], now);
    }

    /// A source without piece asks that has none of `block`'s slices asked any more no longer owes that block.
    fn settle(&mut self, source: SourceId, block: u32) {
        let slices = self.slices_of(block);
        let left = self.asked.get(&source).is_some_and(|asked| asked.range(slices).next().is_some());
        if !left {
            if let Some(whole) = self.whole.get_mut(&source) {
                whole.remove(&block);
            }
        }
    }

    /// When `slice` was asked of each source: forgotten once it arrived or failed.
    fn forget_asked(&mut self, slice: u32) {
        let asked: Vec<(u32, SourceId)> =
            self.asked_at.range((slice, 0)..=(slice, SourceId::MAX)).map(|(k, _)| *k).collect();
        for key in asked {
            self.asked_at.remove(&key);
        }
    }

    /// A block failed its leaf: asked for again whole, of one source. Answers with the device to drop, when it is
    /// known who sent rubbish (`device_of` names a source's device, as one may serve on several lanes). Where all of
    /// the block came from one device, it is that one. Where several sent parts of it nobody can tell yet; a block that
    /// fails so again and again costs the one of them its place that completed the fewest good blocks.
    pub fn failed(&mut self, block: u32, device_of: impl Fn(SourceId) -> u64, now: Duration) -> Option<u64> {
        if block >= self.geometry.blocks {
            return None;
        }
        let slices = self.slices_of(block);
        let mut good: BTreeMap<u64, u32> = BTreeMap::new();
        for source in self.from.remove(&block).unwrap_or_default() {
            *good.entry(device_of(source)).or_default() += self.good.get(&source).copied().unwrap_or(0);
        }
        if self.failures.is_empty() {
            let units = self.slices_per_block();
            self.asked.keys().for_each(|source| self.scheduler.set_lane_group(*source, units));
        }
        let failures = self.failures.entry(block).or_insert(0);
        *failures += 1;
        let known = good.len() == 1 || *failures >= MIXED_FAILURES;
        let rubbish = good.into_iter().rev().min_by_key(|(_, good)| *good).map(|(device, _)| device).filter(|_| known);
        self.scheduler.keep_single(KEY, slices.clone(), now + SINGLE_FOR);
        for asked in self.asked.values_mut() {
            asked.retain(|s| !slices.contains(s));
        }
        for (source, whole) in &mut self.whole {
            if whole.remove(&block) {
                self.spoilt.push((*source, block));
            }
        }
        for slice in slices.clone() {
            self.arrived.remove(&slice);
            self.forget_asked(slice);
        }
        let _ = self.scheduler.want(KEY, &[(slices.start, slices.end - slices.start)], now);
        rubbish
    }

    pub fn tick(&mut self, now: Duration) {
        self.now = now;
        self.scheduler.tick(now);
    }

    pub fn next_timer(&self) -> Option<Duration> {
        self.scheduler.next_timer()
    }

    /// What the planner makes of `source`, for the log: its rate, round trip, what it was asked, its cap, and whether
    /// it is asked for pieces.
    pub fn describe_source(&self, source: SourceId) -> String {
        let Some(l) = self.scheduler.lane_stats(source) else { return "no lane".into() };
        let cap = self.scheduler.lane_cap(source, self.units.block_bytes());
        format!(
            "lane {:.3} MB/s, rtt {} ms, {:.1} MB asked, cap {:.1} MB, {}{}",
            l.rate / 1e6,
            l.rtt.as_millis(),
            l.in_flight as f64 / 1e6,
            cap as f64 / 1e6,
            if self.piece_asks.contains(&source) { "asked by slices" } else { "asked by blocks" },
            if l.silent { ", silent" } else { "" }
        )
    }

    /// Every block arrived.
    pub fn is_done(&self) -> bool {
        self.pending.as_ref().is_none_or(|missing| missing.is_empty()) && self.scheduler.is_done(KEY)
    }

    /// What to send to whom, one WANT and one HAVE per source at most.
    pub fn take_actions(&mut self) -> Vec<PullAction> {
        // Per source: blocks asked whole, slices asked by pieces; blocks and slices to drop.
        let mut want_blocks: BTreeMap<SourceId, BTreeSet<u32>> = BTreeMap::new();
        let mut want_slices: BTreeMap<SourceId, BTreeSet<u32>> = BTreeMap::new();
        let mut have_blocks: BTreeMap<SourceId, BTreeSet<u32>> = BTreeMap::new();
        let mut have_slices: BTreeMap<SourceId, BTreeSet<u32>> = BTreeMap::new();
        let mut opens: Vec<RouteMethod> = Vec::new();
        for (source, block) in std::mem::take(&mut self.not_wanted) {
            have_blocks.entry(source).or_default().insert(block);
        }
        for (source, slice) in std::mem::take(&mut self.trimmed) {
            have_slices.entry(source).or_default().insert(slice);
        }
        for action in self.scheduler.take_actions() {
            match action {
                Action::Send { lane, block: slice, .. } => {
                    // Not asked again of a source asked already (its first ask, a block it sends whole).
                    let Some(asked) = self.asked.get_mut(&lane).filter(|asked| !asked.contains(&slice)) else {
                        continue;
                    };
                    asked.insert(slice);
                    self.asked_at.insert((slice, lane), self.now);
                    if let Some(have) = have_slices.get_mut(&lane) {
                        have.remove(&slice);
                    }
                    if self.piece_asks.contains(&lane) {
                        want_slices.entry(lane).or_default().insert(slice);
                        continue;
                    }
                    let block = self.block_of(slice);
                    if self.whole.entry(lane).or_default().insert(block) {
                        want_blocks.entry(lane).or_default().insert(block);
                        if let Some(have) = have_blocks.get_mut(&lane) {
                            have.remove(&block);
                        }
                    }
                }
                Action::Cancel { lane, block: slice, .. } => {
                    self.asked_at.remove(&(slice, lane));
                    if let Some(wanted) = want_slices.get_mut(&lane) {
                        wanted.remove(&slice);
                    }
                    if !self.asked.get_mut(&lane).is_some_and(|asked| asked.remove(&slice)) {
                        continue;
                    }
                    if self.piece_asks.contains(&lane) {
                        have_slices.entry(lane).or_default().insert(slice);
                        continue;
                    }
                    // A block asked whole is dropped there once none of its slices is asked there.
                    let block = self.block_of(slice);
                    let had = self.whole.get(&lane).is_some_and(|w| w.contains(&block));
                    self.settle(lane, block);
                    if had && !self.whole.get(&lane).is_some_and(|w| w.contains(&block)) {
                        let unasked = want_blocks.get_mut(&lane).is_some_and(|w| w.remove(&block));
                        if !unasked {
                            have_blocks.entry(lane).or_default().insert(block);
                        }
                    }
                }
                // A lane to a holder: the driver's to open (it becomes a source of its own once it serves). Closing a
                // silent source is the session's own liveness, not the pull's.
                Action::Lane(LaneRequest::Open { route } | LaneRequest::OpenBeside { route, .. }) => {
                    if !opens.contains(&route) {
                        opens.push(route);
                    }
                }
                Action::Lane(LaneRequest::Close { .. }) => {}
            }
        }
        let mut out = Vec::new();
        for (source, block) in std::mem::take(&mut self.spoilt) {
            if self.asked.contains_key(&source) {
                out.push(PullAction::Have { source, ranges: vec![(block, 1)], pieces: Vec::new() });
            }
        }
        let sources: BTreeSet<SourceId> = want_blocks.keys().chain(want_slices.keys()).copied().collect();
        for source in sources {
            let ranges = want_blocks.get(&source).map(ranges).unwrap_or_default();
            let pieces = self.pieces(want_slices.get(&source));
            if !ranges.is_empty() || !pieces.is_empty() {
                out.push(PullAction::Want { source, ranges, pieces });
            }
        }
        let sources: BTreeSet<SourceId> = have_blocks.keys().chain(have_slices.keys()).copied().collect();
        for source in sources {
            let blocks = have_blocks.remove(&source).unwrap_or_default();
            let slices: BTreeSet<u32> = have_slices
                .remove(&source)
                .unwrap_or_default()
                .into_iter()
                .filter(|s| !blocks.contains(&self.block_of(*s)))
                .collect();
            let (ranges, pieces) = (ranges(&blocks), self.pieces(Some(&slices)));
            if !ranges.is_empty() || !pieces.is_empty() {
                out.push(PullAction::Have { source, ranges, pieces });
            }
        }
        out.extend(opens.into_iter().map(|route| PullAction::OpenLane { route }));
        out
    }

    /// Slices as piece ranges.
    fn pieces(&self, slices: Option<&BTreeSet<u32>>) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for &slice in slices.into_iter().flatten() {
            let pieces = self.pieces_of(slice);
            if pieces.1 > 0 {
                merge(&mut out, pieces);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};

    const MIB: u64 = 1 << 20;

    /// A source serving what it was asked in order at `rate` bytes per second, after `delay` each way; `lost_at`
    /// ends its session.
    struct Source {
        route: RouteMethod,
        rate: f64,
        delay: Duration,
        queue: VecDeque<u32>,
        busy_until: Duration,
        serving: Option<u32>,
        lost_at: Option<Duration>,
        served: u64,
    }

    /// Runs a pull in virtual time; returns (seconds, blocks each source delivered, blocks delivered twice).
    fn simulate(size: u64, mut sources: Vec<Source>) -> (f64, Vec<u64>, u64) {
        let geometry = Geometry::for_size(size).unwrap();
        let mut now = Duration::ZERO;
        let mut pull = Pull::new(geometry, &[(0, geometry.blocks)], Config::default(), now);
        for (id, source) in sources.iter().enumerate() {
            pull.source_up(id as u64, source.route, now);
        }
        let mut have = vec![false; geometry.blocks as usize];
        let mut twice = 0;
        // Requests in flight toward each source: (arrives at, Want or Have).
        let mut requests: Vec<(Duration, PullAction)> = Vec::new();
        let step = Duration::from_millis(1);
        let mut live: HashMap<u64, bool> = (0..sources.len() as u64).map(|id| (id, true)).collect();
        while !pull.is_done() {
            assert!(now < Duration::from_secs(600), "the pull never finished");
            for action in pull.take_actions() {
                let source = match &action {
                    PullAction::Want { source, .. } | PullAction::Have { source, .. } => *source,
                    PullAction::OpenLane { .. } => continue,
                };
                requests.push((now + sources[source as usize].delay, action));
            }
            requests.retain(|(at, action)| {
                if *at > now {
                    return true;
                }
                match action {
                    PullAction::Want { source, ranges, .. } => {
                        let queue = &mut sources[*source as usize].queue;
                        queue.extend(ranges.iter().flat_map(|&(f, c)| f..f + c));
                    }
                    PullAction::Have { source, ranges, .. } => {
                        let queue = &mut sources[*source as usize].queue;
                        queue.retain(|b| !ranges.iter().any(|&(f, c)| (f..f + c).contains(b)));
                    }
                    PullAction::OpenLane { .. } => {}
                }
                false
            });
            for (id, source) in sources.iter_mut().enumerate() {
                let id = id as u64;
                if !live[&id] {
                    continue;
                }
                if source.lost_at.is_some_and(|at| now >= at) {
                    live.insert(id, false);
                    pull.source_down(id, now);
                    continue;
                }
                if let Some(block) = source.serving {
                    if now >= source.busy_until + source.delay {
                        source.serving = None;
                        source.served += 1;
                        pull.heard(id, now);
                        if have[block as usize] {
                            twice += 1;
                        } else {
                            have[block as usize] = true;
                            pull.arrived(id, block, now);
                        }
                    }
                }
                if source.serving.is_none() {
                    if let Some(block) = source.queue.pop_front() {
                        let bytes = geometry.span(block).1 as f64;
                        source.busy_until = now + Duration::from_secs_f64(bytes / source.rate);
                        source.serving = Some(block);
                    }
                } else if now.as_millis() % 500 == 0 {
                    pull.heard(id, now); // its pings
                }
            }
            pull.tick(now);
            now += step;
        }
        (now.as_secs_f64(), sources.iter().map(|s| s.served).collect(), twice)
    }

    fn source(route: RouteMethod, megabytes_per_second: f64, delay_ms: u64) -> Source {
        Source {
            route,
            rate: megabytes_per_second * 1e6,
            delay: Duration::from_millis(delay_ms),
            queue: VecDeque::new(),
            busy_until: Duration::ZERO,
            serving: None,
            lost_at: None,
            served: 0,
        }
    }

    #[test]
    fn three_holders_fill_one_copy_at_about_their_sum() {
        // The friend's Mac on the LAN, the person's own Mac that already took it, the friend's phone on the LAN.
        let sources = vec![
            source(RouteMethod::Lan, 40.0, 2),
            source(RouteMethod::Lan, 20.0, 2),
            source(RouteMethod::Lan, 10.0, 3),
        ];
        let (seconds, served, twice) = simulate(256 * MIB, sources);
        let alone = 256.0 * MIB as f64 / 40e6;
        let together = 256.0 * MIB as f64 / 70e6;
        eprintln!("three holders: {seconds:.2} s (sum {together:.2} s, fastest alone {alone:.2} s), {served:?}, {twice} twice");
        assert!(seconds < together * 1.15, "{seconds:.2} s against {together:.2} s at the sum ({alone:.2} s alone)");
        assert!(served.iter().all(|&n| n > 0), "every holder served: {served:?}");
        assert!(twice <= 4, "at most the endgame's duplicates: {twice}");
    }

    #[test]
    fn a_holder_that_leaves_half_way_costs_only_its_share() {
        let mut sources = vec![source(RouteMethod::Lan, 40.0, 2), source(RouteMethod::Lan, 40.0, 2)];
        sources[1].lost_at = Some(Duration::from_secs(1));
        let (seconds, served, _) = simulate(256 * MIB, sources);
        let alone = 256.0 * MIB as f64 / 40e6;
        eprintln!("one of two leaves at 1 s: {seconds:.2} s (one alone {alone:.2} s), {served:?}");
        assert!(seconds < alone, "{seconds:.2} s, alone {alone:.2} s");
        assert!(served.iter().sum::<u64>() >= 256);
    }

    #[test]
    fn a_slow_holder_never_holds_up_the_end() {
        // A friend's phone over Bluetooth beside a Mac on a slow network: it helps while much is left, and the last
        // blocks come from the Mac.
        let sources = vec![source(RouteMethod::Lan, 2.0, 2), source(RouteMethod::Bluetooth, 0.17, 30)];
        let (seconds, served, _) = simulate(32 * MIB, sources);
        let alone = 32.0 * MIB as f64 / 2e6;
        eprintln!("slow network and Bluetooth: {seconds:.2} s (the Mac alone {alone:.2} s), {served:?}");
        assert!(seconds <= alone + 1.0, "{seconds:.2} s, the Mac alone {alone:.2} s, served {served:?}");
    }
}
