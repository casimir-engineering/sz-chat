//! 20 ms mono PCM at the app boundary, 20/40/60 ms Opus on adaptive links. Congestion
//! feedback applies to the *sender* and is independent of local microphone use.
use base64::{engine::general_purpose::STANDARD, Engine};
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const SAMPLES: usize = 960;
const RATES: [i32; 7] = [6000, 8000, 10000, 12000, 20000, 32000, 56000];
const TICKS: [usize; 7] = [3, 3, 2, 1, 1, 1, 1];
const LEGACY_MIN: usize = 3;
const MAX_LEVEL: usize = RATES.len() - 1;
const IP_REORDER: Duration = Duration::from_millis(40);
const PLAYBACK_WINDOW: Duration = Duration::from_millis(100);
pub(super) struct Media {
    encoder: Encoder,
    decoder: Decoder,
    level: usize,
    good: u8,
    tx: u64,
    adaptive: bool,
    bluetooth: bool,
    clean_reports: u8,
    video_budget: Option<u32>,
    prompt_writes: u8,
    previous_write: Option<Instant>,
    started: Instant,
    input: Vec<i16>,
    queued_at: Option<Instant>,
    reduced: Option<Instant>,
    growth: u8,
    delay: Delay,
    last_sent: Option<Instant>,
    expected: Option<u64>,
    pending: BTreeMap<u64, (Instant, Vec<u8>)>,
    received: u32,
    missing: u32,
}

impl Media {
    pub fn new() -> Result<Self, opus::Error> {
        let mut encoder = Encoder::new(48000, Channels::Mono, Application::Voip)?;
        encoder.set_complexity(7)?;
        encoder.set_vbr(true)?;
        encoder.set_vbr_constraint(true)?;
        let decoder = Decoder::new(48000, Channels::Mono)?;
        let mut m = Self {
            encoder,
            decoder,
            level: 5,
            adaptive: false,
            bluetooth: false,
            clean_reports: 0,
            video_budget: None,
            prompt_writes: 0,
            previous_write: None,
            started: Instant::now(),
            input: Vec::with_capacity(3 * SAMPLES),
            queued_at: None,
            reduced: None,
            growth: 3,
            delay: Delay::default(),
            good: 0,
            tx: 0,
            last_sent: None,
            expected: None,
            pending: BTreeMap::new(),
            received: 0,
            missing: 0,
        };
        m.configure()?;
        Ok(m)
    }
    pub fn starting(&self) -> bool {
        // The first active reply triggers audio device setup on both ends.
        // Limit the grace period to the start of the call. Mute, unmute and
        // later device changes must never renew it.
        self.started.elapsed() < Duration::from_secs(8)
    }
    pub fn bitrate(&self) -> i32 {
        RATES[self.level]
    }
    pub fn set_link(&mut self, adaptive: bool, bluetooth: bool) {
        self.adaptive = adaptive;
        self.bluetooth = bluetooth;
        self.clean_reports = 0;
        if bluetooth {
            self.change_level(if adaptive { 0 } else { LEGACY_MIN });
        }
    }
    pub fn frame_ms(&self) -> usize {
        20 * TICKS[self.level]
    }
    fn configure(&mut self) -> Result<(), opus::Error> {
        self.encoder.set_vbr(self.level > 1)?;
        self.encoder.set_bitrate(Bitrate::Bits(self.bitrate()))?;
        self.encoder.set_inband_fec(self.level >= LEGACY_MIN && self.level < MAX_LEVEL)?;
        self.encoder.set_packet_loss_perc([0, 0, 0, 22, 14, 6, 0][self.level])
    }
    fn change_level(&mut self, level: usize) {
        self.good = 0;
        if level == self.level {
            return;
        }
        self.input.clear();
        self.level = level;
        let _ = self.configure();
    }
    pub fn set_video_budget(&mut self, budget: Option<u32>, shared: bool) {
        self.video_budget = budget
            .filter(|_| self.adaptive)
            .map(|rate| if self.bluetooth && shared { rate.min(12) } else { rate });
        if self.bluetooth && shared && self.video_budget.is_some() && self.level > 1 {
            self.change_level(1);
        }
    }
    pub fn constrained(&self) -> bool {
        let recent_audio = self.last_sent.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        let recent_pressure = self.reduced.is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        // The UDP loss that triggered TCP fallback can keep Opus at 6–10
        // kb/s for many clean windows. A microphone tick is not new loss.
        // Allow a bounded video probe after two healthy IP reports while
        // retaining the conservative audio ladder and L2CAP startup limit.
        // Require proof of spare capacity above the 6 kb/s speech floor.
        // The former 12 kb/s gate also required 20 ms packets, spending
        // most of the remaining bandwidth on headers before video began.
        if self.bluetooth {
            // A series of speech packets drained inside one tick is a
            // better startup signal than waiting for three audio upgrades.
            let recovering = (self.prompt_writes >= 8 && self.clean_reports >= 1) || self.clean_reports >= 5;
            return (self.level == 0 && !recovering && (recent_pressure || recent_audio))
                || self.queued_at.is_some_and(|at| at.elapsed() >= Duration::from_millis(120));
        }
        let recovering = self.clean_reports >= 2;
        (self.level < LEGACY_MIN && !recovering && (recent_pressure || recent_audio))
            || self.queued_at.is_some_and(|at| at.elapsed() >= Duration::from_millis(80))
    }
    pub fn link_feedback(&mut self, backlog: usize) {
        if self.bluetooth {
            if let Some(sent) = self.previous_write.take() {
                if backlog == 0 && sent.elapsed() < Duration::from_millis(38) {
                    self.prompt_writes = self.prompt_writes.saturating_add(1);
                }
            }
        }
        // A single video burst may be thousands of bytes. Only a queue that
        // stays occupied across polls is a useful signal of writer pressure.
        if backlog < 192 {
            self.queued_at = None;
        } else if self.queued_at.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(120)
            && (!self.bluetooth || self.reduced.is_none_or(|at| at.elapsed() >= Duration::from_millis(400)))
        {
            self.feedback(20);
            if !self.bluetooth {
                self.queued_at = None;
            }
        }
    }
    pub fn feedback(&mut self, loss: u8) {
        let transient = self.bluetooth && self.queued_at.is_some_and(|t| t.elapsed() < Duration::from_millis(80));
        self.clean_reports = if loss <= 1 && (self.queued_at.is_none() || transient) {
            self.clean_reports.saturating_add(1)
        } else {
            0
        };
        let now = Instant::now();
        let target = if self.adaptive {
            match loss {
                15.. => self.level.saturating_sub(2),
                6.. => self.level.saturating_sub(1),
                2.. => self.level.min(5),
                _ => MAX_LEVEL,
            }
        } else {
            match loss {
                15.. => LEGACY_MIN,
                6.. => 4,
                2.. => 5,
                _ => MAX_LEVEL,
            }
        };
        if loss >= 6 && self.adaptive {
            self.prompt_writes = 0;
            self.good = 0;
            if self.reduced.is_some_and(|t| now.duration_since(t) < Duration::from_millis(400)) {
                return;
            }
            self.growth = if self.reduced.is_some_and(|t| now.duration_since(t) < Duration::from_secs(10)) {
                (self.growth + 2).min(12)
            } else {
                4
            };
            self.reduced = Some(now);
        }
        // After congestion, upgrading from 40 to 20 ms packets doubles
        // the packet overhead. Let narrow video recover before upgrading
        // both tracks together. Never lower already healthy IP speech here.
        let ceiling = match self.video_budget {
            Some(0..=48) if !self.bluetooth => 2,
            Some(49..=96) if !self.bluetooth => 4,
            Some(_) if !self.bluetooth => MAX_LEVEL,
            Some(0..=12) => 1,
            Some(13..=24) => 2,
            Some(25..=48) => 3,
            Some(49..=96) => 4,
            _ => MAX_LEVEL,
        };
        let target = target.min(ceiling.max(self.level));
        if target > self.level && self.queued_at.is_none() {
            self.good += 1;
            if self.good >= self.growth {
                self.change_level(self.level + 1);
                self.growth = self.growth.saturating_sub(1).max(3);
            }
        } else {
            self.change_level(self.level.min(target));
        }
    }
    pub fn report(&mut self) -> Option<u8> {
        let total = self.received + self.missing;
        if total == 0 {
            return None;
        }
        let percent = 100 * self.missing / total;
        let percent = percent.max(u32::from(self.delay.pressure()));
        self.received = 0;
        self.missing = 0;
        Some(percent as u8)
    }
    pub fn encode(&mut self, pcm: &str) -> Option<Vec<u8>> {
        if pcm.len() != 2560 || self.last_sent.is_some_and(|at| at.elapsed() < Duration::from_millis(7)) {
            return None;
        }
        let data = STANDARD.decode(pcm).ok()?;
        if data.len() != SAMPLES * 2 {
            return None;
        }
        let now = Instant::now();
        let capture_gap = Duration::from_millis(if self.adaptive && !self.bluetooth { 80 } else { 45 });
        if self.last_sent.is_some_and(|t| now.duration_since(t) > capture_gap) {
            self.input.clear();
        }
        self.last_sent = Some(now);
        self.input.extend(data.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])));
        if self.input.len() < TICKS[self.level] * SAMPLES {
            return None;
        }
        let mut packet = vec![0; 520];
        if self.adaptive {
            // A sender clock relative to this call distinguishes mute and
            // capture jitter from a queue growing inside a platform transport.
            packet[..4].copy_from_slice(&u32::try_from(self.tx).ok()?.to_be_bytes());
            packet[4..8].copy_from_slice(&(self.started.elapsed().as_millis() as u32).to_be_bytes());
        } else {
            packet[..8].copy_from_slice(&self.tx.to_be_bytes());
        }
        let result = self.encoder.encode(&self.input, &mut packet[8..]);
        self.input.clear();
        let len = result.ok()?;
        self.tx = self.tx.checked_add(1)?;
        if self.bluetooth { self.previous_write = Some(Instant::now()); }
        packet.truncate(8 + len);
        Some(packet)
    }
    pub fn receive(&mut self, packet: &[u8]) {
        if !(9..=520).contains(&packet.len()) {
            return;
        }
        let Some(samples) = self.decoder.get_nb_samples(&packet[8..]).ok() else { return };
        if samples != SAMPLES && !(self.adaptive && matches!(samples, 1920 | 2880)) {
            return;
        }
        let seq = if self.adaptive {
            u32::from_be_bytes(packet[..4].try_into().unwrap()).into()
        } else {
            u64::from_be_bytes(packet[..8].try_into().unwrap())
        };
        if seq == u64::MAX || self.expected.is_some_and(|e| seq < e) || self.pending.contains_key(&seq) {
            return;
        }
        let now = Instant::now();
        if self.adaptive {
            self.delay.observe(now, seq, u32::from_be_bytes(packet[4..8].try_into().unwrap()));
        }
        self.pending.insert(seq, (now, packet[8..].to_vec()));
        if self.pending.len() > 4 {
            let (oldest, _) = self.pending.pop_first().unwrap();
            self.account(oldest);
        }
    }
    fn account(&mut self, seq: u64) {
        let gap = seq.saturating_sub(self.expected.unwrap_or(seq));
        self.received += 1;
        self.missing += gap.min(50) as u32;
        self.expected = Some(seq + 1);
    }
    fn decode(&mut self, packet: &[u8], fec: bool, out: &mut Vec<String>) {
        let mut pcm = [0i16; SAMPLES * 3];
        let size = if packet.is_empty() || fec { SAMPLES } else { pcm.len() };
        let Ok(written) = self.decoder.decode(packet, &mut pcm[..size], fec) else { return };
        for tick in pcm[..written].chunks_exact(SAMPLES) {
            let mut bytes = [0; SAMPLES * 2];
            for (p, s) in bytes.chunks_exact_mut(2).zip(tick) {
                p.copy_from_slice(&s.to_le_bytes());
            }
            out.push(STANDARD.encode(bytes));
        }
    }
    pub fn drain(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let ip = self.adaptive && !self.bluetooth;
        let (wait, packets) = if ip { (IP_REORDER, 2) } else { (Duration::from_millis(14), 1) };
        while let Some((&seq, (at, p))) = self.pending.first_key_value() {
            let gap = seq.saturating_sub(self.expected.unwrap_or(seq));
            let age = at.elapsed();
            // Wait for a gap without adding latency to in-order audio.
            if gap > 0 && self.pending.len() <= packets && age < wait {
                break;
            }
            // Keep fresh coalesced packets for the next poll if their PCM
            // won't fit in this response's playback buffer.
            let ticks = self.decoder.get_nb_samples(p).unwrap_or(SAMPLES) / SAMPLES;
            if ip && !out.is_empty() && out.len() + ticks > 3 && age <= PLAYBACK_WINDOW {
                break;
            }
            let (_, (_, p)) = self.pending.pop_first().unwrap();
            if age > PLAYBACK_WINDOW {
                self.account(seq);
                continue;
            }
            self.account(seq);
            if gap == 2 {
                self.decode(&[], false, &mut out);
            }
            if (1..=2).contains(&gap) {
                self.decode(&p, true, &mut out);
            }
            self.decode(&p, false, &mut out);
        }
        if out.len() > 3 {
            // Two 40/60 ms packets already exceed the playback window.
            // Arrival gaps and sustained transit delay drive congestion feedback.
            // A late client poll on either transport can coalesce intact packets.
            out.drain(..out.len() - 3);
        }
        out
    }
}

/// Compare changes in transit delay. No wall clock, synchronization or remote
/// timestamp ever participates in authorization or playback scheduling.
#[derive(Default)]
struct Delay {
    reference: Option<(Instant, u32)>,
    latest: Option<u64>,
    excess: u64,
    late_since: Option<Instant>,
}
impl Delay {
    fn observe(&mut self, now: Instant, seq: u64, sent_ms: u32) {
        if self.latest.is_some_and(|last| seq <= last) {
            return;
        }
        self.latest = Some(seq);
        let (at, origin) = *self.reference.get_or_insert((now, sent_ms));
        let elapsed = now.duration_since(at).as_millis() as u64;
        let sent = u64::from(sent_ms.wrapping_sub(origin));
        if elapsed > 20_000 || sent > elapsed {
            self.reference = Some((now, sent_ms));
            self.late_since = None;
            return;
        }
        let excess = elapsed - sent;
        if excess >= 80 {
            // Several packets can be drained by the same socket poll.
            // Require delay to persist over time, not just three datagrams.
            let since = *self.late_since.get_or_insert(now);
            if now.duration_since(since) >= Duration::from_millis(60) {
                self.excess = self.excess.max(excess);
            }
        } else {
            self.late_since = None;
        }
    }
    fn pressure(&mut self) -> u8 {
        let excess = std::mem::take(&mut self.excess);
        if excess >= 80 {
            self.reference = None;
            self.late_since = None;
        }
        if excess >= 160 {
            18
        } else if excess >= 80 {
            8
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opus_recovers_after_loss_reorders_and_drops_backlog() {
        let mut tx = Media::new().unwrap();
        let mut rx = Media::new().unwrap();
        let pcm = STANDARD.encode((0..960).flat_map(|i| ((i * 701) as i16).to_le_bytes()).collect::<Vec<_>>());
        let packets: Vec<_> = (0..18)
            .map(|_| {
                tx.last_sent = None;
                tx.encode(&pcm).unwrap()
            })
            .collect();
        rx.receive(&packets[0]);
        assert_eq!(rx.drain().len(), 1);
        rx.receive(&packets[2]);
        rx.receive(&packets[1]);
        rx.receive(&packets[2]);
        assert_eq!(rx.drain().len(), 2);
        assert_eq!(rx.report(), Some(0));
        rx.receive(&packets[4]);
        rx.receive(&packets[5]);
        assert_eq!(rx.drain().len(), 3);
        let loss = rx.report().unwrap();
        assert_eq!(loss, 33);
        tx.feedback(loss);
        assert_eq!(tx.bitrate(), 12_000);
        for _ in 0..2 {
            tx.feedback(0);
        }
        assert_eq!(tx.bitrate(), 12_000);
        for _ in 0..7 {
            tx.feedback(0);
        }
        assert_eq!(tx.bitrate(), 56_000);
        for p in &packets[6..] {
            rx.receive(p);
        }
        assert!(rx.pending.len() <= 4);
        assert_eq!(rx.drain().len(), 3);
        assert_eq!(rx.report(), Some(0));
    }

    #[test]
    fn coalesced_opus_bounds_latency_without_false_loss() {
        let mut tx = Media::new().unwrap();
        let mut rx = Media::new().unwrap();
        tx.set_link(true, true);
        rx.set_link(true, false);
        let pcm = STANDARD.encode([0u8; SAMPLES * 2]);
        let packets: Vec<_> = (0..36)
            .filter_map(|_| {
                tx.last_sent = None;
                tx.encode(&pcm)
            })
            .collect();
        for burst in [&packets[..2], &packets[2..8]] {
            for p in burst {
                rx.receive(p);
            }
            assert_eq!(rx.drain().len(), 3);
            while !rx.pending.is_empty() {
                assert_eq!(rx.drain().len(), 3);
            }
            assert_eq!(rx.report(), Some(0));
        }
        rx.receive(&packets[8]);
        rx.pending.get_mut(&8).unwrap().0 -= Duration::from_millis(110);
        assert!(rx.drain().is_empty());
        assert_eq!(rx.report(), Some(0));
        // Sender skipped one packet. Playback is still capped, but the
        // actual sequence gap must reach the bitrate controller.
        rx.receive(&packets[10]);
        rx.receive(&packets[11]);
        rx.pending.get_mut(&10).unwrap().0 -= IP_REORDER;
        assert_eq!(rx.drain().len(), 3);
        assert_eq!(rx.report(), Some(50));
    }

    #[test]
    fn adaptive_ip_preserves_bundled_speech_through_capture_and_arrival_jitter() {
        let mut tx = Media::new().unwrap();
        let mut rx = Media::new().unwrap();
        tx.set_link(true, false);
        tx.change_level(1);
        rx.set_link(true, false);
        let pcm = STANDARD.encode([0u8; SAMPLES * 2]);
        let packets: Vec<_> = (0..12)
            .filter_map(|_| {
                tx.last_sent = Some(Instant::now() - Duration::from_millis(55));
                tx.encode(&pcm)
            })
            .collect();
        assert_eq!(packets.len(), 4);
        rx.receive(&packets[0]);
        assert_eq!(rx.drain().len(), 3);
        rx.receive(&packets[2]);
        rx.receive(&packets[3]);
        assert!(rx.drain().is_empty());
        rx.receive(&packets[1]);
        for _ in 0..3 {
            assert_eq!(rx.drain().len(), 3);
        }
        assert_eq!(rx.report(), Some(0));
    }

    #[test]
    fn radio_starts_with_45_byte_opus_packets_and_climbs_without_changing_pcm_ticks() {
        let mut tx = Media::new().unwrap();
        let mut rx = Media::new().unwrap();
        let mut old = Media::new().unwrap();
        tx.set_link(true, true);
        rx.set_link(true, true);
        old.set_link(false, false);
        assert_eq!(tx.frame_ms(), 60);
        assert_eq!(tx.bitrate(), 6000);
        let mut levels = Vec::new();
        for group in 0..30 {
            let ticks = tx.frame_ms() / 20;
            let mut packet = None;
            for tick in 0..ticks {
                let pcm = STANDARD
                    .encode((0..960).flat_map(|i| ((i * (701 + group)) as i16).to_le_bytes()).collect::<Vec<_>>());
                tx.last_sent = None;
                packet = tx.encode(&pcm);
                assert_eq!(packet.is_some(), tick + 1 == ticks);
            }
            let packet = packet.unwrap();
            if tx.bitrate() == 6000 {
                assert_eq!(packet.len(), 8 + 45);
                old.receive(&packet);
                assert!(old.drain().is_empty());
            }
            levels.push(tx.bitrate());
            rx.receive(&packet);
            let chunks = rx.drain();
            assert_eq!(chunks.len(), ticks);
            assert!(chunks.iter().all(|c| STANDARD.decode(c).unwrap().len() == 1920));
            tx.feedback(rx.report().unwrap());
        }
        levels.dedup();
        assert_eq!(levels, RATES);
        assert_eq!(tx.frame_ms(), 20);
        assert_eq!(old.frame_ms(), 20);
    }
    #[test]
    fn a_clean_stream_can_probe_video_while_voice_is_still_climbing() {
        let mut m = Media::new().unwrap();
        m.set_link(true, false);
        // Two sustained UDP losses cause the path to fall back to TCP.
        m.feedback(18);
        m.reduced = Some(Instant::now() - Duration::from_millis(810));
        m.feedback(18);
        m.last_sent = Some(Instant::now());
        assert_eq!(m.bitrate(), 8000);
        assert!(m.constrained());
        m.feedback(0);
        assert!(m.constrained(), "one report is insufficient");
        m.feedback(0);
        assert_eq!(m.bitrate(), 8000, "voice still recovers conservatively");
        assert!(!m.constrained(), "clean speech can clear a recent video pause");
        m.queued_at = Some(Instant::now() - Duration::from_millis(90));
        assert!(m.constrained(), "an occupied writer still defers video");
        m.link_feedback(0);
        m.feedback(18);
        assert!(m.constrained(), "renewed loss still protects voice");
        let mut radio = Media::new().unwrap();
        radio.set_link(true, true);
        radio.last_sent = Some(Instant::now());
        radio.feedback(0);
        radio.feedback(0);
        assert!(radio.constrained(), "L2CAP still requires a sustainable audio tier");
    }

    #[test]
    fn persistent_writer_pressure_sheds_video_and_takes_any_adaptive_link_to_the_floor() {
        let mut m = Media::new().unwrap();
        m.set_link(true, false);
        m.link_feedback(20000);
        m.link_feedback(0);
        assert_eq!(m.bitrate(), 32000);
        for _ in 0..3 {
            m.reduced = None;
            m.queued_at = Some(Instant::now() - Duration::from_millis(130));
            m.link_feedback(3000);
        }
        assert!(m.constrained());
        assert_eq!((m.frame_ms(), m.bitrate()), (60, 6000));
        for _ in 0..80 {
            m.feedback(0);
        }
        assert_eq!((m.frame_ms(), m.bitrate()), (20, 56000));
    }
    #[test]
    fn narrow_ip_recovery_spaces_voice_and_picture_upgrades() {
        let mut m = Media::new().unwrap();
        m.set_link(true, false);
        m.set_video_budget(Some(32), true);
        m.feedback(0);
        assert_eq!(m.bitrate(), 32000);
        m.feedback(20);
        m.reduced = None;
        m.feedback(20);
        m.reduced = None;
        for _ in 0..30 {
            m.feedback(0);
        }
        assert_eq!((m.frame_ms(), m.bitrate()), (40, 10000));
        assert!(!m.constrained());
        m.set_video_budget(Some(96), true);
        for _ in 0..30 {
            m.feedback(0);
        }
        assert_eq!(m.bitrate(), 20000);
        m.set_video_budget(None, true);
        for _ in 0..30 {
            m.feedback(0);
        }
        assert_eq!(m.bitrate(), 56000);
    }
    #[test]
    fn shared_radio_reserves_airtime_by_bundling_low_bitrate_speech() {
        let mut m = Media::new().unwrap();
        m.set_link(true, true);
        m.change_level(MAX_LEVEL);
        m.set_video_budget(Some(24), true);
        for _ in 0..15 {
            m.feedback(0);
        }
        assert_eq!((m.frame_ms(), m.bitrate()), (60, 8000));

        m.queued_at = Some(Instant::now() - Duration::from_millis(100));
        assert!(!m.constrained());
        m.queued_at = Some(Instant::now() - Duration::from_millis(140));
        m.link_feedback(400);
        assert!(m.constrained());
        assert_eq!(m.bitrate(), 6000);

        m.link_feedback(0);
        m.last_sent = Some(Instant::now());
        assert!(m.constrained());
        m.prompt_writes = 8;
        m.feedback(0);
        assert!(!m.constrained());

        m.set_video_budget(None, false);
        for _ in 0..70 {
            m.feedback(0);
        }
        assert_eq!((m.frame_ms(), m.bitrate()), (20, 56000));
    }
    #[test]
    fn a_single_late_socket_poll_is_not_persistent_congestion() {
        let mut delay = Delay::default();
        let now = Instant::now();
        delay.observe(now, 0, 0);
        for i in 1..=9 {
            delay.observe(now + Duration::from_millis(180), i, i as u32 * 20);
        }
        assert_eq!(delay.pressure(), 0);
    }
    #[test]
    fn delay_growth_distinguishes_sender_silence_and_link_backlog() {
        let mut delay = Delay::default();
        let now = Instant::now();
        for (i, ms) in [0, 20, 40, 600, 1000, 1020].into_iter().enumerate() {
            delay.observe(now + Duration::from_millis(ms), i as u64, ms as u32);
        }
        assert_eq!(delay.pressure(), 0);
        for i in 1..=10 {
            delay.observe(now + Duration::from_millis(1020 + i * 40), 5 + i, 1020 + i as u32 * 20);
        }
        assert_eq!(delay.pressure(), 18);
        assert_eq!(delay.pressure(), 0);
        for i in 1..=10 {
            delay.observe(now + Duration::from_millis(1420 + i * 20), 15 + i, 1220 + i as u32 * 20);
        }
        assert_eq!(delay.pressure(), 0);
    }
}
