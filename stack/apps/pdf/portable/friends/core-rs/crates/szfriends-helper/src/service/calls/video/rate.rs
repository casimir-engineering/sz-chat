//! Sender-only controller. A report with loss 255 means no sample, not success.
//! With a muted microphone, periodic video reports are still enough to recover.
use super::*;

const LEVELS: [u32; 12] = [32, 48, 96, 160, 256, 360, 480, 720, 1000, 1600, 2400, 3200];
// L2CAP has no separate datagram lane. Keep startup frames small enough
// to interleave with speech, and raise the budget only on decoded reports.
const RADIO: [(u32, usize); 6] = [(12, 4), (24, 6), (48, 9), (96, 14), (160, 20), (256, 28)];
const IP_START: usize = 2;
/// Below this a clear line's losses do not lower the rate (as WebRTC's: hold up to a tenth, lower above).
const LOSES: u8 = 10;
const STREAM_LIMIT: usize = 6;
const COOLDOWN: Duration = Duration::from_millis(550);
const NO_PROGRESS: Duration = Duration::from_millis(1800);
const RADIO_VOICE_HOLD: Duration = Duration::from_millis(650);
const IP_PROBE_DELAY: [u64; 4] = [4, 7, 9, 11];

struct IpRecovery {
    ceiling: usize,
    probe_at: Instant,
    failed_probes: usize,
}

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
    clean_voice: Option<Instant>,
    stream_blocked: bool,
    radio: bool,
    shared_radio: bool,
    slow_writer: Option<Instant>,
    ip_recovery: Option<IpRecovery>,
    /// The line has room, whatever it loses: a few packets lost are the radio's, not ours.
    clear: bool,
    /// Between two devices that both answer for pictures, this one says how much goes (`repair.rs`).
    pub(super) line: repair::Line,
    follows: bool,
}

impl Default for Rate {
    fn default() -> Self {
        Self {
            level: IP_START,
            clean: 0,
            strikes: 0,
            reduced: None,
            awaiting: None,
            paused_until: None,
            probing: false,
            failures: 0,
            last_clean: None,
            voice_pressure: None,
            clean_voice: None,
            stream_blocked: false,
            radio: false,
            shared_radio: false,
            slow_writer: None,
            ip_recovery: None,
            clear: false,
            line: repair::Line::default(),
            follows: false,
        }
    }
}

impl Rate {
    /// A new source or codec: the line stays the same.
    pub(super) fn renew(&mut self) {
        let old = std::mem::take(self);
        (self.line, self.follows) = (old.line, old.follows);
    }
    pub(super) fn follow(&mut self, can: bool) {
        self.follows = can && self.line.fresh();
        if self.follows {
            (self.paused_until, self.probing, self.awaiting) = (None, false, None);
        }
    }
    pub(super) fn follows(&self) -> bool {
        self.follows
    }
    pub(super) fn pace(&self, key: Option<usize>) -> f64 {
        self.line.pace(key)
    }
    pub(super) fn kbps(&self, udp: bool) -> u32 {
        if udp && self.follows {
            return self.line.kbps();
        }
        if self.radio {
            return RADIO[self.level.min(RADIO.len() - 1)].0;
        }
        LEVELS[if udp { self.level } else { self.level.min(STREAM_LIMIT) }]
    }
    pub(super) fn radio_limit(&self) -> Option<usize> {
        self.radio.then(|| RADIO[self.level.min(RADIO.len() - 1)].1 * STREAM)
    }
    pub(super) fn narrow_ip_limit(&self) -> Option<usize> {
        if self.follows {
            return None;
        }
        match (self.radio, self.level) {
            (false, 0) => Some(2 * DATAGRAM),
            (false, 1) => Some(NARROW_IP_MAX),
            _ => None,
        }
    }
    pub(super) fn pace_ip(&self) -> bool {
        !self.radio && self.level <= IP_START + 1
    }
    pub(super) fn fallback_to_stream(&mut self) {
        // Carry the measured loss and any voice pause across the route change.
        self.level = self.level.min(IP_START);
        self.awaiting = None;
        self.clean = 0;
    }
    // Auxiliary streams share the measured downlink, without a second
    // controller probing for bandwidth on every tile.
    pub(super) fn tile_budget(&mut self, kbps: u32) {
        self.level = if self.radio {
            RADIO.iter().rposition(|&(v, _)| v <= kbps).unwrap_or(0)
        } else {
            LEVELS.iter().position(|v| *v >= kbps).unwrap_or(LEVELS.len() - 1)
        };
        self.awaiting = None;
    }
    pub(super) fn paused(&self) -> bool {
        self.paused_until.is_some() || self.follows && self.line.resting()
    }
    pub(super) fn probing(&self) -> bool {
        self.probing
    }
    pub(super) fn stream(&mut self, radio: bool, constrained: bool, active: bool) {
        if radio {
            // Start a new L2CAP stream at the lowest video tier, then
            // let the normal measured-report ladder climb to 256 kbps.
            if !self.radio || !active {
                self.level = 0;
            }
        } else if self.radio {
            self.level = 0;
        }
        if self.radio != radio {
            self.ip_recovery = None;
        }
        self.radio = radio;
        self.stream_blocked = constrained;
        if constrained {
            let previous = self.level;
            self.level = 0;
            if active {
                let now = Instant::now();
                // Media::constrained already waits for clean reports
                // and writer relief. Polling that gate is not fresh loss.
                if !self.paused() {
                    self.voice_pressure = Some(now);
                    self.pause(now);
                    if !self.radio {
                        self.limit_ip(now, previous);
                    }
                }
            }
        }
    }
    // A clean report confirms only what actually crossed the link.
    // It cannot prove a mostly static image used the full requested rate.
    // A slow short fragment limits the faster tiers. The 240p tier only
    // falls on delivery loss or sustained voice pressure, not a busy poll.
    pub(super) fn slow_writer(&mut self, now: Instant) {
        self.slow_writer = Some(now);
        self.level = self.level.min(self.maximum(now));
    }
    // Two video publishers share one half-duplex radio. Neither end
    // may independently switch to large fragments while the other sends.
    pub(super) fn share_radio(&mut self, sharing: bool) {
        self.shared_radio = sharing;
        if self.radio && sharing {
            self.level = self.level.min(2);
        }
    }
    fn maximum(&self, now: Instant) -> usize {
        if !self.radio {
            return LEVELS.len() - 1;
        }
        if self.slow_writer.is_some_and(|at| now.duration_since(at) < Duration::from_secs(6)) {
            1
        } else if self.shared_radio {
            2
        } else {
            RADIO.len() - 1
        }
    }
    pub(super) fn sent(&mut self, now: Instant) {
        self.awaiting.get_or_insert(now);
    }
    /// What the way there and back says of the line. A crowded one lowers the rate, at the lowest it only waits.
    pub(super) fn line(&mut self, now: Instant, crowded: Option<bool>) {
        self.clear = crowded == Some(false);
        if crowded == Some(true) && !self.follows && !self.radio && self.level > 0 && !self.paused() {
            self.pressure(now, false);
        }
    }
    pub(super) fn voice(&mut self, now: Instant, loss: u8) {
        if self.follows {
            return;
        }
        let loss = if self.clear && loss < LOSES { 0 } else { loss };
        if let Some(until) = self.paused_until.filter(|_| !self.radio) {
            if loss <= 1 {
                let first = *self.clean_voice.get_or_insert(now);
                let elapsed = now.saturating_duration_since(first);
                if elapsed > NO_PROGRESS {
                    self.clean_voice = Some(now);
                } else if elapsed >= COOLDOWN {
                    self.paused_until = Some(until.min(now));
                    self.voice_pressure = None;
                }
            } else {
                self.clean_voice = None;
            }
        }
        if loss >= 6 {
            let repeated = self.voice_pressure.is_some_and(|at| now.saturating_duration_since(at) < NO_PROGRESS);
            if !self.radio || loss >= 15 {
                self.voice_pressure = Some(now);
            }
            if self.radio && self.level <= 1 && (loss < 15 || !repeated) {
                self.clean = 0;
                return;
            }
            self.pressure(now, loss >= 15);
        }
    }
    fn voice_busy(&self, now: Instant) -> bool {
        let hold = if self.radio { RADIO_VOICE_HOLD } else { NO_PROGRESS };
        self.voice_pressure.is_some_and(|t| now.saturating_duration_since(t) < hold)
    }
    fn pause(&mut self, now: Instant) {
        self.level = 0;
        self.probing = false;
        self.awaiting = None;
        self.strikes = 0;
        self.clean = 0;
        self.clean_voice = None;
        let backoff = if self.radio { [650, 900, 1250, 1800][self.failures as usize] } else { 1600 << self.failures };
        self.paused_until = Some(now + Duration::from_millis(backoff));
        self.failures = (self.failures + 1).min(3);
    }
    pub(super) fn over_budget(&mut self, now: Instant) {
        // A local encoder overshoot is not evidence that even the lowest
        // quality is too much for the network. Keep enforcing the byte
        // budget and requesting a new key, but let actual loss, queueing
        // or stalled delivery decide whether to pause the stream.
        if self.level > usize::from(self.radio) {
            self.reduce(now, false, false);
        }
    }
    pub(super) fn pressure(&mut self, now: Instant, severe: bool) {
        self.reduce(now, severe, true);
    }
    fn reduce(&mut self, now: Instant, severe: bool, network: bool) {
        self.clean = 0;
        if self.follows || self.paused() || self.reduced.is_some_and(|t| now.duration_since(t) < COOLDOWN) {
            return;
        }
        self.reduced = Some(now);
        let previous = self.level;
        if self.level > usize::from(self.radio) {
            self.level = self.level.saturating_sub(if severe { 2 } else { 1 }).max(usize::from(self.radio));
        } else {
            // A single lost reference can spoil a whole GOP. Require repeated
            // bad windows at the floor before interrupting an established stream.
            self.strikes += if severe { 2 } else { 1 };
            if (self.probing && !self.radio) || self.strikes >= 4 {
                if self.level == 0 {
                    self.pause(now);
                } else {
                    self.level = 0;
                    self.strikes = 0;
                }
            }
        }
        if network && !self.radio {
            self.limit_ip(now, previous);
        }
    }
    fn limit_ip(&mut self, now: Instant, previous: usize) {
        let failed_probes = self.ip_recovery.as_ref().map_or(0, |recovery| {
            (recovery.failed_probes + usize::from(previous > recovery.ceiling)).min(IP_PROBE_DELAY.len() - 1)
        });
        self.ip_recovery = Some(IpRecovery {
            ceiling: self.level,
            probe_at: now + Duration::from_secs(IP_PROBE_DELAY[failed_probes]),
            failed_probes,
        });
    }
    pub(super) fn report(&mut self, now: Instant, loss: u8) {
        if self.follows || self.paused() || loss == 255 || self.awaiting.is_none() {
            return;
        }
        self.awaiting = None;
        if self.clear && (3..LOSES).contains(&loss) {
            self.clean = 0;
            return;
        }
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
        self.clean = self.clean.saturating_add(1);
        if self.clean >= 2 {
            self.strikes = 0;
            if self.probing {
                self.probing = false;
                self.clean = 0;
                self.failures = 0;
                return;
            }
        }
        // The first two upgrades buy 240p. Beyond that the radios share
        // airtime in both directions, and a clean run at 2–4 fps can be
        // much cheaper than the next tier's keyframe and audio upgrade.
        // Require a longer stable interval before increasing frame rate.
        let windows = if self.radio && (self.level >= 2 || self.shared_radio && self.level == 1) { 8 } else { 3 };
        if self.clean >= windows {
            if let Some(recovery) = &mut self.ip_recovery {
                // The next tier is a probe until it survives its own clean
                // windows. A failed probe keeps the lower proven ceiling.
                if self.level > recovery.ceiling {
                    recovery.ceiling = self.level;
                    if recovery.ceiling > IP_START + 1 {
                        recovery.failed_probes = 0;
                    }
                } else if self.level == recovery.ceiling && now < recovery.probe_at {
                    return;
                }
            }
            self.clean = 0;
            self.failures = 0;
            self.level = (self.level + 1).min(self.maximum(now));
        }
    }
    // True means the encoder needs to start a new dependency chain.
    pub(super) fn tick(&mut self, now: Instant, udp: bool, peer_ready: bool) -> bool {
        if self.follows {
            self.awaiting = None;
            return self.line.rested();
        }
        if !udp && !self.radio {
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
    fn radio_reaches_240p_promptly_but_waits_for_sustained_headroom_above_it() {
        let mut rate = Rate::default();
        let start = Instant::now();
        rate.stream(true, false, true);
        for i in 1..=14 {
            sample(&mut rate, start + Duration::from_millis(800 * i), 0);
            let target = match i {
                1..=2 => 12,
                3..=5 => 24,
                6..=13 => 48,
                _ => 96,
            };
            assert_eq!(rate.kbps(false), target);
        }
        let busy = start + Duration::from_secs(12);
        rate.slow_writer(busy);
        assert_eq!(rate.kbps(false), 24);
        for i in 1..=6 {
            sample(&mut rate, busy + Duration::from_millis(800 * i), 0);
            assert_eq!(rate.kbps(false), 24);
        }
        rate.slow_writer(busy + Duration::from_secs(5));
        assert_eq!(rate.kbps(false), 24);
    }

    #[test]
    fn shared_radio_retains_240p_through_transient_pressure_and_recovers_after_loss() {
        let start = Instant::now();
        let mut rate = Rate::default();
        rate.stream(true, false, true);
        rate.share_radio(true);
        for i in 1..=3 {
            sample(&mut rate, start + Duration::from_millis(800 * i), 0);
        }
        let mut now = start + Duration::from_secs(3);
        rate.slow_writer(now);
        rate.voice(now, 18);
        sample(&mut rate, now, 22);
        assert_eq!(rate.kbps(false), 24);
        assert!(!rate.paused());

        for _ in 0..3 {
            now += Duration::from_millis(800);
            sample(&mut rate, now, 40);
        }
        assert_eq!(rate.kbps(false), 12);
        assert!(rate.paused());
        now += RADIO_VOICE_HOLD;
        assert!(!rate.tick(now, false, false));
        assert!(rate.tick(now, false, true));
        now += Duration::from_millis(800);
        sample(&mut rate, now, 20);
        assert!(rate.probing() && !rate.paused());
        for _ in 0..5 {
            now += Duration::from_millis(800);
            sample(&mut rate, now, 0);
        }
        assert_eq!(rate.kbps(false), 24);
        assert!(!rate.probing());
    }

    #[test]
    fn two_cameras_share_short_fragments_then_restore_the_single_stream_budget() {
        let mut rate = Rate::default();
        let start = Instant::now();
        rate.stream(true, false, true);
        rate.share_radio(true);
        for i in 1..=30 {
            sample(&mut rate, start + Duration::from_millis(800 * i), 0);
            assert_eq!(
                rate.kbps(false),
                if i < 3 {
                    12
                } else if i < 11 {
                    24
                } else {
                    48
                }
            );
        }
        rate.share_radio(false);
        for i in 31..=38 {
            sample(&mut rate, start + Duration::from_millis(800 * i), 0);
        }
        assert_eq!(rate.kbps(false), 96);
        rate.share_radio(true);
        assert_eq!(rate.kbps(false), 48);
    }

    #[test]
    fn sustained_loss_pauses_and_clean_probes_recover_without_flapping() {
        let mut rate = Rate::default();
        let start = Instant::now();
        rate.tile_budget(480);
        for (i, target) in [256, 96, 32, 32, 32].into_iter().enumerate() {
            let now = start + Duration::from_millis(800 * i as u64);
            sample(&mut rate, now, 40);
            assert_eq!(rate.kbps(true), target);
            assert_eq!(rate.paused(), i == 4);
            for offset in 1..10 {
                rate.pressure(now + Duration::from_millis(offset), true);
            }
            assert_eq!(rate.paused(), i == 4, "duplicates must not consume a second loss window");
        }
        let first = start + Duration::from_millis(4800);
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
            assert_eq!(rate.kbps(true), if index < 5 { 32 } else { 48 });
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
        assert_eq!(rate.kbps(true), 96);
        for i in 0..3 {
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
            if i >= 4 {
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
            assert!(rate.tick(now, false, true), "stale pressure must not block a fresh probe");
            assert!(rate.probing() && !rate.paused());
            assert_eq!(rate.kbps(false), if radio { 12 } else { 32 });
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
    fn two_fresh_clean_ip_voice_reports_allow_an_early_probe_on_an_idle_writer() {
        for udp in [false, true] {
            let mut rate = Rate::default();
            let start = Instant::now();
            rate.failures = 3;
            rate.pause(start);
            rate.voice(start + Duration::from_millis(800), 0);
            rate.voice(start + Duration::from_millis(850), 0);
            assert!(!rate.tick(start + Duration::from_millis(850), udp, true));
            rate.voice(start + Duration::from_millis(1600), 18);
            rate.voice(start + Duration::from_millis(2400), 0);
            assert!(!rate.tick(start + Duration::from_millis(2400), udp, true));
            let probe = start + Duration::from_millis(3200);
            rate.voice(probe, 1);
            assert!(!rate.tick(probe, udp, false));
            if !udp {
                rate.stream(false, true, true);
                assert!(!rate.tick(probe, udp, true));
                rate.stream(false, false, true);
            }
            assert!(rate.tick(probe, udp, true));
            assert!(rate.probing());
            assert_eq!(rate.kbps(udp), 32);
        }
    }

    #[test]
    fn high_tiers_are_reachable_only_on_udp_and_require_real_samples() {
        let mut rate = Rate::default();
        let start = Instant::now();
        for i in 1..=27 {
            let now = start + Duration::from_millis(800 * i);
            sample(&mut rate, now, 0);
            for offset in [100, 200, 300] {
                sample(&mut rate, now + Duration::from_millis(offset), 0);
            }
            let target = IP_START + (i / 3) as usize;
            assert_eq!(rate.kbps(true), LEVELS[target]);
            assert_eq!(rate.kbps(false), LEVELS[target.min(STREAM_LIMIT)]);
        }
        assert_eq!(rate.kbps(true), 3200);
        let now = start + Duration::from_secs(22);
        rate.tick(now, false, true);
        assert_eq!(rate.kbps(true), 480, "switching back to UDP must climb again");
    }

    #[test]
    fn low_ip_congestion_waits_before_reprobing_and_clean_links_recover_quickly() {
        for udp in [false, true] {
            let mut rate = Rate::default();
            let start = Instant::now();
            assert_eq!(rate.kbps(udp), 96);
            assert!(rate.pace_ip());
            rate.voice(start, 20);
            assert_eq!(rate.kbps(udp), 32);

            for i in 1..=4 {
                sample(&mut rate, start + Duration::from_millis(800 * i), 0);
                assert_eq!(rate.kbps(udp), 32, "clean low-rate samples do not prove headroom");
            }
            sample(&mut rate, start + Duration::from_secs(4), 0);
            assert_eq!(rate.kbps(udp), 48);

            let failed = start + Duration::from_millis(4800);
            rate.voice(failed, 20);
            assert_eq!(rate.kbps(udp), 32);
            for i in 1..=8 {
                sample(&mut rate, failed + Duration::from_millis(800 * i), 0);
                assert_eq!(rate.kbps(udp), 32, "a failed probe lengthens the next hold");
            }

            for i in 9..=27 {
                let now = failed + Duration::from_millis(800 * i);
                sample(&mut rate, now, 0);
                rate.tick(now, udp, true);
            }
            assert_eq!(rate.kbps(udp), if udp { 720 } else { 480 });
            assert!(!rate.paused());
        }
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
            tx.rate.tile_budget(target);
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
        let probe_key = json!({"video_kind":"camera","video":STANDARD.encode(image(2, 2200).bytes)});
        video.poll(&probe_key, &mut output, true, |direct, _, _| {
            if direct {
                sent += 1;
            }
            true
        });
        assert_eq!(sent, 1);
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

    #[test]
    fn ip_fallback_preserves_voice_pause_and_recovers_after_a_clean_path_returns() {
        let mut rate = Rate::default();
        let mut now = Instant::now();
        rate.tile_budget(48);
        rate.fallback_to_stream();
        assert_eq!(rate.kbps(false), 48);
        assert_eq!(rate.narrow_ip_limit(), Some(3300));
        rate.pause(now);
        rate.fallback_to_stream();
        assert!(rate.paused());
        assert_eq!(rate.narrow_ip_limit(), Some(2200));
        assert!(!rate.tick(now, false, true));
        now += Duration::from_millis(1600);
        assert!(rate.tick(now, false, true));
        for _ in 0..17 {
            now += Duration::from_millis(800);
            sample(&mut rate, now, 0);
            rate.tick(now, false, true);
        }
        assert_eq!(rate.kbps(false), 360);
        for _ in 0..9 {
            now += Duration::from_millis(800);
            sample(&mut rate, now, 0);
            rate.tick(now, true, true);
        }
        assert_eq!(rate.kbps(true), 1000);
        assert!(!rate.paused());
    }
}

#[test]
fn encoder_overshoot_alone_never_turns_off_the_camera() {
    let mut rate = Rate::default();
    let now = Instant::now();
    for i in 0..12 {
        rate.over_budget(now + Duration::from_secs(i));
    }
    assert_eq!(rate.kbps(true), 32);
    assert!(!rate.paused());
    rate.pressure(now + Duration::from_secs(13), true);
    rate.pressure(now + Duration::from_secs(14), true);
    assert!(rate.paused());
}
