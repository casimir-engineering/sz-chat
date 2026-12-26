//! Liveness while a transfer runs (ADR 0018 § 7). A route that goes out of range stays open to TCP and L2CAP for
//! minutes, so the session notices instead: its driver says when a transfer needs it ([`SecureChannel::set_liveness`]),
//! the channel sends PING after a second without sending anything (four once nothing moves and nothing is owed: an
//! offer waiting for its answer), so the peer always hears something, and closes
//! after the silence limit without hearing a byte. Every minor knows PING and ignores it, so released peers simply
//! receive it; against them the driver watches only while their own traffic is due (PROGRESS for bytes sent, CHUNKs
//! for an incomplete file), which they send anyway.

use std::time::Duration;

use szfriends_wire::{Frame, FrameType, RouteMethod};

use super::channel::{SecureChannel, State};
use super::SessionError;

#[derive(Debug, Default)]
pub(super) struct Liveness {
    /// Send PING after `keepalive` without sending.
    keepalive: bool,
    /// Close after the silence limit without hearing anything.
    watch: bool,
    sent_at: Duration,
    heard_at: Duration,
    /// When something else of this peer last delivered (another path of the session's connection, another session or
    /// lane of theirs): the silence limit counts from the later of this and `heard_at`.
    elsewhere_at: Duration,
    /// When a frame other than PING last went either way: until `keepalive_idle` after it, PINGs stay a second apart.
    pub(super) active_at: Duration,
    /// When the timers last ran: a longer gap is this side's own stall (a busy loop, sleep), not the peer's silence.
    checked_at: Option<Duration>,
    /// The newest STATUS a PING brought (ADR 0027 § 1), until the driver takes it.
    pub(super) peer_status: Option<Vec<u8>>,
    /// The newest PRESENCE, the same way.
    pub(super) peer_presence: Option<Vec<u8>>,
    /// The newest NOTEs, oldest first.
    pub(super) peer_notes: Vec<Vec<u8>>,
    /// COMPAREs, in the order they came.
    pub(super) peer_compares: Vec<Vec<u8>>,
}

impl SecureChannel {
    /// `keepalive`: a transfer runs on this session, so PING whenever this side sent nothing for a second. `watch`:
    /// something from the peer is due (PROGRESS for bytes in flight, the rest of a file being received), so hearing
    /// nothing for the silence limit closes the session ([`SessionError::Silent`]) and the driver redials. The limit
    /// counts from when watching starts. Call it whenever either changes; repeating the same values changes nothing.
    pub fn set_liveness(&mut self, keepalive: bool, watch: bool, now: Duration) {
        let live = &mut self.liveness;
        if keepalive && !live.keepalive {
            live.sent_at = live.sent_at.max(now.saturating_sub(self.config.keepalive));
        }
        if watch && !live.watch {
            live.heard_at = now;
            live.checked_at = Some(now);
        }
        live.keepalive = keepalive;
        live.watch = watch;
    }

    /// Sends a PING carrying `status` (ADR 0027 § 1: STATUS, field 57). A released peer reads a plain PING. `false`
    /// when the session is not live or the field is over its limit.
    pub fn send_status(&mut self, status: Vec<u8>, now: Duration) -> bool {
        self.send_ping(szfriends_wire::tag::STATUS, status, now)
    }

    /// Sends a PING carrying PRESENCE and READ_SPAN, the same way.
    pub fn send_presence(&mut self, presence: Vec<u8>, span: [u8; 16], now: Duration) -> bool {
        use szfriends_wire::tag::{PRESENCE, READ_SPAN};
        self.send_ping_frame(Frame::new(FrameType::Ping).with(PRESENCE, presence).with(READ_SPAN, span), now)
    }

    /// The newest PRESENCE the peer sent since the last call, with its READ_SPAN after it.
    pub fn take_peer_presence(&mut self) -> Option<Vec<u8>> {
        self.liveness.peer_presence.take()
    }

    /// Sends a PING carrying a NOTE, the same way.
    pub fn send_note(&mut self, note: Vec<u8>, now: Duration) -> bool {
        self.send_ping(szfriends_wire::tag::NOTE, note, now)
    }

    /// The NOTEs the peer sent since the last call.
    pub fn take_peer_notes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.liveness.peer_notes)
    }

    /// Sends a PING carrying a COMPARE, the same way.
    pub fn send_compare(&mut self, step: Vec<u8>, now: Duration) -> bool {
        self.send_ping(szfriends_wire::tag::COMPARE, step, now)
    }

    /// The COMPAREs the peer sent since the last call, in their order.
    pub fn take_peer_compares(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.liveness.peer_compares)
    }

    fn send_ping(&mut self, field: u8, value: Vec<u8>, now: Duration) -> bool {
        self.send_ping_frame(Frame::new(FrameType::Ping).with(field, value), now)
    }
    fn send_ping_frame(&mut self, frame: Frame, now: Duration) -> bool {
        if self.state != State::Established {
            return false;
        }
        let Ok(plaintext) = frame.encode() else { return false };
        self.control_queue.push_back(plaintext);
        self.liveness.sent_at = now;
        self.pump_writes(now);
        true
    }

    /// The newest STATUS the peer sent since the last call, as its field's bytes.
    pub fn take_peer_status(&mut self) -> Option<Vec<u8>> {
        self.liveness.peer_status.take()
    }

    /// Whether the session is watching for silence (tests and logs).
    pub fn watching_liveness(&self) -> bool {
        self.liveness.watch
    }

    /// Something else of this peer delivered at `at`: another path of the session's connection, or another session or
    /// lane of theirs. While anything of theirs still delivers, the silence limit does not end the session; it ends
    /// only once everything went quiet (owner's design, 2026-12-07).
    pub fn heard_elsewhere(&mut self, at: Duration) {
        self.liveness.elsewhere_at = self.liveness.elsewhere_at.max(at);
    }

    /// When the peer last sent this session anything.
    pub fn last_heard(&self) -> Duration {
        self.liveness.heard_at
    }

    /// How long the peer has said nothing while the session watches for silence; `None` while it does not watch.
    /// A route that went this quiet in the middle of a transfer is on its way out: no lane is tied to it, and a new
    /// session on another route wins the race against it.
    pub fn silent_for(&self, now: Duration) -> Option<Duration> {
        (self.state == State::Established && self.liveness.watch).then(|| now.saturating_sub(self.liveness.heard_at))
    }

    fn silence_limit(&self) -> Duration {
        match self.initiator_route {
            RouteMethod::Bluetooth => self.config.silence_bluetooth,
            // Both sides of a fast session PING every second while a file moves: three silent seconds on a LAN are a
            // route gone, not a slow one.
            RouteMethod::Lan | RouteMethod::PeerToPeerWifi if self.fast_transfers() => self.config.silence_fast,
            _ => self.config.silence,
        }
    }

    pub(super) fn note_sent(&mut self, now: Duration) {
        self.liveness.sent_at = now;
    }

    pub(super) fn note_heard(&mut self, now: Duration) {
        self.liveness.heard_at = now;
    }

    /// The earlier of the next PING and the silence limit, while either is on.
    pub(super) fn liveness_deadline(&self) -> Option<Duration> {
        if self.state != State::Established {
            return None;
        }
        let live = &self.liveness;
        let ping = live.keepalive.then(|| live.sent_at + self.ping_every(live.sent_at + self.config.keepalive));
        // While watching, wake at least every keepalive, so a long gap between runs means this side stalled.
        let heard = live.heard_at.max(live.elsewhere_at);
        let silence = live.watch.then(|| (heard + self.silence_limit()).min(self.timer_floor()));
        ping.into_iter().chain(silence).min()
    }

    /// How long after the last send the next PING goes, as of `now`: every `keepalive` while anything is watched,
    /// queued or moved within `keepalive_idle`, else every `keepalive_idle`.
    fn ping_every(&self, now: Duration) -> Duration {
        let live = &self.liveness;
        let quiet = now.saturating_sub(live.active_at) >= self.config.keepalive_idle;
        if live.watch || !quiet || !self.control_queue.is_empty() || !self.bulk_queue.is_empty() {
            self.config.keepalive
        } else {
            self.config.keepalive_idle
        }
    }

    fn timer_floor(&self) -> Duration {
        self.liveness.checked_at.unwrap_or_default() + self.config.keepalive
    }

    /// From `handle_timeout`, on an established session.
    pub(super) fn check_liveness(&mut self, now: Duration) {
        if self.state != State::Established {
            return;
        }
        let keepalive = self.config.keepalive;
        let every = self.ping_every(now);
        let limit = self.silence_limit();
        let live = &mut self.liveness;
        if live.watch {
            // This side did not run for a while (its loop was busy, or the device slept): whatever the peer sent
            // may still be waiting to be read, so its silence counts from now.
            if live.checked_at.is_some_and(|at| now.saturating_sub(at) > keepalive * 2) {
                live.heard_at = live.heard_at.max(now);
            }
            live.checked_at = Some(now);
            if now.saturating_sub(live.heard_at.max(live.elsewhere_at)) >= limit {
                self.terminate(Some(SessionError::Silent), None);
                return;
            }
        }
        let live = &mut self.liveness;
        // One PING at a time: when the link takes nothing (a silent route), the next waits for another interval.
        if live.keepalive && now.saturating_sub(live.sent_at) >= every && self.control_queue.is_empty() {
            live.sent_at = now;
            self.enqueue_channel_frame(&Frame::new(FrameType::Ping));
            self.pump_writes(now);
        }
    }
}
