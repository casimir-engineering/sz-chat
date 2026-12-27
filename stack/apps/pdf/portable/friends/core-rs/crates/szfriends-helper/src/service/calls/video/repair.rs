//! Pictures in datagrams between two devices that both answer for them (from library 97 on). The receiver says every few
//! polls what came, how long the line's queue is and which packets it misses; the sender sends those again while they
//! are still of use, and follows the line with its rate, as WebRTC does: up quickly while nothing waits in the line,
//! down to what arrives when a queue grows, and not for a packet lost now and then. An older device ignores these
//! packets, and pictures go to it as before.
use super::tx::Sending;
use super::*;
use std::collections::BTreeMap;

/// In place of a part's index: the whole picture.
const WHOLE: u16 = u16::MAX;
const HEAD: usize = 37;
const ASKS: usize = 90;
/// Pictures in assembly at once.
const OPEN: usize = 48;
/// A part is missed when a later one came. The last ones of a picture have none after them: they are missed after this.
const TAIL: Duration = Duration::from_millis(60);

const LEAST: f64 = 48.0;
const MOST: f64 = 8000.0;
/// What the apps are told: between two of these their encoders are left alone.
const STEPS: [u32; 19] =
    [48, 96, 160, 256, 360, 480, 600, 720, 1000, 1300, 1600, 2000, 2400, 3200, 4000, 5000, 6000, 7000, 8000];
/// More than this waits in the line (ms): it is too full. Less than the second: there is room.
const FULL: u16 = 60;
const ROOM: u16 = 30;

pub(super) struct Said {
    pub top: u64,
    pub got: u64,
    pub bytes: u64,
    pub queue: Option<u16>,
    pub need: bool,
    /// The app there takes pictures up to `BIG`.
    pub big: bool,
    pub source: u8,
    pub seq: u64,
    pub asks: Vec<(u64, u16)>,
}
impl Said {
    pub fn write(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(HEAD + 10 * self.asks.len());
        b.push(1);
        for v in [self.top, self.got, self.bytes, self.seq] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        b.extend_from_slice(&self.queue.unwrap_or(u16::MAX).to_be_bytes());
        b.push(u8::from(self.need) | u8::from(self.big) << 1);
        b.push(self.source);
        for (seq, index) in &self.asks {
            b.extend_from_slice(&seq.to_be_bytes());
            b.extend_from_slice(&index.to_be_bytes());
        }
        b
    }
    /// Anything after what is known here is left to later versions, by the first byte.
    pub fn read(b: &[u8]) -> Option<Self> {
        if b.len() < HEAD || b[0] != 1 || b.len() > HEAD + 10 * ASKS || (b.len() - HEAD) % 10 != 0 || b[36] > 2 {
            return None;
        }
        let long = |at: usize| u64::from_be_bytes(b[at..at + 8].try_into().unwrap());
        if long(25) >= u64::MAX - 1 {
            return None;
        }
        let queue = u16::from_be_bytes([b[33], b[34]]);
        Some(Self {
            top: long(1),
            got: long(9),
            bytes: long(17),
            seq: long(25),
            queue: (queue != u16::MAX).then_some(queue),
            need: b[35] & 1 != 0,
            big: b[35] & 2 != 0,
            source: b[36],
            asks: b[HEAD..]
                .chunks_exact(10)
                .map(|c| (u64::from_be_bytes(c[..8].try_into().unwrap()), u16::from_be_bytes([c[8], c[9]])))
                .collect(),
        })
    }
}

/// How long packets are under way beyond the shortest of the last 10 to 20 s: what waits in the line. The two clocks
/// are never compared, only their difference over time.
pub(super) struct Ear {
    epoch: Instant,
    shortest: (i64, i64),
    span: Instant,
    recent: VecDeque<(Instant, i64)>,
    full: Option<Instant>,
    /// How much later than on the best moment the last pictures were whole (ms), and how long they are held for it.
    late: VecDeque<i64>,
    held: f64,
}
impl Default for Ear {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            epoch: now,
            shortest: (i64::MAX, i64::MAX),
            span: now,
            recent: VecDeque::new(),
            full: None,
            late: VecDeque::new(),
            held: 0.0,
        }
    }
}
impl Ear {
    fn ms(&self) -> i64 {
        self.epoch.elapsed().as_millis() as i64
    }
    /// None before the first packet: a picture from before a new path may still wait then.
    fn base(&self) -> Option<i64> {
        Some(self.shortest.0.min(self.shortest.1)).filter(|base| *base != i64::MAX)
    }
    fn packet(&mut self, sent: u32) {
        let (now, took) = (Instant::now(), self.ms() - i64::from(sent));
        if self.span.elapsed() >= Duration::from_secs(10) {
            (self.span, self.shortest) = (now, (self.shortest.1, took));
        }
        self.shortest.1 = self.shortest.1.min(took);
        self.recent.push_back((now, took));
    }
    /// The quickest of the last packets counts: the others waited for a poll or a radio, not behind a queue.
    fn queue(&mut self) -> Option<u16> {
        while self.recent.front().is_some_and(|(at, _)| at.elapsed() > Duration::from_millis(150)) {
            self.recent.pop_front();
        }
        let least = self.recent.iter().map(|(_, took)| *took).min()?;
        let queue = (least - self.base()?).clamp(0, 10_000);
        if queue <= i64::from(FULL) {
            self.full = None;
        } else if self.full.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
            // The sender gave way all that time and it got no shorter: another way, not a queue.
            (self.span, self.shortest, self.full) = (Instant::now(), (least, least), None);
        }
        Some(queue as u16)
    }
    /// A picture is whole that was taken at `taken` by the sender's clock.
    fn whole(&mut self, taken: i64) {
        let Some(base) = self.base() else { return };
        self.late.push_back((self.ms() - taken - base).clamp(0, 1000));
        if self.late.len() > 60 {
            self.late.pop_front();
        }
        let mut sorted: Vec<i64> = self.late.iter().copied().collect();
        sorted.sort_unstable();
        let wanted = sorted[sorted.len() * 9 / 10].min(120) as f64;
        self.held += (wanted - self.held) * 0.1;
    }
    /// Whether it is shown now: evenly, as late as nine of ten pictures come.
    fn due(&self, taken: i64) -> bool {
        self.base().is_none_or(|base| (self.ms() - taken - base) as f64 + 10.0 >= self.held)
    }
}

struct Part {
    batch: Batch,
    taken: Option<i64>,
    /// The parts below this one were sent before it.
    high: usize,
    moved: Instant,
}
/// Several pictures in assembly, handed on in their order.
#[derive(Default)]
pub(super) struct Lane {
    parts: BTreeMap<u64, Part>,
    asked: BTreeMap<(u64, u16), Instant>,
    /// The last picture the other side says it sent in full.
    known: u64,
    /// The other side sends again what is asked for.
    repairs: bool,
    ear: Ear,
    /// When and how the packet at hand left: its own time, and its picture's.
    stamp: Option<i64>,
    counts: (u64, u64),
    reported: (u64, u64),
    round: Duration,
    waits: Option<Instant>,
}

impl Rx {
    pub(super) fn repair(&mut self, on: bool) {
        if on != self.lane.is_some() {
            self.lane = on.then(Lane::default);
        }
    }
    /// A stamped packet: when it left and how old its picture was then.
    pub(super) fn stamped(&mut self, data: &[u8]) {
        if data.len() <= 6 {
            return;
        }
        let sent = u32::from_be_bytes(data[..4].try_into().unwrap());
        let age = u16::from_be_bytes([data[4], data[5]]);
        let Some(lane) = &mut self.lane else { return };
        lane.ear.packet(sent);
        lane.stamp = Some(i64::from(sent) - i64::from(age));
        self.receive(&data[6..], true);
        if let Some(lane) = &mut self.lane {
            lane.stamp = None;
        }
    }
    pub(super) fn place(
        &mut self,
        (seq, index, stride, total): (u64, usize, usize, usize),
        image: Picture,
        data: &[u8],
    ) {
        let Some(lane) = &mut self.lane else { return };
        if seq <= self.floor || lane.parts.len() >= OPEN && !lane.parts.contains_key(&seq) {
            return;
        }
        let (now, taken) = (Instant::now(), lane.stamp);
        let part = lane.parts.entry(seq).or_insert_with(|| {
            let n = total.div_ceil(stride);
            let image = Picture { bytes: vec![0; total], ..image };
            let batch = Batch { stride, image, udp: true, have: vec![false; n], left: n };
            Part { batch, taken, high: 0, moved: now }
        });
        let b = &mut part.batch;
        if b.image.bytes.len() != total
            || b.image.meta != meta(data).or(b.image.meta)
            || index >= b.have.len()
            || b.have[index]
        {
            return;
        }
        let start = index * stride;
        let body = &data[HEADER + 5..];
        if start + body.len() > b.image.bytes.len() {
            return;
        }
        b.image.bytes[start..start + body.len()].copy_from_slice(body);
        b.have[index] = true;
        b.left -= 1;
        (part.high, part.moved) = (part.high.max(index), now);
        self.advance();
    }
    /// Half a picture from the stream that is no longer needed.
    fn passed(&mut self) {
        if self.batch.as_ref().is_some_and(|b| b.image.seq <= self.floor) {
            self.batch = None;
        }
    }
    pub(super) fn advance(&mut self) {
        loop {
            let Some(lane) = &mut self.lane else { return };
            let next = self.floor + 1;
            let whole = |p: &Part| p.batch.left == 0;
            let key = |p: &Part| p.batch.image.meta.is_some_and(|m| m.key);
            let seq = if lane.parts.get(&next).is_some_and(whole) {
                next
            } else if let Some((seq, _)) = lane.parts.iter().rev().find(|(_, p)| whole(p) && key(p)) {
                // Nothing before a key picture is needed any more.
                *seq
            } else {
                return;
            };
            lane.parts = lane.parts.split_off(&seq);
            lane.waits = None;
            let Some(part) = lane.parts.remove(&seq) else { return };
            lane.asked.retain(|(of, _), _| *of > seq);
            if let Some(taken) = part.taken {
                lane.ear.whole(taken);
            }
            self.floor = seq;
            self.passed();
            let mut image = part.batch.image;
            image.at = Instant::now();
            image.taken = part.taken;
            self.deliver(image, IN_A_ROW + 4);
        }
    }
    /// So many pictures are not whole, and so many of their parts are missing.
    pub(super) fn open(&self) -> (usize, usize) {
        let left = |l: &Lane| (l.parts.len(), l.parts.values().map(|p| p.batch.left).sum());
        self.lane.as_ref().map_or((0, 0), left)
    }
    /// Whether the front picture's moment has come.
    pub(super) fn due(&self) -> bool {
        let taken = self.ready.front().and_then(|(image, _)| image.taken);
        self.ready.len() >= 4 || self.lane.as_ref().zip(taken).is_none_or(|(lane, taken)| lane.ear.due(taken))
    }
    /// A picture that will not get whole in time is given up, and all that build on it.
    pub(super) fn expire_lane(&mut self) {
        let Some(lane) = &mut self.lane else { return };
        lane.parts = lane.parts.split_off(&(self.floor + 1));
        let Some(first) = lane.parts.values().map(|p| p.batch.image.at).min() else {
            lane.waits = None;
            return;
        };
        let since = *lane.waits.get_or_insert(first);
        let patience = if lane.repairs { Duration::from_millis(400) + 2 * lane.round } else { NARROW_IP_DEADLINE };
        if since.elapsed() < patience.min(Duration::from_millis(1200)) {
            return;
        }
        lane.waits = None;
        // A key picture that still moves is worth waiting for: on a slow line a part comes every 200 ms.
        let alive =
            |p: &Part| p.batch.image.meta.is_some_and(|m| m.key) && p.moved.elapsed() < Duration::from_millis(500);
        let key = lane.parts.iter().find(|(_, p)| alive(p)).map(|(seq, _)| *seq);
        let last = lane.parts.keys().next_back().copied().unwrap_or(self.floor);
        self.floor = key.map_or(last, |seq| seq - 1);
        lane.parts = lane.parts.split_off(&(self.floor + 1));
        if key.is_some() {
            lane.waits = Some(Instant::now());
        }
        self.passed();
        self.loss(1);
    }
    /// What is missed and was not asked for within a round trip.
    fn asks(&mut self) -> Vec<(u64, u16)> {
        let (floor, need) = (self.floor, self.need);
        let Some(lane) = &mut self.lane else { return Vec::new() };
        let again = (lane.round * 5 / 4).max(Duration::from_millis(45));
        let newest = lane.parts.keys().next_back().copied().unwrap_or(0);
        let mut asks = Vec::new();
        for seq in floor + 1..=newest.max(lane.known).min(floor.saturating_add(OPEN as u64)) {
            let Some(part) = lane.parts.get(&seq) else {
                if !need {
                    asks.push((seq, WHOLE));
                }
                continue;
            };
            let b = &part.batch;
            if b.left == 0 || need && !b.image.meta.is_some_and(|m| m.key) {
                continue;
            }
            let all = seq < newest || seq <= lane.known || part.moved.elapsed() > TAIL;
            let sent = if all { b.have.len() } else { part.high };
            asks.extend((0..sent).filter(|i| !b.have[*i]).map(|i| (seq, i as u16)));
        }
        asks.retain(|ask| lane.asked.get(ask).is_none_or(|at| at.elapsed() >= again));
        asks.truncate(ASKS);
        for ask in &asks {
            lane.asked.insert(*ask, Instant::now());
        }
        asks
    }
    /// Of a hundred packets so many were lost since the last report; none where nothing says so.
    pub(super) fn packets_lost(&mut self) -> Option<u8> {
        let lane = self.lane.as_mut()?;
        let (top, got) = (lane.counts.0.checked_sub(lane.reported.0), lane.counts.1.checked_sub(lane.reported.1));
        lane.reported = lane.counts;
        let (top, got) = (top?, got?);
        (top >= 5).then(|| (100 * top.saturating_sub(got) / top) as u8)
    }
}

fn meta(data: &[u8]) -> Option<Format> {
    let codec = [Codec::Avc, Codec::Hevc, Codec::Av1].into_iter().find(|c| data[HEADER] & 127 == *c as u8)?;
    Format::read(&data[HEADER..HEADER + 5], codec)
}

/// The sender's idea of the line.
pub(super) struct Line {
    rate: f64,
    home: bool,
    started: bool,
    told: Option<Instant>,
    past: VecDeque<(Instant, u64, u64, u64)>,
    full: u8,
    grown: Option<Instant>,
    cut: Option<Instant>,
    /// What went through when the line was last too full.
    ceiling: Option<f64>,
    /// The rate before it fell, and when it last did.
    before: Option<(f64, Instant)>,
    /// The line began, or began again after a break.
    began: bool,
    /// A burst goes until then (`probe.rs`): what waits or is lost is its own.
    probed: Option<Instant>,
    queue: Option<u16>,
    /// Even the least is too much since then; pictures rest for the sound.
    starved: Option<Instant>,
    rests: Option<Instant>,
    rested: u32,
}
impl Default for Line {
    fn default() -> Self {
        Self {
            rate: 800.0,
            home: false,
            started: false,
            told: None,
            past: VecDeque::new(),
            full: 0,
            grown: None,
            cut: None,
            ceiling: None,
            before: None,
            began: true,
            probed: None,
            queue: None,
            starved: None,
            rests: None,
            rested: 0,
        }
    }
}
impl Line {
    /// A home network carries good pictures from the first one on; elsewhere the line shows within a second or two.
    pub fn start(&mut self, home: bool) {
        self.home = home;
        if !self.started {
            self.rate = if home { 2400.0 } else { 800.0 };
        }
    }
    pub fn fresh(&self) -> bool {
        self.told.is_some_and(|at| at.elapsed() < Duration::from_millis(1500))
    }
    pub fn resting(&self) -> bool {
        self.rests.is_some_and(|until| Instant::now() < until)
    }
    /// The rest is over: a new chain begins.
    pub fn rested(&mut self) -> bool {
        self.rests.is_some_and(|until| Instant::now() >= until) && self.rests.take().is_some()
    }
    pub fn kbps(&self) -> u32 {
        STEPS.into_iter().rfind(|step| f64::from(*step) <= self.rate + 0.5).unwrap_or(STEPS[0])
    }
    /// Bytes a second. A key picture of so many bytes crosses a home line in under 100 ms while nothing waits in it.
    pub fn pace(&self, key: Option<usize>) -> f64 {
        if self.cut.is_some_and(|at| at.elapsed() < Duration::from_millis(1500)) {
            // The line empties first.
            return self.rate * 1.1 * 125.0;
        }
        let pace = (self.rate * 2.5).max(1000.0) * 125.0;
        let free = self.home && self.rate >= 2400.0 && self.full == 0 && self.ceiling.is_none();
        key.filter(|_| free).map_or(pace, |bytes| pace.max((bytes as f64 / 0.07).min(6_500_000.0)))
    }
    fn falls(&mut self, now: Instant) {
        let rate = self.before.filter(|(_, at)| now.duration_since(*at) < Duration::from_secs(2)).map(|(rate, _)| rate);
        self.before = Some((rate.unwrap_or(self.rate).max(self.rate), now));
    }
    pub fn rate(&self) -> f64 {
        self.rate
    }
    pub fn full(&self) -> bool {
        self.queue.is_some_and(|q| q > FULL)
    }
    /// Nothing waits in the line, and it did not lately.
    pub fn calm(&self) -> bool {
        self.fresh()
            && self.rests.is_none()
            && self.queue.is_some_and(|q| q < ROOM)
            && self.cut.is_none_or(|at| at.elapsed() > Duration::from_millis(500))
    }
    /// Once after each beginning.
    pub fn began(&mut self) -> bool {
        std::mem::take(&mut self.began)
    }
    /// What the rate was, where it fell by more than a third in the last seconds.
    pub fn dropped(&self) -> Option<f64> {
        self.before.filter(|(rate, at)| self.rate < rate * 0.66 && at.elapsed() < Duration::from_secs(5)).map(|b| b.0)
    }
    pub fn probed(&mut self, now: Instant) {
        self.probed = Some(now + Duration::from_millis(200));
    }
    /// A burst showed that the line carries so much, and whether that is all.
    pub fn carries(&mut self, kbps: f64, all: bool) {
        if all {
            self.ceiling = Some(kbps);
        } else if self.ceiling.is_some_and(|c| kbps > c) {
            self.ceiling = None;
        }
        let least = if all { LEAST } else { self.rate };
        self.rate = kbps.clamp(least, MOST);
    }
    pub fn told(&mut self, said: &Said) {
        let now = Instant::now();
        let moved = self.past.back().is_some_and(|(_, top, ..)| *top > said.top);
        if moved || !self.fresh() {
            // Another path, or a break: what was before says nothing.
            self.past.clear();
            (self.full, self.grown, self.began) = (0, None, true);
            self.ceiling = self.ceiling.filter(|_| !moved);
        }
        (self.told, self.started, self.queue) = (Some(now), true, said.queue);
        if self.probed.is_some_and(|until| now < until) {
            self.past.clear();
            (self.full, self.grown) = (0, None);
            return;
        }
        self.past.push_back((now, said.top, said.got, said.bytes));
        while self.past.front().is_some_and(|(at, ..)| now.duration_since(*at) > Duration::from_millis(1000)) {
            self.past.pop_front();
        }
        let &(since, top, got, bytes) = self.past.front().unwrap();
        let span = now.duration_since(since).as_secs_f64();
        if span < 0.15 {
            return;
        }
        let (sent, came) = (said.top - top, said.got.saturating_sub(got));
        let loss = if sent >= 20 { 1.0 - came as f64 / sent as f64 } else { 0.0 };
        let arrives = said.bytes.saturating_sub(bytes) as f64 / 125.0 / span;
        let quiet = |ms| self.cut.is_none_or(|at| now.duration_since(at) > Duration::from_millis(ms));
        let queue = said.queue;
        self.full = if queue.is_some_and(|q| q > FULL) { self.full.saturating_add(1) } else { 0 };
        if self.rate <= LEAST && (self.full > 0 || loss > 0.3) {
            if self.starved.get_or_insert(now).elapsed() > Duration::from_secs(2) {
                self.rests = Some(now + Duration::from_secs(2 << self.rested.min(2)));
                self.rested += 1;
                self.starved = None;
            }
        } else {
            self.starved = None;
        }
        if self.full >= 2 {
            if quiet(400) {
                self.falls(now);
                self.ceiling = Some(arrives);
                self.rate = (arrives * 0.85).clamp(self.rate * 0.4, self.rate * 0.95).max(LEAST);
                self.cut = Some(now);
            }
            self.grown = None;
        } else if loss > 0.1 {
            if quiet(1000) {
                self.falls(now);
                self.rate = (self.rate * (1.0 - 0.5 * loss)).max(LEAST);
                self.cut = Some(now);
            }
            self.grown = None;
        } else if loss < 0.05 && queue.is_some_and(|q| q < ROOM) && quiet(500) {
            let since = self.grown.replace(now).map_or(0.05, |at| now.duration_since(at).as_secs_f64().min(0.2));
            // Twice as much each second until the line was full once, then towards that point and slowly past it.
            let near = self.ceiling.is_some_and(|c| self.rate > c * 0.8);
            let next =
                if near { self.rate + since * (self.rate * 0.08).max(40.0) } else { self.rate * 2f64.powf(since) };
            if self.ceiling.is_some_and(|c| next > c * 1.3) {
                self.ceiling = None;
            }
            // What was never sent proves nothing.
            self.rate = next.min((arrives * 1.6 + 200.0).max(self.rate)).min(MOST);
            self.rested = 0;
        } else {
            self.grown = None;
        }
    }
}

impl Tx {
    fn sent_again(&mut self, asks: &[(u64, u16)], round: Duration) {
        self.again.retain(|_, at| at.elapsed() < Duration::from_secs(2));
        for &(seq, index) in asks {
            let parts = |image: &Picture, stride: usize| image.bytes.len().div_ceil(stride);
            let n = match (&self.pending, self.store.iter().rev().find(|s| s.image.seq == seq)) {
                (Some(p), _) if p.image.seq == seq => p.index,
                (_, Some(s)) => parts(&s.image, s.stride),
                _ => continue,
            };
            let all = if index == WHOLE { 0..n } else { usize::from(index)..usize::from(index) + 1 };
            for index in all.filter(|i| *i < n) {
                if self.again.get(&(seq, index)).is_none_or(|at| at.elapsed() >= round.max(Duration::from_millis(35))) {
                    self.again.insert((seq, index), Instant::now());
                    self.resend.push_back((seq, index));
                }
            }
        }
    }
    fn keep(&mut self, sent: Sending) {
        self.store.push_back(sent);
        let mut held: usize = self.store.iter().map(|s| s.image.bytes.len()).sum();
        while self.store.front().is_some_and(|s| held > 3 << 20 || s.image.at.elapsed() > Duration::from_millis(1500)) {
            held -= self.store.pop_front().map_or(0, |s| s.image.bytes.len());
        }
    }
    /// Takes the picture that is out, to send parts of it again.
    pub(super) fn done(&mut self) {
        let next = self.queue.pop_front();
        if let Some(sent) = std::mem::replace(&mut self.pending, next).filter(|s| s.udp && self.keeps) {
            self.whole = sent.image.seq;
            self.keep(sent);
        }
    }
    pub(super) fn pump_line(&mut self, mut send: impl FnMut(u8, Vec<u8>) -> bool) {
        if self.rate.paused() {
            self.resync();
            return;
        }
        let mut went = 0;
        self.pump_pictures(|packet| {
            went += packet.len() + 25;
            send(FRAME3, packet)
        });
        if self.source != 0 && !self.waits {
            for pad in self.prober.step(went, &mut self.rate.line) {
                if !send(FILLER, pad) {
                    return;
                }
            }
        }
    }
    fn pump_pictures(&mut self, mut send: impl FnMut(Vec<u8>) -> bool) {
        // What was cut for the stream starts again beside it, in larger parts.
        for p in self.pending.iter_mut().chain(&mut self.queue).filter(|p| !p.udp) {
            (p.stride, p.index, p.udp) = (DATAGRAM, 0, true);
        }
        if self.waits {
            // Sound does not wait behind pictures.
            (self.room, self.pumped) = (0.0, Some(Instant::now()));
            return;
        }
        let now = Instant::now();
        let since = self.pumped.replace(now).map_or(0.02, |at| now.duration_since(at).as_secs_f64().min(0.06));
        let key = self.pending.as_ref().filter(|p| p.key).map(|p| p.image.bytes.len());
        let pace = self.rate.pace(key);
        // What one poll left over helps the next one, not more.
        self.room = (self.room + pace * since).min((pace * 0.06).clamp(6.0 * DATAGRAM as f64, 160_000.0));
        let sent = self.epoch.elapsed().as_millis() as u32;
        while self.room > 0.0 {
            let (packet, new) = if let Some((seq, index)) = self.resend.front().copied() {
                let of = self.pending.iter().chain(self.store.iter().rev()).find(|s| s.image.seq == seq);
                let Some(s) = of else {
                    self.resend.pop_front();
                    continue;
                };
                (stamp(&s.image, index, s.stride, sent), false)
            } else if let Some(p) = &self.pending {
                (stamp(&p.image, p.index, p.stride, sent), true)
            } else {
                return;
            };
            self.room -= packet.len() as f64 + 60.0;
            if !send(packet) {
                return;
            }
            if !new {
                self.resend.pop_front();
            } else if let Some(p) = &mut self.pending {
                p.index += 1;
                if p.index * p.stride >= p.image.bytes.len() {
                    self.done();
                }
            }
        }
    }
}
fn stamp(image: &Picture, index: usize, stride: usize, sent: u32) -> Vec<u8> {
    let mut b = sent.to_be_bytes().to_vec();
    b.extend_from_slice(&(image.at.elapsed().as_millis().min(60_000) as u16).to_be_bytes());
    b.extend_from_slice(&image.fragment_at(index, stride));
    b
}

impl Video {
    /// What to tell the other side now, after a look at what came: `top` of its packets, `got` of them.
    pub(in super::super) fn say(&mut self, top: u64, got: u64, bytes: u64, round: Duration) -> Option<Vec<u8>> {
        if !self.keeps || self.local.is_none() {
            return None;
        }
        let answers = self.tx.rate.line.fresh();
        let lane = self.rx.lane.as_mut()?;
        if top < lane.counts.0 {
            (lane.ear, lane.reported) = (Ear::default(), (0, 0));
        }
        (lane.counts, lane.round, lane.repairs) = ((top, got), round, answers);
        self.rx.expire();
        let asks = if answers { self.rx.asks() } else { Vec::new() };
        let busy = self.tx.source != 0 || self.rx.source != 0;
        // An older one never answers: it is asked rarely, for it may go on over another app or version in the same call.
        let every = match (answers, busy, self.born.elapsed() < Duration::from_secs(10)) {
            (true, true, _) => 40,
            (_, _, true) => 200,
            (true, ..) => 500,
            _ => 3000,
        };
        let every = if asks.is_empty() { every } else { 15 };
        if self.said.is_some_and(|at| at.elapsed() < Duration::from_millis(every)) {
            for ask in &asks {
                self.rx.lane.as_mut()?.asked.remove(ask);
            }
            return None;
        }
        self.said = Some(Instant::now());
        let queue = self.rx.lane.as_mut()?.ear.queue();
        let big = self.rx.big;
        let (source, seq) = (self.tx.source, if self.tx.source == 0 { self.tx.seq } else { self.tx.whole });
        Some(Said { top, got, bytes, queue, need: self.rx.need && self.rx.source != 0, big, source, seq, asks }.write())
    }
    /// What came of a burst of filler.
    pub(in super::super) fn probed(&mut self, data: &[u8]) {
        self.tx.prober.answer(data, &mut self.tx.rate.line);
    }
    /// What the other side says of the pictures from here, and of its own.
    pub(in super::super) fn heard(&mut self, data: &[u8], round: Duration) {
        let Some(said) = Said::read(data).filter(|_| self.keeps) else { return };
        self.tx.rate.line.told(&said);
        self.tx.big = said.big;
        if self.remote.is_some() && self.tx.peer.is_some() {
            self.tx.peer = Some(Instant::now());
        }
        self.tx.sent_again(&said.asks, round);
        // One that is under way answers it already.
        let asked = round * 3 / 2 + Duration::from_millis(200);
        let coming = self.tx.pending.iter().chain(&self.tx.queue).any(|p| p.key);
        if said.need && !coming && self.tx.keyed.is_none_or(|at| at.elapsed() > asked) {
            self.tx.need = self.tx.source != 0;
        }
        if said.source == 0 {
            if self.rx.source != 0 {
                self.rx.off(said.seq);
            }
        } else if let Some(lane) = &mut self.rx.lane {
            lane.known = lane.known.max(said.seq);
            if said.source == self.rx.source {
                self.rx.last = Some(Instant::now());
            }
        }
    }
}
