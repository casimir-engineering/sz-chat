//! People whose iroh address reached us without the host or an advertisement: from the code an app's source shows
//! (`plugins/connect.rs`), or from the connection their Add by ID request came on. The request and its answer go
//! there beside the usual routes, and so do later sessions with an app's source while nothing else reaches it.
//! The address says where to dial and nothing more: the handshake decides who answers.

use szfriends_core::nearby::limits::HEALTHY_SESSION_SECONDS;
use szfriends_core::nearby::Sighting;
use szfriends_core::session::HandshakeOptions;
use szfriends_core::store::{unix_now, Relation};
use szfriends_core::wire::{Pattern, RouteMethod};

use super::{Method, Purpose, State};
use crate::nearby::quic::{self, PeerAddr};
use crate::nearby::stream::LinkStream;
use crate::service::Input;

/// A session the usual routes bring comes within this.
const OTHERS_FIRST: f64 = 10.0;
const RETRY_FIRST: f64 = 2.0;
/// While a request waits for its answer, and later.
const RETRY_ASKING: f64 = 30.0;
const RETRY_MAX: f64 = 900.0;
/// With the app in front, while something waits for them or their link is shown.
const RETRY_LOOKING: f64 = 15.0;
/// After a wake, a network change, or when the app is in front again.
const RETRY_AGAIN: f64 = 1.0;
/// While this phone rests, connected to the Friends host.
const RETRY_RESTING: f64 = 300.0;
/// An address a request came from is kept this long.
const ANSWER_WITHIN: f64 = 600.0;
const ANSWERS_MAX: usize = 32;

pub struct Known {
    addr: PeerAddr,
    conversation: String,
    /// An address a request came from: only for our answer, until then.
    until: Option<f64>,
    failures: u32,
    next: f64,
    /// The same while the person looks on ([`RETRY_LOOKING`]).
    soon: f64,
    dialing: bool,
    live: bool,
    /// When the last session ended, or the last try began.
    left: f64,
}

impl State {
    #[cfg(feature = "online")]
    pub(in crate::service) fn known_dial_running(&self) -> bool {
        self.nearby.known.values().any(|known| known.dialing)
    }

    /// The source of an app is at `addr`: asked there from now on, and dialled there later (`fresh`: no session yet).
    pub(crate) fn know_source(&mut self, key: [u8; 32], conversation: &str, addr: PeerAddr, fresh: bool) {
        let next = if fresh { 0.0 } else { unix_now() + OTHERS_FIRST };
        self.know(key, conversation, addr, None, next);
    }

    /// Whether `endpoint` is one a code named for the person this request asks.
    pub(super) fn is_known_source(&self, endpoint: &[u8; 32], token: &[u8; 16]) -> bool {
        let Some(request) = self.store.id_request_with_token(token, unix_now()) else { return false };
        let mut named = self.nearby.known.values().filter(|k| k.until.is_none());
        named.any(|k| &k.addr.id == endpoint && k.conversation == request.conversation_id)
    }

    pub(crate) fn forget_source(&mut self, key: &[u8; 32]) {
        self.nearby.known.remove(key);
    }

    /// A request came over iroh from `addr`: its answer can go back the same way.
    pub(super) fn know_requester(&mut self, device: [u8; 32], conversation: &str, addr: PeerAddr) {
        let now = unix_now();
        self.nearby.known.retain(|_, k| k.until.is_none_or(|until| until > now));
        if self.nearby.known.len() < ANSWERS_MAX {
            self.know(device, conversation, addr, Some(now + ANSWER_WITHIN), 0.0);
        }
    }

    fn know(&mut self, device: [u8; 32], conversation: &str, addr: PeerAddr, until: Option<f64>, next: f64) {
        let conversation = conversation.to_owned();
        let known = Known { addr, conversation, until, failures: 0, next, soon: next, dialing: false, live: false, left: 0.0 };
        self.nearby.known.insert(device, known);
        self.schedule_reconsider_after(next - unix_now());
    }

    pub(super) fn reach_known(&mut self) {
        let now = unix_now();
        let in_use = self.clients.values().any(|c| c.is_chat_app());
        for device in self.nearby.known.keys().copied().collect::<Vec<_>>() {
            let known = &self.nearby.known[&device];
            let conversation = known.conversation.clone();
            let person = self.store.person_with_conversation(&conversation).ok().flatten();
            let (answer, over) = (known.until.is_some(), known.until.is_some_and(|until| until <= now));
            let person = person.filter(|p| matches!(p.relation, Relation::Friend | Relation::OutgoingRequest));
            let Some(person) = person.filter(|_| !over) else {
                // A request here may still be accepted.
                if !answer || over {
                    self.nearby.known.remove(&device);
                }
                continue;
            };
            let live = self.sessions.live_for(&conversation).is_some();
            let looking = !live
                && !self.phone_in_background()
                && (self.link_shown(&conversation) || self.notify_focused(&conversation) || self.has_deliverable(&person));
            let known = self.nearby.known.get_mut(&device).expect("listed above");
            if std::mem::replace(&mut known.live, live) != live && !live {
                known.next = now + OTHERS_FIRST;
                known.soon = known.next;
                known.left = now;
            }
            if live || known.dialing {
                continue;
            }
            let next = if looking { known.next.min(known.soon) } else { known.next };
            let addr = known.addr.clone();
            if next > now {
                self.schedule_reconsider_after(next - now);
                continue;
            }
            if self.known_mobile_data_off() || (answer && !self.has_deliverable(&person)) || (!answer && !in_use) {
                continue;
            }
            // One of the two rests, and there is nothing to say: dialed as soon as there is. What the other side has comes
            // over the Friends host, which this side may be cut off from, or the other.
            if self.left_alone(&device, Some(&conversation)) && self.known_over_host() {
                let look = self.nearby.known[&device].left + RETRY_RESTING;
                if look > now {
                    self.schedule_reconsider_after(look - now);
                    continue;
                }
            }
            let mut token = None;
            let options = if person.relation == Relation::OutgoingRequest {
                let pending = self.store.pending_id_requests(now);
                token = pending.into_iter().find(|r| r.conversation_id == conversation).map(|r| r.request_token);
                token.map(|_| HandshakeOptions::new(Pattern::NN, RouteMethod::Lan))
            } else if person.identity_key == Some(device) {
                (person.static_key.is_some() && !person.key_change_pending)
                    .then(|| self.ik_options(&person, RouteMethod::Lan))
            } else {
                self.friend_device_options(&person, &device, RouteMethod::Lan)
            };
            let Some(options) = options else { continue };
            self.dial_known(device, addr, token, options);
        }
    }

    /// The way may be open again: whoever has no session is asked now, whatever the waits had grown to.
    pub(super) fn known_again(&mut self) {
        let at = unix_now() + RETRY_AGAIN;
        let mut any = false;
        for known in self.nearby.known.values_mut().filter(|k| !k.live && k.next > at) {
            (known.failures, known.next, known.soon, any) = (0, at, at, true);
        }
        if any {
            self.schedule_reconsider_after(RETRY_AGAIN);
        }
    }

    /// Whether word of something new can come over the Friends host.
    fn known_over_host(&self) -> bool {
        #[cfg(feature = "online")]
        return self.tries_online();
        #[cfg(not(feature = "online"))]
        false
    }

    fn known_mobile_data_off(&self) -> bool {
        #[cfg(feature = "online")]
        return self.mobile_data_off();
        #[cfg(not(feature = "online"))]
        false
    }

    fn dial_known(&mut self, device: [u8; 32], mut addr: PeerAddr, token: Option<[u8; 16]>, options: HandshakeOptions) {
        // What the device itself said since, in a session, is newer than the code.
        for said in quic::book::get(&device).filter(|p| p.id == addr.id).map(|p| p.addrs).unwrap_or_default() {
            if !addr.direct.contains(&said) {
                addr.direct.push(said);
            }
        }
        let known = self.nearby.known.get_mut(&device).expect("being dialled");
        known.dialing = true;
        known.left = unix_now();
        let conversation = known.conversation.clone();
        let input = self.input.clone();
        std::thread::spawn(move || {
            let found = quic::reach(&addr);
            let _ = input.send(Input::Deferred(Box::new(move |state: &mut State| {
                state.known_dialed(device, conversation, token, options, found);
            })));
        });
    }

    fn known_dialed(
        &mut self,
        device: [u8; 32],
        conversation: String,
        token: Option<[u8; 16]>,
        mut options: HandshakeOptions,
        found: Option<(LinkStream, RouteMethod)>,
    ) {
        let Some(known) = self.nearby.known.get_mut(&device).filter(|k| k.conversation == conversation) else { return };
        known.dialing = false;
        let most = if token.is_some() || known.until.is_some() { RETRY_ASKING } else { RETRY_MAX };
        let wait = (RETRY_FIRST * 2f64.powi(known.failures.min(10) as i32)).min(most);
        // Reached or not: only a session that lasts makes the next wait short again.
        known.failures += 1;
        let least = if found.is_some() { OTHERS_FIRST } else { 0.0 };
        known.next = unix_now() + wait.max(least);
        known.soon = unix_now() + wait.min(RETRY_LOOKING).max(least);
        let soon = known.soon;
        self.schedule_reconsider_after(soon - unix_now());
        // Another route may have brought them meanwhile.
        let Some((stream, route)) = found.filter(|_| self.sessions.live_for(&conversation).is_none()) else { return };
        options.route = route;
        let endpoint = format!("known|{}", hex::encode(&device[..4]));
        let purpose = if token.is_some() { Purpose::ById } else { Purpose::Friend };
        let sighting = Sighting {
            method: Method::Network,
            route,
            endpoint,
            presence_tag: None,
            callback_tags: Vec::new(),
            public: false,
            seen_at: unix_now(),
        };
        let mut plan = self.plan(&sighting, purpose, options);
        plan.conversation = Some(conversation);
        plan.request_token = token;
        let dial = self.nearby.next_dial_id();
        self.nearby.dialing.insert(plan.dial_key.clone());
        self.nearby.dials.insert(dial, plan);
        self.dialed(dial, Some(stream));
    }

    /// A session with someone we know an address of lasted: the next one is looked for without a long wait.
    pub(super) fn known_session_ended(&mut self, conversation: &str, live_at: Option<f64>) {
        if live_at.is_some_and(|at| unix_now() - at >= HEALTHY_SESSION_SECONDS) {
            for known in self.nearby.known.values_mut().filter(|k| k.conversation == conversation) {
                known.failures = 0;
            }
        }
    }
}
