//! A short loss of network: from Wi-Fi to mobile data, a VPN that changes, a lift. A running call between two people
//! stays while there is no way to the other device, looks for one the way a call being placed does, and goes on by
//! itself. Only where both sides do so (CAPABILITY_CALLS_RESUME); a group's call has its own takeover
//! (`conference/continuity.rs`).
use super::*;

/// "Going on with this call here." Whoever doesn't know it any more (hung up meanwhile, or started again) answers END.
/// From 98 on with the number of the sender's move (DATA, 4 bytes): words that waited in a dead connection come late.
pub(super) const RESUME: u8 = 32;
/// With the END of a running call (tag REASON, after the three in `calls.rs`): the sound didn't start on this device.
/// Older versions skip it.
pub(super) const NO_SOUND: u8 = 4;
/// The word for the app when no way came back.
pub(super) const LOST: &str = "connection_lost";
/// With a PULSE (tag REASON): nothing comes from you.
const DEAF: u8 = 1;
/// Without a pulse (one every 0.8 s) or an echo of the media path (one every 0.24 s) for so long, the line is gone.
const SILENT: Duration = Duration::from_secs(2);
/// Their word that they hear nothing counts until the next pulse is due, and so does the end of a silence: words from
/// the gap arrive among better ones, and the person would see it come and go.
const DEAF_FOR: Duration = Duration::from_secs(1);
/// How long the call waits for another. Telegram takes 20 s; a new connection of ours needs a few more.
const WAITS: Duration = Duration::from_secs(30);
/// How long sound and pictures stand for the pulse.
const NO_PULSE: Duration = Duration::from_secs(6);
/// How often the lines are asked while it waits.
const ASKED: Duration = Duration::from_secs(3);

/// What one side knows of the way to the other.
pub(super) struct Line {
    /// Both sides keep the call.
    both: bool,
    /// The last sign of life, of whatever kind.
    alive: Instant,
    /// When they last said that they hear nothing from here.
    deaf: Option<Instant>,
    asked: Option<Instant>,
    /// Since when a way is looked for, and when the last one was found.
    seeking: Option<Instant>,
    found: Option<Instant>,
}
impl Line {
    pub(super) fn new(both: bool) -> Self {
        Self { both, alive: Instant::now(), deaf: None, asked: None, seeking: None, found: None }
    }
    pub(super) fn alive(&mut self, at: Instant) {
        if self.silent() && at.elapsed() < SILENT {
            // They may not hear anything yet, and say so in a moment.
            self.deaf = Some(Instant::now());
        }
        self.alive = self.alive.max(at);
    }
    fn silent(&self) -> bool {
        self.alive.elapsed() > SILENT
    }
    /// Whether the person is told that the call has no way right now: the same on both sides.
    pub(super) fn interrupted(&self) -> bool {
        self.both && (self.silent() || self.deaf.is_some_and(|at| at.elapsed() < DEAF_FOR))
    }
    /// No way now, whether the person is told already or not: what sound and pictures lose says nothing about the line.
    pub(super) fn gone(&self) -> bool {
        self.both && (self.silent() || self.seeking.is_some())
    }
    /// Whether a pulse may still be on its way, the last one having come at `heard`. Where none comes for long, the
    /// words of the call hang (that it ended, for one), and sound that still arrives doesn't help them.
    pub(super) fn pulse_due(&self, heard: Instant) -> bool {
        self.seeking.is_some() || self.found.map_or(heard, |at| at.max(heard)).elapsed() < NO_PULSE
    }
    /// The last sign of life of a call that is given up: they talked until then.
    pub(super) fn last(&self) -> Instant {
        self.alive
    }
    pub(super) fn pulse(&self, pulse: Frame) -> Frame {
        if self.both && self.silent() {
            return pulse.with(tag::REASON, [DEAF]);
        }
        pulse
    }
}

impl Call {
    /// "Going on here", after so many moves.
    pub(super) fn resume(&self) -> Frame {
        control(self.id, RESUME).with(tag::DATA, self.moves.to_be_bytes())
    }
    /// Both sides keep it while there is no way between them.
    pub(super) fn keeps(&self) -> bool {
        self.line.both && self.guest.is_none() && !self.conference
    }
    /// It stays although nothing is heard, or its session is gone. One that rings stays no longer than before without a
    /// word, or a phone would ring on for a caller who is gone; the caller's side has its own limit.
    pub(super) fn waits(&self) -> bool {
        self.keeps()
            && match self.phase {
                Phase::Active => self.line.alive.elapsed() < WAITS,
                Phase::Incoming => self.heard.elapsed() <= Duration::from_secs(7),
                Phase::Outgoing => self.heard != self.started,
            }
    }
}

impl Calls {
    /// The running call that has no way to the other device now: that one is looked for like one being called.
    pub(crate) fn seeking(&self) -> Option<&Call> {
        self.current.as_ref().filter(|c| c.line.seeking.is_some())
    }
}

impl State {
    /// After a look for another session: whether the call has a way now.
    pub(super) fn line_seen(&mut self, c: &mut Call) {
        let gone = c.phase == Phase::Active && c.keeps() && (c.line.silent() || !self.on_its_link(c));
        match (gone, c.line.seeking) {
            (true, None) => {
                crate::log!("call: no way to them, waiting for one");
                (c.line.seeking, c.line.asked) = (Some(Instant::now()), None);
            }
            (false, Some(since)) => {
                crate::log!("call: goes on after {:.1} s", since.elapsed().as_secs_f64());
                (c.line.seeking, c.line.found) = (None, Some(Instant::now()));
                if let Some(media) = &mut c.media {
                    media.after_gap();
                }
                // What came before is no base for the next picture.
                c.video.key_for_viewer();
                if c.answered.is_some() && !(c.theirs && c.ours) {
                    c.answered = Some(Instant::now());
                }
            }
            _ => {}
        }
    }

    /// While the call waits: the lines are asked whether they are there, and the device is looked for on every route.
    /// Its silent sessions are left open (`probe_device` would close them): one over iroh comes back by itself with the
    /// network, sooner than any new one.
    pub(super) fn seek_line(&mut self) {
        let Some(c) = self.calls.current.as_mut().filter(|c| c.line.seeking.is_some()) else { return };
        if c.line.asked.is_some_and(|at| at.elapsed() < ASKED) {
            return;
        }
        c.line.asked = Some(Instant::now());
        let (link, resume) = (c.link, c.resume());
        // Where only their word that they hung up was lost, this brings the answer.
        self.call_send(link, &resume);
        self.ask_lines();
        self.reach_online();
        self.schedule_reconsider_after(0.0);
    }

    /// Whether session `id` is with the device a call looks for and is silent itself: it is no way to them, whatever it
    /// says, and a new one takes its place.
    pub(crate) fn call_lost_on(&self, id: u64) -> bool {
        let Some(session) = self.sessions.map.get(&id) else { return false };
        self.calls.seeking().is_some_and(|c| session.channel.remote_identity() == Some(&c.device)) && self.quiet(id, SILENT)
    }

    /// They dialed again the route of `id`, a session with the device a call runs with: word enough that they left it,
    /// even where this side has not missed them for long.
    pub(crate) fn call_dialed_over(&self, id: u64) -> bool {
        let Some(session) = self.sessions.map.get(&id) else { return false };
        let runs = |c: &Call| c.phase == Phase::Active && c.keeps() && session.channel.remote_identity() == Some(&c.device);
        self.calls.current.as_ref().is_some_and(runs) && self.quiet(id, Duration::from_secs(1))
    }

    pub(super) fn pulse_said(&mut self, link: u64, id: [u8; 16], pulse: &Frame) {
        if let Some(c) = self.calls.current.as_mut().filter(|c| c.link == link && c.id == id) {
            if pulse.get(tag::REASON) == Some(&[DEAF]) {
                c.line.deaf = Some(Instant::now());
            }
        }
    }

    /// The current call ends; one that ran and waited in vain says so to its app.
    pub(super) fn give_up(&mut self) {
        let lost = |c: &&Call| c.keeps() && c.phase == Phase::Active && !c.waits();
        if let Some(c) = self.calls.current.as_ref().filter(lost) {
            crate::log!("call: given up, no way to them came back");
            self.calls.over = Some((c.id, LOST));
        }
        self.end_call();
    }

    /// The app ends the running call because its sound didn't start: the other side hears why.
    pub(super) fn end_without_sound(&mut self) {
        let Some(c) = self.calls.current.as_ref().filter(|c| c.phase == Phase::Active && c.keeps()) else { return };
        let (link, end) = (c.link, control(c.id, END).with(tag::REASON, [NO_SOUND]));
        if self.call_send(link, &end) {
            self.calls.current = None;
        }
    }

    /// A new invitation from the device a call waits for: they hung up or started again, and that word never came.
    pub(super) fn calls_anew(&mut self, id: [u8; 16], device: &[u8; 32]) {
        let anew = |c: &Call| c.phase == Phase::Active && c.keeps() && c.line.gone() && c.device == *device && c.id != id;
        if self.calls.current.as_ref().is_some_and(anew) {
            crate::log!("call: they call anew, the one that waited is over");
            self.calls.over = self.calls.current.take().map(|c| (c.id, LOST));
            self.call_history();
        }
    }

    /// The other side goes on with a call on `link`.
    pub(super) fn resume_frame(&mut self, link: u64, id: [u8; 16], data: &[u8]) {
        if let Some(c) = self.calls.current.as_mut().filter(|c| c.id == id) {
            let theirs = self.sessions.map.get(&link).and_then(|s| s.channel.remote_identity()) == Some(&c.device);
            if theirs {
                if let Ok(n) = data.try_into().map(u32::from_be_bytes) {
                    if c.link != link && c.their_moves.is_some_and(|last| n < last) {
                        // They went on elsewhere since: this word is from before the gap.
                        return;
                    }
                    c.their_moves = c.their_moves.max(Some(n));
                }
                self.leg_frame(link, id, RESUME, &[]);
            } else if self.trusted_caller(link).is_some() {
                // Another of their devices answered too, while it had no way here: this one runs with the first.
                self.call_send(link, &control(id, END).with(tag::REASON, [TAKEN]));
            }
            return;
        }
        if self.calls.dial.as_ref().is_some_and(|d| d.id() == id) {
            // Only a call that was answered goes on: the word itself did not come.
            self.dial_frame(link, id, ACCEPT, &[], false);
            return;
        }
        let early = self.calls.early.as_ref().is_some_and(|e| e.id == id);
        // Never the leg of a group's call: those say nothing of the kind.
        if !early && self.trusted_caller(link).is_some() {
            self.call_send(link, &control(id, END));
        }
    }
}
