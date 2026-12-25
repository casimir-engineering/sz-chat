//! szf: what a path loses all the time, whatever is sent (Shenzhen Friends).
//!
//! BBRv3 takes every loss above 2 % for its own doing. A mobile or intercontinental path that always loses as much is
//! then used at a fraction of its rate, for good. So loss is also counted in rounds in which this connection cannot
//! have caused it: it was not probing for bandwidth, neither in that round nor in the one before (loss is noticed about
//! a round later), and the round trip shows no queue, its own or another's. Only what goes beyond counts as congestion.
//! The idea is that of getlantern/photon#37 and rust-proxy/quinn-congestions#4.

use std::collections::VecDeque;

use crate::Duration;

/// Quiet rounds the rate is taken over, and how many it needs before there is one.
const ROUNDS: usize = 16;
const ENOUGH: usize = 4;
/// Rounds with less than this count together as one, in bytes.
const SAMPLE: u64 = 60_000;
/// So many rounds in a row that were not quiet: what was learned is forgotten.
const STALE: u32 = 64;
/// More than this is never put down to the path.
const MOST: f64 = 0.10;
/// At the start, so much loss is a full line even if no queue shows.
const FULL: f64 = 0.17;
/// A queue: the quickest round trip of a round is this much above the quickest ever, an eighth of it within bounds.
const RISE: (Duration, Duration) = (Duration::from_millis(4), Duration::from_millis(16));

#[derive(Debug, Clone)]
pub(super) struct Background {
    /// Bytes lost, and bytes sent, in each of the last quiet rounds.
    quiet: VecDeque<(u64, u64)>,
    others: u32,
    rate: f64,
    /// The quickest round trip since the connection began. It never expires: a lasting queue would hide in it.
    floor: Duration,
    /// The quickest of this round, and of the one before.
    round: Duration,
    before: Duration,
    /// Whether this round and the one before began without probing.
    calm: (bool, bool),
    /// `lost` and `delivered` when this round began.
    began: (u64, u64),
    /// The same for the rounds that BBR looks at loss in.
    loss_round: (u64, u64),
    /// The last round with a mark of congestion from the network itself: nothing is discounted then.
    marked: Option<u64>,
}

impl Background {
    pub(super) fn new() -> Self {
        Self {
            quiet: VecDeque::with_capacity(ROUNDS),
            others: 0,
            rate: 0.0,
            floor: Duration::MAX,
            round: Duration::MAX,
            before: Duration::MAX,
            calm: (false, false),
            began: (0, 0),
            loss_round: (0, 0),
            marked: None,
        }
    }

    pub(super) fn round_trip(&mut self, rtt: Duration) {
        if !rtt.is_zero() {
            self.floor = self.floor.min(rtt);
            self.round = self.round.min(rtt);
        }
    }

    fn queue(&self, rtt: Duration) -> bool {
        self.floor != Duration::MAX && rtt > self.floor + (self.floor / 8).clamp(RISE.0, RISE.1)
    }

    /// Whether the round now, or the one before if this one just began, shows a queue.
    pub(super) fn queued(&self) -> bool {
        self.queue(if self.round == Duration::MAX { self.before } else { self.round })
    }

    /// A round begins; `calm`: BBR is not probing.
    pub(super) fn round_begins(&mut self, calm: bool, lost: u64, delivered: u64) {
        let gone = lost.saturating_sub(self.began.0);
        let sent = gone + delivered.saturating_sub(self.began.1);
        if self.calm == (true, true) && sent > 0 && self.round != Duration::MAX && !self.queue(self.round) {
            self.others = 0;
            match self.quiet.back_mut() {
                // The few packets of a pause say little: they do not push out what was learned.
                Some(last) if last.1 < SAMPLE => *last = (last.0 + gone, last.1 + sent),
                _ => {
                    if self.quiet.len() == ROUNDS {
                        self.quiet.pop_front();
                    }
                    self.quiet.push_back((gone, sent));
                }
            }
        } else {
            self.others = self.others.saturating_add(1);
            if self.others >= STALE {
                self.quiet.clear();
            }
        }
        self.rate = match self.quiet.len() >= ENOUGH {
            true => {
                let (gone, sent) = self.quiet.iter().fold((0, 0), |sum, round| (sum.0 + round.0, sum.1 + round.1));
                (gone as f64 / sent.max(1) as f64).min(MOST)
            }
            false => 0.0,
        };
        self.calm = (calm, self.calm.0);
        self.began = (lost, delivered);
        self.before = self.round;
        self.round = Duration::MAX;
    }

    pub(super) fn marked(&mut self, round: u64) {
        self.marked = Some(round);
    }

    /// The part of what is sent that is lost anyway.
    pub(super) fn rate(&self, round: u64) -> f64 {
        match self.marked.is_some_and(|marked| round <= marked + 1) {
            true => 0.0,
            false => self.rate,
        }
    }

    /// One of BBR's loss rounds ends: whether its loss is more than this path always has, and by more than chance.
    pub(super) fn loss_round_ends(&mut self, round: u64, lost: u64, delivered: u64, packet: u64, threshold: f64) -> bool {
        let gone = lost.saturating_sub(self.loss_round.0);
        let sent = gone + delivered.saturating_sub(self.loss_round.1);
        self.loss_round = (lost, delivered);
        // With a queue to be seen, only what is lost anyway is overlooked.
        let threshold = if self.queued() { 0.0 } else { threshold };
        self.rate(round) == 0.0 || gone as f64 > sent as f64 * (threshold + self.usual(round, sent, packet))
    }

    /// What may be lost of `sent` bytes without it meaning anything: the path's rate, and as much more as chance does.
    pub(super) fn usual(&self, round: u64, sent: u64, packet: u64) -> f64 {
        let rate = self.rate(round);
        let packets = (sent / packet.max(1)).max(1) as f64;
        rate + (3.0 * (rate * (1.0 - rate) / packets).sqrt()).min(0.05)
    }

    /// Whether loss at the start may end the search for the bandwidth: there is a queue, a mark, or very much is lost.
    pub(super) fn ends_startup(&self, round: u64, lost: u64, in_flight: u64) -> bool {
        self.queued()
            || self.marked.is_some_and(|marked| round <= marked + 1)
            || lost as f64 > in_flight as f64 * FULL
    }
}
