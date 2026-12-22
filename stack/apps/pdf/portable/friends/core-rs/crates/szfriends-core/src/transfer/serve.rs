//! The sending side of a fast transfer (ADR 0018 § 3 and 4), sans-IO: the blocks a WANT names queue up in order;
//! each is read whole, checked against this side's own leaf (a snapshot that changed fails at its first changed block,
//! never after sending it) and cut into parts; at most a window of blocks is sent and not yet in a HAVE. A pull may also
//! ask a copy's serve for pieces (ADR 0018 § 9.6, capability bit 9): a WANT's Pieces send only those pieces of their
//! block, outside the window (the asker bounds what it asks), and a HAVE's Pieces drop pieces not yet sent.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use szfriends_wire::consts::{BLOCKS_IN_FLIGHT_MAX, BYTES_IN_FLIGHT_MAX, PART_BYTES_MAX, PIECE_SHIFT};
use szfriends_wire::Frame;

use super::blockset::BlockSet;
use super::frames;
use super::geometry::Geometry;
use super::tree::{self, Leaf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServeError {
    /// WANT or HAVE naming a block past the file.
    OutOfRange,
    /// A block read from the snapshot does not match its leaf: the file changed under the sender.
    Changed,
}

#[derive(Debug)]
struct Current {
    block: u32,
    data: Vec<u8>,
    /// Byte ranges of the block still to send: the whole block, or the pieces asked of it.
    runs: VecDeque<(usize, usize)>,
    /// Sent whole (in the window) rather than by pieces.
    whole: bool,
}

/// What a computer serving a Get or a copy to another of the person's computers may have sent and not yet seen in a
/// HAVE: 32 MiB, so the asker's own cap is what bounds a copy. At 8 MiB a phone's LAN copy waited on HAVEs whenever
/// they took longer than a third of a second to come back, at under 20 MB/s.
pub const SERVE_WINDOW_BYTES: u64 = 32 << 20;

#[derive(Debug)]
pub struct BlockServe {
    id: Vec<u8>,
    geometry: Geometry,
    leaves: Vec<Leaf>,
    queue: BTreeSet<u32>,
    in_flight: BTreeSet<u32>,
    acknowledged: BlockSet,
    /// Blocks a WANT named, whole or by pieces, and whether any was: what the receiver misses, as far as this serve
    /// knows (a session resuming is asked only for those).
    asked: BlockSet,
    was_asked: bool,
    current: Option<Current>,
    /// Pieces asked of blocks not queued whole, by block.
    pieces: BTreeMap<u32, BTreeSet<u32>>,
    part_bytes: usize,
    window_bytes: u64,
}

impl BlockServe {
    /// `part_bytes` is the route's part size; `window_bytes` what may be sent and not yet in a HAVE (at least two
    /// blocks, within § 3's limits).
    pub fn new(id: &[u8], geometry: Geometry, leaves: Vec<Leaf>, part_bytes: usize, window_bytes: u64) -> Self {
        let window = window_bytes.max(2 * geometry.block_bytes()).min(BYTES_IN_FLIGHT_MAX);
        Self {
            id: id.to_vec(),
            geometry,
            acknowledged: BlockSet::new(geometry.blocks),
            asked: BlockSet::new(geometry.blocks),
            was_asked: false,
            leaves,
            queue: BTreeSet::new(),
            in_flight: BTreeSet::new(),
            current: None,
            pieces: BTreeMap::new(),
            part_bytes: part_bytes.clamp(1, PART_BYTES_MAX),
            window_bytes: window,
        }
    }

    /// Block `block`'s leaf, what a read of it must match.
    pub fn leaf(&self, block: u32) -> Option<Leaf> {
        self.leaves.get(block as usize).copied()
    }

    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// The leaves, for HASHES.
    pub fn hashes_frames(&self) -> Vec<Frame> {
        frames::hashes(&self.id, &self.leaves)
    }

    /// Blocks the receiver is missing: queued, even if sent before (a block that failed its check, or parts lost
    /// with a lane), unless already acknowledged since.
    pub fn want(&mut self, ranges: &[(u32, u32)]) -> Result<(), ServeError> {
        if !self.acknowledged.fits(ranges) {
            return Err(ServeError::OutOfRange);
        }
        self.was_asked |= !ranges.is_empty();
        for &(first, count) in ranges {
            for block in first..first + count {
                self.asked.insert(block);
                self.in_flight.remove(&block);
                self.acknowledged.remove(block);
                self.pieces.remove(&block);
                if self.current.as_ref().is_none_or(|c| c.block != block || !c.whole) {
                    self.queue.insert(block);
                }
            }
        }
        Ok(())
    }

    /// Every block wanted: a first acceptance, before any WANT.
    pub fn want_all(&mut self) {
        let _ = self.want(&[(0, self.geometry.blocks)]);
    }

    /// Blocks the receiver has checked and written.
    pub fn have(&mut self, ranges: &[(u32, u32)]) -> Result<(), ServeError> {
        if !self.acknowledged.fits(ranges) {
            return Err(ServeError::OutOfRange);
        }
        for &(first, count) in ranges {
            for block in first..first + count {
                self.in_flight.remove(&block);
                self.queue.remove(&block);
                self.pieces.remove(&block);
                self.acknowledged.insert(block);
                // Its parts not yet sent go no further: on Bluetooth the rest of a block is seconds of the radio,
                // which went on after the other side stopped the copy or took the block from elsewhere (2026-12-04).
                if self.current.as_ref().is_some_and(|c| c.block == block) {
                    self.current = None;
                }
            }
        }
        Ok(())
    }

    /// The pieces of the file, and those of `block`.
    fn piece_count(&self) -> u32 {
        self.geometry.size.div_ceil(1 << PIECE_SHIFT).max(1) as u32
    }

    fn pieces_of_block(&self, block: u32) -> std::ops::Range<u32> {
        let per = 1u32 << (self.geometry.shift - PIECE_SHIFT);
        let all = self.piece_count();
        (block * per).min(all)..((block + 1) * per).min(all)
    }

    fn block_of_piece(&self, piece: u32) -> u32 {
        piece >> (self.geometry.shift - PIECE_SHIFT)
    }

    /// A WANT's Pieces (a pull asking by slices): these pieces are sent, and only these of their block (unless it is
    /// wanted whole), even if sent before.
    pub fn want_pieces(&mut self, pieces: &[(u32, u32)]) -> Result<(), ServeError> {
        let all = self.piece_count();
        if pieces.iter().any(|&(first, count)| u64::from(first) + u64::from(count) > u64::from(all)) {
            return Err(ServeError::OutOfRange);
        }
        self.was_asked |= !pieces.is_empty();
        for &(first, count) in pieces {
            for piece in first..first + count {
                let block = self.block_of_piece(piece);
                self.asked.insert(block);
                self.acknowledged.remove(block);
                if !self.queue.contains(&block) {
                    self.pieces.entry(block).or_default().insert(piece);
                }
            }
        }
        Ok(())
    }

    /// A HAVE's Pieces: the receiver has these pieces (or takes them from elsewhere); those not yet sent are not sent.
    pub fn have_pieces(&mut self, pieces: &[(u32, u32)]) -> Result<(), ServeError> {
        let all = self.piece_count();
        if pieces.iter().any(|&(first, count)| u64::from(first) + u64::from(count) > u64::from(all)) {
            return Err(ServeError::OutOfRange);
        }
        let piece_bytes = 1usize << PIECE_SHIFT;
        for &(first, count) in pieces {
            for piece in first..first + count {
                let block = self.block_of_piece(piece);
                // A block queued whole is now asked by its other pieces.
                if self.queue.remove(&block) {
                    let rest: BTreeSet<u32> = self.pieces_of_block(block).collect();
                    self.pieces.insert(block, rest);
                }
                if let Some(set) = self.pieces.get_mut(&block) {
                    set.remove(&piece);
                    if set.is_empty() {
                        self.pieces.remove(&block);
                    }
                }
                let (block_offset, _) = self.geometry.span(block);
                if let Some(current) = self.current.as_mut().filter(|c| c.block == block) {
                    let start = ((u64::from(piece) << PIECE_SHIFT) - block_offset) as usize;
                    let end = (start + piece_bytes).min(current.data.len());
                    let mut runs = VecDeque::new();
                    for (from, to) in current.runs.drain(..) {
                        if to <= start || from >= end {
                            runs.push_back((from, to));
                            continue;
                        }
                        if from < start {
                            runs.push_back((from, start));
                        }
                        if to > end {
                            runs.push_back((end, to));
                        }
                    }
                    current.runs = runs;
                }
            }
        }
        if self.current.as_ref().is_some_and(|c| c.runs.is_empty()) {
            self.current = None;
        }
        Ok(())
    }

    /// Blocks waiting to be sent (wanted, not in flight), whole or by pieces.
    pub fn queued(&self) -> usize {
        self.queue.len() + self.pieces.len()
    }

    /// The part size for the parts cut from now on: each lane cuts its blocks at its own route's size (ADR 0018
    /// § 9.8: 4 KiB on the Rust helper's Bluetooth).
    pub fn set_part_bytes(&mut self, part_bytes: usize) {
        self.part_bytes = part_bytes.clamp(1, PART_BYTES_MAX);
    }

    /// Bytes of the file the receiver has not acknowledged yet (ADR 0019 weighs the boost by them).
    pub fn remaining_bytes(&self) -> u64 {
        let acknowledged: u64 = self.acknowledged.iter().map(|block| self.geometry.span(block).1 as u64).sum();
        self.geometry.size.saturating_sub(acknowledged)
    }

    /// Bytes of the file the receiver holds as far as this serve knows: all but the blocks asked for and not
    /// acknowledged since. A session that resumes a send is asked only for what the receiver misses, so this counts
    /// what earlier sessions delivered too (a block asked by pieces counts as missing whole). None before any WANT.
    pub fn held_bytes(&self) -> Option<u64> {
        if !self.was_asked {
            return None;
        }
        let missing: u64 = self
            .asked
            .iter()
            .filter(|&block| !self.acknowledged.contains(block))
            .map(|block| self.geometry.span(block).1 as u64)
            .sum();
        Some(self.geometry.size.saturating_sub(missing))
    }

    /// Every block acknowledged.
    pub fn all_acknowledged(&self) -> bool {
        self.acknowledged.is_full()
    }

    /// Blocks wanted and not yet acknowledged: queued, being cut into parts, or sent and waiting for a HAVE. A serve
    /// that is not busy gave everything it was asked for (a receiver resuming asks for the blocks it misses only).
    pub fn busy(&self) -> bool {
        !self.idle() || !self.in_flight.is_empty()
    }

    /// Nothing queued or being cut into parts.
    pub fn idle(&self) -> bool {
        self.queue.is_empty() && self.pieces.is_empty() && self.current.is_none()
    }

    fn in_flight_bytes(&self) -> u64 {
        self.in_flight.iter().map(|&b| self.geometry.span(b).1 as u64).sum()
    }

    /// The block to read next, when there is no block being sent and the window has room (blocks asked by pieces
    /// need none).
    pub fn next_block(&self) -> Option<u32> {
        if self.current.is_some() {
            return None;
        }
        let whole = self.queue.first().copied().filter(|&block| {
            self.in_flight.len() < BLOCKS_IN_FLIGHT_MAX
                && (self.in_flight.is_empty()
                    || self.in_flight_bytes() + self.geometry.span(block).1 as u64 <= self.window_bytes)
        });
        let pieces = self.pieces.keys().next().copied();
        match (whole, pieces) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Whether `data` is block `block` as the leaves say (the snapshot unchanged), without taking it to send.
    pub fn check_block(&self, block: u32, data: &[u8]) -> Result<(), ServeError> {
        let fits = data.len() == self.geometry.span(block).1
            && self.leaves.get(block as usize).is_some_and(|leaf| tree::leaf(block, data) == *leaf);
        fits.then_some(()).ok_or(ServeError::Changed)
    }

    /// The block `next_block` named, as read from the snapshot.
    pub fn load_block(&mut self, block: u32, data: Vec<u8>) -> Result<(), ServeError> {
        if data.len() != self.geometry.span(block).1 || tree::leaf(block, &data) != self.leaves[block as usize] {
            return Err(ServeError::Changed);
        }
        self.load_checked(block, data)
    }

    /// The blocks `next_block` will name after the current one, lowest first, at most `count`: what to read ahead.
    pub fn upcoming(&self, count: usize) -> Vec<u32> {
        let next: BTreeSet<u32> =
            self.queue.iter().take(count).chain(self.pieces.keys().take(count)).copied().collect();
        next.into_iter().take(count).collect()
    }

    /// As [`BlockServe::load_block`], for data already checked against [`BlockServe::leaf`] (read ahead, `ReadAhead`).
    pub fn load_checked(&mut self, block: u32, data: Vec<u8>) -> Result<(), ServeError> {
        if data.len() != self.geometry.span(block).1 {
            return Err(ServeError::Changed);
        }
        let asked = if self.queue.remove(&block) { None } else { self.pieces.remove(&block) };
        let whole = asked.is_none();
        let runs = match asked {
            None => {
                self.pieces.remove(&block);
                self.in_flight.insert(block);
                VecDeque::from([(0, data.len())])
            }
            Some(pieces) => {
                let (block_offset, _) = self.geometry.span(block);
                let mut runs: VecDeque<(usize, usize)> = VecDeque::new();
                for piece in pieces {
                    let start = ((u64::from(piece) << PIECE_SHIFT) - block_offset) as usize;
                    let end = (start + (1 << PIECE_SHIFT)).min(data.len());
                    match runs.back_mut() {
                        Some(run) if run.1 == start => run.1 = end,
                        _ => runs.push_back((start, end)),
                    }
                }
                runs
            }
        };
        self.current = Some(Current { block, data, runs, whole });
        Ok(())
    }

    /// The next PART of the block being sent.
    pub fn next_part(&mut self) -> Option<Frame> {
        let current = self.current.as_mut()?;
        let (block_offset, _) = self.geometry.span(current.block);
        let (from, to) = *current.runs.front()?;
        let end = (from + self.part_bytes).min(to);
        let frame = frames::part(&self.id, block_offset + from as u64, &current.data[from..end]);
        if end == to {
            current.runs.pop_front();
        } else {
            current.runs[0].0 = end;
        }
        if current.runs.is_empty() {
            self.current = None;
        }
        Some(frame)
    }

    /// A lane or session ended: what was sent and not acknowledged is wanted again on the next one.
    pub fn requeue_in_flight(&mut self) {
        let blocks: Vec<u32> = self.in_flight.iter().copied().collect();
        self.in_flight.clear();
        // Pieces of a block being sent by pieces that had not gone yet are asked still.
        if let Some(current) = self.current.take().filter(|c| !c.whole) {
            let (block_offset, _) = self.geometry.span(current.block);
            for (from, to) in current.runs {
                let (first, last) =
                    ((block_offset + from as u64) >> PIECE_SHIFT, (block_offset + to as u64 - 1) >> PIECE_SHIFT);
                self.pieces.entry(current.block).or_default().extend(first as u32..=last as u32);
            }
        }
        for block in &blocks {
            self.pieces.remove(block);
        }
        self.queue.extend(blocks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use szfriends_wire::tag;

    #[test]
    fn serves_wanted_blocks_within_the_window_and_refuses_a_changed_one() {
        let size = 5 * (1 << 20);
        let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let geometry = Geometry::for_size(size as u64).unwrap();
        let leaves: Vec<Leaf> =
            (0..5).map(|i| tree::leaf(i, &bytes[(i as usize) << 20..((i as usize) + 1) << 20])).collect();
        let mut serve = BlockServe::new(&[1; 16], geometry, leaves, 61_440, 2 << 20);
        assert_eq!(serve.next_block(), None);
        serve.want(&[(1, 3)]).unwrap();
        assert_eq!(serve.want(&[(4, 2)]), Err(ServeError::OutOfRange));
        let block = serve.next_block().unwrap();
        assert_eq!(block, 1);
        let mut changed = bytes[1 << 20..2 << 20].to_vec();
        changed[0] ^= 1;
        assert_eq!(serve.load_block(1, changed), Err(ServeError::Changed));
        serve.load_block(1, bytes[1 << 20..2 << 20].to_vec()).unwrap();
        let mut sent = 0;
        while let Some(frame) = serve.next_part() {
            sent += frame.get(tag::DATA).unwrap().len();
        }
        assert_eq!(sent, 1 << 20);
        serve.load_block(2, bytes[2 << 20..3 << 20].to_vec()).unwrap();
        while serve.next_part().is_some() {}
        assert_eq!(serve.next_block(), None, "two blocks fill a 2 MiB window");
        serve.have(&[(1, 1)]).unwrap();
        assert_eq!(serve.next_block(), Some(3));
        serve.requeue_in_flight();
        assert_eq!(serve.next_block(), Some(2));
        serve.have(&[(0, 5)]).unwrap();
        assert!(serve.all_acknowledged() && serve.idle());
    }
}
