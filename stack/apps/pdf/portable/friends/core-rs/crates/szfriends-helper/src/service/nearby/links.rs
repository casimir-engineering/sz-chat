//! Sessions with nearby devices (`SZFriendsNearbyService+Sessions.m`, `SZFriendsPeerLink.h`): accepted and dialed
//! links, what each is for, which conversation it belongs to once live, the session race (ADR 0001 § Session race),
//! and what happens when one ends.

use crate::nearby::stream::LinkStream;

use szfriends_core::nearby::Method;
use szfriends_core::session::{monotonic_now, ChannelIdentity, SecureChannel, SessionError};
use szfriends_core::store::{unix_now, OutboxEvent, Relation};
use szfriends_core::wire::route::session_a_wins;
use szfriends_core::wire::{CloseReason, Fields, Pattern, RouteMethod};

use super::policy::{key_policy, Hooks};
use crate::service::{sessions::Rival, State};

/// How long a second key's answer to one Add by ID waits for the list that says whose device it is. After that it is
/// someone else's answer.
const SECOND_DEVICE_WAIT: f64 = 10.0;

/// Why a link exists (`SZFriendsLinkPurpose`). A responder link starts Incoming and its handshake says the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    #[default]
    Incoming,
    /// IK to a known person: a friend, or a request in either direction.
    Friend,
    /// XX to a public entry, stopping after its profile.
    Browse,
    /// XX to a public entry, to deliver a friend request.
    Request,
    /// NN carrying one Add by ID request.
    ById,
    /// NN from a new computer: its join request, or a run of the code it was shown.
    Join,
    /// IK to another of our own devices, to sync.
    OwnDevice,
    /// IK to a friend's device, or another of our own (own_lanes.rs), we have a live first session with: one more lane
    /// of its group (ADR 0018 § 6).
    Lane,
}

/// What the service tracks of one session beside its channel (`SZFriendsPeerLink`).
#[derive(Clone, Debug, Default)]
pub struct LinkMeta {
    /// Over iroh (Friends protocol 3): the endpoint id the connection's peer proved, and whether it was checked against
    /// the one bound to the identity the session authenticated (`routes::status`).
    pub iroh_peer: Option<[u8; 32]>,
    pub iroh_checked: bool,
    /// Since when its peer is another than the one bound to that identity, and its device has not named one yet.
    pub iroh_unnamed: Option<std::time::Duration>,
    pub purpose: Purpose,
    pub dialed_route: RouteMethod,
    pub endpoint: Option<(Method, String)>,
    pub public_entry: bool,
    pub probe: bool,
    pub dial_key: Option<String>,
    pub request_token: Option<[u8; 16]>,
    pub attempt_key: Option<String>,
    pub live: bool,
    pub live_at: Option<f64>,
    pub created_at: f64,
    pub adopted: bool,
    /// A pending group event requires an IK friend session instead of the XX introduction.
    pub group_upgrade: bool,
    /// It is written down that this device takes reactions, edits and taking back.
    pub changes_noted: bool,
    pub superseded: bool,
    pub creates_friendship: bool,
    pub code_started: bool,
    pub comparison_code: Option<String>,
    /// Admitted as someone who is not a friend; counted against the strangers' cap.
    pub stranger: bool,
    /// Let in by our Add by ID token alone: carries friendship creation only until they are a friend.
    pub token_admitted: bool,
    pub answer_for_id: Option<String>,
    pub answer_attested: bool,
    pub by_id_answered: bool,
    /// When the session last moved a request forward (or went live): strangers' idle limit.
    pub last_frame_at: Option<f64>,
    pub profile_received: bool,
    pub request_received: bool,
    pub answer_received: bool,
    /// A stranger's PROFILE before their REQUEST names them.
    pub pending_profile: Option<Fields>,
    /// A close scheduled at this Unix time (an NN session's linger and life).
    pub close_at: Option<f64>,
    /// The listener's admission place, by this session's id.
    pub admitted: bool,
    /// First contact (chain.rs): our chain went before a request or an answer; theirs came before their request.
    pub first_contact_chain_sent: bool,
    /// Our chain went to the friend on this session.
    pub chain_sent: bool,
    /// Its hash, and when, for a friend that closes over it (chain.rs).
    pub list_sent: Option<([u8; 32], std::time::Duration)>,
    pub pending_chain: Option<szfriends_core::identity::chain::DeviceChain>,
    /// The name the racer knows the dialed peer by when it is not a conversation: "dev-" and one of our devices' keys.
    pub race_name: Option<String>,
    /// The reason we closed it with, if we did (for the log).
    pub our_close: Option<u8>,
    /// Closed under the owner's rule (direct Wi-Fi not allowed by both): no failure of the person's.
    pub rule_closed: bool,
    /// Its TCP socket, while the link runs, and the kernel's counters last read (`tcp_health.rs`).
    pub tcp_fd: Option<i32>,
    pub tcp_counters: Option<super::super::tcp_health::Counters>,
    /// The IP transport under it ("TCP", "iroh"), for the log; `None` on Bluetooth and data channels.
    pub native_tcp: bool,
    pub destinations: Option<crate::nearby::stream::DestinationWatch>,
    pub voice_path: Option<crate::nearby::stream::PathWatch>,
    pub transport: Option<&'static str>,
    /// The peer's address on the direct path an iroh session or a data channel takes now.
    pub iroh_path: Option<crate::nearby::stream::PathWatch>,
    /// Every path of its iroh connection and the bytes each carried (`path_meter.rs`).
    pub iroh_paths: Option<crate::nearby::stream::PathsWatch>,
    /// How good each of them is (`path_log.rs`).
    pub iroh_quality: Option<crate::nearby::stream::QualityWatch>,
    /// What counts the datagrams its iroh connection received (`repeated.rs`, probing a session the peer lost).
    pub iroh_rx: Option<crate::nearby::stream::RxWatch>,
    /// What ends its iroh connection at once (`repeated.rs`).
    pub iroh_close: Option<crate::nearby::stream::Closer>,
    /// Its iroh connection's datagrams, for a call's media.
    pub datagrams: Option<crate::nearby::stream::Datagrams>,
    /// The datagrams its iroh connection had received when the silence watch last looked (`sessions.rs`).
    pub iroh_rx_seen: Option<u64>,
    /// The iroh connection that could take this data channel's place, since when, and what it had received by then.
    pub replaced: Option<(u64, std::time::Duration, u64)>,
    /// The datagrams its iroh connection had received when the oldest message or PING was written that the other side
    /// has not answered as far as we know (`message_paths.rs`).
    pub asked: Option<u64>,
    /// When something of ours was last confirmed on it.
    pub confirmed_at: Option<std::time::Instant>,
    /// More waits than goes at once (`sessions_outbox.rs`): the rest follows as this is confirmed.
    pub more_waits: bool,
    /// It seemed gone and another connection was opened: that one takes over if it still does by then.
    pub replaceable: bool,
    /// A probe under way: when we sent it and the datagrams received by then.
    pub liveness_probe: Option<(std::time::Instant, u64)>,
    /// A first session the peer left (it restarted: no answer to a probe, `repeated.rs`) while its group has other live
    /// links: the one that carries on asks again for what this side was receiving (`lanes.rs`).
    pub peer_left: bool,
}

impl LinkMeta {
    /// The route both sides agree a session runs on: the initiator's declared class once established.
    pub(crate) fn race_route(&self, channel: &SecureChannel) -> RouteMethod {
        if channel.is_established() {
            channel.initiator_route()
        } else {
            self.dialed_route
        }
    }
}

/// Whether an end says something about reaching this person rather than a decision (the race, our own close).
fn end_counts(error: Option<&SessionError>) -> bool {
    match error {
        None => false,
        Some(SessionError::PeerClosed(reason)) => {
            *reason != CloseReason::Superseded as u8
                && *reason != CloseReason::Expired as u8
                && *reason != CloseReason::Resting as u8
        }
        Some(SessionError::Expired) => false,
        Some(_) => true,
    }
}

impl State {
    /// A connection on a listener: a responder whose public profile is served only on the public entry while the 5
    /// minutes last, behind the key policy and the listener's admission limits.
    pub(crate) fn accept_stream(
        &mut self,
        stream: LinkStream,
        route: RouteMethod,
        public: bool,
        listener: &str,
        address: Option<&str>,
    ) {
        if self.nearby.shut_down {
            return;
        }
        let visible = public && self.nearby.visibility.is_visible(szfriends_core::nearby::visibility::Instant::now());
        let profile = visible.then(|| self.profile_fields());
        let id = self.reserve_session_id();
        let policy = key_policy(self.nearby.policy.clone(), id, visible);
        let mut channel = SecureChannel::responder(ChannelIdentity::new(&self.identity), profile, policy);
        channel.set_listener_hooks(Box::new(Hooks { admission: self.nearby.admission.clone(), connection: id }));
        let evicted =
            self.nearby.admission.lock().unwrap_or_else(|e| e.into_inner()).admit(id, listener, address, unix_now());
        for old in evicted {
            self.close(old, CloseReason::Normal);
        }
        let meta = LinkMeta {
            purpose: Purpose::Incoming,
            dialed_route: route,
            public_entry: visible,
            created_at: unix_now(),
            admitted: true,
            ..LinkMeta::default()
        };
        self.adopt_session_id(id, channel, stream, meta);
    }

    /// A dial's stream arrived (or did not).
    pub(crate) fn dialed(&mut self, dial: u64, stream: Option<LinkStream>) {
        let Some(mut plan) = self.nearby.dials.remove(&dial) else { return };
        crate::service::path_log::try_ends(&dial.to_be_bytes(), if stream.is_some() { "ok" } else { "no-answer" });
        let known = plan.endpoint == super::last_known::ENDPOINT;
        if known && !self.last_known_dialed(&mut plan, stream.as_ref()) {
            self.nearby.dialing.remove(&plan.dial_key);
            self.trace_dial(&plan, Some(dial), if stream.is_some() { "not needed" } else { "no answer" });
            if let Some(stream) = stream {
                drop(stream);
            }
            return;
        }
        let Some(stream) = stream.filter(|_| !self.nearby.shut_down) else {
            self.nearby.dialing.remove(&plan.dial_key);
            if let Some(adapter) = self.nearby.adapters.iter_mut().find(|a| a.method() == plan.method) {
                adapter.dial_failed(&plan.endpoint);
            }
            self.trace_dial(&plan, Some(dial), "no connection");
            self.dial_failed(&plan);
            return;
        };
        let mut channel = SecureChannel::initiator(ChannelIdentity::new(&self.identity), plan.options.clone());
        if plan.options.request_token.is_some() {
            // Answering their Add by ID: the host's word that we hold the ID they asked for, beside our certificate.
            channel.set_local_attestation(self.attestation_for_our_answer());
        }
        let personal = matches!(plan.purpose, Purpose::Friend | Purpose::Request);
        let meta = LinkMeta {
            purpose: plan.purpose,
            dialed_route: plan.route,
            endpoint: Some((plan.method, plan.endpoint.clone())),
            probe: plan.probe && !known,
            dial_key: Some(plan.dial_key.clone()),
            request_token: plan.request_token,
            attempt_key: plan.attempt_key.clone(),
            // Another of our devices, or a lane to one (own_lanes.rs): the name the log knows it by.
            race_name: if matches!(plan.purpose, Purpose::OwnDevice | Purpose::Lane) {
                plan.conversation.clone()
            } else {
                None
            },
            created_at: unix_now(),
            // The session that creates a friendship runs the code exchange: our XX request, or our IK callback.
            creates_friendship: plan.purpose == Purpose::Request
                || (plan.purpose == Purpose::Friend && plan.options.request_token.is_some()),
            ..LinkMeta::default()
        };
        let id = self.reserve_session_id();
        self.lane_dialed(&plan, id);
        if plan.purpose == Purpose::Browse {
            // Browsing ends before message 3 would reveal who we are; what the entry served is kept for when the
            // channel closes (`browsed`).
            let browsed = self.nearby.browsed.clone();
            channel.set_profile_decision(Box::new(move |fields: &Fields| {
                browsed.lock().unwrap_or_else(|e| e.into_inner()).insert(id, fields.clone());
                false
            }));
        }
        if self.adopt_session_id(id, channel, stream, meta).is_none() {
            self.nearby.dialing.remove(&plan.dial_key);
            return;
        }
        if let Some(s) = self.sessions.map.get_mut(&id) {
            s.conversation = if personal { plan.conversation.clone() } else { None };
        }
    }

    /// The handshake completed (initiator) or the initiator's HELLO arrived (responder).
    pub(crate) fn went_live(&mut self, id: u64) {
        let now = unix_now();
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        session.meta.live = true;
        session.meta.live_at = Some(now);
        session.meta.last_frame_at = Some(now);
        if let Some(key) = session.meta.dial_key.take() {
            self.nearby.dialing.remove(&key);
        }
        let route = session.meta.race_route(&session.channel);
        crate::service::path_log::up(id, route);
        self.trace_up(id);
        if self.direct_wifi_refuses(id) {
            return self.close_under_rule(id); // the owner's rule (direct_wifi.rs)
        }
        self.note_phone_dials(id); // whether a phone may be left to dial over Bluetooth (phone_dials.rs)
        let session = self.sessions.map.get(&id).expect("looked up");
        let (initiator, pattern) = (session.channel.is_initiator(), session.channel.pattern());
        let meta = session.meta.clone();
        if initiator && matches!(meta.purpose, Purpose::Friend | Purpose::OwnDevice) {
            let name = session.conversation.as_ref().or(meta.race_name.as_ref());
            if let (Some((method, endpoint)), Some(name)) = (&meta.endpoint, name) {
                self.nearby.racer.note_succeeded(endpoint, *method, name);
            }
        }
        if pattern == Pattern::NN {
            if initiator && meta.purpose == Purpose::Join {
                self.join_leg_live(id);
            } else if initiator {
                self.send_request_by_id(id);
            } else {
                self.close_after(id, szfriends_core::nearby::limits::BY_ID_SESSION_LIFE_SECONDS);
            }
            return;
        }
        if self.lane_went_live(id) {
            let head = self.head_of(id);
            if self.sessions.map.get(&head).is_some_and(|s| s.meta.group_upgrade) {
                self.queue_group_link(head);
            }
            return; // a lane of a group (lanes.rs): never raced, never a conversation of its own
        }
        if self.chain_refuses_live(id) || self.own_device_live(id) {
            return; // a removed device (chain.rs), or another of our devices: sync (own.rs)
        }
        let session = self.sessions.map.get(&id).expect("looked up");
        let remote = session.channel.remote_identity().copied();
        let token = session.channel.presented_token().map(<[u8]>::to_vec);
        let mut conversation = session.conversation.clone();
        if initiator {
            // An XX request must reach the person whose public entry we browsed, not whoever answers there now.
            let person = conversation.as_deref().and_then(|c| self.store.person_with_conversation(c).ok().flatten());
            if meta.purpose == Purpose::Request && person.and_then(|p| p.identity_key) != remote {
                return self.close(id, CloseReason::Normal);
            }
        } else {
            let person = remote.and_then(|k| self.store.person_with_identity_key(&k).ok().flatten());
            conversation = person.as_ref().map(|p| p.conversation_id.clone());
            if let (Some(token), Some(key)) = (&token, &remote) {
                if self.store.answer_may_be_a_second_device(token, key, SECOND_DEVICE_WAIT, now) {
                    crate::log!("session {id}: a second answer to one Add by ID waits until we know whose it is");
                    self.hold_answer(token, now);
                    return self.close(id, CloseReason::Normal);
                }
            }
            if token.is_some() {
                let Some(callback) = self.conversation_for_callback(id) else {
                    return self.close(id, CloseReason::Normal);
                };
                conversation = Some(callback.clone());
                // They call back with our token, so the request reached them.
                self.acknowledge_request_entries(&callback);
                let s = self.sessions.map.get_mut(&id).expect("live");
                s.meta.creates_friendship = true;
                s.meta.token_admitted = person.as_ref().is_none_or(|p| p.relation == Relation::Removed);
            }
            // XX completed on a public entry is a friend request; its session creates the friendship.
            if pattern == Pattern::XX && person.as_ref().is_none_or(|p| p.relation != Relation::Friend) {
                self.sessions.map.get_mut(&id).expect("live").meta.creates_friendship = true;
            }
        }
        let Some(conversation) = conversation else { return }; // a stranger's request: REQUEST says who they are
        if self.key_changed(id, &conversation) {
            return;
        }
        self.attach(id, &conversation);
        self.send_chain_to_friend(id);
        // A responder commits to a code only once the friendship's first step is durable (an XX request after its
        // REQUEST is stored); everyone else starts now.
        if initiator || pattern != Pattern::XX {
            self.run_code_exchange(id);
        }
        if token.is_some() || (initiator && meta.request_token.is_some()) {
            self.refresh_advertisement();
            self.changed();
        }
    }

    /// A known person presenting another static key: never accepted silently; marked for review and closed.
    fn key_changed(&mut self, id: u64, conversation: &str) -> bool {
        let Some(mut person) = self.store.person_with_conversation(conversation).ok().flatten() else { return false };
        let Some(presented) = self.sessions.map.get(&id).and_then(|s| s.channel.remote_static().copied()) else {
            return false;
        };
        // Another of their computers has its own static key in their chain: one that differs is refused, not reviewed.
        if let Some(matches) = self.other_device_static_matches(&person, id) {
            if !matches {
                self.close(id, CloseReason::Normal);
            }
            return !matches;
        }
        match person.static_key {
            None => {
                person.static_key = Some(presented);
                let _ = self.store.save_person(&person);
                false
            }
            Some(known) if known == presented => false,
            Some(_) => {
                // Their identity certified the new key: kept for review, so accept_key_change can make it the one we
                // dial. Without a certificate that names them, only marked: continuing keeps the key we know.
                let certificate =
                    self.sessions.map.get(&id).and_then(|s| s.channel.remote_certificate().map(<[u8]>::to_vec));
                let certified = certificate
                    .and_then(|c| szfriends_identity::identity::identity_key_from_certificate(&c, &presented))
                    .is_some_and(|key| Some(key) == person.identity_key);
                let was_pending = person.key_change_pending;
                if certified {
                    if let Some(device) = &person.identity_key {
                        let _ = self.store.key_used(device, &presented, unix_now());
                    }
                    let _ = self.store.hold_pending_static_key(conversation, &presented);
                } else if !was_pending {
                    person.key_change_pending = true;
                    let _ = self.store.save_person(&person);
                }
                if !was_pending {
                    let _ = self.store.record_event(conversation, szfriends_core::store::requests::event::KEY_CHANGED);
                }
                self.close(id, CloseReason::Normal);
                self.changed();
                true
            }
        }
    }

    pub(crate) fn run_code_exchange(&mut self, id: u64) {
        let Some(session) = self.sessions.map.get(&id) else { return };
        if !session.meta.creates_friendship || session.meta.code_started || session.channel.is_closed() {
            return;
        }
        let Some(conversation) = session.conversation.clone() else { return };
        // A stored code is never replaced: every attempt at steering the codes leaves a request row of its own.
        let person = self.store.person_with_conversation(&conversation).ok().flatten();
        if person.is_none_or(|p| p.comparison_code.is_some()) {
            return;
        }
        let session = self.sessions.map.get_mut(&id).expect("looked up");
        session.meta.code_started = true;
        session.channel.run_code_exchange(monotonic_now());
    }

    pub(crate) fn code_finished(&mut self, id: u64, result: Result<String, SessionError>) {
        let Ok(code) = result else { return };
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        session.meta.comparison_code = Some(code);
        self.store_comparison_code(id);
    }

    pub(crate) fn store_comparison_code(&mut self, id: u64) {
        let Some(session) = self.sessions.map.get(&id) else { return };
        let (Some(code), Some(conversation)) = (session.meta.comparison_code.clone(), session.conversation.clone())
        else {
            return;
        };
        let Some(mut person) = self.store.person_with_conversation(&conversation).ok().flatten() else { return };
        if person.comparison_code.is_none() {
            person.comparison_code = Some(code);
            let _ = self.store.save_person(&person);
            self.changed();
        }
    }

    /// The link now belongs to this conversation: adopt it, or settle the race with the one carrying it.
    pub(crate) fn attach(&mut self, id: u64, conversation: &str) {
        if let Some(s) = self.sessions.map.get_mut(&id) {
            s.conversation = Some(conversation.to_owned());
        }
        if let Some(device) = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied()) {
            self.hand_over_closed(id, &device);
        }
        if let Rival::Same(current) = self.sessions.rival(conversation, id) {
            // Only now that the new one is there: one that was only slow has confirmed meanwhile, and stays.
            if self.sessions.map.get(&current).is_some_and(|s| s.meta.replaceable) && self.unanswered(current) {
                self.trace_race(id, Some(current), "new one wins: the one carrying does not answer");
                self.close(current, CloseReason::Expired);
            }
        }
        let current = match self.sessions.rival(conversation, id) {
            Rival::None => {
                self.trace_race(id, None, "carries the conversation (no other session)");
                return self.adopt(id);
            }
            Rival::OtherDevice => {
                // both stay: this one stands by (ADR 0016)
                let current = self.sessions.live_for(conversation);
                self.trace_race(id, current, "both stay (another of their devices)");
                return self.stand_by(id, conversation);
            }
            Rival::Same(current) => current,
        };
        // Whoever dialed: over iroh the peer may have restarted and left the older ones (repeated.rs).
        match self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied()) {
            Some(device) => self.probe_device(&device, Some(id)),
            None => self.probe_beside(current),
        }
        // Every route at once (both sides set bit 11): nothing is replaced because it ranks lower. The new session
        // joins the group of the one it met as a member, unless the group has a live link on its route already.
        if self.all_routes_with(id, current) {
            return self.beside(id, current);
        }
        // A peer that races (no bit 11): its rules, so both sides keep the same session.
        // The session carrying them went quiet in the middle of a transfer: its route is gone (the peer, which dialed
        // this one, ended it already), so the new one carries from now on whatever its route (ADR 0027 rule 5). The
        // race would keep the dead LAN against a live Bluetooth until the silence closed it.
        let quiet = crate::service::lanes::QUIET;
        if self.head_quiet(current, quiet) && !self.head_quiet(id, quiet) {
            self.trace_race(id, Some(current), "new one wins: the one carrying went quiet mid-transfer");
            self.supersede(current);
            return self.take_over(id, conversation);
        }
        match self.race(id, current) {
            Some(true) => {
                self.trace_race(id, Some(current), "new one wins, the other is superseded");
                self.supersede(current);
                self.take_over(id, conversation);
            }
            // one dial too many from a device with a live session here is refused, so it backs off (repeated.rs)
            Some(false) | None if self.refuse_repeated_dial(id, current) => {}
            Some(false) => {
                self.trace_race(id, Some(current), "new one loses, superseded");
                self.supersede(id);
            }
            // the responder's copy of a double dial waits for the initiator's CLOSE
            None => self.trace_race(id, Some(current), "waits for the initiator's close (double dial)"),
        }
    }

    /// The session race (ADR 0001 § Session race) between a new live link `id` and `current`, the one carrying the
    /// same peer: the better route in the owner's order wins (`session_a_wins`), then the lower initiator key. Friends'
    /// conversations and the sync with our own devices settle it here alike, so a profile moves to a better route
    /// exactly as a friend's files do. `Some(true)`: the new link carries from now on; `Some(false)`: the new link
    /// closes; `None`: one side dialed twice on one class and this side answered both, so only that initiator acts.
    pub(crate) fn race(&self, id: u64, current: u64) -> Option<bool> {
        let own = self.identity.public_key();
        let initiator_key = |state: &State, link: u64| -> (RouteMethod, Vec<u8>) {
            let s = &state.sessions.map[&link];
            let key = if s.channel.is_initiator() { Some(own) } else { s.channel.remote_identity().copied() };
            (s.meta.race_route(&s.channel), key.map(|k| k.to_vec()).unwrap_or_default())
        };
        let (new_route, new_key) = initiator_key(self, id);
        let (old_route, old_key) = initiator_key(self, current);
        // A call- or group-capable IK redial supersedes a Nearby XX introduction on
        // single-link routes. Both endpoints see the same negotiated flags.
        if new_route == old_route {
            let a = &self.sessions.map[&id].channel;
            let b = &self.sessions.map[&current].channel;
            if (a.direct_calls() || a.groups()) && b.pattern() == Pattern::XX { return Some(true); }
            if (b.direct_calls() || b.groups()) && a.pattern() == Pattern::XX { return Some(false); }
        }
        let quic = |link: u64| self.sessions.map[&link].meta.transport == Some("iroh");
        if new_route == old_route
            && matches!(new_route, RouteMethod::Internet | RouteMethod::Relay)
            && quic(id) != quic(current)
        {
            // An app from before keeps a direct data channel for calls. Nothing here may hang on what only this side
            // knows, or each side would close the other one.
            let pair = [id, current];
            if new_route == RouteMethod::Internet
                && !pair.iter().all(|i| self.sessions.map[i].channel.iroh_first())
                && pair.iter().all(|i| self.sessions.map[i].channel.direct_calls())
            {
                return Some(!quic(id));
            }
            // At equal rank online, an iroh path wins over a data channel (ADR 0028 § 2); both ends see the same pair.
            return Some(quic(id));
        }
        if new_route == old_route && new_key == old_key {
            // One side dialed twice on one class: that initiator keeps the one carrying traffic.
            return self.sessions.map[&id].channel.is_initiator().then_some(false);
        }
        Some(session_a_wins(new_route as u8, &new_key, old_route as u8, &old_key))
    }

    fn adopt(&mut self, id: u64) {
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        session.meta.adopted = true;
        let Some(conversation) = session.conversation.clone() else { return };
        self.nearby.failures.remove(&conversation);
        self.nearby.retry_after.remove(&conversation);
        self.nearby.not_reached.remove(&conversation);
        self.form_group(id);
        self.send_profile(id);
        self.store_comparison_code(id);
        // Resume and route migration are one mechanism: unfinished downloads announce their durable offsets.
        self.resume_incoming(id, &conversation);
        self.deliver_pending(id);
        self.changed();
    }

    /// The winner of a race with the same device: it carries the conversation, unless the session it replaced stood by
    /// beside another of the person's devices that carries it (ADR 0016); then it stands by in its place.
    fn take_over(&mut self, id: u64, conversation: &str) {
        match self.sessions.live_for(conversation) {
            Some(other) if other != id => self.stand_by(id, conversation),
            _ => self.adopt(id),
        }
    }

    /// A session with another of the person's devices than the one carrying the conversation (ADR 0016): what that
    /// device offered is answered and received on it, and the lanes that device opens join it, as they join the one
    /// carrying. Without a group here, a phone's lanes beside a Mac's session were refused (token) every 5 s.
    fn stand_by(&mut self, id: u64, conversation: &str) {
        self.form_group(id);
        self.resume_incoming(id, conversation);
        self.deliver_pending(id);
    }

    /// The race's loser closes after what it queued; its transfers stop, durable first.
    fn supersede(&mut self, id: u64) {
        let _ = self.store.flush_progress();
        let Some(session) = self.sessions.map.get_mut(&id) else { return };
        session.meta.superseded = true;
        session.meta.adopted = false;
        session.senders.clear();
        session.receivers.clear();
        session.block_senders.clear();
        let receiving: Vec<String> = session.block_receivers.drain().collect();
        self.store.blocks_session_ended(&receiving);
        self.close(id, CloseReason::Superseded);
    }
}

#[path = "links_end.rs"]
mod ends;

#[path = "links_beside.rs"]
mod beside;
