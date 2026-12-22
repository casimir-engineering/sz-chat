//! Sender-only controller. A report with loss 255 means no sample, not success.
//! With a muted microphone, periodic video reports are still enough to recover.
use super::*;

const LEVELS: [u32; 10] = [96, 160, 256, 360, 480, 720, 1000, 1600, 2400, 3200];
const STREAM_LIMIT: usize = 4;
const COOLDOWN: Duration = Duration::from_millis(550);
const NO_PROGRESS: Duration = Duration::from_millis(1800);

pub(super) struct Rate {
    level: usize,
    clean: u8,
    strikes: u8,
    reduced: Option<Instant>,
    awaiting: Option<Instant>,
    paused_until: Option<Instant>,
    probing: bool,
    failures: u8,
    last_clean: Option<Instant>,
    voice_pressure: Option<Instant>,
    stream_blocked: bool,
}

impl Default for Rate {
    fn default() -> Self {
        Self {
            level: STREAM_LIMIT,
            clean: 0,
            strikes: 0,
            reduced: None,
            awaiting: None,
            paused_until: None,
            probing: false,
            failures: 0,
            last_clean: None,
            voice_pressure: None,
            stream_blocked: false,
        }
    }
}

impl Rate {
    pub(super) fn kbps(&self, udp: bool) -> u32 {
        LEVELS[if udp { self.level } else { self.level.min(STREAM_LIMIT) }]
    }
    // Auxiliary streams share the measured downlink, without a second
    // controller probing for bandwidth on every tile.
    pub(super) fn tile_budget(&mut self, kbps: u32) {
        self.level = LEVELS.iter().position(|v| *v >= kbps).unwrap_or(LEVELS.len() - 1);
        self.awaiting = None;
    }
    pub(super) fn paused(&self) -> bool {
        self.paused_until.is_some()
    }
    pub(super) fn probing(&self) -> bool {
        self.probing
    }
    pub(super) fn stream(&mut self, radio: bool, constrained: bool, active: bool) {
        if radio {
            // Start a new L2CAP stream at the lowest video tier, then
            // let the normal measured-report ladder climb to 256 kbps.
            self.level = if active { self.level.min(2) } else { 0 };
        }
        self.stream_blocked = constrained;
        if constrained {
            self.level = 0;
            if active {
                let now = Instant::now();
                // Media::constrained already waits for clean IP reports
                // and writer relief. Polling that gate is not fresh loss.
                // Keep the extra quiet period on low-rate radio links.
                if radio || !self.paused() {
                    self.voice_pressure = Some(now);
                }
                if !self.paused() {
                    self.pause(now);
                }
            }
        }
    }
    pub(super) fn sent(&mut self, now: Instant) {
        self.awaiting.get_or_insert(now);
    }
    pub(super) fn voice(&mut self, now: Instant, loss: u8) {
        if loss >= 6 {
            self.voice_pressure = Some(now);
            self.pressure(now, loss >= 15);
        }
    }
    fn voice_busy(&self, now: Instant) -> bool {
        self.voice_pressure.is_some_and(|t| now.duration_since(t) < NO_PROGRESS)
    }
    fn pause(&mut self, now: Instant) {
        self.level = 0;
        self.probing = false;
        self.awaiting = None;
        self.strikes = 0;
        self.clean = 0;
        self.paused_until = Some(now + Duration::from_millis(1600 << self.failures));
        self.failures = (self.failures + 1).min(3);
    }
    pub(super) fn over_budget(&mut self, now: Instant) {
        // A local encoder overshoot is not evidence that even the lowest
        // quality is too much for the network. Keep enforcing the byte
        // budget and requesting a new key, but let actual loss, queueing
        // or stalled delivery decide whether to pause the stream.
        if self.level > 0 {
            self.pressure(now, false);
        }
    }
    pub(super) fn pressure(&mut self, now: Instant, severe: bool) {
        self.clean = 0;
        if self.paused() || self.reduced.is_some_and(|t| now.duration_since(t) < COOLDOWN) {
            return;
        }
        self.reduced = Some(now);
        if self.level > 0 {
            self.level = self.level.saturating_sub(if severe { 2 } else { 1 });
        } else {
            // A single lost reference can spoil a whole GOP. Require repeated
            // bad windows at the floor before interrupting an established stream.
            self.strikes += if severe { 2 } else { 1 };
            if self.probing || self.strikes >= 4 {
                self.pause(now);
            }
        }
    }
    pub(super) fn report(&mut self, now: Instant, loss: u8) {
        if self.paused() || loss == 255 || self.awaiting.is_none() {
            return;
        }
        self.awaiting = None;
        if loss >= 3 {
            self.pressure(now, loss >= 15);
            return;
        }
        if loss != 0 || self.voice_busy(now) {
            self.clean = 0;
            return;
        }
        // A fast series of key requests or duplicated reports is not proof
        // of adequate bandwidth. Sample distinct, sustained clean windows.
        if self.last_clean.is_some_and(|t| now.duration_since(t) < COOLDOWN) {
            return;
        }
        self.last_clean = Some(now);
        self.clean += 1;
        if self.clean >= 2 {
            self.strikes = 0;
            if self.probing {
                self.probing = false;
                self.clean = 0;
                return;
            }
        }
        if self.clean >= 3 {
            self.clean = 0;
            self.failures = 0;
            self.level = (self.level + 1).min(LEVELS.len() - 1);
        }
    }
    // True means the encoder needs to start a new dependency chain.
    pub(super) fn tick(&mut self, now: Instant, udp: bool, peer_ready: bool) -> bool {
        if !udp {
            self.level = self.level.min(STREAM_LIMIT);
        }
        if let Some(until) = self.paused_until {
            if now >= until && peer_ready && (udp || !self.stream_blocked) && !self.voice_busy(now) {
                self.paused_until = None;
                self.probing = true;
                self.reduced = None;
                return true;
            }
            return false;
        }
        if self.awaiting.is_some_and(|t| now.duration_since(t) >= NO_PROGRESS) {
            // Total video loss yields empty receiver reports, even if the audio
            // and path heartbeats are fine. Do not wait forever for a sample.
            self.awaiting = None;
            self.pressure(now, true);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::calls::video::tests::image;

    fn sample(rate: &mut Rate, now: Instant, loss: u8) {
        rate.sent(now - Duration::from_millis(20));
        rate.report(now, loss);
    }

    #[test]
    fn sustained_loss_pauses_and_clean_probes_recover_without_flapping() {
        let mut rate = Rate::default();
        let start = Instant::now();
        for (i, target) in [256, 96, 96, 96].into_iter().enumerate() {
            let now = start + Duration::from_millis(800 * i as u64);
            sample(&mut rate, now, 40);
            assert_eq!(rate.kbps(true), target);
            assert_eq!(rate.paused(), i == 3);
            for offset in 1..10 {
                rate.pressure(now + Duration::from_millis(offset), true);
            }
            assert_eq!(rate.paused(), i == 3, "duplicates must not consume a second loss window");
        }
        let first = start + Duration::from_secs(4);
        assert!(!rate.tick(first - Duration::from_millis(1), true, true));
        assert!(!rate.tick(first, true, false), "no probe without a fresh peer report");
        assert!(rate.tick(first, true, true));
        assert!(rate.probing() && !rate.paused());
        sample(&mut rate, first + Duration::from_millis(800), 20);
        assert!(rate.paused() && !rate.probing());
        assert!(!rate.tick(first + Duration::from_secs(3), true, true));
        let second = first + Duration::from_secs(4);
        assert!(rate.tick(second, true, true));
        for index in 1..=5 {
            let now = second + Duration::from_millis(index * 800);
            sample(&mut rate, now, 0);
            assert_eq!(rate.probing(), index < 2);
            assert_eq!(rate.kbps(true), if index < 5 { 96 } else { 160 });
        }
    }

    #[test]
    fn no_sample_reports_cannot_hide_complete_loss_or_inflate_an_idle_rate() {
        let mut rate = Rate::default();
        let start = Instant::now();
        for i in 0..50 {
            let now = start + Duration::from_millis(i * 800);
            rate.report(now, 0);
            assert!(!rate.tick(now, true, true));
        }
        assert_eq!(rate.kbps(true), 480);
        for i in 0..4 {
            let now = start + Duration::from_secs(40 + i * 2);
            rate.sent(now);
            for offset in [250, 800, 1600] {
                let poll = now + Duration::from_millis(offset);
                rate.sent(poll);
                rate.report(poll, 255);
                assert!(!rate.tick(poll, true, true));
            }
            assert!(rate.tick(now + NO_PROGRESS, true, true));
        }
        assert!(rate.paused());
    }

    #[test]
    fn impaired_voice_delays_probes_but_muted_voice_does_not_block_them() {
        let mut rate = Rate::default();
        let start = Instant::now();
        for i in 0..10 {
            let now = start + Duration::from_millis(i * 800);
            rate.voice(now, 20);
            sample(&mut rate, now, 0);
            if i >= 3 {
                assert!(!rate.tick(now, true, true));
                assert!(rate.paused());
            }
        }
        assert!(rate.tick(start + Duration::from_secs(10), true, true));
        assert!(rate.probing() && !rate.paused());
    }

    #[test]
    fn tcp_recovery_does_not_restart_the_voice_guard_on_every_poll() {
        for radio in [false, true] {
            let mut rate = Rate::default();
            rate.stream(radio, true, true);
            assert!(rate.paused());
            // Model a transport that stayed constrained longer than the
            // initial pause and the guard for the last real voice loss.
            let now = Instant::now();
            rate.paused_until = Some(now);
            rate.voice_pressure = Some(now - Duration::from_secs(2));
            rate.stream(radio, true, true);
            assert!(!rate.tick(now, false, true), "still constrained");
            rate.stream(radio, false, true);
            assert!(!rate.tick(now, false, false), "stale peer");
            assert_eq!(rate.tick(now, false, true), !radio, "only TCP may probe immediately");
            if radio {
                assert!(rate.tick(now + Duration::from_secs(2), false, true));
            }
            assert!(rate.probing() && !rate.paused());
            assert_eq!(rate.kbps(false), 96);
        }
    }

    #[test]
    fn fresh_voice_loss_and_probe_backoff_still_gate_tcp_recovery() {
        let mut rate = Rate::default();
        rate.stream(false, true, true);
        let now = Instant::now() + Duration::from_secs(3);
        rate.voice(now, 25);
        rate.stream(false, false, true);
        assert!(!rate.tick(now + NO_PROGRESS - Duration::from_millis(1), false, true));
        let probe = now + NO_PROGRESS;
        assert!(rate.tick(probe, false, true));
        sample(&mut rate, probe + Duration::from_millis(800), 25);
        assert!(rate.paused());
        assert!(!rate.tick(probe + Duration::from_millis(3999), false, true));
        assert!(rate.tick(probe + Duration::from_secs(4), false, true));
    }

    #[test]
    fn high_tiers_are_reachable_only_on_udp_and_require_real_samples() {
        let mut rate = Rate::default();
        let start = Instant::now();
        for i in 1..=15 {
            let now = start + Duration::from_millis(800 * i);
            sample(&mut rate, now, 0);
            for offset in [100, 200, 300] {
                sample(&mut rate, now + Duration::from_millis(offset), 0);
            }
            assert_eq!(rate.kbps(true), LEVELS[4 + (i / 3) as usize]);
            assert_eq!(rate.kbps(false), 480);
        }
        assert_eq!(rate.kbps(true), 3200);
        let now = start + Duration::from_secs(16);
        rate.tick(now, false, true);
        assert_eq!(rate.kbps(true), 480, "switching back to UDP must climb again");
    }

    #[test]
    fn healthy_full_rate_video_survives_multi_poll_keys() {
        // Simulated 20 ms polls, including adjacent polls with 30 fps input.
        // Real SPS/PPS and IDR, padded delta NALs at the remaining budget.
        for (udp, fps, key_size, delta_size, target) in
            [(true, 30, MAX, 11330, 3200), (false, 15, MAX_STREAM, 2550, 480)]
        {
            let mut tx = Tx::default();
            tx.feedback(&[1, 255, 0]);
            tx.rate.level = if udp { 9 } else { 4 };
            let mut rx = Rx::default();
            let key = json!({"video_kind":"camera","video":STANDARD.encode(image(1, key_size).bytes)});
            let mut bytes = vec![0, 0, 1, 0x41, 0x80];
            bytes.resize(delta_size, 0xff);
            let delta = json!({"video_kind":"camera","video":STANDARD.encode(bytes)});
            let mut previous = 0;
            let mut received = 0;
            for poll in 0..420 {
                if poll < 400 && (poll * fps) % 50 < fps {
                    let now = Instant::now();
                    tx.last = Some(now - Duration::from_millis((poll - previous).max(1) * 20));
                    if poll % 100 == 0 {
                        tx.burst = None;
                        tx.input(&key, udp);
                    } else {
                        tx.input(&delta, udp);
                    }
                    previous = poll;
                } else {
                    tx.input(&Value::Null, udp);
                }
                tx.pump(|direct, bytes| {
                    assert_eq!(udp, direct);
                    rx.receive(&bytes, udp);
                    true
                });
                let mut output = json!({});
                rx.drain(&Value::Null, &mut output);
                received += u64::from(output["video"].is_string());
                assert!(!tx.need && !rx.need, "poll {poll}, udp {udp}");
                assert_eq!(tx.kbps(udp), target, "poll {poll}");
            }
            assert_eq!(received, fps * 8);
            assert!(tx.pending.is_none());
        }
    }

    #[test]
    fn pause_keeps_negotiation_and_reports_but_obeys_stop_and_requires_a_fresh_key() {
        let mut video = Video::default();
        let settings = json!({"video_ready":true});
        let mut output = json!({});
        video.poll(&settings, &mut output, true, |_, _, _| true);
        video.receive(REPORT, &[1, 255, 0], false);
        let key = json!({"video_kind":"camera","video":STANDARD.encode(image(1, 12000).bytes)});
        video.poll(&key, &mut output, true, |_, _, _| true);
        assert_eq!(video.tx.source, 1);
        video.tx.rate.pause(Instant::now());
        video.rx.reported = None;
        let mut reports = 0;
        video.poll(&key, &mut output, true, |direct, step, _| {
            assert!(!direct && step == REPORT);
            reports += 1;
            true
        });
        assert_eq!(reports, 1);
        assert_eq!(output["video_send_codec"], "avc");
        assert_eq!(output["video_paused"], true);
        assert_eq!(output["video_probing"], false);
        assert_eq!(output["video_request_idr"], false);
        video.tx.rate.paused_until = Some(Instant::now());
        video.poll(&settings, &mut output, true, |_, _, _| true);
        assert_eq!(output["video_paused"], false);
        assert_eq!(output["video_probing"], true);
        assert_eq!(output["video_request_idr"], true);
        let mut sent = 0;
        video.poll(&key, &mut output, true, |direct, _, _| {
            if direct {
                sent += 1;
            }
            true
        });
        assert_eq!(sent, 2);
        assert!(video.tx.pending.is_some());
        video.tx.rate.pause(Instant::now());
        let mut off = false;
        video.poll(&json!({"video_kind":"off"}), &mut output, true, |direct, step, _| {
            assert!(!direct);
            off |= step == OFF;
            true
        });
        assert!(off && video.tx.pending.is_none());
        assert!(video.tx.source == 0 && !video.tx.rate.paused() && !video.tx.rate.probing());
    }
}

#[test]
fn encoder_overshoot_alone_never_turns_off_the_camera() {
    let mut rate = Rate::default();
    let now = Instant::now();
    for i in 0..12 {
        rate.over_budget(now + Duration::from_secs(i));
    }
    assert_eq!(rate.kbps(true), 96);
    assert!(!rate.paused());
    rate.pressure(now + Duration::from_secs(13), true);
    rate.pressure(now + Duration::from_secs(14), true);
    assert!(rate.paused());
}
