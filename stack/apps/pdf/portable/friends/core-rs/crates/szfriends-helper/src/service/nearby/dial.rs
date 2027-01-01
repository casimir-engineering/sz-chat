//! Whom to connect to, and how (`SZFriendsNearbyService+Dial.m`; ADR 0004 § Route racing, § Add by ID nearby).
//!
//! One pass over the merger's candidates decides every attempt: IK to friends seen by tag on all their routes,
//! staggered toward the faster ones; a browse-only XX to each public entry nobody has identified; a full XX to deliver
//! a nearby friend request; IK probes at unrecognised devices for a person whose tags we cannot match but who has
//! something waiting; and the NN Add by ID request to every device once a day. Nothing here sends application data; a
//! live session does that.
//!
//! Outbound first (ADR 0015 § 15): a computer that cannot listen also probes for the people whose answer it waits
//! for (a request it sent nearby), since their answer can only arrive over a session it dials itself.

use std::collections::HashSet;

use szfriends_core::nearby::callbacks::{callback_day, window, window_end};
use szfriends_core::nearby::limits::*;
use szfriends_core::nearby::merger::Candidate;
use szfriends_core::nearby::racer::should_start;
use szfriends_core::nearby::{is_better, Method};
use szfriends_core::session::HandshakeOptions;
use szfriends_core::store::{changes, unix_now, OutboxEntry, OutboxEvent, OutboxKind, OutboxState, Person, Relation};
use szfriends_core::wire::{Fields, Pattern, RouteMethod};

use super::phone_dials::Dialed;
use super::{DialPlan, Purpose};

/// Test builds only (SZFRIENDS_TEST_INTERNET_ONLY when the core is compiled; szfriends_online::order says more).
const TEST_INTERNET_ONLY: bool = option_env!("SZFRIENDS_TEST_INTERNET_ONLY").is_some();
/// Test builds only (SZFRIENDS_TEST_BLUETOOTH_ONLY when the core is compiled): own devices and friends only over
/// Bluetooth, and nothing online.
pub(crate) const TEST_BLUETOOTH_ONLY: bool = option_env!("SZFRIENDS_TEST_BLUETOOTH_ONLY").is_some();
use crate::service::sessions::deliverable;
use crate::service::State;

fn dial_key(purpose: Purpose, method: Method, endpoint: &str) -> String {
    format!("{purpose:?}|{}|{endpoint}", method as u8)
}

fn backoff(count: u32) -> f64 {
    (DIAL_BACKOFF_FIRST_SECONDS * 2f64.powi(count.saturating_sub(1).min(10) as i32)).min(DIAL_BACKOFF_MAX_SECONDS)
}

impl State {
    /// IK toward a person on `route`, presenting their Add by ID token until our ACCEPT reaches them.
    pub(crate) fn ik_options(&self, person: &Person, route: RouteMethod) -> HandshakeOptions {
        let mut options = HandshakeOptions::new(Pattern::IK, route);
        options.remote_static = person.static_key;
        options.expected_identity = person.identity_key;
        options.request_token = person.callback_token.map(|t| t.to_vec());
        options
    }

    pub(super) fn plan(
        &self,
        candidate_sighting: &szfriends_core::nearby::Sighting,
        purpose: Purpose,
        options: HandshakeOptions,
    ) -> DialPlan {
        DialPlan {
            method: candidate_sighting.method,
            endpoint: candidate_sighting.endpoint.clone(),
            route: candidate_sighting.route,
            purpose,
            options,
            conversation: None,
            probe: false,
            request_token: None,
            attempt_key: None,
            dial_key: dial_key(purpose, candidate_sighting.method, &candidate_sighting.endpoint),
            lane: None,
        }
    }

    /// A reaction, an edit or a missed call for somebody none of whose devices knows it waits here, and nobody is looked for.
    fn taken(&self, entry: &OutboxEntry, person: &Person) -> bool {
        let known = |root| changes::taken_by_one(self.store.connection(), root);
        entry.kind != OutboxKind::Change || person.identity_key.as_ref().is_some_and(known)
    }

    /// Something waits for this person: an outbox entry they may receive now, or a file asked again of them.
    /// Keep the conservative empty-work check in `rest.rs` aware of these sources.
    pub(crate) fn has_deliverable(&self, person: &Person) -> bool {
        // An open call-capable chat can establish a normal Friends session
        // before the first message. No call information enters discovery.
        // Not while one of the two rests: a chat left open would keep the phone awake, or have it dialed for ever.
        (person.relation == Relation::Friend
            && !person.key_change_pending
            && (self.calls.dialing(&person.conversation_id)
                || person.identity_key.as_ref().is_some_and(|k| self.calls.preparing_conference(k))
                || self.expects_caller(person)
                || !self.rests_with(person) && self.clients.values().any(|c| {
                    c.audience.capabilities.contains("calls.direct")
                        && c.subscriptions.values().any(|s| {
                            s.view == crate::service::views::ViewKind::Conversation
                                && s.conversation_id.as_ref() == Some(&person.conversation_id)
                        })
                })))
            || self
                .store
                .pending_outbox(&person.conversation_id)
                .unwrap_or_default()
                .iter()
                .any(|e| deliverable(e, person) && self.taken(e, person))
            || (person.relation == Relation::Friend && self.has_asked_again(&person.conversation_id))
            || (person.relation == Relation::Friend && self.group_pull_reaches(&person.conversation_id))
            || (person.relation == Relation::Friend && self.shares.waiting_for(&person.conversation_id))
    }

    /// One pass over every candidate and everything waiting.
    pub(crate) fn reconsider(&mut self) {
        if self.nearby.shut_down {
            return;
        }
        self.reach_known();
        if self.nearby.adapters.is_empty() {
            return;
        }
        let mut seen = HashSet::new();
        let candidates: Vec<Candidate> = self.nearby.merger.candidates().to_vec();
        for candidate in candidates {
            // Another device of ours (own.rs), one we removed (removed.rs), a friend's other computer.
            if self.reach_own_device_candidate(&candidate)
                || self.reach_removed_device_candidate(&candidate)
                || self.reach_friend_device_candidate(&candidate)
            {
                continue;
            }
            let mut conversation = candidate.conversation_id.clone();
            if conversation.is_none() {
                if let Some(key) = candidate.identity_key {
                    // Browsed as a stranger, in the list since: the merger learns whose entry it is.
                    let known = self.store.person_with_identity_key(&key).ok().flatten();
                    if let Some(known) = known.filter(|p| !matches!(p.relation, Relation::Blocked | Relation::Removed))
                    {
                        conversation = Some(known.conversation_id.clone());
                        for sighting in &candidate.sightings {
                            let id = Some(known.conversation_id.clone());
                            self.nearby.merger.identify(&sighting.endpoint, sighting.method, key, id);
                        }
                    }
                }
            }
            let Some(conversation) = conversation else {
                if candidate.public && !candidate.identified() {
                    self.browse_candidate(&candidate);
                }
                continue;
            };
            let Some(person) = self.store.person_with_conversation(&conversation).ok().flatten() else { continue };
            seen.insert(conversation);
            self.reach_person(&person, &candidate);
        }
        self.probe_for_people_not_seen(&seen);
        self.offer_requests_by_id();
        self.probe_for_own_devices();
        self.offer_join_nearby();
        #[cfg(feature = "online")]
        self.offer_join_online();
    }

    /// The XX introduction remains usable for chat while the IK friend
    /// session opens. Group events and their ACKs require an IK head.
    /// For calls, an IK lane suffices except on single-link routes.
    fn replace_intro(&self, head: u64, route: RouteMethod) -> bool {
        let Some(s) = self.sessions.map.get(&head) else { return false };
        s.channel.pattern() == Pattern::XX
            && s.channel.initiator_route() == route
            && (s.meta.group_upgrade
                || ((route == RouteMethod::Bluetooth || !self.runs_all_routes(head))
                    && s.conversation.as_deref().is_some_and(|c| self.calls.dialing(c))))
    }

    // Chat follows the adopted session. Calling a profile needs to reach
    // each device independently, including a standby behind another head.
    pub(super) fn live_for_dial(&self, conversation: &str, device: Option<&[u8; 32]>) -> Option<u64> {
        if device.is_some_and(|key| self.calls.dialing_device(conversation, key)) {
            return self.sessions.open_for(conversation).into_iter()
                // One that a call lost carries nothing, whatever it says.
                .find(|&id| self.sessions.map[&id].channel.remote_identity() == device && !self.call_lost_on(id));
        }
        self.sessions.live_for(conversation)
    }

    fn reach_person(&mut self, person: &Person, candidate: &Candidate) {
        let conversation = &person.conversation_id;
        let live = self.live_for_dial(conversation, person.identity_key.as_ref());
        let deliverable = self.has_deliverable(person);
        match person.relation {
            Relation::Blocked | Relation::IncomingRequest => return,
            Relation::OutgoingRequest => {
                if live.is_some() || person.identity_key.is_none() || !deliverable || !self.may_dial(conversation) {
                    return;
                }
                let Some(sighting) = candidate.sightings.iter().find(|s| s.public).cloned() else { return };
                let mut options = HandshakeOptions::new(Pattern::XX, sighting.route);
                // The person whose entry we browsed, or nobody: anyone else is refused before message 3.
                options.expected_identity = person.identity_key;
                let mut plan = self.plan(&sighting, Purpose::Request, options);
                plan.conversation = Some(conversation.clone());
                if self.dial(plan, 0.0) {
                    self.mark_connecting(conversation);
                }
                return;
            }
            Relation::Removed if !deliverable => return,
            Relation::Removed => {}
            // Two who just became friends still talk over the introduction, which carries neither STATUS nor a call. The
            // session of friends takes its place now, before anything runs that would have to move.
            Relation::Friend => {
                if let Some(head) = live {
                    self.prepare_group_link(head);
                }
            }
        }
        if person.static_key.is_none() || person.identity_key.is_none() {
            return self.trace_routes(conversation, "no keys to dial with yet".into());
        }
        if !self.may_dial(conversation) {
            let wait = self.nearby.retry_after.get(conversation).map_or(0.0, |at| at - unix_now());
            let why = match self.nearby.kept_elsewhere.contains_key(conversation) {
                true => "they keep a session with another of our devices",
                false => "backing off after failed or short sessions",
            };
            return self.trace_routes(conversation, format!("not dialing for {wait:.0} s: {why}"));
        }
        let current = live.map_or(RouteMethod::None, |id| self.sessions.map[&id].channel.initiator_route());
        // This candidate is their first device. A session with another of theirs carrying the conversation says
        // nothing about this one's routes: a dial "faster" than it only stands by beside it (ADR 0016), and was
        // dialed again at every sighting. Like their other devices (friend_devices.rs), this one is dialed while none
        // of theirs carries one.
        if let Some(id) = live.filter(|id| self.with_other_device(*id, person.identity_key.as_ref())) {
            return self.trace_routes(conversation, format!("not dialed: session #{id} with another of their devices"));
        }
        let now = unix_now();
        let attempts = self.usable_attempts(candidate, now);
        if attempts.is_empty() && live.is_none() && deliverable {
            // Every route to them is backing off: look again when the first backoff ends. A sooner reconsider would
            // otherwise take the place of the one the failure asked for, and nothing would dial them until the next
            // window (a removed friend's answer to their Add by ID waited out the test's half minute).
            if let Some(end) = self.nearby.racer.next_backoff_end(now) {
                self.schedule_reconsider_after(end - now);
            }
        }
        let mut sighted: Vec<RouteMethod> = Vec::new();
        for sighting in &candidate.sightings {
            if !sighted.contains(&sighting.route) {
                sighted.push(sighting.route);
            }
        }
        let tried: Vec<RouteMethod> = attempts.iter().map(|a| a.sighting.route).collect();
        let mut notes: Vec<String> = sighted
            .iter()
            .filter(|r| !tried.contains(r))
            .map(|r| format!("{r} skipped (backing off, or not usable here)"))
            .collect();
        let mut started = false;
        // Every route at once (bit 11 on both sides): each route with no link of the group opens beside it, as a lane
        // (`lanes.rs`); none is dialed to replace the one carrying. Bluetooth's lane is the planner's (rule 4 says
        // which side dials it).
        let beside = live.filter(|id| self.runs_all_routes(*id));
        for attempt in attempts {
            let route = attempt.sighting.route;
            let replace = live.is_some_and(|id| self.replace_intro(id, route));
            if let Some(head) = beside.filter(|_| !replace) {
                if self.needs_call_lane(head, conversation, route) {
                    if self.open_lane(head, route) {
                        notes.push(format!("{route} direct call lane beside session #{head}"));
                    }
                } else if self.group_has_route(head, route) {
                    notes.push(format!("{route} not dialed (a link of the group runs on it)"));
                } else if route == RouteMethod::Bluetooth {
                    notes.push(format!("{route} left to the route planner's lane"));
                } else if self.open_lane(head, route) {
                    notes.push(format!("{route} lane dialing beside session #{head}"));
                } else {
                    notes.push(format!("{route} lane not dialed now"));
                }
                continue;
            }
            if !replace && !should_start(&attempt, current) {
                notes.push(format!("{route} not dialed (no better than the live {current})"));
                continue;
            }
            let options = self.ik_options(person, route);
            let mut plan = self.plan(&attempt.sighting, Purpose::Friend, options);
            plan.conversation = Some(conversation.clone());
            // A phone dials a Mac over Bluetooth itself, faster (phone_dials.rs): the Mac's own dial waits for it,
            // unless the phone's STATUS said it does not see us or cannot scan (ADR 0027 rule 4): then nobody else
            // would dial, and a transfer whose LAN just died would wait 8 s for nothing.
            let delay = if self.peer_leaves_bluetooth_dial(conversation) {
                attempt.delay
            } else {
                self.bluetooth_dial_delay(attempt.sighting.method, Dialed::Person(person.identity_key), attempt.delay)
            };
            let dialing = self.dial(plan, delay);
            notes.push(match dialing {
                true => format!("{route} dialing in {delay:.1} s"),
                false => format!("{route} already being dialed"),
            });
            started |= dialing;
        }
        let line = super::trace::routes_line(&sighted, current, &notes);
        self.trace_routes(conversation, line);
        if started && live.is_none() && deliverable {
            self.mark_connecting(conversation);
        }
    }

    /// IK at each unrecognised device, once per device and window, for people with something to deliver whose tags
    /// we cannot match. A wrong device cannot decrypt IK's first message and learns nothing.
    fn probe_for_people_not_seen(&mut self, seen: &HashSet<String>) {
        let devices: Vec<Candidate> = self.nearby.merger.unmatched().to_vec();
        if devices.is_empty() {
            return;
        }
        let (now, current) = (unix_now(), window(unix_now()));
        let listening = self.nearby.listening();
        for person in self.store.people_by_latest_interaction().unwrap_or_default() {
            let conversation = person.conversation_id.clone();
            let awaited = !listening && person.relation == Relation::OutgoingRequest && person.request_found_nearby;
            let reachable = matches!(person.relation, Relation::Friend | Relation::Removed) || awaited;
            if !reachable
                || seen.contains(&conversation)
                || person.static_key.is_none()
                || person.identity_key.is_none()
                || self.sessions.live_for(&conversation).is_some()
                || !(awaited || self.has_deliverable(&person))
            {
                continue;
            }
            let mut started = false;
            for device in &devices {
                let Some(sighting) = device.sightings.first().filter(|s| !s.public).cloned() else { continue };
                let key = format!("probe|{conversation}|{}|{current}", sighting.endpoint);
                if self.nearby.attempts.contains_key(&key) {
                    continue;
                }
                self.nearby.attempts.insert(key, window_end(now));
                let options = self.ik_options(&person, sighting.route);
                let mut plan = self.plan(&sighting, Purpose::Friend, options);
                plan.conversation = Some(conversation.clone());
                plan.probe = true;
                started |= self.dial(plan, 0.0);
            }
            if started {
                self.mark_connecting(&conversation);
            }
        }
    }

    /// Who is behind a public entry? A browse-only XX returns their key and profile and stops before revealing us.
    fn browse_candidate(&mut self, candidate: &Candidate) {
        let now = unix_now();
        for sighting in candidate.sightings.iter().filter(|s| s.public) {
            let key = format!("browse|{}", sighting.endpoint);
            if self.nearby.attempts.get(&key).is_some_and(|until| *until > now) {
                continue;
            }
            self.nearby.attempts.insert(key, f64::MAX); // until it answers or fails
            let mut options = HandshakeOptions::new(Pattern::XX, sighting.route);
            options.browse_only = true;
            let plan = self.plan(sighting, Purpose::Browse, options);
            self.dial(plan, 0.0);
        }
    }

    pub(crate) fn browse_failed(&mut self, endpoint: &str) {
        self.nearby.attempts.insert(format!("browse|{endpoint}"), unix_now() + BROWSE_RETRY_SECONDS);
        self.schedule_reconsider_after(BROWSE_RETRY_SECONDS);
    }

    /// A browse returned this person's key and public profile: the merger learns whose entry it is.
    pub(crate) fn browsed_profile(
        &mut self,
        method: Method,
        endpoint: &str,
        key: [u8; 32],
        static_key: Option<[u8; 32]>,
        mut fields: Fields,
    ) {
        if key == self.identity.public_key() {
            return;
        }
        fields.remove(&szfriends_core::wire::tag::DATA); // nothing decodes a stranger's photo, so nothing keeps it
        self.nearby.public_profiles.insert(key, (fields, static_key));
        let person = self.store.person_with_identity_key(&key).ok().flatten();
        if person.as_ref().is_some_and(|p| p.relation == Relation::Blocked) {
            return;
        }
        // A removed person is identified like a stranger, so Nearby offers a new request.
        let conversation = person.filter(|p| p.relation != Relation::Removed).map(|p| p.conversation_id);
        self.nearby.merger.identify(endpoint, method, key, conversation);
        self.schedule_reconsider();
        self.changed();
    }

    /// Each pending Add by ID goes to every device we cannot recognise, hidden or public, once per device per day of
    /// the request, carrying that day's callback secret; every device answers alike.
    fn offer_requests_by_id(&mut self) {
        let now = unix_now();
        let requests = self.store.pending_id_requests(now);
        if requests.is_empty() {
            return;
        }
        let mut devices: Vec<Candidate> = self.nearby.merger.unmatched().to_vec();
        devices.extend(
            self.nearby.merger.candidates().iter().filter(|c| c.conversation_id.is_none() && c.public).cloned(),
        );
        for request in requests {
            let day = callback_day(request.created_at, now);
            let day_end = request.created_at + (day + 1) as f64 * CALLBACK_DAY_SECONDS;
            for device in &devices {
                let Some(sighting) = device.sightings.first().cloned() else { continue };
                let key = format!("byid|{}|{}|{day}", hex::encode(request.request_token), sighting.endpoint);
                if self.nearby.attempts.contains_key(&key) {
                    continue;
                }
                self.nearby.attempts.insert(key.clone(), day_end);
                // NN carries the token inside REQUEST_BY_ID, never in the handshake.
                let options = HandshakeOptions::new(Pattern::NN, sighting.route);
                let mut plan = self.plan(&sighting, Purpose::ById, options);
                plan.request_token = Some(request.request_token);
                plan.attempt_key = Some(key);
                self.dial(plan, 0.0);
            }
        }
    }

    pub(crate) fn by_id_attempt_failed(&mut self, key: &str) {
        self.nearby.attempts.insert(key.to_owned(), unix_now() + BY_ID_RETRY_SECONDS);
        self.schedule_reconsider_after(BY_ID_RETRY_SECONDS);
    }

    /// Stages a dial after `delay`; `false` when one for that purpose and endpoint already runs.
    pub(crate) fn dial(&mut self, plan: DialPlan, delay: f64) -> bool {
        // A test build that measures the Internet's direct route to our own devices and friends dials them, and lanes
        // beside them, on nothing nearby (SZFRIENDS_TEST_INTERNET_ONLY set when the core is compiled; never in a
        // release).
        if TEST_INTERNET_ONLY && matches!(plan.purpose, Purpose::OwnDevice | Purpose::Friend | Purpose::Lane) {
            return false;
        }
        // A test build that measures Bluetooth dials our own devices and friends on nothing else.
        if TEST_BLUETOOTH_ONLY
            && matches!(plan.purpose, Purpose::OwnDevice | Purpose::Friend)
            && plan.method != Method::Bluetooth
        {
            return false;
        }
        if self.nearby.dialing.contains(&plan.dial_key) || !self.nearby.has_adapter(plan.method) {
            return false;
        }
        if matches!(plan.purpose, Purpose::OwnDevice | Purpose::Friend) {
            let device = plan.options.expected_identity;
            if device.is_some_and(|device| self.left_alone(&device, plan.conversation.as_deref())) {
                return false;
            }
        }
        self.nearby.dialing.insert(plan.dial_key.clone());
        self.nearby.staged.push((unix_now() + delay, plan));
        true
    }

    /// Dials whose stagger has passed, asked again first: a faster session may have won meanwhile.
    pub(crate) fn start_staged_dials(&mut self, now: f64) {
        let (due, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.nearby.staged).into_iter().partition(|(at, _)| *at <= now);
        self.nearby.staged = waiting;
        // A Bluetooth lane to another of our devices carries a copy that waits for it: it goes before other Bluetooth
        // dials, which wait while it is due or running (a phone's radio opens one link after another, and three
        // friends' dials once held a copy's lane back past the Mac's 8 s). A Bluetooth dial that only upgrades a
        // friend's live session while nothing waits for it goes only when no other Bluetooth dial runs.
        let copy_lane = |plan: &DialPlan| {
            plan.method == Method::Bluetooth
                && plan.purpose == Purpose::Lane
                && plan.conversation.as_deref().is_some_and(|c| crate::service::routes::own_device(c).is_some())
        };
        let copy_lane_due = due.iter().any(|(_, p)| copy_lane(p)) || self.nearby.dials.values().any(copy_lane);
        let mut bluetooth_running = self.nearby.dials.values().filter(|p| p.method == Method::Bluetooth).count();
        let mut due = due;
        due.sort_by_key(|(_, p)| !copy_lane(p));
        for (_, plan) in due {
            if plan.method == Method::Bluetooth && !copy_lane(&plan) {
                let idle_upgrade = plan.purpose == Purpose::Friend
                    && plan.conversation.as_deref().is_some_and(|c| {
                        self.sessions.live_for(c).is_some()
                            && self
                                .store
                                .person_with_conversation(c)
                                .ok()
                                .flatten()
                                .is_none_or(|p| !self.has_deliverable(&p))
                    });
                let why = if copy_lane_due {
                    Some("held: a Bluetooth lane for a copy with another of our devices goes first")
                } else if idle_upgrade && bluetooth_running > 0 {
                    Some("held: an idle friend's Bluetooth dial waits for the one running")
                } else {
                    None
                };
                if let Some(why) = why {
                    if !self.nearby.held_logged.contains(&plan.dial_key) {
                        self.nearby.held_logged.insert(plan.dial_key.clone());
                        self.trace_dial(&plan, None, why);
                    }
                    self.nearby.staged.push((now + 1.0, plan));
                    continue;
                }
            }
            self.nearby.held_logged.remove(&plan.dial_key);
            if plan.method == Method::Bluetooth {
                bluetooth_running += 1;
            }
            let live = match plan.purpose {
                Purpose::Friend => plan.conversation.as_deref().and_then(|c| {
                    self.live_for_dial(c, plan.options.expected_identity.as_ref())
                }),
                // Another of our devices: the session carrying our sync with it.
                Purpose::OwnDevice => plan.options.expected_identity.and_then(|d| self.own_device_live_link(&d)),
                _ => None,
            };
            // Except when ringing multiple devices, a dial is redundant
            // while another device carries the conversation (reach_person).
            let elsewhere = plan.purpose == Purpose::Friend
                && live.is_some_and(|id| self.with_other_device(id, plan.options.expected_identity.as_ref()));
            // Every route at once: pointless only on a route the group has; otherwise only when no faster.
            let pointless = elsewhere
                || live.filter(|&id| !self.replace_intro(id, plan.route)).is_some_and(|id| match self.runs_all_routes(id) {
                    true => self.group_has_route(id, plan.route),
                    false => !is_better(plan.route, self.sessions.map[&id].channel.initiator_route()),
                });
            // A VPN may have come to keep the LAN off since the dial was planned: this side's network moved, or the
            // peer's STATUS came (usable_attempts).
            let pair = match plan.purpose {
                Purpose::Friend => plan.conversation.clone(),
                Purpose::OwnDevice => plan.options.expected_identity.map(|d| crate::service::routes::own_key(&d)),
                _ => None,
            };
            let lan_blocked = pair.is_some()
                && matches!(plan.route, RouteMethod::Lan | RouteMethod::PeerToPeerWifi)
                && self.lan_blocked_for(pair.as_deref());
            if self.nearby.shut_down || pointless || lan_blocked {
                if lan_blocked {
                    self.trace_dial(&plan, None, "dropped: a VPN keeps this route off the LAN now");
                } else if elsewhere {
                    self.trace_dial(&plan, None, "dropped: a session with another of their devices went live");
                } else if pointless {
                    self.trace_dial(&plan, None, "dropped: a session as good went live meanwhile");
                }
                self.nearby.dialing.remove(&plan.dial_key);
                continue;
            }
            let dial = self.nearby.next_dial_id();
            // Friends protocol 3: which device the dial is for, so the adapter can reach its iroh endpoint.
            let for_calls = match plan.lane {
                Some((head, _)) => self.conversation_of(head).is_some_and(|c| self.calls.dialing(&c)),
                None => plan.purpose == Purpose::Friend
                    && self.clients.values().any(|c| c.audience.capabilities.contains("calls.direct")),
            };
            crate::nearby::quic::expect(&plan.endpoint, plan.options.expected_identity);
            let adapter = self.nearby.adapters.iter_mut().find(|a| a.method() == plan.method);
            let started = adapter.is_some_and(|a| a.dial_for_calls(&plan.endpoint, dial, for_calls));
            if started {
                // Why we dial, in the Mac's helper's words: a lane, a faster route than the live session, or no
                // session (they may not see us). The dial's number shows on the line that says how it ended.
                let why = match live.and_then(|id| self.sessions.map.get(&id)) {
                    _ if plan.lane.is_some() => "opening a lane".to_owned(),
                    Some(s) if self.runs_all_routes(live.unwrap_or(0)) => {
                        format!("opening: beside session #{} on {}", live.unwrap_or(0), s.meta.race_route(&s.channel))
                    }
                    Some(s) => format!(
                        "opening: faster than session #{} on {}",
                        live.unwrap_or(0),
                        s.meta.race_route(&s.channel)
                    ),
                    None => "opening: no session with them, so we dial".to_owned(),
                };
                self.trace_dial(&plan, None, &why);
                crate::service::path_log::try_begins(&dial.to_be_bytes(), plan.route);
                self.nearby.dials.insert(dial, plan);
            } else {
                self.trace_dial(&plan, Some(dial), "could not start (adapter off, or nothing known to open)");
                self.nearby.dialing.remove(&plan.dial_key);
                self.dial_failed(&plan);
            }
        }
    }

    /// Unreachable endpoints are normal (a device that just left); only a person's own attempts back off.
    pub(crate) fn dial_failed(&mut self, plan: &DialPlan) {
        self.lane_dial_failed(plan);
        if let (RouteMethod::Bluetooth, Some(key)) = (plan.route, plan.conversation.as_deref()) {
            self.bluetooth_failed(key, std::time::Instant::now());
        }
        match (&plan.purpose, &plan.attempt_key, &plan.conversation) {
            (Purpose::Browse, _, _) => self.browse_failed(&plan.endpoint),
            (Purpose::Join, Some(key), _) if key.starts_with("joincode|") => self.join_code_unsent(key),
            (_, Some(key), _) => self.by_id_attempt_failed(key),
            (Purpose::Friend, None, Some(conversation)) => {
                if !plan.probe {
                    self.note_failure(conversation, None);
                }
                self.nearby.racer.note_failed(&plan.endpoint, plan.method, conversation, unix_now());
            }
            (Purpose::OwnDevice, None, Some(name)) => {
                self.nearby.racer.note_failed(&plan.endpoint, plan.method, name, unix_now());
            }
            _ => {}
        }
    }

    pub(crate) fn may_dial(&self, conversation: &str) -> bool {
        self.nearby.retry_after.get(conversation).is_none_or(|after| *after <= unix_now())
    }

    /// A failed attempt or an ended session backs the person off; a session that lasted starts afresh.
    pub(crate) fn note_failure(&mut self, conversation: &str, live_at: Option<f64>) {
        let now = unix_now();
        if live_at.is_some_and(|at| now - at >= HEALTHY_SESSION_SECONDS) {
            self.nearby.failures.remove(conversation);
            self.nearby.kept_elsewhere.remove(conversation);
        }
        let count = self.nearby.failures.entry(conversation.to_owned()).or_insert(0);
        *count += 1;
        let delay = backoff(*count);
        self.nearby.retry_after.insert(conversation.to_owned(), now + delay);
        self.schedule_reconsider_after(delay);
        // A nearby dial that failed says nothing yet while the Internet is still tried.
        if live_at.is_none() && !self.tries_online() {
            self.note_not_reached(conversation);
        }
    }

    /// A try to reach this friend failed: from now until a session their line says that they are not connected.
    pub(crate) fn note_not_reached(&mut self, conversation: &str) {
        if self.sessions.live_for(conversation).is_none() && self.nearby.not_reached.insert(conversation.to_owned()) {
            self.changed();
        }
    }

    /// A friend whose helper keeps one session per person (before ADR 0016) let one with another of our devices win
    /// the race: dialing again at once would only be closed again, every few seconds. Wait instead, longer each time
    /// in a row, while the device they kept delivers for ours (ADR 0014); a session that lasted starts afresh.
    /// `noteSessionKeptElsewhereForConversation:` in the Mac helper.
    pub(crate) fn note_session_kept_elsewhere(&mut self, conversation: &str) {
        let count = self.nearby.kept_elsewhere.entry(conversation.to_owned()).or_insert(0);
        *count += 1;
        let delay = backoff(*count);
        self.nearby.retry_after.insert(conversation.to_owned(), unix_now() + delay);
        self.schedule_reconsider_after(delay);
    }

    /// The person's entries say Connecting while a dial is under way, and go back to Queued if none connects.
    fn mark_connecting(&mut self, conversation: &str) {
        let Some(person) = self.store.person_with_conversation(conversation).ok().flatten() else { return };
        let mut queued = self.store.pending_outbox(conversation).unwrap_or_default();
        queued.retain(|entry| entry.state == OutboxState::Queued && deliverable(entry, &person));
        let _ = self.store.apply_outbox_events(queued.iter().map(|e| &e.entry_id), OutboxEvent::RouteAvailable);
        if !queued.is_empty() {
            self.nearby.connecting.insert(conversation.to_owned(), unix_now() + CONNECTING_TIMEOUT_SECONDS);
            self.changed();
        }
    }

    pub(crate) fn connecting_timed_out(&mut self, now: f64) {
        let due: Vec<String> =
            self.nearby.connecting.iter().filter(|(_, at)| **at <= now).map(|(c, _)| c.clone()).collect();
        for conversation in due {
            self.nearby.connecting.remove(&conversation);
            if self.sessions.live_for(&conversation).is_some() {
                continue;
            }
            let mut waiting = self.store.pending_outbox(&conversation).unwrap_or_default();
            waiting.retain(|entry| entry.state == OutboxState::Connecting);
            let _ = self.store.apply_outbox_events(waiting.iter().map(|e| &e.entry_id), OutboxEvent::SessionLost);
            if !waiting.is_empty() {
                self.changed();
            }
        }
    }
}
