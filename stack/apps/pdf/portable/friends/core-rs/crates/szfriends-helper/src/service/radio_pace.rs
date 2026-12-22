//! A Bluetooth link's own pace: bytes go to the platform's channel only as fast as the radio carries them, so what
//! waits for the radio waits in the session's queues, where a message, an ask or a HAVE overtakes file data.
//!
//! WHY: an Android phone's Bluetooth stack takes 170 to 236 KB/s into an L2CAP channel while its radio carries 43 to
//! 98 (measured 2026-11-28, a POCO F7 and a MacBook Pro): the stack's queue grew by a megabyte in four seconds, and
//! every control frame written after it waited twenty seconds behind it. Nothing on the platform says how much the
//! stack holds, so the pace is learned from the friend's acknowledgements: on Bluetooth the receiver sends a HAVE
//! naming each 16 KiB piece as it arrives (ADR 0018 § 3; the piece that completes a block is named by the block), and
//! the rate those come back at is the rate the radio carries.
//!
//! HOW: the bytes of PARTs handed and not yet acknowledged (in flight) stay under a cap: what the radio carries in one
//! acknowledgement round trip (its rate × the shortest round trip lately, from a part handed to the HAVE naming it,
//! counted up to half a second), one piece (a HAVE names whole pieces) and what the stack may hold beyond that, a
//! quarter second of the radio and never less than [`QUEUE_FLOOR`]. The rate is the highest delivery rate measured over
//! the last few seconds. Nothing in the cap can collapse: learned too low, the rate still leaves [`QUEUE_FLOOR`] and a
//! piece in flight, which keeps a 90 KB/s radio busy whenever the round trip is under about 0.6 s, and the next
//! samples measure the radio again; learned too high (the radio slowed), the stack holds at most the cap until the
//! rate window passes. A token bucket at twice the rate (at least [`PACE_FLOOR`]) only smooths bursts.
//!
//! Only PARTs are acknowledged, so only writes carrying them are held: before the first acknowledgement
//! [`FIRST_WINDOW`] of parts goes, and a link that gets none within [`FIRST_WAIT`] is not paced (what it carries is not
//! acknowledged). A radio that stalls holds parts at the cap. Parts handed before the last acknowledgement and still
//! not acknowledged [`ACK_QUIET`] later never will be (cancelled, or acknowledged on another lane): they no longer
//! count. Parts held [`HOLD_MAX`] without an acknowledgement are not acknowledged: the link is not paced until one
//! comes. (Until 2026-12-04 the pace learned its rate through phases of gains and drains, and a first sample on a
//! slow interval or one late HAVE taught it 11 to 14 KB/s, which its holds then kept: a phone's lane to its Mac
//! carried 10 to 55 KB/s where the radio did 90.)

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use szfriends_core::transfer::frames;
use szfriends_core::wire::consts::PIECE_SHIFT;
use szfriends_core::wire::{tag, Frame, FrameType};

/// The bucket is no deeper than what the pace lets through in this long.
const STACK_TIME: Duration = Duration::from_millis(50);
/// Nor shallower than this: a part and its framing pass in one go.
const STACK_FLOOR: f64 = 8.0 * 1024.0;
/// The bucket runs at this many times the rate, and never slower than [`PACE_FLOOR`]: the cap bounds the stack.
const PACE_GAIN: f64 = 2.0;
const PACE_FLOOR: f64 = 128_000.0;
/// A delivery-rate sample spans at least this long and this many acknowledgements.
const SAMPLE_MIN: Duration = Duration::from_millis(500);
const SAMPLE_ACKS: u32 = 2;
/// The rate is the highest sample this recent.
const RATE_WINDOW: Duration = Duration::from_secs(4);
/// The round trip is the shortest this recent, counted up to [`RTT_COUNTED`]. Measured while the stack holds data, a
/// round trip includes the wait there, and a cap that counted it would let the stack grow by itself: so when the
/// shortest is [`RTT_PROBE_EVERY`] old, in flight is cut to [`RTT_PROBE_FLIGHT`] for a round trip (at least
/// [`RTT_PROBE_FOR`]), which empties the stack and measures the round trip again (BBR's ProbeRTT).
const RTT_WINDOW: Duration = Duration::from_secs(12);
const RTT_COUNTED: f64 = 0.5;
const RTT_PROBE_EVERY: Duration = Duration::from_secs(10);
const RTT_PROBE_FLIGHT: f64 = PIECE + 4096.0;
const RTT_PROBE_FOR: Duration = Duration::from_millis(200);
/// What the stack may hold beyond what the radio carries in a round trip: this much of the radio's time, never less
/// than [`QUEUE_FLOOR`].
const QUEUE_LIMIT: Duration = Duration::from_millis(250);
const QUEUE_FLOOR: f64 = 24.0 * 1024.0;
/// The longest the writer sleeps before looking again.
const NAP: Duration = Duration::from_millis(20);
/// Before the first acknowledgement this many bytes of parts go at once; then the writer waits for one, at most
/// `FIRST_WAIT`, and a link that gets none by then is not paced until one comes (what it carries is not
/// acknowledged). Writes without parts never wait for one.
const FIRST_WINDOW: u64 = 32 * 1024;
const FIRST_WAIT: Duration = Duration::from_secs(3);
/// Parts after this long without one start a new burst.
const BURST_GAP: Duration = Duration::from_secs(1);
/// Parts after this long without one, and without an acknowledgement, find nothing earlier still to come: the friend
/// cancelled what went before or has it all, so what it left unacknowledged no longer counts as waiting.
const RESUME_GAP: Duration = Duration::from_secs(2);
/// One piece: what a HAVE's Pieces name.
const PIECE: f64 = (1u64 << PIECE_SHIFT) as f64;
/// Parts held at the cap with no acknowledgement for this long (or three of their recent spacings, when longer):
/// what was handed before the last one and is still not acknowledged never will be.
const ACK_QUIET: Duration = Duration::from_secs(2);
/// Parts held this long with no acknowledgement are not acknowledged (Bluetooth's silence closes a session at 12 s).
const HOLD_MAX: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// No acknowledgement yet: [`FIRST_WINDOW`] goes, then the writer waits for one (since when).
    First {
        waiting: Option<Instant>,
    },
    /// None came in time, or parts were held [`HOLD_MAX`]: not paced until one comes.
    Unpaced,
    Paced,
}

/// A delivery-rate sample in progress: since when, and what was acknowledged then.
#[derive(Clone, Copy, Debug)]
struct Sample {
    started: Instant,
    acked: u64,
    acks: u32,
}

#[derive(Debug)]
struct State {
    phase: Phase,
    /// The radio's rate as measured, bytes a second, and the samples it is the highest of.
    rate: f64,
    samples: VecDeque<(Instant, f64)>,
    /// Round trips (seconds) from a part handed to the HAVE that names it, the shortest first among those kept.
    rtts: VecDeque<(Instant, f64)>,
    /// Bytes of PART data handed to the platform, and the friend's acknowledgements (never more than were handed).
    parts: u64,
    acked: u64,
    /// After each write that carried parts: the parts handed so far, and when.
    marks: VecDeque<(u64, Instant)>,
    /// Parts handed at the last acknowledgement, and when it came.
    parts_at_ack: u64,
    last_ack: Option<Instant>,
    /// The longest time between two acknowledgements lately (seconds, decaying).
    ack_spacing: f64,
    sample: Option<Sample>,
    /// What the bucket holds, as of `level_at`.
    level: f64,
    level_at: Instant,
    /// The first part of the current burst, and the last.
    burst: Option<(Instant, Instant)>,
    /// Since when parts have been held at the cap.
    held: Option<Instant>,
    /// Measuring the round trip again: since when, and since when in flight was down to [`RTT_PROBE_FLIGHT`].
    probe: Option<(Instant, Option<Instant>)>,
}

/// One Bluetooth link's pace, shared by the link's writer (which waits on it) and the service's thread (which hears
/// the acknowledgements).
#[derive(Debug)]
pub struct RadioPace(Mutex<State>);

impl Default for RadioPace {
    fn default() -> Self {
        Self::new()
    }
}

/// The bytes a HAVE acknowledges: its Pieces, and the last piece of each block its Ranges complete (the HAVE that
/// completes a block names the block, not that piece; a block's other pieces were named as they came).
pub fn have_bytes(frame: &Frame) -> u64 {
    if frame.frame_type != FrameType::Have {
        return 0;
    }
    let pieces = frames::ranges_of(frame, tag::PIECES).unwrap_or_default();
    let blocks = frames::ranges_of(frame, tag::RANGES).unwrap_or_default();
    let named = pieces.iter().chain(&blocks).map(|&(_, count)| u64::from(count)).sum::<u64>();
    named << PIECE_SHIFT
}

impl RadioPace {
    pub fn new() -> Self {
        let now = Instant::now();
        Self(Mutex::new(State {
            phase: Phase::First { waiting: None },
            rate: 0.0,
            samples: VecDeque::new(),
            rtts: VecDeque::new(),
            parts: 0,
            acked: 0,
            marks: VecDeque::new(),
            parts_at_ack: 0,
            last_ack: None,
            ack_spacing: 0.0,
            sample: None,
            level: 0.0,
            level_at: now,
            burst: None,
            held: None,
            probe: None,
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Before handing `length` bytes to the platform, `parts` of them PART data
    /// ([`szfriends_core::session::LinkWrite::part_data_bytes`]): waits until the bucket and the cap have room for
    /// them, then counts them.
    pub fn wait_for_room(&self, length: usize, parts: usize) {
        loop {
            let wait = self.state().take(length, parts, Instant::now());
            match wait {
                None => return,
                Some(wait) => std::thread::sleep(wait.min(NAP)),
            }
        }
    }

    /// The friend acknowledged `bytes` ([`have_bytes`]).
    pub fn acknowledged(&self, bytes: u64) {
        if bytes > 0 {
            self.state().acknowledged(bytes, Instant::now());
        }
    }

    /// The pace as a log line shows it: the rate, the round trip, and what is in flight against the cap.
    pub fn describe(&self) -> String {
        let state = self.state();
        let phase = match state.phase {
            Phase::First { .. } => "first",
            Phase::Unpaced => "unpaced",
            Phase::Paced => "paced",
        };
        let held = if state.probe.is_some() {
            ", measuring the round trip"
        } else if state.held.is_some() {
            ", parts held"
        } else {
            ""
        };
        format!(
            "{phase} at {:.1} KB/s, round trip {:.0} ms, {:.1} KB in flight of {:.1}{held}",
            state.rate / 1e3,
            state.rtt() * 1e3,
            state.in_flight() / 1e3,
            state.cap() / 1e3
        )
    }
}

impl State {
    fn paced(&self) -> bool {
        self.phase == Phase::Paced
    }

    fn pace(&self) -> f64 {
        (PACE_GAIN * self.rate).max(PACE_FLOOR)
    }

    fn depth(&self) -> f64 {
        (self.pace() * STACK_TIME.as_secs_f64()).max(STACK_FLOOR)
    }

    /// The shortest round trip lately, seconds (0 until one is measured).
    fn rtt(&self) -> f64 {
        self.rtts.front().map_or(0.0, |(_, rtt)| *rtt)
    }

    fn in_flight(&self) -> f64 {
        self.parts.saturating_sub(self.acked) as f64
    }

    /// What may be in flight: a round trip of the radio, a piece, and what the stack may hold.
    fn cap(&self) -> f64 {
        if self.probe.is_some() {
            return RTT_PROBE_FLIGHT;
        }
        let queue = (self.rate * QUEUE_LIMIT.as_secs_f64()).max(QUEUE_FLOOR);
        self.rate * self.rtt().min(RTT_COUNTED) + PIECE + queue
    }

    fn drain_level(&mut self, now: Instant) {
        let seconds = now.saturating_duration_since(self.level_at).as_secs_f64();
        self.level = if self.paced() { (self.level - seconds * self.pace()).max(0.0) } else { 0.0 };
        self.level_at = now;
    }

    /// What was handed before the last acknowledgement no longer counts as in flight: it will not be acknowledged.
    fn forget_unacknowledged(&mut self) {
        if self.acked < self.parts_at_ack {
            self.acked = self.parts_at_ack;
            self.sample = None;
            while self.marks.front().is_some_and(|&(total, _)| total <= self.acked) {
                self.marks.pop_front();
            }
        }
    }

    /// Starts and ends the round trip's measurement (see [`RTT_PROBE_EVERY`]).
    fn probe_rtt(&mut self, now: Instant) {
        match self.probe {
            None => {
                let stale =
                    self.rtts.front().is_some_and(|(at, _)| now.saturating_duration_since(*at) >= RTT_PROBE_EVERY);
                if self.paced() && stale {
                    self.probe = Some((now, None));
                }
            }
            Some((since, low)) => {
                let low = low.or((self.in_flight() <= RTT_PROBE_FLIGHT).then_some(now));
                self.probe = Some((since, low));
                let long = RTT_PROBE_FOR.as_secs_f64().max(self.rtt().min(RTT_COUNTED));
                let done = low.is_some_and(|low| now.saturating_duration_since(low).as_secs_f64() >= long);
                // Whatever it measured, it ends within the hold's limit.
                if done || now.saturating_duration_since(since) >= ACK_QUIET {
                    self.probe = None;
                    // The shortest from now on is what the probe measured, or the next one.
                    while self.rtts.len() > 1 && self.rtts.front().is_some_and(|(at, _)| *at < since) {
                        self.rtts.pop_front();
                    }
                    if let Some(front) = self.rtts.front_mut() {
                        front.0 = front.0.max(since);
                    }
                }
            }
        }
    }

    /// Counts `length` bytes (`parts` of them PART data) as handed when the bucket and the cap have room, else says
    /// how long until they may.
    fn take(&mut self, length: usize, parts: usize, now: Instant) -> Option<Duration> {
        if parts > 0 {
            let quiet = |at: Option<Instant>| at.map_or(true, |at| now.saturating_duration_since(at) >= RESUME_GAP);
            if self.burst.is_some() && quiet(self.burst.map(|(_, last)| last)) && quiet(self.last_ack) {
                self.parts_at_ack = self.parts;
                self.forget_unacknowledged();
                self.held = None;
            }
            self.burst = match self.burst {
                Some((first, last)) if now.saturating_duration_since(last) < BURST_GAP => Some((first, now)),
                _ => Some((now, now)),
            };
        }
        if let Phase::First { waiting } = self.phase {
            if parts > 0 && self.parts > 0 && self.parts + parts as u64 > FIRST_WINDOW {
                let since = waiting.unwrap_or(now);
                if now.saturating_duration_since(since) < FIRST_WAIT {
                    self.phase = Phase::First { waiting: Some(since) };
                    return Some(NAP);
                }
                // FRIENDS-PROTOCOL-1: remove after 2027-06-30. A Friends protocol 1 Rust helper sends no piece HAVEs
                // for copies and pulls: the link goes unpaced.
                self.phase = Phase::Unpaced;
            }
        }
        self.drain_level(now);
        if parts > 0 {
            self.probe_rtt(now);
        }
        let room = (self.depth() - length as f64).max(0.0);
        if self.paced() && self.level > room {
            return Some(Duration::from_secs_f64((self.level - room) / self.pace()));
        }
        if parts > 0 && self.paced() && self.in_flight() > 0.0 && self.in_flight() + parts as f64 > self.cap() {
            let since = *self.held.get_or_insert(now);
            let quiet = (3.0 * self.ack_spacing).max(ACK_QUIET.as_secs_f64());
            if self.last_ack.is_some_and(|at| now.saturating_duration_since(at).as_secs_f64() >= quiet) {
                self.forget_unacknowledged();
            }
            if now.saturating_duration_since(since) < HOLD_MAX {
                return Some(NAP);
            }
            self.phase = Phase::Unpaced;
            self.sample = None;
        }
        self.held = None;
        self.level += length as f64;
        if parts > 0 {
            self.parts += parts as u64;
            self.marks.push_back((self.parts, now));
        }
        None
    }

    fn acknowledged(&mut self, bytes: u64, now: Instant) {
        self.drain_level(now);
        self.acked = (self.acked + bytes).min(self.parts);
        self.parts_at_ack = self.parts;
        self.held = None;
        if let Some(last) = self.last_ack {
            let spacing = now.saturating_duration_since(last).as_secs_f64();
            self.ack_spacing = (0.8 * self.ack_spacing).max(spacing);
        }
        self.last_ack = Some(now);
        // The round trip of the last byte acknowledged: from the write that handed it.
        let mut handed = None;
        while let Some(&(total, at)) = self.marks.front() {
            if total > self.acked {
                break;
            }
            handed = Some(at);
            self.marks.pop_front();
        }
        if let Some(at) = handed {
            let rtt = now.saturating_duration_since(at).as_secs_f64();
            while self.rtts.back().is_some_and(|&(_, kept)| kept >= rtt) {
                self.rtts.pop_back();
            }
            self.rtts.push_back((now, rtt));
        }
        while self.rtts.len() > 1
            && self.rtts.front().is_some_and(|(t, _)| now.saturating_duration_since(*t) > RTT_WINDOW)
        {
            self.rtts.pop_front();
        }
        if !self.paced() {
            // The first acknowledgement, or the first after parts went unacknowledged too long: paced from now on.
            self.phase = Phase::Paced;
            self.level = 0.0;
            self.level_at = now;
        }
        let fresh = Sample { started: now, acked: self.acked, acks: 0 };
        let Some(sample) = self.sample else {
            self.sample = Some(fresh);
            return;
        };
        let acks = sample.acks + 1;
        let span = now.saturating_duration_since(sample.started);
        if span < SAMPLE_MIN || acks < SAMPLE_ACKS {
            self.sample = Some(Sample { acks, ..sample });
            return;
        }
        self.sample = Some(fresh);
        let rate = self.acked.saturating_sub(sample.acked) as f64 / span.as_secs_f64();
        self.samples.push_back((now, rate));
        while self.samples.front().is_some_and(|(at, _)| now.saturating_duration_since(*at) > RATE_WINDOW) {
            self.samples.pop_front();
        }
        self.rate = self.samples.iter().map(|(_, r)| *r).fold(0.0, f64::max);
    }
}
