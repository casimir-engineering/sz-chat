//! A call is local until a pinned direct route exists. A cold start requests
//! ordinary Friends discovery. Only an enrolled mailbox can also receive a
//! short-lived wake hint. The call itself always needs a direct connection.
use super::*;
use std::collections::{BTreeMap, HashSet};

const DISCOVERY: Duration = Duration::from_secs(12);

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
    #[cfg(feature = "online")]
    wake_sent: HashSet<[u8; 32]>,
    ringing: BTreeMap<u64, ([u8; 32], Call)>,
}
impl Dial {
    fn expired(&self) -> bool {
        self.seen.elapsed() > Duration::from_secs(3)
            || (self.ringing.is_empty() && (self.waiting.is_empty() || self.started.elapsed() > DISCOVERY))
    }
    fn response(&self, state: &State) -> Value {
        if let Some((_, call)) = self.ringing.values().min_by_key(|(_, call)| {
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
                    && d.started.elapsed() <= DISCOVERY
                    && !d.expired()
            })
    }
    pub(crate) fn dialing_device(&self, conversation: &str, device: &[u8; 32]) -> bool {
        self.dialing(conversation) && self.dial.as_ref().is_some_and(|d| d.waiting.contains(device))
    }
}

impl State {
    fn cancel_dial(&mut self) {
        let Some(d) = self.calls.dial.take() else { return };
        for (_, call) in d.ringing.into_values() {
            if self.direct_peer(call.link) == Some((call.peer, call.route)) {
                self.call_send(call.link, &control(call.id, END));
            }
        }
    }

    pub(super) fn expire_dial(&mut self, client: Option<u64>) {
        if self.calls.dial.as_ref().is_some_and(|d| d.expired() || Some(d.owner) == client) {
            self.cancel_dial();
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
                && d.started.elapsed() <= DISCOVERY
                && self.direct_peer(link) != Some((leg.peer, leg.route));
            self.calls.current = Some(leg);
            self.leg_tick();
            if let Some(call) = self.calls.current.take() {
                d.ringing.insert(link, (peer, call));
            } else if raced {
                d.waiting.insert(peer);
                self.schedule_reconsider_after(0.0);
            }
        }
        self.calls.dial = Some(d);
    }

    pub(super) fn dial_frame(&mut self, link: u64, id: [u8; 16], step: u8, data: &[u8]) {
        if !matches!(step, PULSE | ACCEPT | END) {
            return;
        }
        let Some(d) = self.calls.dial.as_ref() else { return };
        if d.id != id || d.expired() {
            return;
        }
        let Some(&(peer, ref leg)) = d.ringing.get(&link) else { return };
        if !self.trusted_leg(leg) || self.removed_computer() {
            return;
        }
        self.calls.current = self.calls.dial.as_mut().unwrap().ringing.remove(&link).map(|(_, call)| call);
        self.leg_frame(link, id, step, data);
        if self.calls.current.as_ref().is_some_and(|call| call.phase == Phase::Active) {
            self.cancel_dial();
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
        if let Some(d) = self.calls.dial.as_mut() {
            if d.owner != client {
                return Some(if kind == "call_poll" { idle() } else { Err(denied()) });
            }
            let id = v["call_id"].as_str();
            if id.is_some_and(|i| i != hex(&d.id)) {
                return Some(idle());
            }
            if kind == "call_end" && id.is_some() {
                self.cancel_dial();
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
                wake_sent: HashSet::new(),
                ringing: BTreeMap::new(),
            });
        } else {
            return None;
        }
        let mut d = self.calls.dial.take().unwrap();
        // Stable ordering keeps crossed dials deterministic. Several links
        // can reach the same device, but only its best direct link rings.
        if !d.waiting.is_empty() && d.started.elapsed() <= DISCOVERY {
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
                if self.send_on(link, &control(d.id, INVITE)) {
                    d.waiting.remove(&peer);
                    d.attempted.insert(link);
                    d.ringing.insert(link, (peer, call));
                }
            }
        }
        #[cfg(feature = "online")]
        if d.started.elapsed() < Duration::from_secs(6) {
            let targets = wake_targets(
                d.started.elapsed(),
                &d.wake_sent,
                &d.waiting,
                d.ringing.values().map(|(device, leg)| (*device, leg.heard != leg.started)),
            );
            if !targets.is_empty() {
                if let Ok(Some(person)) = self.store.person_with_conversation(&d.conversation) {
                    let trusted = person.relation == Relation::Friend && !person.key_change_pending;
                    if let Some(root) = person.identity_key.filter(|_| trusted) {
                        if self.wake_call(root, d.id, &targets) {
                            d.wake_sent.extend(targets);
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
            self.reach_online();
        }
        Some(Ok(response))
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
