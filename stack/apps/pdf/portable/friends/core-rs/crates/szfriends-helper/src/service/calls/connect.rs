//! A call is local until a pinned direct route exists. A cold start requests
//! ordinary Friends discovery. Only an enrolled mailbox can also receive a
//! short-lived wake hint. Any connection to the friend carries the call when
//! both apps know that (CAPABILITY_CALLS_ANYWHERE); an app from before needs a
//! data channel or a LAN link, which is opened for it here.
use super::*;
use std::collections::{BTreeMap, HashSet};

const DISCOVERY: Duration = Duration::from_secs(12);
/// A phone woken for this call starts its app, connects to the host and then to us. Twelve seconds is too short for that.
const WOKEN: Duration = Duration::from_secs(30);
/// The host connection may itself be coming back when the call starts, so the wake can go out a little later.
const WAKE_WINDOW: Duration = Duration::from_secs(15);
/// The host ignores a repeat for the same call, so asking again only matters when the first never got there.
#[cfg(feature = "online")]
const WAKE_AGAIN: Duration = Duration::from_secs(5);
/// The data channel an app from before needs opens within this, or not at all.
#[cfg(feature = "online")]
const CHANNEL_WAIT: Duration = Duration::from_secs(8);
/// A device that is awake answers an invitation within a second.
const SILENT: Duration = Duration::from_millis(1800);

pub(super) struct Dial {
    owner: u64,
    id: [u8; 16],
    conversation: String,
    name: String,
    started: Instant,
    seen: Instant,
    // One pending offer per device. No retries after a decline or accept.
    waiting: HashSet<[u8; 32]>,
    attempted: HashSet<u64>,
    /// Devices with an app from before whose iroh connection made way for a data channel.
    #[cfg(feature = "online")]
    changed: BTreeMap<[u8; 32], Instant>,
    #[cfg(feature = "online")]
    wake_sent: BTreeMap<[u8; 32], Instant>,
    ringing: BTreeMap<u64, ([u8; 32], Call)>,
    /// On one of their devices, where it rang.
    declined: bool,
}
impl Dial {
    pub(super) fn id(&self) -> [u8; 16] {
        self.id
    }
    pub(super) fn conversation(&self) -> &str {
        &self.conversation
    }
    pub(super) fn rang(&self) -> bool {
        self.ringing.values().any(|(_, leg)| leg.heard != leg.started)
    }
    fn searching(&self) -> bool {
        #[cfg(feature = "online")]
        if !self.wake_sent.is_empty() {
            return self.started.elapsed() <= WOKEN;
        }
        self.started.elapsed() <= DISCOVERY
    }
    fn expired(&self) -> bool {
        self.seen.elapsed() > Duration::from_secs(3)
            || (self.ringing.is_empty() && (self.waiting.is_empty() || !self.searching()))
    }
    fn response(&self, state: &State) -> Value {
        // A leg nobody answers is a phone that sleeps behind an old connection: it is not ringing yet.
        let rings = |(_, call): &&([u8; 32], Call)| call.heard != call.started || call.started.elapsed() < SILENT;
        if let Some((_, call)) = self.ringing.values().filter(rings).min_by_key(|(_, call)| {
            state.sessions.map.get(&call.link).map_or(u8::MAX, |s| super::conference::rank(s.channel.initiator_route()))
        }) {
            return json!({"state":"outgoing","connecting":false,"call_id":hex(&self.id),
                "conversation_id":self.conversation,"name":self.name,"route":state.call_display_route(call)});
        }
        json!({"state":"outgoing","connecting":true,"call_id":hex(&self.id),
            "conversation_id":self.conversation,"name":self.name})
    }
}
impl Calls {
    pub(crate) fn dialing(&self, conversation: &str) -> bool {
        self.room.as_ref().is_some_and(|r| r.waiting.contains(conversation))
            || self.dial.as_ref().is_some_and(|d| {
                d.conversation == conversation
                    && !d.waiting.is_empty()
                    && d.searching()
                    && !d.expired()
            })
            || self.seeking().is_some_and(|c| c.conversation == conversation)
    }
    /// Any call of ours toward this person that nobody has answered.
    pub(super) fn dialing_person(&self, conversation: &str) -> bool {
        self.dial.as_ref().is_some_and(|d| d.conversation == conversation)
    }
    /// This person is being called, whether a device of theirs is still looked for or rings already.
    pub(crate) fn calling(&self, conversation: &str) -> bool {
        self.dialing(conversation) || self.dialing_person(conversation)
    }
    pub(crate) fn dialing_device(&self, conversation: &str, device: &[u8; 32]) -> bool {
        self.dialing(conversation) && self.dial.as_ref().is_some_and(|d| d.waiting.contains(device))
            || self.seeking().is_some_and(|c| c.conversation == conversation && c.device == *device)
    }
}

impl State {
    /// `answered`: the device that took it, which is told no END. The others hear it on every connection the call may
    /// have gone over to there.
    pub(super) fn cancel_dial(&mut self, answered: Option<[u8; 32]>) {
        let Some(d) = self.calls.dial.take() else { return };
        // The devices that still ring hear why it is over, where another of theirs took or declined it.
        let reason = answered.map(|_| TAKEN).or(d.declined.then_some(REFUSED));
        let end = |id| reason.into_iter().fold(control(id, END), |end, why| end.with(tag::REASON, [why]));
        for (device, call) in d.ringing.into_values().filter(|(device, _)| Some(*device) != answered) {
            let own = self.direct_peer(call.link) == Some((call.peer, call.route));
            let others = (self.sessions.map.iter())
                .filter(|(&link, s)| link != call.link && s.channel.remote_identity() == Some(&device))
                .map(|(&link, _)| link)
                .filter(|&link| self.takes_call(link, &call));
            for link in own.then_some(call.link).into_iter().chain(others).collect::<Vec<_>>() {
                self.call_send(link, &end(call.id));
            }
        }
    }

    pub(super) fn expire_dial(&mut self, client: Option<u64>) {
        self.needs_update();
        if self.calls.dial.as_ref().is_some_and(|d| d.expired() || Some(d.owner) == client) {
            self.cancel_dial(None);
        }
    }

    // Use the same heartbeat and pinned route checks as a single leg. No
    // codecs, media keys or media frames until a verified acceptance wins.
    pub(super) fn dial_tick(&mut self) {
        self.expire_dial(None);
        let Some(mut d) = self.calls.dial.take() else { return };
        for (link, (peer, leg)) in std::mem::take(&mut d.ringing) {
            // Crossed dials can retire the first authenticated stream just
            // after INVITE. Only retry a vanished, unanswered carrier before
            // we hear a pulse. An explicit END removes the leg in dial_frame.
            let raced = leg.heard == leg.started
                && d.searching()
                && self.direct_peer(link) != Some((leg.peer, leg.route))
                && !leg.anywhere;
            // One that nobody heard, with no other connection to go to, is tried again on the next.
            let unheard = leg.anywhere && leg.heard == leg.started && d.searching();
            self.calls.current = Some(leg);
            self.leg_tick();
            if let Some(call) = self.calls.current.take() {
                d.ringing.insert(call.link, (peer, call));
            } else if raced || unheard {
                // Also on this one: their app may only be starting.
                d.attempted.remove(&link);
                d.waiting.insert(peer);
                self.schedule_reconsider_after(0.0);
            }
        }
        // Its old connection may never come back: look for a new one beside it, and ring there too.
        let silent: Vec<_> = (d.ringing.values())
            .filter(|(peer, leg)| {
                leg.heard == leg.started && leg.started.elapsed() > SILENT && !d.waiting.contains(peer)
            })
            .map(|(peer, _)| *peer)
            .collect();
        let silent = if d.searching() { silent } else { Vec::new() };
        d.waiting.extend(&silent);
        self.calls.dial = Some(d);
        for device in silent {
            if self.call_unanswered(&device) {
                self.probe_device(&device, None);
                self.last_known_soon();
            }
            self.schedule_reconsider_after(0.0);
        }
    }

    /// Whether an invitation to `device` was not even acknowledged by its system: the connection it went on may be gone.
    pub(crate) fn call_unanswered(&self, device: &[u8; 32]) -> bool {
        self.calls.dial.as_ref().is_some_and(|d| {
            d.ringing.values().any(|(peer, leg)| {
                peer == device
                    && leg.heard == leg.started
                    && leg.started.elapsed() > SILENT
                    && self.reached(leg.link) == Some(false)
            })
        }) || self.calls.seeking().is_some_and(|c| c.device == *device)
    }

    pub(super) fn dial_frame(&mut self, link: u64, id: [u8; 16], step: u8, data: &[u8], unanswered: bool) {
        // Sound, a report on pictures or the offer for media: they answered, whatever became of the word itself.
        let runs = super::connected(step);
        if !runs && !matches!(step, PULSE | ACCEPT | END) {
            return;
        }
        let Some(d) = self.calls.dial.as_ref() else { return };
        if d.id != id || d.expired() {
            return;
        }
        // The other side may have moved the call to another connection (`links.rs`): its leg goes there first.
        let left = (!d.ringing.contains_key(&link))
            .then(|| d.ringing.iter().find(|(_, (_, leg))| self.takes_call(link, leg)).map(|(&old, _)| old))
            .flatten();
        if let Some((peer, mut leg)) = left.and_then(|old| self.calls.dial.as_mut().unwrap().ringing.remove(&old)) {
            self.move_call(&mut leg, link);
            self.calls.dial.as_mut().unwrap().ringing.insert(link, (peer, leg));
        }
        // Answered while no connection was there, after its leg was given up.
        let d = self.calls.dial.as_ref().unwrap();
        if step == ACCEPT && !d.ringing.contains_key(&link) {
            let (owner, conversation) = (d.owner, d.conversation.clone());
            let leg = self.new_call(link, id, owner, Phase::Outgoing);
            if let Some(leg) = leg.filter(|leg| leg.conversation == conversation && leg.keeps()) {
                self.calls.dial.as_mut().unwrap().ringing.insert(link, (leg.device, leg));
            }
        }
        let d = self.calls.dial.as_ref().unwrap();
        let Some(&(peer, ref leg)) = d.ringing.get(&link) else { return };
        if !self.trusted_leg(leg) || self.removed_computer() {
            return;
        }
        let answers = leg.heard != leg.started;
        if step == PULSE || (step == END && answers) {
            // It rings, or was declined: no other connection to this device needs an invitation.
            let d = self.calls.dial.as_mut().unwrap();
            d.waiting.remove(&peer);
            d.declined |= step == END && !unanswered;
            // The others go without a word: an END there would end the call that rings here.
            d.ringing.retain(|other, (device, _)| *other == link || *device != peer);
        }
        self.calls.current = self.calls.dial.as_mut().unwrap().ringing.remove(&link).map(|(_, call)| call);
        if runs {
            crate::log!("call: they answered, though the word itself did not come");
            self.leg_frame(link, id, ACCEPT, &[]);
        }
        self.leg_frame(link, id, step, data);
        if let Some(device) = self.calls.current.as_ref().filter(|c| c.phase == Phase::Active).map(|c| c.device) {
            self.cancel_dial(Some(device));
        } else if let Some(leg) = self.calls.current.take() {
            self.calls.dial.as_mut().unwrap().ringing.insert(link, (peer, leg));
        }
    }

    pub(super) fn refresh_call_routes(&mut self) {
        // Acceptance rotates the hidden L2CAP channel and presence tag. A
        // cached pre-acceptance GATT read can outlive the entire dial.
        for adapter in &mut self.nearby.adapters {
            if adapter.method() == szfriends_core::nearby::Method::Bluetooth {
                adapter.reread();
            }
        }
        self.schedule_reconsider_after(0.0);
    }

    pub(super) fn dial_command(&mut self, client: u64, kind: &str, v: &Value) -> Option<Answer> {
        if self.calls.current.is_some() {
            return None;
        }
        self.expire_dial(None);
        if kind == "call_start" {
            self.calls.outdated = None;
        } else if v["call_id"].is_string() && v["call_id"].as_str() == self.calls.outdated.as_deref() {
            return Some(Ok(json!({"state":"idle","reason":"needs_update"})));
        }
        if let Some(d) = self.calls.dial.as_mut() {
            if d.owner != client {
                return Some(if kind == "call_poll" { idle() } else { Err(denied()) });
            }
            let id = v["call_id"].as_str();
            if id.is_some_and(|i| i != hex(&d.id)) {
                return Some(idle());
            }
            if kind == "call_end" && id.is_some() {
                self.cancel_dial(None);
                return Some(idle());
            }
            if kind != "call_poll" {
                return Some(Err(denied()));
            }
            d.seen = Instant::now();
            for (_, call) in d.ringing.values_mut() {
                call.polled = d.seen;
            }
        } else if kind == "call_start" {
            let Some(conv) = v["conversation_id"].as_str() else { return Some(Err(denied())) };
            let Some(p) = self.store.person_with_conversation(conv).ok().flatten() else { return Some(Err(denied())) };
            if p.relation != Relation::Friend
                || p.key_change_pending
                || p.identity_key.is_none()
                || p.left_list_at.is_some()
            {
                return Some(Err(denied()));
            }
            let mut id = [0; 16];
            szfriends_crypto::random_bytes(&mut id);
            let mut waiting: HashSet<_> = self.friend_other_devices(&p).into_iter().map(|d| d.device_key).collect();
            waiting.extend(p.identity_key);
            let now = Instant::now();
            self.calls.dial = Some(Dial {
                owner: client,
                id,
                conversation: conv.to_owned(),
                name: p.name.or(p.friends_id).unwrap_or_else(|| "Friend".into()),
                started: now,
                seen: now,
                waiting,
                attempted: HashSet::new(),
                #[cfg(feature = "online")]
                changed: BTreeMap::new(),
                #[cfg(feature = "online")]
                wake_sent: BTreeMap::new(),
                ringing: BTreeMap::new(),
                declined: false,
            });
            self.find_caller_on_network();
        } else {
            return None;
        }
        let mut d = self.calls.dial.take().unwrap();
        // Stable ordering keeps crossed dials deterministic. Several links
        // can reach the same device, but only its best direct link rings.
        if !d.waiting.is_empty() && d.searching() {
            let mut links: Vec<_> = self
                .sessions
                .map
                .iter()
                .filter_map(|(&link, s)| {
                    let peer = *s.channel.remote_identity()?;
                    (!d.attempted.contains(&link)
                        && d.waiting.contains(&peer)
                        && self.carrier_conversation(link) == Some(&d.conversation))
                    .then(|| (super::conference::rank(s.channel.initiator_route()), link, peer))
                })
                .collect();
            links.sort_unstable();
            for (_, link, peer) in links {
                if !d.waiting.contains(&peer) || self.defer_call_link(link, &d.conversation, d.started.elapsed()) {
                    continue;
                }
                let Some(call) = self.new_call(link, d.id, client, Phase::Outgoing) else { continue };
                if self.send_message_on(link, &control(d.id, INVITE)) {
                    d.waiting.remove(&peer);
                    d.attempted.insert(link);
                    d.ringing.insert(link, (peer, call));
                }
            }
        }
        #[cfg(feature = "online")]
        for device in d.waiting.iter().filter(|device| d.searching() && !d.changed.contains_key(*device)).copied().collect::<Vec<_>>() {
            if self.data_channel_for_call(&device) {
                d.changed.insert(device, Instant::now());
            }
        }
        #[cfg(feature = "online")]
        if d.started.elapsed() < WAKE_WINDOW {
            let sent = d.wake_sent.iter().filter(|(_, at)| at.elapsed() < WAKE_AGAIN).map(|(key, _)| *key).collect();
            let targets = wake_targets(
                d.started.elapsed(),
                &sent,
                &d.waiting,
                d.ringing.values().map(|(device, leg)| (*device, leg.heard != leg.started)),
            );
            if !targets.is_empty() {
                if let Ok(Some(person)) = self.store.person_with_conversation(&d.conversation) {
                    let trusted = person.relation == Relation::Friend && !person.key_change_pending;
                    if let Some(root) = person.identity_key.filter(|_| trusted) {
                        if self.wake_call(root, d.id, &targets) {
                            d.wake_sent.extend(targets.into_iter().map(|key| (key, Instant::now())));
                        }
                    }
                }
            }
        }
        let response = d.response(self);
        let discover = kind == "call_start" && !d.waiting.is_empty();
        self.calls.dial = Some(d);
        if discover {
            self.refresh_call_routes();
            #[cfg(feature = "online")]
            if let Some(person) =
                v["conversation_id"].as_str().and_then(|c| self.store.person_with_conversation(c).ok().flatten())
            {
                self.reach_caller(&person);
            }
            self.reach_online();
        }
        Some(Ok(response))
    }
}

impl State {
    /// No data channel came for a friend whose app is from before: the call ends, the app is told why
    /// (`"reason":"needs_update"`), and iroh connects them again.
    #[cfg(feature = "online")]
    fn needs_update(&mut self) {
        let Some(d) = self.calls.dial.as_ref().filter(|d| d.ringing.is_empty()) else { return };
        let old = |device: &[u8; 32]| {
            d.changed.get(device).is_some_and(|at| at.elapsed() >= CHANNEL_WAIT)
                || (d.started.elapsed() >= CHANNEL_WAIT && self.only_on_iroh(device))
        };
        // Their other devices may still answer: as long as the search for those goes on, so does the call.
        let last = d.waiting.iter().all(old) || !d.searching();
        if !last || !d.waiting.iter().any(old) {
            return;
        }
        let changed: Vec<_> = d.changed.keys().copied().collect();
        self.calls.outdated = Some(hex(&d.id));
        self.cancel_dial(None);
        if let Some(online) = &self.online {
            changed.into_iter().for_each(|device| online.online.reach_after_call(device));
        }
    }
    #[cfg(not(feature = "online"))]
    fn needs_update(&mut self) {}
}

#[cfg(feature = "online")]
impl State {
    /// Tells the online driver who is being called and not found yet: it offers to them until they answer.
    pub(super) fn tell_called(&mut self) {
        let mut called: Vec<[u8; 32]> =
            self.calls.dial.iter().filter(|d| d.searching()).flat_map(|d| d.waiting.iter().copied()).collect();
        for conversation in self.calls.room.iter().flat_map(|r| &r.waiting) {
            if let Ok(Some(person)) = self.store.person_with_conversation(conversation) {
                called.extend(person.identity_key);
                called.extend(self.friend_other_devices(&person).iter().map(|d| d.device_key));
            }
        }
        called.extend(self.calls.seeking().map(|c| c.device));
        if self.mobile_data_off() {
            called.clear();
        }
        called.sort_unstable();
        called.dedup();
        if called != self.calls.called {
            if let Some(online) = &self.online {
                online.online.call(called.clone());
                self.calls.called = called;
            }
        }
    }

    /// Whether the app on that device is from before, and connected over iroh alone.
    fn only_on_iroh(&self, device: &[u8; 32]) -> bool {
        let open = || self.sessions.map.iter().filter(|(_, s)| {
            s.channel.remote_identity() == Some(device) && s.channel.is_established() && !s.channel.is_closed()
        });
        open().any(|(_, s)| s.meta.iroh_peer.is_some() && s.channel.direct_calls())
            && !open().any(|(&link, s)| s.channel.calls_anywhere() || self.direct_peer(link).is_some())
    }

    /// An app from before takes no call on the iroh connection to it. That one gives way to a data channel, unless a
    /// file is moving. Whether it was asked for.
    pub(crate) fn data_channel_for_call(&self, device: &[u8; 32]) -> bool {
        let Some(online) = self.online.as_ref().filter(|o| o.is_available()) else { return false };
        if !self.only_on_iroh(device) || self.sessions.moving() {
            return false;
        }
        crate::log!("call: a data channel for {}, whose app takes no call on iroh", hex(&device[..4]));
        online.online.reach_for_call(*device);
        true
    }
}

// A suspended device may leave a seemingly live connection behind. Waking
// an offline sibling immediately must not suppress the later check for it.
#[cfg(feature = "online")]
fn wake_targets(
    elapsed: Duration,
    sent: &HashSet<[u8; 32]>,
    waiting: &HashSet<[u8; 32]>,
    ringing: impl Iterator<Item = ([u8; 32], bool)>,
) -> Vec<[u8; 32]> {
    let silent = ringing.filter_map(|(key, heard)| {
        (!heard && elapsed >= Duration::from_millis(900)).then_some(key)
    });
    waiting.iter().copied().chain(silent).filter(|key| !sent.contains(key)).take(64).collect()
}

#[cfg(all(test, feature = "online"))]
#[test]
fn wakes_each_silent_device_once_without_disturbing_answering_devices() {
    let offline = [1; 32];
    let sleeping = [2; 32];
    let awake = [3; 32];
    let waiting = HashSet::from([offline]);
    let mut sent = HashSet::new();
    let targets = |ms, sent: &HashSet<_>| {
        wake_targets(Duration::from_millis(ms), sent, &waiting, [(sleeping, false), (awake, true)].into_iter())
    };
    assert_eq!(targets(0, &sent), [offline]);
    sent.insert(offline);
    assert!(targets(899, &sent).is_empty());
    assert_eq!(targets(900, &sent), [sleeping]);
    sent.insert(sleeping);
    assert!(targets(1500, &sent).is_empty());
}
