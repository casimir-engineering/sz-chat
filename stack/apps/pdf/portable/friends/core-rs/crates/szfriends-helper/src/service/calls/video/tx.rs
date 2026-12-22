use super::*;
use std::collections::VecDeque;

pub(super) struct Sending {
    pub(super) image: Picture,
    index: usize,
    udp: bool,
}
pub(super) struct Tx {
    pub(super) selected: Option<Codec>,
    pub(super) local_v2: bool,
    pub(super) wire_v2: bool,
    pub(super) format: Option<Format>,
    pub(super) seq: u64,
    pub(super) source: u8,
    pub(super) pending: Option<Sending>,
    pub(super) peer: Option<Instant>,
    pub(super) need: bool,
    pub(super) rate: rate::Rate,
    queue: VecDeque<Sending>,
    pub(super) last: Option<Instant>,
    debt: f64,
    pub(super) burst: Option<Instant>,
}
impl Default for Tx {
    fn default() -> Self {
        Self {
            selected: Some(Codec::Avc),
            local_v2: false,
            wire_v2: false,
            format: None,
            seq: 0,
            source: 0,
            pending: None,
            peer: None,
            need: false,
            rate: rate::Rate::default(),
            queue: VecDeque::new(),
            last: None,
            debt: 0.0,
            burst: None,
        }
    }
}
impl Tx {
    pub(super) fn kbps(&self, udp: bool) -> u32 {
        self.rate.kbps(udp)
    }
    fn clear_frames(&mut self) {
        self.pending = None;
        self.queue.clear();
    }
    pub(super) fn reset(&mut self) {
        self.clear_frames();
        self.last = None;
        self.burst = None;
        self.debt = 0.0;
        self.rate = rate::Rate::default();
    }
    fn resync(&mut self) {
        self.clear_frames();
        self.need = true;
        self.last = None;
        self.burst = None;
        self.debt = 0.0;
    }
    fn reject_capture(&mut self) {
        // An unadmitted picture has no sequence number. Finish the valid
        // prefix already in flight, then require a key before new deltas.
        self.rate.over_budget(Instant::now());
        self.need = true;
    }
    fn drop_frame(&mut self) {
        self.clear_frames();
        self.rate.pressure(Instant::now(), false);
        self.need = true;
    }
    pub(super) fn ready(&self) -> bool {
        self.peer.is_some_and(|t| t.elapsed() < Duration::from_secs(3))
    }
    pub(super) fn feedback(&mut self, data: &[u8]) {
        if data == [0] {
            self.peer = None;
            self.reset();
            self.need = self.source != 0;
            return;
        }
        let &[1, loss, need] = data else { return };
        if (loss > 100 && loss != 255) || need > 1 {
            return;
        }
        if self.peer.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) {
            return;
        }
        self.peer = Some(Instant::now());
        if need == 1 {
            self.need = true;
        }
        self.rate.report(Instant::now(), loss);
    }
    pub(super) fn input(&mut self, v: &Value, udp: bool) -> Option<u64> {
        if self.pending.as_ref().is_some_and(|p| p.image.at.elapsed() >= DEADLINE || (p.udp && !udp)) {
            self.drop_frame();
        }
        if self.rate.tick(Instant::now(), udp, self.ready()) || self.rate.paused() {
            self.resync();
        }
        let source = match v["video_kind"].as_str() {
            Some("off") => {
                if self.source == 0 {
                    return None;
                }
                self.source = 0;
                self.reset();
                self.need = false;
                return Some(self.seq);
            }
            Some("camera") => 1,
            Some("screen") => 2,
            _ => return None,
        };
        if self.rate.paused() {
            if source != self.source {
                let barrier = (self.source != 0).then_some(self.seq);
                self.source = source;
                return barrier;
            }
            return None;
        }
        let encoded = v["video"].as_str()?;
        let rotate = match v.get("video_rotation") {
            None => 0,
            Some(value) => value.as_u64()?,
        };
        if rotate > 270 || rotate % 90 != 0 || encoded.len() > MAX.div_ceil(3) * 4 {
            self.need = true;
            return None;
        }
        let Ok(bytes) = STANDARD.decode(encoded) else {
            self.need = true;
            return None;
        };
        let Some(format) =
            Format::validate(self.selected?, &bytes, self.format).filter(|f| !self.local_v2 || f.matches(v))
        else {
            self.need = true;
            return None;
        };
        let key = format.key;
        let switched = source != self.source;
        let barrier = (switched && self.source != 0).then_some(self.seq);
        if switched {
            self.need = true;
            self.source = source;
            self.clear_frames();
        }
        if !key && self.need {
            return barrier;
        }
        if !self.ready() {
            // Old audio-only peers silently ignore the versioned report.
            self.need = true;
            return barrier;
        }
        // A large IDR legitimately spans polls. Retain a small bounded
        // chain behind it instead of forcing a second IDR on every overlap.
        if self.queue.len() >= 4 || self.queue.iter().map(|p| p.image.bytes.len()).sum::<usize>() + bytes.len() > MAX {
            self.reject_capture();
            return barrier;
        }
        let now = Instant::now();
        let rate = f64::from(self.kbps(udp)) * 125.0;
        let elapsed = self.last.map_or(1.0, |t| t.elapsed().as_secs_f64());
        self.debt = (self.debt - rate * elapsed).max(0.0);
        self.last = Some(now);
        let allowance = (rate * 0.45).max(8192.0);
        let burst = key && self.burst.is_none_or(|t| t.elapsed() > Duration::from_millis(500));
        if elapsed < 0.010
            || !udp && bytes.len() > MAX_STREAM
            || self.rate.probing() && bytes.len() > 20 * 1024
            || !burst && self.debt + bytes.len() as f64 > allowance
        {
            self.reject_capture();
            return barrier;
        }
        if burst {
            self.burst = Some(now);
            self.debt = (bytes.len() as f64).min(allowance / 2.0);
        } else {
            self.debt += bytes.len() as f64;
        }
        self.seq = self.seq.checked_add(1)?;
        self.need = false;
        self.format = Some(format);
        let image = Picture {
            meta: self.wire_v2.then_some(format),
            seq: self.seq,
            kind: source,
            rotation: (rotate / 90) as u8,
            bytes,
            at: now,
        };
        let sending = Sending { image, index: 0, udp };
        if self.pending.is_some() {
            self.queue.push_back(sending);
        } else {
            self.pending = Some(sending);
        }
        barrier
    }
    pub(super) fn pump(&mut self, mut send: impl FnMut(bool, Vec<u8>) -> bool) {
        self.pump_bounded(usize::MAX, &mut send)
    }
    pub(super) fn pump_bounded(&mut self, bound: usize, mut send: impl FnMut(bool, Vec<u8>) -> bool) {
        if self.pending.is_some() && !self.ready() {
            self.drop_frame();
            return;
        }
        if self.rate.paused() {
            self.resync();
            return;
        }
        let high = self.kbps(true) >= 1600;
        let Some(p) = self.pending.as_mut() else { return };
        let limit = match (p.udp, self.rate.probing()) {
            (true, true) => 2,
            (false, true) => 4,
            (true, false) if high => 16,
            (true, false) => 12,
            (false, false) => 8,
        };
        for _ in 0..limit.min(bound) {
            if !send(p.udp, p.image.fragment(p.index, p.udp)) {
                self.drop_frame();
                return;
            }
            p.index += 1;
            if p.index * size(p.udp) >= p.image.bytes.len() {
                self.pending = self.queue.pop_front();
                self.rate.sent(Instant::now());
                return;
            }
        }
    }
}
