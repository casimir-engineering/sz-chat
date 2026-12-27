//! Friends reached over the Internet (`SZFriendsNearbyService+Online.m`): the service gives `szfriends-online` the
//! friends and our other devices it may reach and the routes outside it, asks it for a session with every one who
//! has something waiting, and makes each stream it opens a session exactly like a nearby one: IK initiator on the
//! side that offered, the friends-only responder on the other. The session race keeps the best route in the owner's
//! order (direct on the same network, peer to peer, Bluetooth, the relay): online is asked to reach a friend only
//! while the session carrying them ranks after a direct Internet connection, and the driver ends its attempt once a
//! better route carries them.
//!
//! What starts it: a person's own home checks in with the bundled signed list over `wss://`, as the Mac helper does. A
//! test home (`$SZFRIENDS_STATE_DIR`) never does: it goes online only when `$SZFRIENDS_TEST_HOST_LIST` and
//! `$SZFRIENDS_TEST_HOST_KEYS` name a signed list of loopback hosts, as the Mac helper's tests give theirs, with
//! `$SZFRIENDS_TEST_HOST_CA` naming the CA a `wss://` test host's certificate chains to, or, in a `netsim` test build
//! with `$SZFRIENDS_TEST_REAL_HOST=1`, with the bundled list's real host for a device check over the Internet.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use szfriends_core::identity::Identity;
use szfriends_core::nearby::is_better;
use szfriends_core::session::{ChannelIdentity, HandshakeOptions, SecureChannel};
use szfriends_core::store::{devices, unix_now, IdRequest, Relation, Store};
use szfriends_core::wire::{Pattern, RouteMethod};
use szfriends_online::byid::{IdEvent, OPENS_PER_HOUR, OPEN_WINDOW_SECONDS};
use szfriends_online::driver::{Friends, OnlineFriend, ATTEMPT_LIMIT};
use szfriends_online::host::list::{bundled, pinned_keys, HostList};
use szfriends_online::order::EndReason;
use szfriends_online::{Online, OnlineConfig, OnlineEvent};

#[path = "online_attestation.rs"]
mod attestation;
#[path = "online_cache.rs"]
mod cache;
#[path = "online_people.rs"]
mod people;
#[path = "online_release.rs"]
mod release;
use people::{friends, in_review, membership, Person};

use super::devices::REMOVED_BY_HOST;
use super::nearby::{LinkMeta, Purpose};
use super::{Input, State};
use crate::log;
use crate::nearby::stream::LinkStream;
use crate::state::ENV_STATE_DIR;

pub const ENV_TEST_HOST_LIST: &str = "SZFRIENDS_TEST_HOST_LIST";
pub const ENV_TEST_HOST_KEYS: &str = "SZFRIENDS_TEST_HOST_KEYS";
pub const ENV_TEST_HOST_CA: &str = "SZFRIENDS_TEST_HOST_CA";
/// `1`: a test home checks in with the bundled list's real Friends host, as a person's own home does, for device checks
/// over the Internet against a phone. Test builds (`netsim`) only; it registers the test identity with that host.
pub const ENV_TEST_REAL_HOST: &str = "SZFRIENDS_TEST_REAL_HOST";
/// Tests: while this file exists in the state directory, no direct candidate is sent or applied.
pub const BLOCK_DIRECT_FILE: &str = "online-block-direct";

/// What the online thread may ask about friends, kept up to date by the service's thread.
#[derive(Debug, Default)]
pub struct Directory {
    friends: HashMap<[u8; 32], OnlineFriend>,
    /// Friends whose changed key waits for review.
    in_review: HashSet<[u8; 32]>,
    routes: HashMap<[u8; 32], RouteMethod>,
    own_secret: Option<[u8; 32]>,
    membership: Option<Person>,
    /// The ID from before joining a profile is still to be released (`devices::PRE_JOIN_RELEASE`).
    pub(super) release_owed: bool,
}

#[derive(Debug)]
struct Shared(Arc<Mutex<Directory>>, Arc<Mutex<super::nearby::policy::PolicyView>>);

impl Friends for Shared {
    fn friend(&self, key: &[u8; 32]) -> Option<OnlineFriend> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).friends.get(key).cloned()
    }

    fn in_review(&self, key: &[u8; 32]) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).in_review.contains(key)
    }

    fn nearby_route(&self, key: &[u8; 32]) -> RouteMethod {
        let directory = self.0.lock().unwrap_or_else(|e| e.into_inner());
        directory.routes.get(key).copied().unwrap_or(RouteMethod::None)
    }

    fn own_presence_secret(&self) -> Option<[u8; 32]> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).own_secret
    }

    fn answering(&self, key: &[u8; 32], token: &[u8]) -> Option<OnlineFriend> {
        let admitted = self.1.lock().unwrap_or_else(|e| e.into_inner()).admits(token, key, false, unix_now());
        admitted.then(|| OnlineFriend {
            identity_key: *key,
            static_key: [0; 32],
            presence_secret: None,
            request_token: <[u8; 16]>::try_from(token).ok(),
            root_key: None,
        })
    }
}

#[derive(Debug)]
pub struct OnlineRoutes {
    pub(super) online: Online,
    pub(super) directory: Arc<Mutex<Directory>>,
    available: bool,
    /// The host's last word whether this app is too old for it.
    pub(super) update_required: bool,
    id_requests: IdRetries,
    /// The web origin download links name (the signed list's `links`, else the main host's own).
    link_origin: Option<String>,
    /// Where receive_link opens a link as a guest: the first rendezvous host of the list.
    guest: Option<super::link_open::GuestHost>,
    /// The signed list as the host connection has it now: Add by ID answers' attestations are checked against it.
    pub(crate) list: HostList,
}

const HAS_ID: &str = "SELECT friends_id IS NOT NULL FROM profile WHERE id = 1";

impl OnlineRoutes {
    /// Online: the bundled list in a person's own home; in a test home, only a test list of loopback hosts.
    pub fn from_environment(
        identity: &Identity,
        store: &mut Store,
        input: Sender<Input>,
        links: Box<dyn szfriends_online::links::LinkFiles>,
        policy: Arc<Mutex<super::nearby::policy::PolicyView>>,
    ) -> Option<Self> {
        // A test build that measures Bluetooth alone never checks in, so no Internet or relay route forms.
        if option_env!("SZFRIENDS_TEST_BLUETOOTH_ONLY").is_some() {
            log!("online: off in this Bluetooth-only test build");
            return None;
        }
        let test_home = std::env::var_os(ENV_STATE_DIR).is_some();
        let real_host = cfg!(feature = "netsim") && std::env::var_os(ENV_TEST_REAL_HOST).is_some_and(|v| v == "1");
        let test_host = test_home && !real_host;
        // A computer another of the person's computers removed never checks in again (the host would refuse it).
        let by_host = szfriends_core::store::sync_log::state(store.connection(), REMOVED_BY_HOST);
        if devices::is_revoked_device(store.connection(), &identity.public_key()).unwrap_or(false)
            || by_host.is_ok_and(|v| v == rusqlite::types::Value::Integer(1))
        {
            return None;
        }
        let (list, pinned, host_roots) = if test_host {
            let list = std::fs::read(std::env::var_os(ENV_TEST_HOST_LIST)?).ok()?;
            let (pinned, _) = pinned_keys(&std::fs::read(std::env::var_os(ENV_TEST_HOST_KEYS)?).ok()?)?;
            let Some(list) = HostList::from_signed(&list, &pinned).filter(HostList::is_loopback_only) else {
                log!("online: the test host list does not verify or names a host that is not loopback");
                return None;
            };
            let roots = std::env::var_os(ENV_TEST_HOST_CA).and_then(|path| std::fs::read(path).ok());
            (list, pinned, roots)
        } else {
            let (list, keys) = bundled();
            let (pinned, _) = pinned_keys(keys)?;
            (HostList::from_signed(list, &pinned)?, pinned, None)
        };
        let list = cache::load(store.state_dir(), &pinned, list, test_host);
        let directory = Arc::new(Mutex::new(Directory {
            in_review: in_review(store),
            friends: friends(store),
            routes: HashMap::new(),
            own_secret: store.ensure_own_presence_secret().ok(),
            membership: membership(store, &identity.public_key()),
            release_owed: super::devices::release_owed(store.connection()),
        }));
        let owed = directory.clone();
        let person = directory.clone();
        let block = store.state_dir().join(BLOCK_DIRECT_FILE);
        let words = szfriends_identity::friends_id::WordList::bundled();
        let link_origin = list.link_origin();
        let host_list = list.clone();
        let guest =
            list.entries.iter().find(|e| e.rendezvous && !e.urls.is_empty()).map(|entry| super::link_open::GuestHost {
                url: entry.urls[0].clone(),
                stun: entry.turn_uris.iter().filter(|u| u.starts_with("stun:")).cloned().collect(),
                roots: host_roots.clone(),
                loopback: test_host,
            });
        // The ID this profile shows is the one asked for first; a collision draws another. A new profile's is drawn
        // here, before anything asked to show it: the host was else asked for one while the profile showed another.
        if !store.connection().query_row(HAS_ID, [], |r| r.get(0)).unwrap_or(false) {
            super::facts::draw_friends_id(store);
        }
        let shown: Option<String> = store
            .connection()
            .query_row("SELECT friends_id FROM profile WHERE id = 1", [], |r| r.get(0))
            .ok()
            .flatten();
        szfriends_online::transport::set_log(|line| crate::log!("{line}"));
        let config = OnlineConfig {
            identity: Arc::new(Identity::from_secret_item(&identity.secret_item()).ok()?),
            app_version: crate::stamp::own().version,
            list,
            pinned,
            loopback_only: test_host,
            direct_blocked: test_home
                .then(|| -> szfriends_online::driver::DirectBlocked { Arc::new(move || block.exists()) }),
            friends: Box::new(Shared(directory.clone(), policy)),
            id_provider: Box::new(move |collisions| {
                if let Some(shown) = shown.clone().filter(|_| collisions == 0) {
                    return shown;
                }
                let count = szfriends_identity::friends_id::word_count_for_new_id(2, u64::from(collisions));
                words.map_or_else(String::new, |w| w.random_id(count, szfriends_identity::friends_id::system_uniform))
            }),
            technique_log: Some(store.state_dir().join("online-techniques.json")),
            links: Some(links),
            host_roots,
            membership: Some(Arc::new(move || person.lock().unwrap_or_else(|e| e.into_inner()).membership.clone())),
            release_owed: Some(Arc::new(move || owed.lock().unwrap_or_else(|e| e.into_inner()).release_owed)),
            quic: szfriends_online::QuicSide {
                enabled: crate::nearby::quic::enabled(test_home),
                // A test home plays a phone with SZFRIENDS_TEST_QUIC_PHONE=1 (the QUIC client toward a computer).
                phone: cfg!(any(target_os = "android", target_os = "ios"))
                    || (test_home && std::env::var_os("SZFRIENDS_TEST_QUIC_PHONE").is_some_and(|v| v == "1")),
            },
        };
        // Friends protocol 3's relay, as the signed list names it (none: iroh still takes direct paths).
        crate::nearby::quic::set_relays(&host_list.iroh_relays());
        let (online, events) = Online::start(config);
        std::thread::Builder::new()
            .name("szfriends-online-events".into())
            .spawn(move || {
                for event in events {
                    if input.send(Input::Online(event)).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        log!("online: checking in with {}", if test_host { "the test host" } else { "the Friends host" });
        Some(Self {
            online,
            directory,
            available: false,
            update_required: false,
            id_requests: IdRetries::default(),
            link_origin,
            guest,
            list: host_list,
        })
    }

    /// The friends and our other devices, the routes outside online, and every one with something waiting.
    pub fn refresh(
        &mut self,
        store: &Store,
        own_devices: Vec<OnlineFriend>,
        routes: HashMap<[u8; 32], RouteMethod>,
        wanted: &[[u8; 32]],
    ) {
        {
            let mut directory = self.directory.lock().unwrap_or_else(|e| e.into_inner());
            directory.friends = friends(store);
            directory.in_review = in_review(store);
            directory.friends.extend(own_devices.into_iter().map(|d| (d.identity_key, d)));
            directory.routes = routes;
            // A computer that joined a profile seals its records under the profile's secret from then on.
            directory.own_secret = store.own_presence_secret().or(directory.own_secret);
        }
        self.online.nearby_routes_changed();
        if self.available {
            for key in wanted {
                self.online.reach(*key);
            }
        }
    }

    pub fn network_changed(&self) {
        self.online.network_changed();
    }

    /// The profile's chain as the store holds it now: a change checks in again for the person.
    fn set_membership(&self, store: &Store, me: &[u8; 32]) {
        let now = membership(store, me);
        let mut directory = self.directory.lock().unwrap_or_else(|e| e.into_inner());
        // Before a new check-in asks: a computer that just joined releases its own ID first.
        directory.release_owed = super::devices::release_owed(store.connection());
        if directory.membership != now {
            directory.membership = now;
            drop(directory);
            self.online.membership_changed();
        }
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    /// What a probe that begins now calls with whether the host answered.
    pub(super) fn host_probed(&self) -> impl FnOnce(bool) + Send + 'static {
        self.online.host_probed()
    }

    /// Whether the host takes no more connections from here for now.
    pub(super) fn host_refuses(&self) -> bool {
        self.online.host_refuses()
    }

    /// Whether the host's connection is still there is asked now.
    pub(super) fn check_host(&self) {
        self.online.check_host();
    }

    /// What the reachability probes check: the first host's first address, and the iroh relay.
    pub(super) fn probe_targets(&self) -> super::probe::Targets {
        let host = self.list.entries.first().and_then(|e| e.urls.first()).map(String::as_str);
        super::probe::Targets::from_urls(host, self.list.iroh_relay())
    }

    pub fn link_origin(&self) -> Option<String> {
        self.link_origin.clone()
    }

    pub fn guest_host(&self) -> Option<super::link_open::GuestHost> {
        self.guest.clone()
    }

    /// Every live link (and every tombstone) to the host again.
    pub fn register_links(&self) {
        self.online.links(|links, host| links.register_all(host));
    }

    /// A revoked link: its tombstone, then its binding let go.
    pub fn end_link(&self, link_id: [u8; 16], tombstones: Vec<szfriends_online::links::Tombstone>) {
        self.online.links(move |_, host| {
            host.send_link_tombstones(&tombstones);
            host.unregister_link(&link_id);
        });
    }

    pub fn join_request(&self, friends_id: &str, message: Vec<u8>) {
        self.online.join_request(friends_id, message);
    }

    pub fn join_code(&self, pipe: u64, friends_id: &str) {
        self.online.join_code(pipe, friends_id);
    }

    pub fn join_send(&self, pipe: u64, messages: Vec<Vec<u8>>) {
        self.online.join_send(pipe, messages);
    }

    pub fn join_close(&self, pipe: u64, linger: f64) {
        self.online.join_close(pipe, linger);
    }

    /// This device's NAT on the current network for STATUS (ADR 0027 § 1, tags 7 and 8): the class and port step
    /// when the host's STUN servers measured them, and the server-reflexive IPv4 address.
    pub fn nat(&self) -> (Option<szfriends_core::wire::status::Nat>, Option<[u8; 4]>) {
        let facts = self.online.nat();
        let nat = (facts.class != szfriends_online::nat::classifier::NatClass::Unknown)
            .then(|| szfriends_core::wire::status::Nat { class: facts.class as u8, step: facts.step });
        (nat, facts.public4.map(|a| a.octets()))
    }

    /// Whether this device holds an approval, so answers a new computer's code through the host.
    pub fn set_holds_approval(&self, holds: bool) {
        self.online.holds_approval.store(holds, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn send_tombstones(&self, tombstones: Vec<szfriends_online::links::Tombstone>) {
        self.online.links(move |_, host| host.send_link_tombstones(&tombstones));
    }
}

/// The online responder's admission: IK from exactly the friend (or other device of ours) the signalling named, and
/// nobody else, so a stream set up for one friend never carries another's session.
fn signalled_only(friend: [u8; 32]) -> impl Fn(Option<&[u8; 32]>, Pattern, Option<&[u8]>) -> bool + Send + 'static {
    move |key, pattern, _token| pattern == Pattern::IK && key == Some(&friend)
}

#[derive(Debug)]
enum IdProgress {
    Waiting { until: Instant, misses: usize },
    InFlight { number: u64, misses: usize },
    Received,
}

/// Store entries outlive a host connection. Keep a single exchange per
/// pending token and leave the existing driver and host budgets in force.
#[derive(Debug, Default)]
struct IdRetries {
    requests: HashMap<[u8; 16], IdProgress>,
    opens: VecDeque<Instant>,
    next: u64,
}

impl IdRetries {
    fn retain(&mut self, pending: impl Fn(&[u8; 16]) -> bool) {
        self.requests.retain(|token, _| pending(token));
    }

    fn due(&self, token: &[u8; 16], now: Instant) -> Option<usize> {
        match self.requests.get(token) {
            None => Some(0),
            Some(IdProgress::Waiting { until, misses }) if *until <= now => Some(*misses),
            _ => None,
        }
    }

    fn begin(&mut self, token: [u8; 16], now: Instant) -> Option<u64> {
        let misses = self.due(&token, now)?;
        while self.opens.front().is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(OPEN_WINDOW_SECONDS)) {
            self.opens.pop_front();
        }
        if self.opens.len() >= OPENS_PER_HOUR {
            return None;
        }
        let number = self.next;
        self.next += 1;
        self.opens.push_back(now);
        self.requests.insert(token, IdProgress::InFlight { number, misses });
        Some(number)
    }

    /// Asked for again by the person: the wait is over.
    fn hurry(&mut self, token: &[u8; 16], now: Instant) {
        if let Some(IdProgress::Waiting { until, .. }) = self.requests.get_mut(token) {
            *until = now;
        }
    }

    fn complete(&mut self, number: u64, received: bool, lost: bool, now: Instant) {
        let Some(progress) = self.requests.values_mut().find(|progress| {
            matches!(progress, IdProgress::InFlight { number: active, .. } if *active == number)
        }) else {
            return;
        };
        let IdProgress::InFlight { misses, .. } = *progress else { return };
        *progress = if received {
            IdProgress::Received
        } else if lost {
            // It never went: with the connection it goes at once, and the budget is untouched.
            self.opens.pop_back();
            IdProgress::Waiting { until: now, misses }
        } else {
            let seconds = [30, 90, 300, 900, 3600][misses.min(4)];
            IdProgress::Waiting { until: now + Duration::from_secs(seconds), misses: misses + 1 }
        };
    }
}

#[cfg(test)]
mod id_retry_tests {
    use super::*;

    #[test]
    fn no_duplicate_while_in_flight_and_retry_only_without_receipt() {
        let now = Instant::now();
        let token = [1; 16];
        let mut attempts = IdRetries::default();
        let first = attempts.begin(token, now).unwrap();
        assert!(attempts.begin(token, now + Duration::from_secs(45)).is_none());
        attempts.complete(first, false, false, now);
        assert!(attempts.begin(token, now + Duration::from_secs(29)).is_none());
        let retry = attempts.begin(token, now + Duration::from_secs(30)).unwrap();
        assert_ne!(first, retry);
        attempts.complete(first, false, false, now + Duration::from_secs(30));
        assert!(attempts.begin(token, now + Duration::from_secs(120)).is_none());
        attempts.complete(retry, true, false, now + Duration::from_secs(31));
        assert!(attempts.begin(token, now + Duration::from_secs(7200)).is_none());
    }

    #[test]
    fn honors_shared_budget_and_forgets_cancelled_tokens() {
        let now = Instant::now();
        let mut attempts = IdRetries::default();
        for id in 0..OPENS_PER_HOUR as u8 {
            let number = attempts.begin([id; 16], now).unwrap();
            attempts.complete(number, false, false, now);
        }
        attempts.retain(|_| false);
        assert!(attempts.requests.is_empty());
        assert!(attempts.begin([45; 16], now + Duration::from_secs(1)).is_none());
        assert!(attempts.begin([45; 16], now + Duration::from_secs(OPEN_WINDOW_SECONDS)).is_some());
    }
}

impl State {
    /// Asks the driver for a session with every friend who has something waiting (a message, a file, an answer) or
    /// something on its way to us and no session on a route better than a direct Internet connection, telling it
    /// first which routes outside it carry a session now.
    pub(crate) fn reach_online(&mut self) {
        self.last_known_soon();
        if self.online.is_none() {
            return;
        }
        let mut routes: HashMap<[u8; 32], RouteMethod> = HashMap::new();
        let carrying = self
            .sessions
            .map
            .iter()
            .filter(|(_, s)| s.meta.live && !s.meta.superseded && s.channel.is_established() && !s.channel.is_closed());
        for (id, session) in carrying {
            let mut route = session.channel.initiator_route();
            // A file moves and Bluetooth is all there is: the relay may carry beside it (ADR 0032).
            if route == RouteMethod::Bluetooth && self.heavy_on(*id) {
                continue;
            }
            let ours = matches!(route, RouteMethod::Internet | RouteMethod::Relay);
            // Every route at once (bit 11): a nearby route stands beside a direct Internet connection, never in its
            // place, so the driver hears it as one that works but ranks after the Internet: its attempt is neither
            // ended for it nor kept from starting, and it still leaves the relay for it (ADR 0020).
            if session.channel.all_routes() && is_better(route, RouteMethod::Internet) {
                route = RouteMethod::Bluetooth;
            }
            if let (Some(key), false) = (session.channel.remote_identity(), ours) {
                let best = routes.entry(*key).or_insert(RouteMethod::None);
                if *best == RouteMethod::None || is_better(route, *best) {
                    *best = route;
                }
            }
        }
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        self.doubled_over();
        let mut wanted: Vec<[u8; 32]> = Vec::new();
        let groups = self.groups_to_tell();
        let waiting = people
            .iter()
            .filter(|p| p.relation == Relation::Friend)
            .filter(|p| {
                // A live sibling does not reach the other devices of a profile.
                let live = self.sessions.live_for(&p.conversation_id);
                self.calls.dialing(&p.conversation_id) || live.is_none_or(|id| match self.runs_all_routes(id) {
                    // Every route at once: while the group has no Internet link.
                    true => !self.group_has_route(id, RouteMethod::Internet),
                    false => is_better(RouteMethod::Internet, self.sessions.map[&id].channel.initiator_route()),
                })
            })
            .filter(|p| {
                (self.has_deliverable(p) && !self.left_to_mailbox(p))
                    || self.link_shown(&p.conversation_id)
                    || !self.store.unfinished_incoming_transfers(&p.conversation_id).unwrap_or_default().is_empty()
                    || groups.is_some_and(|mine| !self.store.group_devices_told(&p.conversation_id, &mine))
            });
        let mut watched: Vec<[u8; 32]> = Vec::new();
        let mut to_reach: Vec<String> = Vec::new();
        for person in waiting {
            to_reach.push(person.conversation_id.clone());
            let first = wanted.len();
            wanted.extend(person.identity_key);
            // Each of their other computers too: whichever one is online answers (nearby/friend_devices.rs).
            wanted.extend(self.friend_other_devices(person).iter().map(|d| d.device_key));
            if self.looked_at_while_away(person) || self.link_shown(&person.conversation_id) {
                watched.extend_from_slice(&wanted[first..]);
            }
        }
        // Our other devices with no session better than a direct Internet connection (nearby/own.rs).
        wanted.extend(self.own_devices_to_reach_online());
        // Connected over the relay, and the last search ended there too (nearby/doubled.rs).
        wanted.retain(|device| !self.doubled(device));
        // Mobile data alone with Use mobile data off: nobody is reached over the Internet or the relay (cellular.rs).
        if self.mobile_data_off() {
            wanted.clear();
            watched.clear();
        }
        let own_devices = self.own_devices_online();
        let me = self.identity.public_key();
        if let Some(online) = self.online.as_mut() {
            online.set_membership(&self.store, &me);
            online.refresh(&self.store, own_devices, routes, &wanted);
            online.online.watch(watched);
        }
        self.offer_id_requests(None);
        self.trace_online_wanted();
        self.note_cannot_try(to_reach);
    }

    /// A friend came over the Internet with another key, as `key_changed` (nearby/links.rs) sees it nearby: held for
    /// review, never accepted silently.
    pub(in crate::service) fn online_key_changed(&mut self, friend: &[u8; 32], presented: &[u8; 32]) {
        let person = self.store.person_with_identity_key(friend).ok().flatten();
        // Another of their computers has its key in their chain: one that differs is refused, not reviewed.
        let person = person.filter(|p| p.relation == Relation::Friend && p.identity_key.as_ref() == Some(friend));
        let Some(person) = person.filter(|p| p.static_key.is_some() && p.static_key.as_ref() != Some(presented)) else {
            return;
        };
        let conversation = &person.conversation_id;
        if self.store.pending_static_key(conversation).ok().flatten().as_ref() == Some(presented) {
            return;
        }
        if self.store.hold_pending_static_key(conversation, presented).is_err() {
            return;
        }
        if !person.key_change_pending {
            let _ = self.store.record_event(conversation, szfriends_core::store::requests::event::KEY_CHANGED);
        }
        crate::log!("online: a friend came with another key: held for review");
        self.reach_online();
        self.changed();
    }

    /// A sealed item in a friend's name without the signature their device gives all of its items: held for review like
    /// a changed key, only that there is no other key to compare.
    pub(in crate::service) fn hold_unsigned(&mut self, person: &szfriends_core::store::Person) {
        if person.key_change_pending || self.store.hold_for_review(&person.conversation_id).is_err() {
            return;
        }
        let event = szfriends_core::store::requests::event::KEY_CHANGED;
        let _ = self.store.record_event(&person.conversation_id, event);
        crate::log!("mailbox: an item in a friend's name is not signed by their key: held for review");
        self.changed();
    }

    /// Whether friends can be tried over the Internet now.
    pub(crate) fn tries_online(&self) -> bool {
        self.online.as_ref().is_some_and(|online| online.available) && !self.mobile_data_off()
    }

    /// No connection to a host, so probably no Internet here.
    pub(crate) fn lacks_host(&self) -> bool {
        self.online.is_some() && !self.tries_online()
    }

    /// Without a connection of our own nobody is tried: that counts as a failed try at
    /// the first look (`timers.rs`, every 30 s at the latest) after as long as one takes.
    fn note_cannot_try(&mut self, to_reach: Vec<String>) {
        if self.tries_online() {
            return self.nearby.cannot_try.clear();
        }
        let now = unix_now();
        self.nearby.cannot_try.retain(|conversation, _| to_reach.contains(conversation));
        for conversation in to_reach {
            if self.nearby.not_reached.contains(&conversation) || self.sessions.live_for(&conversation).is_some() {
                continue;
            }
            let since = *self.nearby.cannot_try.entry(conversation.clone()).or_insert(now);
            if now - since >= ATTEMPT_LIMIT {
                self.note_not_reached(&conversation);
            }
        }
    }

    /// Whether the person looks at the chat of this friend, who is away: an app said that its window in front shows it
    /// (`set_focus`; an open chat in a hidden window or behind a locked screen is not), and neither side rests.
    fn looked_at_while_away(&self, person: &szfriends_core::store::Person) -> bool {
        self.notify_in_front(&person.conversation_id)
            && self.sessions.live_for(&person.conversation_id).is_none()
            && !self.phone_in_background()
            && !self.rests_with(person)
    }

    /// Add by ID online: our pending request `token` to whoever holds its Friends ID, signed over that NN session.
    pub(crate) fn request_by_id_online(&mut self, token: &[u8; 16]) {
        if let Some(online) = self.online.as_mut() {
            online.id_requests.hurry(token, Instant::now());
        }
        self.offer_id_requests(Some(token));
    }

    fn offer_id_requests(&mut self, only: Option<&[u8; 16]>) {
        if !self.online.as_ref().is_some_and(|online| online.available) || self.mobile_data_off() {
            return;
        }
        let wall = unix_now();
        let clock = Instant::now();
        let mut pending = self.store.pending_id_requests(wall);
        if let Some(online) = self.online.as_mut() {
            online.id_requests.retain(|token| pending.iter().any(|r| &r.request_token == token));
            pending.retain(|request| online.id_requests.due(&request.request_token, clock).is_some());
            // Give unsent requests priority over retries if the host budget is shared.
            pending.sort_by_key(|request| online.id_requests.requests.contains_key(&request.request_token));
        }
        for request in pending.iter().filter(|request| only.is_none_or(|token| &request.request_token == token)) {
            self.offer_id_request(request, wall, clock);
        }
    }

    fn offer_id_request(&mut self, request: &IdRequest, now: f64, clock: Instant) {
        let day = szfriends_core::nearby::callbacks::callback_day(request.created_at, now);
        let Some(secret) = szfriends_core::nearby::callbacks::callback_secret_for_day(&request.callback_secret, day)
        else {
            return;
        };
        let Ok(identity) = Identity::from_secret_item(&self.identity.secret_item()) else { return };
        let (target, token) = (request.target_friends_id.clone(), request.request_token);
        let invite = self.store.invite_token_for_id_request(&request.conversation_id);
        let chain = self.chain_for_request_by_id();
        let Some(online) = self.online.as_mut() else { return };
        let Some(number) = online.id_requests.begin(token, clock) else { return };
        let frame = Box::new(move |h: &[u8]| {
            let mut frame = szfriends_identity::request_by_id::make_frame(&identity, &target, &token, &secret, h)?;
            // From a friend link: its invite, bound to this session (friend_links.rs).
            if let Some(proof) = invite.and_then(|invite| szfriends_core::crypto::invite::invite_proof(&invite, h)) {
                frame = frame.with(szfriends_core::wire::tag::INVITE_PROOF, proof.to_vec());
            }
            if let Some(chain) = chain {
                frame = frame.with(szfriends_core::wire::tag::CHAIN, chain);
            }
            frame.encode().ok()
        });
        online.online.request_by_id(number, &request.target_friends_id, frame);
    }

    /// On a computer other than its profile's first, the chain an Add by ID request carries: every computer of a
    /// profile listens online under the profile's first key, so the holder needs the chain to call this one back.
    /// None on a first computer, or when the chain would not fit the host's setup payload beside the request.
    pub(super) fn chain_for_request_by_id(&self) -> Option<Vec<u8>> {
        /// The host forwards setup payloads of up to 4,096 bytes; the request and the session's overhead take the rest.
        const CHAIN_IN_REQUEST_MAX: usize = 3_200;
        let me = self.identity.public_key();
        let (root, chain) = membership(&self.store, &me)?;
        chain.filter(|c| root != me && c.len() <= CHAIN_IN_REQUEST_MAX)
    }

    /// What the online thread reported.
    pub(crate) fn online_event(&mut self, event: OnlineEvent) {
        match event {
            OnlineEvent::Mailbox(data) => {
                if let Some(result) = data {
                    self.mailbox_step(Some(result));
                } else {
                    self.mailbox = Default::default();
                }
            }
            OnlineEvent::UpdateRequired(required) => {
                if let Some(online) = self.online.as_mut().filter(|o| o.update_required != required) {
                    online.update_required = required;
                    crate::log!("online: the host says this app is {}", if required { "too old for it" } else { "new enough" });
                    self.changed();
                }
            }
            OnlineEvent::Available(available) => {
                self.nearby.trace.say(
                    "online|host",
                    format!("online: the host connection is {}", ["down", "up"][available as usize]),
                );
                if let Some(online) = self.online.as_mut() {
                    online.available = available;
                }
                if available {
                    self.devices.request_online_at = 0.0;
                    self.offer_join_online();
                    self.reach_online();
                    self.greet_online();
                } else {
                    // Whoever was left alone because word of them comes over the host (`nearby/known.rs`), unless it is
                    // back in a moment.
                    self.schedule_reconsider_after(10.0);
                }
            }
            OnlineEvent::Stream { friend, stream, route, initiator } => {
                self.online_stream(friend, LinkStream::Online(stream), route, initiator)
            }
            #[cfg(feature = "quic")]
            OnlineEvent::QuicStream { friend, stream, route, initiator } => {
                self.online_stream(friend, LinkStream::Quic(stream), route, initiator)
            }
            #[cfg(not(feature = "quic"))]
            OnlineEvent::QuicStream { stream, .. } => match stream {},
            OnlineEvent::Reserved(id, attestation) => self.friends_id_reserved(&id, attestation),
            OnlineEvent::ReservationWaits => {
                self.devices.id_waits = true;
                self.changed();
            }
            OnlineEvent::DirectTry { friend, trying, direct } => self.routes_direct_try(friend, trying, direct),
            OnlineEvent::PreJoinReleased(released) => self.pre_join_released(released),
            OnlineEvent::HostList(list) => {
                crate::nearby::quic::set_relays(&list.iroh_relays());
                if let Some(online) = self.online.as_mut() {
                    if cache::save(self.store.state_dir(), &list).is_err() {
                        log!("online: could not cache the signed host list");
                    }
                    online.link_origin = list.link_origin();
                    if let (Some(guest), Some(entry)) =
                        (online.guest.as_mut(), list.entries.iter().find(|e| e.rendezvous))
                    {
                        guest.url = entry.urls[0].clone();
                        guest.stun = entry.turn_uris.iter().filter(|u| u.starts_with("stun:")).cloned().collect();
                    }
                    online.list = list;
                }
            }
            OnlineEvent::Link(szfriends_online::links::LinkEvent::Downloaded(id)) => self.link_downloaded(&id),
            OnlineEvent::Join(event) => self.join_event(event),
            OnlineEvent::Removed => {
                // The host knew first: the chain carrying the removal reaches this computer later, or never.
                log!("online: the host says this computer was removed from its profile");
                let conn = self.store.connection();
                let _ = szfriends_core::store::sync_log::set_state(conn, REMOVED_BY_HOST, true.into());
                self.own_devices_changed();
            }
            OnlineEvent::ById(IdEvent::Request { frame, handshake_hash }) => {
                if let Ok(frame) = szfriends_core::wire::Frame::decode(&frame) {
                    self.received_request_by_id(&frame, &handshake_hash);
                }
            }
            OnlineEvent::ById(IdEvent::Sent { request, received, lost }) => {
                if let Some(online) = self.online.as_mut() {
                    online.id_requests.complete(request, received, lost, Instant::now());
                }
                if lost {
                    log!("online: an Add by ID request waits for the host connection");
                    return;
                }
                log!("online: an Add by ID request {}", if received { "reached its holder" } else { "found nobody" });
            }
            OnlineEvent::KeyChanged { friend, static_key } => {
                let _ = self.store.key_used(&friend, &static_key, unix_now());
                self.online_key_changed(&friend, &static_key);
            }
            OnlineEvent::AttemptEnded { friend, entry } => {
                self.trace_online_attempt(&friend, &entry);
                super::path_log::try_ends(&friend, "given-up");
                super::path_log::techniques(
                    entry.first_technique as u8,
                    entry.final_technique as u8,
                    entry.techniques_tried,
                    entry.direct_retries,
                    entry.relay_needed,
                    entry.end_reason as u8,
                );
                self.note_doubled(&friend, &entry);
                // One that never carried a stream, unless a nearby session took its place.
                let failed = entry.seconds_to_first_stream < 0.0 && entry.end_reason != EndReason::Superseded;
                let person = self.store.person_with_identity_key(&friend).ok().flatten().filter(|p| failed && !self.only_greeted(p, &friend));
                if let Some(person) = person {
                    self.note_not_reached(&person.conversation_id);
                }
                // It carried until now: whatever waits for them asks for the next one, which had to wait for this end.
                if entry.seconds_to_first_stream >= 0.0 && self.ask_again(&friend) {
                    self.reach_online();
                }
            }
            OnlineEvent::ReachChanged(_) | OnlineEvent::Link(_) => {}
        }
    }

    /// A data channel to a friend: a session like a nearby one, which the session race then weighs against the rest.
    fn online_stream(
        &mut self,
        friend: [u8; 32],
        stream: LinkStream,
        route: szfriends_online::transport::Route,
        initiator: bool,
    ) {
        if self.mobile_data_off() {
            log!("online: a session with a friend refused: Use mobile data is off, and it is the only network");
            return;
        }
        let known = self.online.as_ref().map(|o| o.directory.lock().unwrap_or_else(|e| e.into_inner()).friends.clone());
        let known = known.and_then(|f| f.get(&friend).cloned());
        let channel = match (initiator, known) {
            (true, Some(known)) => {
                let mut options = HandshakeOptions::new(Pattern::IK, route.method());
                options.remote_static = Some(known.static_key);
                options.expected_identity = Some(friend);
                // Our acceptance of their Add by ID has not reached them yet: their token says who we are.
                options.request_token = known.request_token.map(|t| t.to_vec());
                let answering = options.request_token.is_some();
                let mut channel = SecureChannel::initiator(ChannelIdentity::new(&self.identity), options);
                if answering {
                    // The host's word that we hold the ID they asked for, beside our certificate.
                    channel.set_local_attestation(self.attestation_for_our_answer());
                }
                channel
            }
            (false, Some(_)) => {
                SecureChannel::responder(ChannelIdentity::new(&self.identity), None, Box::new(signalled_only(friend)))
            }
            (false, None) => {
                // Someone we asked by ID, calling back with our token: that key, and the nearby policy's admission.
                let view = self.nearby.policy.clone();
                let policy = Box::new(move |key: Option<&[u8; 32]>, pattern: Pattern, token: Option<&[u8]>| {
                    let admitted = token.is_some_and(|t| {
                        key.is_some_and(|k| {
                            view.lock().unwrap_or_else(|e| e.into_inner()).admits(t, k, false, unix_now())
                        })
                    });
                    pattern == Pattern::IK && key == Some(&friend) && admitted
                });
                SecureChannel::responder(ChannelIdentity::new(&self.identity), None, policy)
            }
            (true, None) => {
                return match stream {
                    LinkStream::Online(stream) => stream.writer.close(),
                    #[cfg(feature = "quic")]
                    LinkStream::Quic(stream) => stream.split().1.finish(std::time::Duration::ZERO),
                    _ => {}
                }
            }
        };
        self.trace_online_stream(&friend, route.method(), initiator);
        let own = self.is_own_device(&friend);
        let meta = LinkMeta {
            purpose: match (initiator, own) {
                (true, true) => Purpose::OwnDevice,
                (true, false) => Purpose::Friend,
                (false, _) => Purpose::Incoming,
            },
            dialed_route: route.method(),
            created_at: unix_now(),
            ..LinkMeta::default()
        };
        let conversation = self.store.person_with_identity_key(&friend).ok().flatten().map(|p| p.conversation_id);
        let id = self.reserve_session_id();
        if self.adopt_session_id(id, channel, stream, meta).is_some() && initiator {
            if let Some(session) = self.sessions.map.get_mut(&id) {
                session.conversation = conversation;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_responder_admits_only_the_signalled_friend() {
        let policy = signalled_only([1; 32]);
        assert!(policy(Some(&[1; 32]), Pattern::IK, None));
        assert!(!policy(Some(&[2; 32]), Pattern::IK, None), "another friend, on a stream set up for the first");
        assert!(!policy(Some(&[1; 32]), Pattern::XX, None), "IK only");
        assert!(!policy(None, Pattern::NN, None));
    }
}
