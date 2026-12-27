//! Nearby Friends in the service (`service/helper/nearby/`, ADR 0004): discovery, sessions and requests wired
//! together on the service's thread. The adapters ([`crate::nearby`]) find devices and accept connections; the merger
//! and racer (`szfriends-core::nearby`) decide who is who and what to dial; this decides who may connect, what each
//! session is for, and what friend requests, Add by ID and visibility do.
//!
//! | File | Mirrors | What |
//! |---|---|---|
//! | `mod.rs` | `SZFriendsNearbyService.m`, `…DiscoveryCoordinator.m` | adapters, advertising, windows, visibility |
//! | `policy.rs` | `+KeyPolicy.m` | who may open a session to us |
//! | `links.rs` | `+Sessions.m` | accepting, dialing, going live, the session race |
//! | `dial.rs` | `+Dial.m` | whom to connect to and how |
//! | `inbound.rs` | `+Inbound.m` | requests, answers, presence secrets, profiles |
//! | `by_id.rs` | `+RequestByID.m` | Add by ID nearby |
//! | `people.rs` | `SZFriendsIntentRouter+People.m` | the people intents |
//! | `facts.rs` | `+Facts.m` | what Nearby shows |
//! | `join.rs` | `+Join.m`, `+JoinNearby.m` | joining a profile from a new computer |
//! | `own.rs` | `+Sync.m` | finding, reaching and syncing with our own other devices |
//! | `chain.rs` | `+Chain.m` | our chain to friends, theirs kept, a chain before a first request |
//! | `friend_devices.rs` | `+FriendDevices.m` | finding and reaching friends' other computers |
//! | `last_known.rs` | | dialing the addresses a device was last known at |
//! | `removed.rs` | `+Removed.m` | telling a computer we removed that it was removed |
//! | `trace.rs` | | the log of dials, sessions, the race, routes tried and transfers |

mod by_id;
mod chain;
mod dial;
#[cfg(feature = "online")]
mod doubled;
mod facts;
mod friend_devices;
mod inbound;
mod join;
#[cfg(feature = "online")]
mod join_online;
mod known;
mod last_known;
mod links;
mod own;
mod people;
mod phone_dials;
pub mod policy;
mod removed;
mod repeated;
mod trace;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use szfriends_core::nearby::admission::{Admission, Limits};
use szfriends_core::nearby::callbacks::{window, CallbackSlots, TagMatcher};
use szfriends_core::nearby::merger::Merger;
use szfriends_core::nearby::racer::Racer;
use szfriends_core::nearby::visibility::{Instant, Visibility};
use szfriends_core::nearby::{start_adapter_at_launch, AdapterState, Method, Permission, Tag};
use szfriends_core::store::{unix_now, Relation};
use szfriends_core::wire::Fields;

pub use by_id::AnswerAttestation;
pub(crate) use facts::view_route;
pub use links::{LinkMeta, Purpose};
pub(crate) use trace::short;

use super::{Input, State};
use crate::nearby::{Adapter, Event};

/// Requests nobody answers lapse; looked at this often.
const EXPIRE_REQUESTS_EVERY: f64 = 60.0;

/// One planned connection attempt (`SZFriendsDialPlan`).
#[derive(Clone, Debug)]
pub struct DialPlan {
    pub method: Method,
    pub endpoint: String,
    pub route: szfriends_core::wire::RouteMethod,
    pub purpose: Purpose,
    pub options: szfriends_core::session::HandshakeOptions,
    pub conversation: Option<String>,
    pub probe: bool,
    /// NN: the Add by ID request it carries; and its one-shot key.
    pub request_token: Option<[u8; 16]>,
    pub attempt_key: Option<String>,
    pub dial_key: String,
    /// A lane (ADR 0018 § 6): its group's first session, and the provisional id it is reserved under.
    pub lane: Option<(u64, u64)>,
}

/// Everything nearby keeps besides the sessions themselves.
pub struct Nearby {
    pub adapters: Vec<Box<dyn Adapter>>,
    started: HashSet<Method>,
    pub merger: Merger,
    pub racer: Racer,
    pub visibility: Visibility,
    slots: CallbackSlots,
    advertised: Option<(Option<Tag>, Vec<Tag>, bool)>,
    window: i64,
    /// From browse handshakes, by identity key: what a public entry served, and its static key.
    pub public_profiles: HashMap<[u8; 32], (Fields, Option<[u8; 32]>)>,
    /// When a one-shot attempt may be made again ("browse|…", "probe|…", "byid|…"), Unix seconds.
    pub attempts: HashMap<String, f64>,
    pub dialing: HashSet<String>,
    pub retry_after: HashMap<String, f64>,
    pub failures: HashMap<String, u32>,
    /// Friends the last try to reach failed for, and none connected since: their line says so (facts.rs).
    pub not_reached: HashSet<String>,
    /// Friends to reach while there is no way to try (no connection of our own), since when, Unix seconds.
    pub cannot_try: HashMap<String, f64>,
    /// Sessions in a row a friend closed as superseded while keeping one with another of our devices (dial.rs).
    pub kept_elsewhere: HashMap<String, u32>,
    /// By a friend's device: the conversation, and the hash of our device list it closed a session over (chain.rs).
    pub lists_refused: HashMap<[u8; 32], (String, [u8; 32])>,
    /// Friends' devices whose own list begins anew, said once each in the log.
    pub lists_anew: HashSet<[u8; 32]>,
    /// By device key: their dials that lost to, or doubled, a live session with them, and when the last came
    /// (monotonic seconds; repeated.rs).
    pub repeated_dials: HashMap<[u8; 32], (u32, f64)>,
    /// Searches for a direct way that only doubled a relay link (doubled.rs).
    #[cfg(feature = "online")]
    pub doubled: doubled::Doubled,
    /// What the log said lately and the transfers it follows (trace.rs).
    pub trace: trace::Trace,
    pub by_id_senders: HashMap<[u8; 32], f64>,
    /// When REQUEST_BY_ID last went to a device, by token: its callback tags are on the air for hours after.
    pub callback_broadcasts: HashMap<[u8; 16], f64>,
    /// Requests by ID whose second answer was turned away for now, by token: advertised until then (by_id.rs).
    pub held_answers: HashMap<[u8; 16], f64>,
    /// Staggered dials not started yet (due, plan), and dials waiting for their stream.
    pub staged: Vec<(f64, DialPlan)>,
    pub dials: HashMap<u64, DialPlan>,
    last_known: last_known::LastKnown,
    /// Staged dials whose hold behind a more urgent Bluetooth dial the log has said (dial.rs).
    pub held_logged: HashSet<String>,
    next_dial: u64,
    /// Conversations whose entries say Connecting, until when.
    pub connecting: HashMap<String, f64>,
    /// Addresses a code or a request gave us, by device key (known.rs).
    known: HashMap<[u8; 32], known::Known>,
    pub admission: Arc<Mutex<Admission>>,
    pub policy: Arc<Mutex<policy::PolicyView>>,
    /// What public entries served our browse-only handshakes, by session, read once each closes.
    pub browsed: Arc<Mutex<HashMap<u64, Fields>>>,
    states: HashMap<Method, AdapterState>,
    working_since: Option<f64>,
    reconsider_at: Option<f64>,
    expire_at: f64,
    callback_refresh_at: Option<f64>,
    pub shut_down: bool,
}

impl std::fmt::Debug for Nearby {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Nearby").field("adapters", &self.adapters.len()).field("window", &self.window).finish()
    }
}

impl Nearby {
    pub fn new(adapters: Vec<Box<dyn Adapter>>, stored_deadline: Option<f64>) -> Self {
        let states = adapters.iter().map(|a| (a.method(), AdapterState::NotAsked)).collect();
        Self {
            adapters,
            started: HashSet::new(),
            merger: Merger::default(),
            racer: Racer::default(),
            visibility: Visibility::restored(stored_deadline, Instant::now()),
            slots: CallbackSlots::default(),
            advertised: None,
            window: window(unix_now()),
            public_profiles: HashMap::new(),
            attempts: HashMap::new(),
            dialing: HashSet::new(),
            retry_after: HashMap::new(),
            failures: HashMap::new(),
            not_reached: HashSet::new(),
            cannot_try: HashMap::new(),
            kept_elsewhere: HashMap::new(),
            lists_refused: HashMap::new(),
            lists_anew: HashSet::new(),
            repeated_dials: HashMap::new(),
            #[cfg(feature = "online")]
            doubled: HashMap::new(),
            trace: trace::Trace::default(),
            by_id_senders: HashMap::new(),
            callback_broadcasts: HashMap::new(),
            held_answers: HashMap::new(),
            staged: Vec::new(),
            held_logged: HashSet::new(),
            dials: HashMap::new(),
            last_known: last_known::LastKnown::default(),
            next_dial: 0,
            connecting: HashMap::new(),
            known: HashMap::new(),
            admission: Arc::new(Mutex::new(Admission::new(Limits::nearby()))),
            policy: Arc::new(Mutex::new(policy::PolicyView::default())),
            browsed: Arc::new(Mutex::new(HashMap::new())),
            states,
            working_since: None,
            reconsider_at: None,
            expire_at: 0.0,
            callback_refresh_at: None,
            shut_down: false,
        }
    }

    pub fn has_adapter(&self, method: Method) -> bool {
        self.adapters.iter().any(|a| a.method() == method)
    }

    /// What a method shows: unavailable without an adapter (a test home without a test network), else its state.
    pub fn state_of(&self, method: Method) -> AdapterState {
        if !self.has_adapter(method) {
            return AdapterState::Unavailable;
        }
        self.states.get(&method).copied().unwrap_or_default()
    }

    /// Whether this computer accepts nearby connections (`false` where the firewall admits no listener).
    pub fn listening(&self) -> bool {
        self.adapters.iter().all(|a| a.listening())
    }

    pub fn working_since(&self) -> Option<f64> {
        self.working_since
    }

    pub(crate) fn next_dial_id(&mut self) -> u64 {
        self.next_dial += 1;
        self.next_dial
    }
}

// A change of signing identity can leave a Mac profile that already
// activated Nearby with undetermined Bluetooth access. Only hosts opting
// into restoration may let CoreBluetooth ask again for this profile.
// A refusal or restriction always wins over the stored activation.
fn launch_state(method: Method, permission: Permission, asked: bool, resume_bluetooth: bool) -> AdapterState {
    if permission == Permission::Denied {
        return AdapterState::Denied;
    }
    let restore = resume_bluetooth && asked && method == Method::Bluetooth && permission == Permission::NotDetermined;
    if restore || start_adapter_at_launch(permission, asked) {
        AdapterState::Starting
    } else {
        AdapterState::NotAsked
    }
}

impl State {
    /// After the store opened: the adapters the person allowed at launch, the first advertisement.
    pub fn start_nearby(&mut self) {
        self.rebuild_matcher();
        self.refresh_advertisement();
        let asked = self.store.nearby_permissions_requested();
        let resume_bluetooth = cfg!(all(target_os = "macos", feature = "resume-macos-bluetooth"))
            && std::env::var_os(crate::state::ENV_STATE_DIR).is_none();
        for index in 0..self.nearby.adapters.len() {
            let adapter = &self.nearby.adapters[index];
            let method = adapter.method();
            let state = launch_state(method, adapter.permission(), asked, resume_bluetooth);
            if state == AdapterState::Starting {
                self.start_adapter(index);
            } else {
                // No radio callback is coming for an adapter we never started.
                self.nearby.states.insert(method, state);
            }
        }
        self.schedule_reconsider();
    }

    fn start_adapter(&mut self, index: usize) {
        let adapter = &mut self.nearby.adapters[index];
        let method = adapter.method();
        if !self.nearby.started.insert(method) {
            return;
        }
        if let Some((tag, slots, public)) = &self.nearby.advertised {
            adapter.advertise(*tag, slots, *public);
        }
        adapter.start();
    }

    /// A wake looks on this network too, also for someone who never opened Nearby: the host can be slow or out of reach
    /// while both devices share a Wi-Fi. Only on Android, where this asks for nothing.
    pub(crate) fn find_caller_on_network(&mut self) {
        if !cfg!(target_os = "android") || self.nearby.shut_down || self.nearby.started.contains(&Method::Network) {
            return;
        }
        if let Some(index) = self.nearby.adapters.iter().position(|a| a.method() == Method::Network) {
            self.start_adapter(index);
            self.schedule_reconsider();
        }
    }

    /// The person opened Friends, or tapped Allow or Try Again: recorded, so the next launch starts Nearby without
    /// waiting; every adapter starts, and one already started that is not asked yet, refused or unavailable starts
    /// again, which is when the system may ask again (Android, until the person refuses for good).
    pub fn activate_nearby(&mut self) {
        if !self.store.nearby_permissions_requested() {
            let _ = self.store.set_nearby_permissions_requested();
        }
        self.refresh_advertisement();
        for index in 0..self.nearby.adapters.len() {
            let method = self.nearby.adapters[index].method();
            let stuck = matches!(
                self.nearby.adapters[index].state(),
                AdapterState::NotAsked | AdapterState::Denied | AdapterState::Unavailable
            );
            if stuck && self.nearby.started.remove(&method) {
                self.nearby.adapters[index].stop();
            }
            self.start_adapter(index);
        }
        // A second app on a nearby computer can add its own GATT service
        // without changing the advertised UUIDs. Explicit activation must
        // re-read it. Ordinary scan refreshes still reuse the presence cache.
        // On LAN the default reread refreshes the firewall and the browser.
        self.nearby.adapters.iter_mut().for_each(|adapter| adapter.reread());
        self.schedule_reconsider();
        self.changed();
    }

    /// Exit or handover: nothing more is advertised, dialed or accepted.
    pub fn stop_nearby(&mut self) {
        self.nearby.shut_down = true;
        self.mobile_data_stop();
        for adapter in &mut self.nearby.adapters {
            adapter.stop();
        }
        self.nearby.started.clear();
        self.nearby.merger.clear();
    }

    /// Sleep is near: what was seen before lingers through its grace; after wake everything is looked for again.
    pub fn restart_nearby_after_wake(&mut self) {
        let _ = self.nearby.visibility.is_visible(Instant::now());
        if self.nearby.visibility.deadline().is_none() {
            let _ = self.store.set_visibility_deadline(None);
        }
        self.rebuild_matcher();
        self.refresh_advertisement();
        let started: Vec<usize> = (0..self.nearby.adapters.len())
            .filter(|i| self.nearby.started.contains(&self.nearby.adapters[*i].method()))
            .collect();
        for index in started {
            let adapter = &mut self.nearby.adapters[index];
            adapter.stop();
            adapter.start();
        }
        self.schedule_reconsider();
        self.changed();
    }

    /// The network moved under a phone (its platform status said so; phones get no network events): the LAN's
    /// discovery starts again on the new network and what it saw on the old one is lost. Bluetooth does not ride
    /// the network and keeps its links.
    pub fn restart_lan_after_network_move(&mut self) {
        let started = self.nearby.started.contains(&Method::Network);
        for adapter in self.nearby.adapters.iter_mut().filter(|a| started && a.method() == Method::Network) {
            adapter.stop();
            adapter.start();
        }
        self.schedule_reconsider();
        self.changed();
    }

    /// One adapter event, on the service's thread.
    pub fn nearby_event(&mut self, event: Event) {
        if self.nearby.shut_down {
            return;
        }
        match event {
            Event::State(method, state) => {
                if self.nearby.states.insert(method, state) != Some(state) {
                    crate::log!("nearby: {method:?} adapter {state:?}");
                }
                let working = self.nearby.states.values().any(|s| *s == AdapterState::Working);
                if working && self.nearby.working_since.is_none() {
                    self.nearby.working_since = Some(unix_now());
                } else if !working {
                    self.nearby.working_since = None;
                }
                self.changed();
            }
            Event::Browse(browse) => {
                let mut produced = Vec::new();
                for adapter in self.nearby.adapters.iter_mut().filter(|a| a.method() == Method::Network) {
                    produced.extend(adapter.browse_event(browse.clone()));
                }
                for event in produced {
                    self.nearby_event(event);
                }
            }
            Event::Radio(report) => {
                let adapter = self.nearby.adapters.iter_mut().find(|a| a.method() == Method::Bluetooth);
                let produced = adapter.map(|a| a.radio_event(report)).unwrap_or_default();
                for event in produced {
                    self.nearby_event(event);
                }
            }
            Event::Sighted(sighting) => {
                // A device seen again as it was (Bluetooth repeats an advertisement several times a second) changes
                // nothing anyone decides or shows: only a new or different sighting is looked at again.
                let before = self.nearby.merger.generation();
                self.nearby.merger.add_sighting(sighting);
                if self.nearby.merger.generation() != before {
                    self.candidates_changed();
                }
            }
            Event::Lost(method, endpoint) => {
                self.nearby.merger.remove_endpoint(&endpoint, method, unix_now());
                self.candidates_changed();
            }
            Event::Accepted { stream, route, public, listener, address } => {
                self.accept_stream(stream, route, public, &listener, address.as_deref());
            }
            Event::Dialed { dial, stream } => self.dialed(dial, stream),
        }
    }

    fn candidates_changed(&mut self) {
        self.schedule_reconsider();
        self.changed();
    }

    /// Tags we recognise: friends' presence secrets and Add by ID requesters' callback secrets; never removed or
    /// blocked people. Rebuilt every window and every change to those secrets.
    pub fn rebuild_matcher(&mut self) {
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        let mut secrets: Vec<(String, Vec<u8>)> = Vec::new();
        for person in people.iter().filter(|p| !matches!(p.relation, Relation::Blocked | Relation::Removed)) {
            if let Some(secret) = person.presence_secret.filter(|_| person.relation == Relation::Friend) {
                secrets.push((person.conversation_id.clone(), secret.to_vec()));
            }
            if let Some(secret) = person.callback_secret {
                secrets.push((person.conversation_id.clone(), secret.to_vec()));
            }
        }
        // Our other devices, as "dev-<key>" (own.rs); friends' other computers; computers we removed.
        secrets.extend(self.own_device_tag_secrets_rereading());
        secrets.extend(self.friend_device_tag_secrets());
        secrets.extend(self.removed_device_tag_secrets());
        let pairs = secrets.iter().map(|(c, s)| (c.as_str(), s.as_slice()));
        self.nearby.merger.set_matcher(TagMatcher::new(pairs, unix_now()));
        self.refresh_policy();
        self.schedule_reconsider();
        self.changed();
    }

    /// The key policy's view of the store, kept current: who may open a session to us.
    pub fn refresh_policy(&mut self) {
        let mut fresh = policy::PolicyView::read(&self.store, self.identity.public_key());
        fresh.own_devices = self.devices.engine.other_device_keys(&self.store).into_iter().collect();
        fresh.own_removed = self.own_removed_devices().into_iter().collect();
        for (device, root) in self.friend_device_keys() {
            // A friend's other computer is that friend to the policy.
            if let Some(person) = fresh.people.get(&root).cloned() {
                fresh.people.insert(device, person);
            }
        }
        let mut view = self.nearby.policy.lock().unwrap_or_else(|e| e.into_inner());
        fresh.strangers = std::mem::take(&mut view.strangers);
        fresh.make_room = view.make_room;
        fresh.closed = self.nearby.shut_down;
        *view = fresh;
    }

    /// Our tag for this window, the callback slots and the public entry, to every adapter.
    pub fn refresh_advertisement(&mut self) {
        if self.nearby.shut_down {
            return;
        }
        let now = unix_now();
        let tag =
            self.store.own_presence_secret().map(|secret| szfriends_core::crypto::presence::tag(&secret, window(now)));
        // One of several devices of this profile, not the first: friends find it by a tag of its own (own.rs).
        let tag = self.own_friend_presence_tag(now).or(tag);
        let pending = self.advertised_callbacks(now);
        // Our other devices find this one by a tag only they can match; it takes the first callback slot.
        let mut callbacks: Vec<Tag> = self.own_device_tag(now).into_iter().collect();
        callbacks.extend(szfriends_core::nearby::callbacks::tags_to_advertise(&pending, now));
        let held = self.nearby.held_answers.values().copied().filter(|until| *until > now);
        let next = szfriends_core::nearby::callbacks::next_change(&pending, now);
        self.nearby.callback_refresh_at = held.chain(next).min_by(f64::total_cmp);
        let rotation = tag.map_or_else(|| window(now).to_be_bytes().to_vec(), |t| t.to_vec());
        let slots = self.nearby.slots.slots(&callbacks, &rotation);
        let public = self.nearby.visibility.is_visible(Instant::now()) && self.nearby.listening();
        let advertisement = (tag, slots, public);
        if self.nearby.advertised.as_ref() == Some(&advertisement) {
            return;
        }
        for adapter in &mut self.nearby.adapters {
            adapter.advertise(advertisement.0, &advertisement.1, advertisement.2);
        }
        self.nearby.advertised = Some(advertisement);
    }

    /// start_visibility: the deadline, never extended, stored and advertised at once.
    pub fn start_visibility(&mut self) -> f64 {
        let deadline = self.nearby.visibility.start(Instant::now());
        let _ = self.store.set_visibility_deadline(Some(deadline));
        self.refresh_advertisement();
        self.changed();
        self.store.visibility_deadline().unwrap_or(deadline)
    }

    pub fn stop_visibility(&mut self) {
        self.nearby.visibility.stop();
        let _ = self.store.set_visibility_deadline(None);
        self.refresh_advertisement();
        self.changed();
    }

    /// Relations, secrets or Add by ID requests changed: tags, advertisement, sessions, dials and whom online may
    /// reach follow.
    pub fn people_changed(&mut self) {
        #[cfg(feature = "online")]
        crate::service::mailbox::address::forget_left(&self.store);
        self.rebuild_matcher();
        self.refresh_advertisement();
        self.close_links_people_left();
        let conversations: Vec<String> = self.sessions.adopted_conversations();
        for conversation in conversations {
            self.deliver_to(&conversation);
        }
        self.schedule_reconsider();
        self.reach_online();
        self.changed();
    }

    /// Asks for one pass over every candidate soon (coalesced).
    pub fn schedule_reconsider(&mut self) {
        self.schedule_reconsider_after(0.0);
    }

    pub fn schedule_reconsider_after(&mut self, delay: f64) {
        let at = unix_now() + delay.max(0.0);
        self.nearby.reconsider_at = Some(self.nearby.reconsider_at.map_or(at, |due| due.min(at)));
    }
}

/// How the service's input wraps adapter events.
pub(crate) fn sink(input: std::sync::mpsc::Sender<Input>) -> Arc<crate::nearby::Sink> {
    let input = Mutex::new(input);
    Arc::new(Box::new(move |event: Event| {
        let _ = input.lock().unwrap_or_else(|e| e.into_inner()).send(Input::Nearby(event));
    }))
}

#[path = "tick.rs"]
mod tick;

#[test]
fn bluetooth_launch_respects_nearby_activation_and_os_authorization() {
    use AdapterState::{Denied, NotAsked, Starting};
    for resume in [false, true] {
        for asked in [false, true] {
            let launch = |method, permission| launch_state(method, permission, asked, resume);
            assert_eq!(launch(Method::Bluetooth, Permission::Denied), Denied);
            assert_eq!(launch(Method::Bluetooth, Permission::Allowed), Starting);
            assert_eq!(
                launch(Method::Bluetooth, Permission::NotDetermined),
                if asked && resume { Starting } else { NotAsked }
            );
            assert_eq!(launch(Method::Network, Permission::NotDetermined), NotAsked);
            assert_eq!(launch(Method::Network, Permission::Unknown), if asked { Starting } else { NotAsked });
        }
    }
}
