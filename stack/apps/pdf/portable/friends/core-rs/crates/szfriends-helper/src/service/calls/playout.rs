//! When a call's sound over the internet or a home network is played. Packets arrive unevenly, so each waits a little,
//! as long as the last ten seconds' arrivals varied, and leaves on a clock. What is missing when its turn comes is
//! concealed by Opus. The reserve grows and shrinks by whole pitch periods, which nobody hears. After WebRTC's NetEq
//! (<https://webrtc.googlesource.com/src/+/refs/heads/main/modules/audio_coding/neteq/g3doc/index.md>).
use opus::Decoder;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{Duration, Instant},
};

const TICK: usize = 960;
const TICK_TIME: Duration = Duration::from_millis(20);
/// Handed out this far ahead: an app that asks late still has sound to play.
const LEAD: Duration = Duration::from_millis(20);
const WINDOW: Duration = Duration::from_secs(10);
const LEAST: i64 = 20;
const MOST: i64 = 300;
/// Concealed in a row before it is a pause (a muted microphone, a line gone) and the reserve is built anew.
const CONCEAL: usize = 5;
/// This much too late (ms) is caught up at once by leaving out whole packets.
const BEHIND: i64 = 250;
/// The shortest and longest pitch period looked for.
const PITCH: (usize, usize) = (120, 480);

pub(super) type Pending = BTreeMap<u64, (Instant, Vec<u8>)>;

/// What became of packets since the last call, for the report to the sender.
#[derive(Default)]
pub(super) struct Taken {
    pub received: u32,
    pub missing: u32,
}

pub(super) struct Playout {
    pcm: Vec<i16>,
    /// When the next tick is due; none before the reserve is there.
    next: Option<Instant>,
    /// While the reserve is built: when its first packet would have been here on a good moment. After a stall that is
    /// long ago, and nothing more is waited for.
    begun: Option<Instant>,
    /// Samples in the last packet: a missing one had as many.
    span: usize,
    concealed: usize,
    /// Packets whose place was filled lately: one that still comes was late, not lost.
    filled: BTreeSet<u64>,
    origin: Option<(Instant, u32)>,
    transits: VecDeque<(Instant, i64)>,
    target: i64,
    counted: u8,
    /// How long after the fastest packet's arrival sound is played (ms), smoothed.
    delay: Option<i64>,
    changed: Option<Instant>,
    /// Since when a shorter reserve would do: in steady noise no place is ever good, so the best one must serve.
    wanted: Option<Instant>,
}

impl Default for Playout {
    fn default() -> Self {
        Self {
            pcm: Vec::new(),
            next: None,
            begun: None,
            span: TICK,
            concealed: 0,
            filled: BTreeSet::new(),
            origin: None,
            transits: VecDeque::new(),
            target: 2 * LEAST,
            counted: 0,
            delay: None,
            changed: None,
            wanted: None,
        }
    }
}

fn ms(samples: usize) -> i64 {
    (samples / 48) as i64
}

impl Playout {
    fn waiting(&self, decoder: &Decoder, pending: &Pending, before: u64) -> i64 {
        let packets: usize = pending.range(..before).map(|(_, (_, p))| decoder.get_nb_samples(p).unwrap_or(TICK)).sum();
        ms(self.pcm.len() + packets)
    }

    /// A packet that comes after its place was filled: the reserve was too small for it. True once for each.
    pub fn late(&mut self, now: Instant, seq: u64, sent: u32) -> bool {
        let first = self.filled.remove(&seq);
        if first {
            self.note(now, sent);
        }
        first
    }

    /// How long this packet and the fastest one were under way, on a common scale (ms).
    fn note(&mut self, now: Instant, sent: u32) -> (i64, i64) {
        let (at, first) = *self.origin.get_or_insert((now, sent));
        let transit = now.duration_since(at).as_millis() as i64 - i64::from(sent.wrapping_sub(first) as i32);
        self.transits.push_back((now, transit));
        while self.transits.front().is_some_and(|(t, _)| now.duration_since(*t) > WINDOW) {
            self.transits.pop_front();
        }
        self.counted += 1;
        if self.counted >= 10 || self.transits.len() < 20 {
            self.counted = 0;
            let mut sorted: Vec<i64> = self.transits.iter().map(|(_, t)| *t).collect();
            sorted.sort_unstable();
            let late = sorted[(sorted.len() * 97 / 100).min(sorted.len() - 1)] - sorted[0];
            self.target = late.clamp(LEAST, MOST);
        }
        (transit, self.transits.iter().map(|(_, t)| *t).min().unwrap_or(transit))
    }

    /// A packet arrived in time: `sent` is the sender's own clock, only its differences count.
    pub fn arrived(&mut self, now: Instant, seq: u64, sent: u32, decoder: &Decoder, pending: &Pending) {
        let (transit, fastest) = self.note(now, sent);
        if let Some(next) = self.next {
            let until = next.saturating_duration_since(now).as_millis() as i64;
            let delay = until + self.waiting(decoder, pending, seq) + transit - fastest;
            self.delay = Some(self.delay.map_or(delay, |d| (d * 7 + delay) / 8));
        } else {
            let ideal = now.checked_sub(Duration::from_millis((transit - fastest) as u64)).unwrap_or(now);
            self.begun = Some(self.begun.map_or(ideal, |b| b.min(ideal)));
        }
    }

    /// The ticks due now.
    pub fn due(
        &mut self,
        now: Instant,
        decoder: &mut Decoder,
        pending: &mut Pending,
        expected: &mut Option<u64>,
    ) -> (Vec<Vec<i16>>, Taken) {
        let (mut out, mut taken) = (Vec::new(), Taken::default());
        if self.next.is_none() {
            let waited = self.begun.map_or(0, |b| now.duration_since(b).as_millis() as i64);
            if pending.is_empty() || waited < self.target {
                return (out, taken);
            }
            (self.next, self.begun, self.delay, self.concealed) = (Some(now), None, None, 0);
        }
        while pending.len() > 1 && self.waiting(decoder, pending, u64::MAX) > self.target + BEHIND {
            let Some((seq, _)) = pending.pop_first() else { break };
            taken.received += 1;
            taken.missing += expected.map_or(0, |e| seq.saturating_sub(e).min(50) as u32);
            *expected = Some(seq + 1);
            self.delay = None;
        }
        let mut next = self.next.unwrap_or(now);
        if now.duration_since(next) > Duration::from_millis(100) {
            // The app did not ask for a while: what it missed is not made up for all at once.
            next = now - TICK_TIME;
        }
        while next <= now + LEAD {
            while self.pcm.len() < TICK && self.take(now, decoder, pending, expected, &mut taken) {}
            if self.pcm.len() < TICK {
                if self.concealed >= CONCEAL {
                    self.pcm.clear();
                    (self.next, self.delay) = (None, None);
                    return (out, taken);
                }
                self.conceal(decoder, None, TICK);
                self.concealed += 1;
                if self.pcm.len() < TICK {
                    self.pcm.resize(TICK, 0);
                }
            }
            out.push(self.pcm.drain(..TICK).collect());
            next += TICK_TIME;
        }
        self.next = Some(next);
        (out, taken)
    }

    /// Decodes the packet whose turn it is, or conceals it when only later ones are there.
    fn take(
        &mut self,
        now: Instant,
        decoder: &mut Decoder,
        pending: &mut Pending,
        expected: &mut Option<u64>,
        taken: &mut Taken,
    ) -> bool {
        let Some((&seq, (_, later))) = pending.first_key_value() else { return false };
        let gap = seq.saturating_sub(expected.unwrap_or(seq));
        if gap > 0 {
            if gap as usize > CONCEAL {
                taken.missing += gap.min(50) as u32;
                *expected = Some(seq);
                return true;
            }
            taken.missing += 1;
            self.filled.insert(seq - gap);
            if self.filled.len() > 50 {
                self.filled.pop_first();
            }
            *expected = expected.map(|e| e + 1);
            // Its place may have been filled already, while nothing at all was there.
            let filled = self.concealed.min(self.span / TICK);
            self.concealed -= filled;
            let (left, copy) = (self.span - filled * TICK, (gap == 1 && filled == 0).then(|| later.clone()));
            if left > 0 {
                self.conceal(decoder, copy.as_deref(), left);
            }
            return true;
        }
        let Some((_, (_, packet))) = pending.pop_first() else { return false };
        taken.received += 1;
        *expected = Some(seq + 1);
        self.concealed = 0;
        let mut pcm = [0i16; TICK * 3];
        if let Ok(written) = decoder.decode(&packet, &mut pcm, false) {
            self.span = written.max(TICK);
            self.pcm.extend_from_slice(&pcm[..written]);
            self.adjust(now);
        }
        true
    }

    /// From the next packet's copy of the missing one where there is one, else what Opus makes up.
    fn conceal(&mut self, decoder: &mut Decoder, next: Option<&[u8]>, samples: usize) {
        let mut pcm = [0i16; TICK * 3];
        let samples = samples.min(pcm.len());
        if let Ok(written) = decoder.decode(next.unwrap_or(&[]), &mut pcm[..samples], next.is_some()) {
            self.pcm.extend_from_slice(&pcm[..written]);
        }
    }

    /// One pitch period less when sound is played later than needed, one more when the reserve is too small.
    fn adjust(&mut self, now: Instant) {
        let Some(delay) = self.delay else { return };
        if self.changed.is_some_and(|t| now.duration_since(t) < Duration::from_millis(60)) {
            return;
        }
        let shorter = delay > self.target + 30;
        let since = if shorter { *self.wanted.get_or_insert(now) } else { now };
        if !shorter {
            self.wanted = None;
        }
        if !shorter && delay >= self.target - 10 {
            return;
        }
        let urgent = delay > self.target + 100 || now.duration_since(since) > Duration::from_secs(2);
        let Some(period) = pitch(&self.pcm, urgent) else { return };
        let blend = |a: i16, b: i16, i: usize| {
            ((i32::from(a) * (period - i) as i32 + i32::from(b) * i as i32) / period as i32) as i16
        };
        let x = &self.pcm;
        let mut changed = Vec::with_capacity(x.len() + period);
        if shorter {
            changed.extend((0..period).map(|i| blend(x[i], x[period + i], i)));
            changed.extend_from_slice(&x[2 * period..]);
        } else {
            changed.extend_from_slice(&x[..period]);
            changed.extend((0..period).map(|i| blend(x[period + i], x[i], i)));
            changed.extend_from_slice(&x[period..]);
        }
        self.pcm = changed;
        self.delay = Some(if shorter { delay - ms(period) } else { delay + ms(period) });
        (self.changed, self.wanted) = (Some(now), None);
    }
}

/// The period at which the sound repeats itself best; none where it does not and nothing urges.
fn pitch(x: &[i16], urgent: bool) -> Option<usize> {
    let longest = PITCH.1.min(x.len() / 2);
    let mut best = None;
    for period in (PITCH.0..=longest).step_by(4) {
        let (mut ab, mut aa, mut bb) = (0f32, 1f32, 1f32);
        for i in (0..period).step_by(4) {
            let (a, b) = (f32::from(x[i]), f32::from(x[period + i]));
            (ab, aa, bb) = (ab + a * b, aa + a * a, bb + b * b);
        }
        let quiet = (aa + bb) / (period as f32 / 2.0) < 200.0 * 200.0;
        let alike = if quiet { 1.0 } else { ab / (aa * bb).sqrt() };
        if best.is_none_or(|(b, _)| alike >= b) {
            best = Some((alike, period));
        }
    }
    best.filter(|(alike, _)| urgent || *alike > 0.7).map(|(_, period)| period)
}
