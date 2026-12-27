//! What the line carries while the app sends far less than it may: a still or small picture proves nothing, and the rate
//! would stay where it is. The rules are WebRTC's (`AlrDetector`, `ProbeController`, `ProbeBitrateEstimator`): while
//! the app limits what goes, a short burst of filler goes at twice the rate. What arrives of it is the new rate, and one
//! that got through is followed by the next at once. The bursts are WebRTC's longer ones, paced by the polls; packets are
//! looked at just as rarely there. Where nothing is known, at the start of a line and after a drop, a tiny one goes first,
//! and none is larger than the sound can wait for on the line as far as it is known.
//! Libraries before 99 skip the filler and never answer; after a few tries they get none.
use super::repair::Line;
use super::*;

/// The app limits what goes when it uses less than this of the rate, seen over half a second.
const USED: f64 = 0.65;
const STARTS: f64 = 0.8;
const STOPS: f64 = 0.5;
const AGAIN: Duration = Duration::from_secs(5);
/// A line so full that the answer takes long tells most.
const ANSWER: Duration = Duration::from_secs(3);
const ENDED: Duration = Duration::from_secs(3);
/// What a burst led to is old after this.
const FOLLOWS: Duration = Duration::from_secs(1);
const MOST: f64 = 5000.0;
const LASTS: f64 = 0.08;
const LARGEST: usize = 30_000;
/// So long, in seconds, a burst may fill the line as far as it is known.
const FILLS: f64 = 0.2;
/// Packets are looked at so often, in milliseconds.
const LOOK: f64 = 20.0;
const PADS: usize = 5;
const PAD: usize = 1127;
/// The tiny burst's fillers go at once: only a line that carries `KNOWN` and more has them there in one look.
const TINY: usize = 400;
const KNOWN: f64 = 400.0;
/// A path that never answered so many is left alone.
const TRIES: u8 = 3;

struct Run {
    /// None is the tiny one.
    target: Option<f64>,
    size: usize,
    whole: usize,
    pads: usize,
    begun: Instant,
    /// All that went since it began, without the last poll's, and when that left.
    bytes: usize,
    before: usize,
    last: Instant,
    ended: Option<Instant>,
}

/// The burst after this one: what it goes at, the rate it was meant for, and since when.
struct Next {
    target: Option<f64>,
    rate: f64,
    at: Instant,
}

#[derive(Default)]
pub(super) struct Prober {
    budget: f64,
    seen: Option<Instant>,
    limited: Option<Instant>,
    free: Option<Instant>,
    number: u8,
    run: Option<Run>,
    last: Option<Instant>,
    next: Option<Next>,
    /// The line carries at least this; 0 while nothing is known.
    known: f64,
    answered: bool,
    /// The last burst said nothing, or less than the rate, and goes once more.
    again: bool,
    less: Option<f64>,
    tries: u8,
}
impl Prober {
    /// After the pictures of a poll, `went` bytes of them: the filler that goes now.
    pub(super) fn step(&mut self, went: usize, line: &mut Line) -> Vec<Vec<u8>> {
        let now = Instant::now();
        let since = self.seen.replace(now).map_or(0.02, |at| now.duration_since(at).as_secs_f64().min(0.1));
        let least = line.rate() * USED * 125.0;
        let most = least * 0.5;
        self.budget = (self.budget + least * since - went as f64).clamp(-most, most);
        if self.budget > most * STARTS {
            self.limited.get_or_insert(now);
        } else if self.budget < most * STOPS && self.limited.take().is_some() {
            self.free = Some(now);
        }
        if let Some(run) = &mut self.run {
            if run.ended.is_some_and(|at| at.elapsed() > ANSWER) {
                self.run = None;
                self.tries = self.tries.saturating_add(1);
            } else if run.ended.is_none() && run.last.elapsed() > Duration::from_millis(200) {
                // The app did not ask for so long: what is due now would go at once.
                self.run = None;
            }
        } else if let Some(target) = self.wanted(now, line) {
            self.number = self.number.wrapping_add(1);
            self.last = Some(now);
            let (size, whole) = target.map_or((TINY, 0), |target| {
                let whole = (target * LASTS).min(self.known * FILLS) * 125.0;
                (((target * 125.0 * 0.016) as usize).clamp(200, PAD), (whole as usize).min(LARGEST))
            });
            self.run =
                Some(Run { target, size, whole, pads: 0, begun: now, bytes: 0, before: 0, last: now, ended: None });
        }
        let Some(run) = self.run.as_mut().filter(|run| run.ended.is_none()) else { return Vec::new() };
        if run.target.is_some() {
            line.probed(now);
        }
        run.before = run.bytes;
        run.last = now;
        run.bytes += went;
        // The first poll sends what is due until the next one.
        let lasts = now.duration_since(run.begun).as_secs_f64() + 0.02;
        let due = run.target.map_or(f64::MAX, |target| target * 125.0 * lasts);
        let mut pads = Vec::new();
        while (run.bytes as f64) < due && (run.bytes < run.whole || run.pads < PADS) {
            run.pads += 1;
            run.bytes += run.size + 25;
            let mut pad = vec![0; run.size];
            pad[0] = self.number;
            pad[1] = u8::from(run.bytes >= run.whole && run.pads >= PADS);
            pads.push(pad);
        }
        if run.bytes >= run.whole && run.pads >= PADS || line.full() {
            run.ended = Some(now);
        }
        pads
    }
    /// The burst that goes now, `Some(None)` for the tiny one.
    fn wanted(&mut self, now: Instant, line: &mut Line) -> Option<Option<f64>> {
        let limited = self.limited.is_some() || self.free.is_some_and(|at| now.duration_since(at) < ENDED);
        if !limited || !line.calm() {
            return None;
        }
        let rate = line.rate();
        if line.began() {
            // Another line, perhaps another library there.
            (self.answered, self.tries, self.next, self.less, self.known) = (false, 0, None, None, 0.0);
            return Some(None);
        }
        if !self.answered && self.tries >= TRIES {
            return None;
        }
        let next = self.next.take().filter(|next| now.duration_since(next.at) < FOLLOWS && rate >= next.rate);
        if let Some(next) = next {
            return Some(next.target);
        }
        let rested = |last: Option<Instant>| last.is_none_or(|at| now.duration_since(at) >= AGAIN);
        if line.dropped().is_some() && rested(self.last) {
            self.again = false;
            return Some(None);
        }
        let due = self.limited.is_some_and(|at| rested(Some(self.last.unwrap_or(at))));
        let target = (rate * 2.0).min(MOST);
        if !due || target * 0.95 <= rate {
            return None;
        }
        self.again = false;
        if self.known * 4.0 <= rate || self.less.is_some() {
            // The rate is far above what a burst showed, or one found less and was not asked again.
            return Some(None);
        }
        self.known = self.known.min(rate);
        Some(Some(target.min(self.known * 5.0)))
    }
    fn follow(&mut self, target: Option<f64>, line: &Line) {
        self.next = Some(Next { target, rate: line.rate(), at: Instant::now() });
    }
    /// So many bytes came there within so many milliseconds, those of the first look not counted, and so many fillers.
    pub(super) fn answer(&mut self, data: &[u8], line: &mut Line) {
        let &[number, a, b, c, d, e, f, pads] = data else { return };
        let ours = |run: &mut Run| number == self.number && run.ended.is_some();
        let Some(run) = self.run.take_if(ours) else { return };
        (self.answered, self.tries) = (true, 0);
        let took = f64::from(u16::from_be_bytes([e, f]));
        let went = run.last.duration_since(run.begun).as_secs_f64() * 1000.0;
        let came = f64::from(u32::from_be_bytes([a, b, c, d])) * 8.0 / took.max(1.0);
        let sent = match run.target {
            Some(target) if went > 0.0 => (run.before as f64 * 8.0 / went).min(target),
            Some(target) => target,
            None => KNOWN,
        };
        let stretched = (took + LOOK) / (went + LOOK);
        let there = usize::from(pads) * 10 >= run.pads * 8;
        if stretched > 1.3 && took - went > LOOK * 1.5 {
            // A full line does this, and so does a moment without radio: one alone lowers nothing.
            let carries = (came * 0.95).min(sent);
            if carries >= line.rate() {
                (self.known, self.less) = (carries, None);
                line.carries(carries, true);
            } else if let Some(less) = self.less.take() {
                self.known = carries.max(less);
                line.carries(self.known, true);
            } else {
                self.less = Some(carries);
                self.follow(run.target, line);
            }
        } else if stretched > 0.6 && there && (run.target.is_some() || took < LOOK * 0.5) {
            (self.again, self.less) = (false, None);
            let Some(target) = run.target else {
                self.known = KNOWN;
                // Not faster: it has to last longer than one poll to be measured.
                return self.follow(Some((line.rate() * 2.0).clamp(KNOWN * 4.0, KNOWN * 5.0)), line);
            };
            self.known = sent / stretched.max(1.0);
            line.carries(self.known, false);
            if self.known > target * 0.7 && target < MOST {
                self.follow(Some((self.known * 2.0).min(MOST)), line);
            }
        } else if !std::mem::replace(&mut self.again, true) {
            // Lost, or looked at all at once: it says nothing. Once more, not for ever.
            self.follow(run.target, line);
        }
    }
}

/// The other side of it: what came of a burst.
#[derive(Default)]
pub(in super::super) struct Heard {
    number: u8,
    pads: u8,
    whole: bool,
    first: Option<(Instant, u64)>,
    last: Option<(Instant, u64)>,
}
impl Heard {
    /// A look at what came at `now`: one of `number`'s fillers, perhaps its last, `bytes` in all so far.
    pub(in super::super) fn pad(&mut self, number: u8, whole: bool, now: Instant, bytes: u64) {
        if self.first.is_none() || self.number != number {
            *self = Self { number, first: Some((now, bytes)), ..Default::default() };
        }
        if self.first.is_some_and(|(at, _)| at == now) {
            self.first = Some((now, bytes));
        }
        self.pads = self.pads.saturating_add(1);
        self.whole |= whole;
        self.last = Some((now, bytes));
    }
    /// The word for the sender once the last is there, or no more comes. On a slow line they are far apart.
    pub(in super::super) fn word(&mut self, now: Instant) -> Option<Vec<u8>> {
        let ends = Duration::from_millis(if self.whole { 10 } else { 400 });
        let (last, bytes) = self.last.filter(|(at, _)| now.duration_since(*at) > ends)?;
        let (first, before) = self.first.take()?;
        self.last = None;
        let mut word = vec![self.number];
        word.extend_from_slice(&((bytes - before).min(1 << 30) as u32).to_be_bytes());
        word.extend_from_slice(&(last.duration_since(first).as_millis().min(60_000) as u16).to_be_bytes());
        word.push(self.pads);
        Some(word)
    }
}
