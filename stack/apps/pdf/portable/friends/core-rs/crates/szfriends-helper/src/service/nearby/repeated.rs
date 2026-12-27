//! Dials that only repeat a session already live (`refuseRepeatedDialOnLink:` in the Mac helper's +Backoff.m).
//!
//! A helper that dials a device again and again while a session with it is live (an older one comparing that device's
//! route with a session it keeps with another of the person's devices, ADR 0016) redials at once after each superseded
//! close: 25 dials a second, for hours. CLOSE superseded never backs it off and any other reason does, so from the
//! third such dial the new session closes with `RepeatedDial` and the session already live carries on.

use std::time::{Duration, Instant};

use szfriends_core::session::monotonic_now;
use szfriends_core::wire::{tag, CloseReason, Frame, FrameType, RouteMethod};

use crate::service::State;

/// The first two dials beside a live session settle as the race says (two crossing dials are normal); every later one
/// is refused until this long has passed without one.
const SETTLED: u32 = 2;
const MEMORY_SECONDS: f64 = 600.0;
/// How long a peer has to acknowledge a probe: a LAN answers in milliseconds, the Internet in well under a second.
const PROBE_ANSWER: Duration = Duration::from_millis(1500);
/// The same on the relay, one TCP connection each way: what it lost on a bad line holds up everything behind it, and a
/// file fills it. Living sessions were closed there again and again, each time to be built up for ten seconds.
const PROBE_ANSWER_RELAY: Duration = Duration::from_secs(6);
/// The same over Bluetooth, where the app itself answers ([`question`]) and a file's parts go first.
const PROBE_ANSWER_BLUETOOTH: Duration = Duration::from_secs(3);
/// So long such a line waits for another one that is asked too, before it goes on as if nobody had asked.
const PROBE_OTHERS: Duration = Duration::from_secs(10);

fn answer_within(session: &crate::service::sessions::Session) -> Duration {
    match session.meta.race_route(&session.channel) {
        RouteMethod::Relay => PROBE_ANSWER_RELAY,
        RouteMethod::Bluetooth => PROBE_ANSWER_BLUETOOTH,
        _ => PROBE_ANSWER,
    }
}

/// What every version answers and none keeps, for a line without a sign of life of its own (Bluetooth, a platform's own
/// connections): a change of a kind nobody knows, which is acknowledged on the line it came on (`receive_change`).
fn question() -> Frame {
    let mut id = [0u8; 16];
    szfriends_core::crypto::random_bytes(&mut id);
    let head = [&[u8::MAX][..], &id, &0i64.to_be_bytes()].concat();
    Frame::new(FrameType::Message).with(tag::ID, id).with(tag::SENT_AT, 0u64.to_be_bytes()).with(tag::CHANGE, head)
        .with(tag::TEXT, Vec::new())
}

/// What grows when something arrives: the datagrams of an iroh connection, else when the session last heard anything.
fn heard(session: &crate::service::sessions::Session) -> u64 {
    match &session.meta.iroh_rx {
        Some(rx) => (rx.0)(),
        None => session.channel.last_heard().as_micros() as u64,
    }
}

impl State {
    /// Whether link `id`, which lost the race to (or doubled) `current`, a live session with the same device, was one
    /// dial too many from them and is closed here.
    pub(crate) fn refuse_repeated_dial(&mut self, id: u64, current: u64) -> bool {
        let Some(session) = self.sessions.map.get(&id) else { return false };
        let Some(device) = session.channel.remote_identity().copied() else { return false };
        if session.channel.is_initiator() {
            return false;
        }
        let now = monotonic_now().as_secs_f64();
        let before = self.nearby.repeated_dials.get(&device).copied().filter(|(_, at)| now - at < MEMORY_SECONDS);
        let count = before.map_or(0, |(count, _)| count) + 1;
        self.nearby.repeated_dials.insert(device, (count, now));
        if count <= SETTLED {
            return false;
        }
        let since = before.map_or(0.0, |(_, at)| now - at);
        let who = super::trace::who(session.meta.purpose, session.conversation.as_deref());
        let line = format!(
            "race {who}: #{id} against #{current}: refused: their dial {count} beside it, {since:.1} s after the last \
             (they back off)"
        );
        self.nearby.trace.say(&format!("refused|{}", hex::encode(device)), line);
        if let Some(session) = self.sessions.map.get_mut(&id) {
            session.meta.superseded = true; // our decision, never a failure of theirs to reach
            session.meta.adopted = false;
        }
        self.close(id, CloseReason::RepeatedDial);
        true
    }

    /// A device dialed beside the session carrying it. Over TCP a peer that restarted resets the old connection at
    /// once; over iroh it just goes silent, and the old session would hold the race for a minute while every new dial
    /// loses. So the session carrying it sends a PING, which a live peer's QUIC acknowledges within a round trip:
    /// when nothing at all arrives on its connection within [`answer_within`], `probes_tick` closes it and the next dial
    /// carries.
    pub(crate) fn probe_beside(&mut self, current: u64) {
        let friends = self.carrier_conversation(current).is_some();
        if self.only_line(current, true) {
            return;
        }
        let Some(s) = self.sessions.map.get_mut(&current) else { return };
        let iroh = s.meta.iroh_rx.is_some();
        // Without iroh only a friend's app that knows changes answers.
        if s.meta.liveness_probe.is_some() || !s.channel.is_established() || !(iroh || friends && s.channel.changes()) {
            return;
        }
        s.meta.liveness_probe = Some((Instant::now(), heard(s)));
        self.send_on(current, &if iroh { Frame::new(FrameType::Ping) } else { question() });
    }

    /// Something for `device` stays without an answer, or it just came with a new connection (`new`): every other one
    /// open with it is asked whether it is still there, and closes if not. The device may have been ended and started
    /// again without a word.
    pub(crate) fn probe_device(&mut self, device: &[u8; 32], new: Option<u64>) {
        let open = |s: &crate::service::sessions::Session| {
            s.channel.remote_identity() == Some(device) && !s.meta.superseded && !s.channel.is_closed()
        };
        let old: Vec<u64> =
            self.sessions.map.iter().filter(|(id, s)| Some(**id) != new && open(s)).map(|(id, _)| *id).collect();
        old.into_iter().for_each(|id| self.probe_beside(id));
    }

    /// Whether `id` shows no sign of life by itself and is the only line to that device; `doubtful`: those asked too, and
    /// without an answer so far, count as lines. The only one is never closed for a question: a phone whose screen is off
    /// may answer late, and closing gains nothing but a new line to the same phone.
    fn only_line(&self, id: u64, doubtful: bool) -> bool {
        let Some(s) = self.sessions.map.get(&id).filter(|s| s.meta.iroh_rx.is_none()) else { return false };
        let device = s.channel.remote_identity();
        !self.sessions.map.iter().any(|(other, o)| {
            *other != id && o.channel.remote_identity() == device && (doubtful || o.meta.liveness_probe.is_none())
                && !o.meta.superseded && o.channel.is_established() && !o.channel.is_closed()
        })
    }

    /// Settles the probes under way (every tick): an answer clears one, silence past [`answer_within`] closes its session.
    pub(crate) fn probes_tick(&mut self) {
        let mut silent = Vec::new();
        let asked = self.sessions.map.iter().filter(|(_, s)| s.meta.liveness_probe.is_some()).map(|(id, _)| *id);
        let only: Vec<u64> = asked.filter(|id| self.only_line(*id, false)).collect();
        for (id, s) in self.sessions.map.iter_mut() {
            let Some((at, before)) = s.meta.liveness_probe else { continue };
            if heard(s) > before {
                s.meta.liveness_probe = None;
            } else if only.contains(id) {
                if at.elapsed() >= PROBE_OTHERS {
                    s.meta.liveness_probe = None;
                }
            } else if at.elapsed() >= answer_within(s) {
                s.meta.liveness_probe = None;
                silent.push(*id);
            }
        }
        // A call judges its own connection, and gives it longer.
        silent.retain(|&id| !self.calls.runs_on(id));
        let any = !silent.is_empty();
        // None of them takes over from another, which would end the working links beside them.
        for id in &silent {
            let head = self.sessions.groups.head_of.get(id).copied();
            if let Some(group) = head.and_then(|head| self.sessions.groups.by_head.get_mut(&head)) {
                group.lanes.lane_down(*id);
            }
        }
        for id in silent {
            // A first session whose group has another live link (every route at once): the group goes on with that
            // one, which asks again for what this side was receiving (`lanes.rs`), as the peer may have restarted.
            let grouped = self
                .sessions
                .groups
                .by_head
                .get(&id)
                .is_some_and(|g| (g.device.is_none() || self.runs_all_routes(id)) && g.lanes.live().count() > 1);
            let Some(s) = self.sessions.map.get_mut(&id) else { continue };
            let who = super::trace::who(s.meta.purpose, s.conversation.as_deref());
            let within = answer_within(s);
            if grouped {
                s.meta.peer_left = true;
            } else {
                s.meta.superseded = true; // the peer left it; nobody failed to reach anyone
            }
            self.nearby.trace.say(
                &format!("probe|{id}"),
                format!(
                    "race {who}: #{id} closed: it did not answer within {within:?}"
                ),
            );
            let end = s.meta.iroh_close.clone();
            self.close(id, CloseReason::Expired);
            if let Some(end) = end {
                (end.0)();
            }
        }
        if any {
            // What waited on them goes on a new one now.
            self.last_known_soon();
            self.reach_online();
        }
    }

    /// Whether live session `id` is with another device than `device` (the one a dial or a candidate is for).
    pub(crate) fn with_other_device(&self, id: u64, device: Option<&[u8; 32]>) -> bool {
        let remote = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity());
        matches!((remote, device), (Some(remote), Some(device)) if remote != device)
    }
}
