use super::*;
use std::collections::VecDeque;

pub(super) struct Sending {
    pub(super) stride: usize,
    pub(super) image: Picture,
    pub(super) key: bool,
    pub(super) index: usize,
    pub(super) udp: bool,
}

pub(super) struct Tx {
    pub(super) short_ok: bool,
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
    pub(super) queue: VecDeque<Sending>,
    pub(super) last: Option<Instant>,
    debt: f64,
    next_fragment: Option<Instant>,
    short_write: Option<Instant>,
    mixer: bool,
    pub(super) burst: Option<Instant>,
    /// Between two people (`repair.rs`): what went out lately, and what goes again.
    pub(super) keeps: bool,
    pub(super) store: VecDeque<Sending>,
    pub(super) resend: VecDeque<(u64, usize)>,
    pub(super) again: std::collections::HashMap<(u64, usize), Instant>,
    /// The last picture that is out in full.
    pub(super) whole: u64,
    pub(super) keyed: Option<Instant>,
    /// Their app takes pictures up to `BIG`.
    pub(super) big: bool,
    /// The line has not taken yet what went before.
    pub(super) waits: bool,
    pub(super) pumped: Option<Instant>,
    pub(super) room: f64,
    pub(super) epoch: Instant,
    pub(super) prober: probe::Prober,
}
impl Default for Tx {
    fn default() -> Self {
        Self {
            short_ok: false,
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
            next_fragment: None,
            short_write: None,
            mixer: false,
            burst: None,
            keeps: false,
            store: VecDeque::new(),
            resend: VecDeque::new(),
            again: Default::default(),
            whole: 0,
            keyed: None,
            big: false,
            waits: false,
            pumped: None,
            room: 0.0,
            epoch: Instant::now(),
            prober: Default::default(),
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
        self.resend.clear();
        self.next_fragment = None;
        self.short_write = None;
    }
    pub(super) fn reset(&mut self) {
        self.clear_frames();
        self.last = None;
        self.burst = None;
        self.debt = 0.0;
        self.rate.renew();
        if self.mixer {
            self.rate.tile_budget(480);
        }
    }
    pub(super) fn begin_mixer(&mut self) {
        self.mixer = true;
        self.reset();
    }
    pub(super) fn fallback_to_stream(&mut self) {
        self.resync();
        self.rate.fallback_to_stream();
        self.need = self.source != 0;
    }
    pub(super) fn resync(&mut self) {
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
    /// They take pictures, though nothing may have been heard for a while: a call that waits for a way keeps its codecs,
    /// or the apps would end the camera.
    pub(super) fn known(&self) -> bool {
        self.ready() || self.keeps && self.peer.is_some_and(|t| t.elapsed() < Duration::from_secs(35))
    }
    /// The largest picture that goes now.
    pub(super) fn most(&self, udp: bool) -> usize {
        if !udp {
            MAX_STREAM
        } else if self.big && self.rate.follows() {
            BIG
        } else {
            MAX
        }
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
        // A report generated before a paced key arrived can reach us while
        // its fragments are still in flight. Finish that repair
        // first. Expiring the queued key already requests a replacement.
        if need == 1
            && !(self.rate.follows() && self.keyed.is_some_and(|at| at.elapsed() < Duration::from_millis(600)))
            && !((self.rate.radio_limit().is_some() || self.rate.narrow_ip_limit().is_some())
                && self.pending.iter().chain(&self.queue).any(|frame| frame.key))
        {
            self.need = true;
        }
        self.rate.report(Instant::now(), loss);
    }
    pub(super) fn input(&mut self, v: &Value, udp: bool) -> Option<u64> {
        let radio = self.rate.radio_limit().is_some();
        let follows = self.rate.follows();
        let patience = |p: &Sending| match (follows, p.key) {
            // Another key picture would only have to cross the same line.
            (true, true) => Duration::from_millis(2500),
            (true, false) => Duration::from_millis(800),
            _ => assembly_deadline(radio, p.image.bytes.len()),
        };
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.image.at.elapsed() >= patience(p) || (p.udp && !udp))
        {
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
        if rotate > 270 || rotate % 90 != 0 || encoded.len() > self.most(true).div_ceil(3) * 4 {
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
        let (row, held) = if follows { (15, 4 * self.most(true)) } else { (4, MAX) };
        if self.queue.len() >= row || self.queue.iter().map(|p| p.image.bytes.len()).sum::<usize>() + bytes.len() > held
        {
            self.reject_capture();
            return barrier;
        }
        let now = Instant::now();
        let rate = f64::from(self.kbps(udp)) * 125.0;
        let elapsed = self.last.map_or(1.0, |t| t.elapsed().as_secs_f64());
        self.debt = (self.debt - rate * elapsed).max(0.0);
        self.last = Some(now);
        let allowance = self.rate.radio_limit().map_or((rate * 0.45).max(8192.0), |n| n as f64 * 1.5);
        let burst = key && self.burst.is_none_or(|t| t.elapsed() > Duration::from_millis(500));
        if follows {
            // The line's own measure sets the rate, and what is too much waits its turn.
        } else if elapsed < 0.010
            || !udp && bytes.len() > MAX_STREAM
            || self.rate.radio_limit().is_some_and(|cap| bytes.len() > cap)
            || self.rate.narrow_ip_limit().is_some_and(|cap| bytes.len() > cap)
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
        if key {
            self.keyed = Some(now);
        }
        self.format = Some(format);
        let image = Picture {
            meta: self.wire_v2.then_some(format),
            seq: self.seq,
            kind: source,
            rotation: (rotate / 90) as u8,
            bytes,
            at: now,
            taken: None,
        };
        let stride =
            if self.short_ok && self.wire_v2 && !udp && self.kbps(false) <= 48 { RADIO_SHORT } else { size(udp) };
        let sending = Sending { stride, image, key, index: 0, udp };
        if self.pending.is_some() {
            self.queue.push_back(sending);
        } else {
            self.pending = Some(sending);
        }
        barrier
    }
    pub(super) fn sample_writer(&mut self, busy: bool) {
        if let Some(start) = self.short_write {
            let now = Instant::now();
            let elapsed = now.duration_since(start);
            if elapsed >= Duration::from_millis(35) {
                if busy {
                    self.rate.slow_writer(now);
                }
                self.short_write = None;
            } else if !busy {
                self.short_write = None;
            }
        }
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
        // The wire budget includes per-fragment overhead. Let keys borrow
        // additional airtime to finish within the assembly deadline. A busy
        // writer defers this fragment, preserving the dependency chain.
        let radio = self.rate.radio_limit().is_some();
        let paced = radio || self.rate.narrow_ip_limit().is_some() || (bound == usize::MAX && self.rate.pace_ip());
        let now = Instant::now();
        let mut next = self.next_fragment.unwrap_or(now);
        if paced {
            next = next.max(now - Duration::from_millis(20));
        }
        let Some(p) = self.pending.as_mut() else { return };
        let kbps = self.rate.kbps(p.udp) as usize;
        // A picture larger than the rate was meant for has to be out before the other side gives it up.
        let hurry = if p.udp { p.image.bytes.len() * 5 } else { 0 };
        let bytes_per_sec = (kbps * if p.key { 250 } else { 190 }).max(hurry);
        let limit = match (paced, p.udp, self.rate.probing()) {
            (true, _, _) => 1,
            (_, true, true) => 2,
            (_, false, true) => 4,
            (_, true, false) if high => 16,
            (_, true, false) => 12,
            (_, false, false) => 8,
        };
        for _ in 0..limit.min(bound) {
            if paced && now < next {
                return;
            }
            if !send(p.udp, p.image.fragment_at(p.index, p.stride)) {
                if !paced {
                    self.drop_frame();
                }
                return;
            }
            if paced {
                let bytes = (p.image.bytes.len() - p.index * p.stride).min(p.stride);
                next += Duration::from_micros(((bytes + 80) * 1_000_000 / bytes_per_sec) as u64);
                self.next_fragment = Some(next);
                if radio && p.stride == RADIO_SHORT && bytes >= 150 {
                    self.short_write = Some(now);
                }
            }
            p.index += 1;
            if p.index * p.stride >= p.image.bytes.len() {
                self.done();
                self.rate.sent(Instant::now());
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::calls::video::{tests::image, Rx};

    #[test]
    fn key_request_does_not_duplicate_a_radio_repair_in_flight() {
        let mut tx = Tx::default();
        tx.rate.stream(true, false, true);
        tx.peer = Some(Instant::now() - Duration::from_millis(200));
        let key = json!({"video_kind":"camera", "video":STANDARD.encode(image(1, 1400).bytes)});
        tx.input(&key, false);
        tx.pump(|_, _| true);
        assert!(tx.pending.is_some());
        tx.feedback(&[1, 255, 1]);
        assert!(!tx.need);

        tx.drop_frame();
        assert!(tx.need);
    }

    #[test]
    fn narrow_stream_key_survives_busy_writer_and_assembly_jitter() {
        let mut tx = Tx::default();
        tx.rate.tile_budget(48);
        tx.peer = Some(Instant::now());
        let picture = image(1, NARROW_IP_MAX);
        let bytes = STANDARD.encode(&picture.bytes);
        tx.input(&json!({"video_kind":"camera", "video":bytes}), false);
        let mut rx = Rx::default();
        tx.pump(|direct, fragment| {
            assert!(!direct);
            rx.receive(&fragment, direct);
            true
        });
        let stalled = Duration::from_millis(420);
        tx.pending.as_mut().unwrap().image.at -= stalled;
        rx.batch.as_mut().unwrap().image.at -= stalled;
        tx.next_fragment = Some(Instant::now());
        tx.pump(|_, _| false);
        tx.input(&Value::Null, false);
        assert_eq!(tx.pending.as_ref().unwrap().index, 1);
        assert!(!tx.need, "a busy speech writer must defer the key fragment");
        for _ in 1..picture.bytes.len().div_ceil(STREAM) {
            tx.next_fragment = Some(Instant::now());
            tx.pump(|direct, fragment| {
                rx.receive(&fragment, direct);
                true
            });
        }
        assert!(tx.pending.is_none());
        let mut out = json!({});
        rx.drain(&Value::Null, &mut out);
        assert_eq!(out["video"], bytes);
        assert_eq!(rx.report(), Some([1, 0, 0]));

        let next = image(2, NARROW_IP_MAX);
        rx.receive(&next.fragment(0, false), false);
        rx.batch.as_mut().unwrap().image.at -= NARROW_IP_DEADLINE;
        rx.receive(&next.fragment(1, false), false);
        assert!(rx.need && rx.batch.is_none(), "expired repair must not consume more airtime");
    }

    #[test]
    fn oversized_ip_key_requests_a_replacement_and_the_next_capped_key_recovers() {
        for (rate, cap) in [(32, 2200), (48, 3300)] {
            let mut tx = Tx::default();
            tx.rate.tile_budget(rate);
            tx.peer = Some(Instant::now());
            let over = STANDARD.encode(image(1, cap + 1).bytes);
            tx.input(&json!({"video_kind":"camera", "video":over}), true);
            assert!(tx.pending.is_none() && tx.need);
            assert_eq!(tx.seq, 0);

            tx.last = Some(Instant::now() - Duration::from_millis(20));
            tx.burst = None;
            let fitted = STANDARD.encode(image(2, 2200).bytes);
            tx.input(&json!({"video_kind":"camera", "video":fitted}), true);
            assert_eq!(tx.seq, 1);
            let mut rx = Rx::default();
            for _ in 0..2 {
                tx.next_fragment = Some(Instant::now());
                tx.pump(|udp, bytes| {
                    rx.receive(&bytes, udp);
                    true
                });
            }
            assert!(tx.pending.is_none() && !tx.need);
            let mut out = json!({});
            rx.drain(&Value::Null, &mut out);
            assert_eq!(out["video"], fitted);
        }
    }
}
