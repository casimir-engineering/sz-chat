//! The Friends service behind the protocol server: identity, store, views, intents and sessions, joined on one
//! thread as the Objective-C helper joins them on its queue (`service/helper/`). The presentation and the intents'
//! field rules are `szfriends-core`'s; this is what acts on them.
//!
//! What it serves today, the first of the helper's areas to come over:
//!
//! - the badge, list, conversation, details, profile, settings and Nearby views, built from the store;
//! - naming, messages and files to friends (offers, accepting, declining, cancelling, resuming), with the outbox's
//!   delivery states, over IK sessions between friends;
//! - nearby ([`nearby`], ADR 0004): discovery on the LAN, presence tags, the hidden and public listeners, friend
//!   requests, Add by ID and visibility; in a test home only test networks (a directory of entries on loopback, or a
//!   test service type), never the person's network;
//! - online ([`online`]): friends over the Internet, only in a test home whose test host list names loopback hosts
//!   (a person's own home would need the host's `wss://`, so messages for friends out of reach wait and say so). A
//!   friend is reached direct on the same network, then peer to peer, then over Bluetooth, then through the relay
//!   (`szfriends_core::wire::route::rank`): the session race keeps the best, and neither side dials a worse route;
//! - one profile on several computers ([`devices`], ADR 0012 to 0014): Your computers, joining over nearby, and sync
//!   with our other devices over the same nearby and online routes (`nearby/join.rs`, `nearby/own.rs`).
//!
//! - links ([`friend_links`], `links.rs`, `link_receive.rs`; PROTOCOL.md § Links): Add from a mention or a friend
//!   link, download links made and served, and download links received through a guest connection to the host.
//!
//! - pictures ([`pictures`]), previews of files ([`thumbnails`]), search, Try again and key review ([`review`]).
//!
//! Reset Friends replaces the service with a new identity's, so whoever runs it answers that ([`reset`]).

mod again;
mod blocks;
mod boost;
mod cellular;
mod device_files;
mod devices;
mod direct_wifi;
mod facts;
#[cfg(feature = "feedback")]
mod feedback;
#[cfg(feature = "translate")]
mod translate;
mod friend_links;
mod calls;
mod captions;
mod auto_files;
mod compare;
mod presence;
mod group_files;
mod group_pulls;
mod group_members;
mod groups;
mod idle_report;
mod intents;
mod lanes;
mod link;
#[cfg(feature = "online")]
mod link_open;
#[cfg(feature = "online")]
mod link_receive;
#[cfg(feature = "online")]
mod links;
#[cfg(feature = "online")]
mod mailbox;
mod folders;
mod tags;
mod plugins;
mod mesh;
mod bitchat;
mod bitchat_wire;
mod message_info;
mod meter;
#[cfg(feature = "online")]
pub use mailbox::radio as sealed_radio;
pub mod nearby;
mod notifications;
#[cfg(feature = "online")]
mod online;
#[cfg(not(feature = "online"))]
#[path = "online_off.rs"]
mod online;
mod own_lanes;
pub(crate) mod path_log;
mod path_meter;
#[cfg_attr(not(feature = "feedback"), allow(dead_code))]
#[path = "feedback/picture.rs"]
mod picture_facts;
mod pictures;
mod probe;
pub(crate) mod pulls;
mod radio_pace;
pub mod reset;
mod review;
mod room;
mod route_view;
mod rest;
mod routes;
pub mod seed;
mod serving;
mod sessions;
mod stickers;
mod shares;
mod shares_fs;
mod shares_grants;
mod shown_files;
#[cfg(feature = "online")]
mod small_files;
mod tcp_health;
mod test_routes;
mod thumbnails;
mod timers;
mod transfers;
mod views;
mod write_rate;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use szfriends_contract::handshake::ClientInfo;
use szfriends_core::identity::Identity;
use szfriends_core::presentation::{Audience, Strings};
use szfriends_core::store::Store;
use szfriends_identity::keystore::{IdentityManager, KeyStore, StoreIdentity};

use crate::events::SystemEvent;
use crate::log;
use crate::presentation::Presentation;
use crate::server::{Connection, Reply};

/// The test network a helper in a test home meets others on (a directory of entries on loopback).
pub const ENV_TEST_LOOPBACK: &str = crate::nearby::ENV_TEST_NETWORK;
pub use devices::set_local_device_name;
pub use online::{BLOCK_DIRECT_FILE, ENV_TEST_HOST_KEYS, ENV_TEST_HOST_LIST};
pub use room::TEST_FREE_BYTES_FILE;

/// What the service announces in every welcome (PROTOCOL.md § Capabilities); `nearby.bluetooth` too where this
/// helper has a Bluetooth adapter (not on Windows, nor on Linux without the `bluetooth` feature). `devices`: one
/// profile on several computers, joined and synced over the same nearby and online routes friends use.
/// `received.folder`: received files go to a folder the person can choose (Downloads until they do).
/// `notifications`: this helper decides and posts system notifications (ADR 0017).
const CAPABILITIES: &[&str] = &[
    "nearby.network",
    "messages.status",
    "conversation.preview",
    plugins::shelf::CAPABILITY,
    plugins::storage::CAPABILITY,
    calls::history::CAPABILITY,
    "calls.direct",
    "calls.group",
    "calls.group.media",
    "groups",
    "groups.owner",
    "groups.change",
    "groups.mute",
    "groups.files",
    "groups.members",
    "groups.mention",
    "groups.search",
    "mesh.relay",
    "chat.folders",
    tags::CAPABILITY,
    "chat.folders.nested",
    folders::TABS,
    folders::MUTE,
    folders::ALWAYS,
    stickers::CAPABILITY,
    stickers::FROM_FILE,
    "chat.plugins",
    "chat.plugins2",
    "chats.linked",
    "chats.captions", "files.auto", "chats.presence", "chats.seen", "chats.mute_until",
    szfriends_core::presentation::COMPARE,
    plugins::contacts::CAPABILITY,
    plugins::adding::CAPABILITY,
    plugins::importing::CAPABILITY,
    plugins::AI,
    "chats.delete",
    "chat.coming",
    "chat.notes",
    "chat.typing",
    plugins::needs::CAPABILITY,
    plugins::link::CAPABILITY,
    "messages.cancel",
    "mentions",
    "devices",
    "files.again",
    "received.folder",
    "notifications",
    "folders.share",
];

fn capabilities(bluetooth: bool) -> Vec<String> {
    let mut capabilities: Vec<String> = CAPABILITIES.iter().map(|c| (*c).to_owned()).collect();
    if plugins::chats::QUOTE_ORIGINAL_SUPPORTED {
        capabilities.push(plugins::chats::QUOTE_ORIGINAL.to_owned());
    }
    if bitchat::SUPPORTED {
        capabilities.push(bitchat::CAPABILITY.to_owned());
    }
    if bluetooth {
        capabilities.insert(1, "nearby.bluetooth".to_owned());
    }
    capabilities
}

pub(crate) enum Input {
    Connected(Connection),
    Intent(Connection, Value, Reply),
    Disconnected(u64),
    System(SystemEvent),
    Nearby(crate::nearby::Event),
    Link(link::LinkEvent),
    #[cfg(feature = "online")]
    Online(szfriends_online::OnlineEvent),
    /// A click or a reply on a notification, from the system's notifier.
    Notify(crate::notify::Response),
    /// Work that finished off the service's thread, to be completed on it.
    Deferred(Box<dyn FnOnce(&mut State) + Send>),
    /// Finishes a local save that an open feedback form is waiting for.
    #[cfg(feature = "feedback")]
    FeedbackSaved(Box<dyn FnOnce(&mut State) + Send>),
    Shutdown(Sender<()>),
}

/// The service, shared by the protocol server's threads; all work happens on its own thread.
pub struct Service {
    input: Mutex<Sender<Input>>,
    busy: Arc<AtomicBool>,
    identity_key: Option<[u8; 32]>,
    capabilities: Vec<String>,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service").field("busy", &self.busy.load(Ordering::Relaxed)).finish()
    }
}

/// Why the service could not start; the helper then serves the stub, which says nothing is there.
#[derive(Debug)]
pub enum StartError {
    Identity(String),
    Store(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Identity(why) => write!(f, "identity: {why}"),
            Self::Store(why) => write!(f, "store: {why}"),
        }
    }
}

/// The app the core runs in on a phone, which holds Friends' permissions for every app that reaches it there.
static HOME_APP: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Names the app this process's core runs in (a phone's embedded start), so the words for another app's connection
/// name it where its permissions are meant. The first name stays.
pub fn set_home_app(name: &str) {
    let _ = HOME_APP.set(name.to_owned());
}

/// The app set with [`set_home_app`], if any.
pub fn home_app() -> Option<String> {
    HOME_APP.get().cloned()
}

/// The audience a connection's snapshots are worded for.
pub(crate) fn audience(client: &ClientInfo, capabilities: &[String]) -> Audience {
    Audience {
        home_app: home_app(),
        one_app: mesh::chat_app(&client.app_id),
        app_name: client.app_name.clone(),
        reveal_in: client.reveal_in.clone(),
        locale: client.locale.clone(),
        capabilities: client.capabilities.clone(),
        open_formats: client.open_formats.clone(),
        helper_capabilities: capabilities.iter().cloned().collect(),
        time_zone: local_time_zone(),
    }
}

/// This computer's time zone, so a time reads as the clock here does ("Today at 14:40"), daylight saving
/// included; UTC only where the system cannot say.
pub(crate) fn local_time_zone() -> szfriends_core::presentation::time::TimeZone {
    szfriends_core::presentation::time::TimeZone::from_fn(|instant| {
        szfriends_helper_sys::local_time::utc_offset_at(instant.floor() as i64).unwrap_or(0)
    })
}

impl Service {
    /// Loads the identity for the store in `state_dir` (creating both on a first start), opens the store and starts
    /// the service's thread.
    /// Received files go to `$SZFRIENDS_DOWNLOADS_DIR` or `Downloads` inside `state_dir` until the person chooses a
    /// folder: what tests and in-process services get. A helper for the person's own home passes their Downloads
    /// with [`Service::start_with`].
    pub fn start(state_dir: &Path, keys: Box<dyn KeyStore>) -> Result<Arc<Self>, StartError> {
        Self::start_with(state_dir, keys, szfriends_core::store::ReceivedDefaults::contained(state_dir))
    }

    /// As [`Service::start`], with where received files go until the person chooses a folder.
    pub fn start_with(
        state_dir: &Path,
        keys: Box<dyn KeyStore>,
        received: szfriends_core::store::ReceivedDefaults,
    ) -> Result<Arc<Self>, StartError> {
        std::fs::create_dir_all(state_dir).map_err(|e| StartError::Store(e.to_string()))?;
        let recorded = Store::identity_of(state_dir).map_err(|e| StartError::Store(e.to_string()))?;
        let manager = IdentityManager::new(Keys(keys));
        let (identity, _) = manager.load_or_create(recorded).map_err(|e| StartError::Identity(format!("{e:?}")))?;
        let options = szfriends_core::store::StoreOptions { received: Some(received), ..Default::default() };
        let mut store = Store::open_with(state_dir, options).map_err(|e| StartError::Store(e.to_string()))?;
        for left in std::mem::take(&mut store.left_over) {
            log!("left for the next start: {left}");
        }
        if matches!(recorded, StoreIdentity::NoStore | StoreIdentity::Unrecorded { .. }) {
            if let StoreIdentity::Unrecorded { holds_history } = recorded {
                log!("store made without an identity record (holds history: {holds_history}): recording this key");
            }
            store.record_identity(&identity.public_key()).map_err(|e| StartError::Store(e.to_string()))?;
        }
        if let Err(error) = message_info::install(&store) {
            log!("no details of messages until the next start: {error}");
        }
        let service = Self::run(identity, store);
        // A test build's network conditions (`crate::netsim`): its control, and the network change it announces.
        #[cfg(feature = "netsim")]
        {
            let input = service.input.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let changed = move || {
                let _ = input.send(Input::System(SystemEvent::NetworkChanged));
            };
            crate::netsim::control::start(state_dir, Box::new(changed));
            let input = service.input.lock().unwrap_or_else(|e| e.into_inner()).clone();
            crate::netsim::control::set_sighting(Box::new(move || {
                let sighting = crate::netsim::control::synthetic_sighting();
                let _ = input.send(Input::Nearby(crate::nearby::Event::Sighted(sighting)));
            }));
            let input = Mutex::new(service.input.lock().unwrap_or_else(|e| e.into_inner()).clone());
            crate::netsim::control::set_service(Box::new(move |verb, rest| {
                let (verb, rest) = (verb.to_string(), rest.to_string());
                let (answer, answered) = channel();
                let job = move |state: &mut State| {
                    let _ = answer.send(state.netsim_service(&verb, &rest));
                };
                let _ = input.lock().unwrap_or_else(|e| e.into_inner()).send(Input::Deferred(Box::new(job)));
                answered.recv_timeout(Duration::from_secs(10)).map_err(|_| "the service did not answer".to_string())?
            }));
        }
        Ok(service)
    }

    fn run(identity: Identity, store: Store) -> Arc<Self> {
        let switches = test_routes::compiled_test_switches();
        if !switches.is_empty() {
            log!("test build: compiled with {} (never a release)", switches.join(", "));
        }
        let (input, inbox) = channel();
        let busy = Arc::new(AtomicBool::new(false));
        let identity_key = Some(identity.public_key());
        // Messages stored before mentions were folded as their labels are found by those labels from now on.
        if let Err(error) = szfriends_core::presentation::search::refold(&store) {
            log!("search could not refold earlier messages: {error}");
        }
        let state = State::new(identity, store, input.clone(), busy.clone());
        let capabilities = state.capabilities.clone();
        let spawned = std::thread::Builder::new().name("szfriends-service".into()).spawn(move || run(state, inbox));
        if let Err(error) = spawned {
            log!("no service thread: {error}");
        }
        Arc::new(Self { input: Mutex::new(input), busy, identity_key, capabilities })
    }

    fn send(&self, input: Input) {
        let _ = self.input.lock().unwrap_or_else(|e| e.into_inner()).send(input);
    }

    /// This helper's identity key.
    pub fn identity_key(&self) -> Option<[u8; 32]> {
        self.identity_key
    }

    /// Stops the service for Reset Friends ([`reset`]): the host releases this identity first (bounded; see
    /// `online_release.rs`), then sessions, nearby and online close as at exit, and the store is closed before it
    /// returns. Whether the person had opened Friends here (Nearby activated).
    pub fn stop(&self) -> bool {
        let (tell, told) = channel();
        self.send(Input::Deferred(Box::new(move |state| {
            state.release_identity_for_reset();
            let _ = tell.send(state.store.nearby_permissions_requested());
        })));
        let activated = told.recv_timeout(STOP_WAIT).unwrap_or(false);
        let (done, wait) = channel();
        self.send(Input::Shutdown(done));
        let _ = wait.recv_timeout(STOP_WAIT);
        activated
    }

    /// Stops the service as at exit, keeping its identity (the host releases nothing): a phone's Friends home that
    /// takes another app's account while it runs (ADR 0030 § 3) closes this store before the folder changes, then
    /// starts a service on the account now there. Whether the person had opened Friends here (Nearby activated).
    pub fn close(&self) -> bool {
        let (tell, told) = channel();
        self.send(Input::Deferred(Box::new(move |state| {
            let _ = tell.send(state.store.nearby_permissions_requested());
        })));
        let activated = told.recv_timeout(STOP_WAIT).unwrap_or(false);
        let (done, wait) = channel();
        self.send(Input::Shutdown(done));
        let _ = wait.recv_timeout(STOP_WAIT);
        activated
    }

    /// Starts Nearby in full, as the person opening Friends does (`activate`).
    pub fn activate_nearby(&self) {
        self.send(Input::Deferred(Box::new(State::activate_nearby)));
    }

    /// Puts a host's own notifier in place (a phone's native code: ADR 0017 § The request). Every request the
    /// service decides from now on goes to it; until one is installed a phone posts nothing.
    pub fn install_notifier(&self, notifier: Arc<dyn crate::notify::Notifier>) {
        self.send(Input::Deferred(Box::new(move |state| state.install_notifier(notifier))));
    }

    /// A click (`Open`) or an inline reply (`Reply`) on a notification the notifier posted, as the system reported
    /// it. Open needs nothing more where the system opens the request's URL itself (phones, Windows); a reply is sent
    /// in that conversation and marks it read.
    pub fn notification_response(&self, response: crate::notify::Response) {
        self.send(Input::Notify(response));
    }
}

/// How long a reset waits for the service to stop: its store must be closed before it is removed.
const STOP_WAIT: Duration = Duration::from_secs(10);

impl Presentation for Service {
    fn welcome(&self, client: &ClientInfo) -> Value {
        let strings = Strings::new(audience(client, &self.capabilities));
        if !mesh::chat_app(&client.app_id) {
            // Another app this phone's Friends serves never hears of these.
            let own = [plugins::shelf::CAPABILITY, plugins::contacts::CAPABILITY, plugins::adding::CAPABILITY, plugins::importing::CAPABILITY, plugins::storage::CAPABILITY, plugins::needs::CAPABILITY, plugins::link::CAPABILITY, "feedback.v1", "chats.channels"];
            let own = [&own[..], &["translate.v1", "translate.v2", "translate.near", "voice.text.v1"]].concat();
            let others: Vec<&String> = self.capabilities.iter().filter(|c| !own.contains(&c.as_str())).collect();
            return json!({"capabilities": others, "strings": strings.static_strings()});
        }
        json!({"capabilities": self.capabilities, "strings": strings.static_strings()})
    }

    fn connected(&self, connection: &Connection) {
        self.send(Input::Connected(connection.clone()));
    }

    fn intent(&self, connection: &Connection, intent: &Value, reply: Reply) {
        self.send(Input::Intent(connection.clone(), intent.clone(), reply));
    }

    fn disconnected(&self, connection_id: u64) {
        self.send(Input::Disconnected(connection_id));
    }

    fn system_event(&self, event: SystemEvent) {
        self.send(Input::System(event));
    }

    fn work_in_flight(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    fn shutdown(&self) {
        let (done, wait) = channel();
        self.send(Input::Shutdown(done));
        let _ = wait.recv_timeout(Duration::from_secs(2));
    }
}

/// One client's subscriptions and wording.
pub(crate) struct Client {
    pub connection: Connection,
    pub audience: Audience,
    pub subscriptions: HashMap<String, views::Subscription>,
}

impl Client {
    /// SZ Chat, the one app that shows linked apps.
    pub(crate) fn is_chat_app(&self) -> bool {
        self.connection.client().is_some_and(|c| mesh::chat_app(&c.app_id))
    }
}

/// Everything the service's thread owns.
/// A test home's switch for fast transfers (ADR 0018 § 1): "0" plays a helper without them.
pub const ENV_TEST_FAST_TRANSFERS: &str = "SZFRIENDS_TEST_FAST_TRANSFERS";
/// A test home's switch for Get again and own-device copies by blocks: "0" asks for them by offset.
pub const ENV_TEST_COPIES_BY_BLOCKS: &str = "SZFRIENDS_TEST_COPIES_BY_BLOCKS";
/// A test home's switch for lanes (ADR 0018 § 6): "0" opens and admits none.
pub const ENV_TEST_LANES: &str = "SZFRIENDS_TEST_LANES";
/// A test home's switches for AES-GCM lanes, AES sessions and compressed parts (ADR 0018 § 9.2, § 9.4): "0"
/// leaves that bit out of the handshake, so the pair runs without it (the bench's before and after).
pub const ENV_TEST_AES_LANES: &str = "SZFRIENDS_TEST_AES_LANES";
pub const ENV_TEST_AES_SESSION: &str = "SZFRIENDS_TEST_AES_SESSION";
pub const ENV_TEST_COMPRESSED_PARTS: &str = "SZFRIENDS_TEST_COMPRESSED_PARTS";
/// A test home's switch for piece asks in pulls (ADR 0018 § 9.6): "0" plays a holder released before them.
pub const ENV_TEST_PIECE_ASKS: &str = "SZFRIENDS_TEST_PIECE_ASKS";
/// "0": groups' files come from the creator alone and go to nobody else, as with released helpers.
pub const ENV_TEST_GROUP_PULLS: &str = "SZFRIENDS_TEST_GROUP_PULLS";
/// "0": this helper takes no reactions, edits or taking back in private chats, as released ones.
pub const ENV_TEST_CHANGES: &str = "SZFRIENDS_TEST_CHANGES";
/// The same for those of groups' messages.
pub const ENV_TEST_GROUP_CHANGES: &str = "SZFRIENDS_TEST_GROUP_CHANGES";
pub(crate) use test_routes::{route_name, route_rates};
pub use test_routes::{ENV_TEST_ROUTE_BUFFERS, ENV_TEST_ROUTE_DELAYS, ENV_TEST_ROUTE_RATES, ENV_TEST_ROUTE_SILENCE};

pub(crate) struct State {
    assistant_tickets: folders::agents::Tickets,
    carry: folders::carry::Carry,
    stickers: stickers::Stickers,
    connects: plugins::Connects,
    presence: presence::PresenceArea,
    compare: compare::CompareArea,
    #[cfg(feature = "feedback")]
    feedback: feedback::Feedback,
    #[cfg(feature = "translate")]
    translate: translate::Translate,
    mesh: mesh::Relay,
    bitchat: bitchat::Session,
    pub identity: Identity,
    pub store: Store,
    pub clients: HashMap<u64, Client>,
    pub next_subscription: u64,
    pub input: Sender<Input>,
    pub busy: Arc<AtomicBool>,
    pub sessions: sessions::Sessions,
    calls: calls::Calls,
    group_delivery: groups::Delivery,
    pub nearby: nearby::Nearby,
    pub online: Option<online::OnlineRoutes>,
    #[cfg(feature = "online")]
    mailbox: mailbox::Mailbox,
    #[cfg(feature="online")]
    radio_mesh: mailbox::mesh::Network,
    #[cfg(feature="online")]
    wakes: mailbox::wake::Wakes,
    /// The download links the online thread serves.
    #[cfg(feature = "online")]
    pub links: links::LinkShelf,
    #[cfg(feature = "online")]
    pub links_swept_at: f64,
    /// Download links being received, by number.
    #[cfg(feature = "online")]
    pub link_receipts: HashMap<u64, link_receive::Receipt>,
    #[cfg(feature = "online")]
    pub next_receipt: u64,
    /// What this helper announces.
    pub capabilities: Vec<String>,
    /// The handshake's capability bits ([`szfriends_core::session::local_capabilities`]): none without fast
    /// transfers, which are off only in a test home that plays a released helper (`SZFRIENDS_TEST_FAST_TRANSFERS=0`)
    /// or by the settings key; less a test home's other switches.
    pub session_capabilities: u32,
    /// Files received by blocks whose check before saving is running, since when (`blocks.rs`).
    pub finishing: HashMap<String, std::time::Instant>,
    /// Offers a person took whose file is here already: it is checked and copied first (`transfers.rs`).
    pub accepting: std::collections::HashSet<String>,
    /// What each route carried for each transfer moving, for its bar, routes, speed and time left (`meter.rs`).
    pub meter: std::cell::RefCell<szfriends_core::transfer::RouteMeter>,
    /// ADR 0027: the route planner's pairs, STATUS in and out, this device's status (`routes/`).
    pub(crate) routes: routes::RoutesArea,
    /// ADR 0019: the Wi-Fi Direct boost (`boost.rs`).
    pub(crate) boost: boost::BoostArea,
    /// ADR 0029: folders shared with friends and friends' folders browsed (`shares.rs`).
    pub(crate) shares: shares::SharesArea,
    /// Mobile data: beside Wi-Fi on Android, or kept off by Settings' "Use mobile data" (`cellular.rs`).
    pub(crate) cellular: cellular::CellularArea,
    /// Get again and own-device copies asked for by blocks on fast sessions (ADR 0018 § 4), which both helpers
    /// answer. Served by blocks whenever asked; asked for by offset only in a test home that says so
    /// (`SZFRIENDS_TEST_COPIES_BY_BLOCKS=0`).
    pub copies_by_blocks: bool,
    /// ADR 0018 § 6: lanes beside a fast session; off only in a test home (`SZFRIENDS_TEST_LANES=0`).
    pub lanes: bool,
    /// A test home's emulated routes: bytes per second each route's links write at (`SZFRIENDS_TEST_ROUTE_RATES`).
    pub route_rates: HashMap<szfriends_core::wire::RouteMethod, f64>,
    /// A test home's file naming routes to silence (`SZFRIENDS_TEST_ROUTE_SILENCE`), as out of range.
    pub route_silence: Option<std::path::PathBuf>,
    /// A test home's emulated stacks and delays over a platform's stream (`SZFRIENDS_TEST_ROUTE_BUFFERS`, bytes, and
    /// `SZFRIENDS_TEST_ROUTE_DELAYS`, milliseconds).
    pub route_buffers: HashMap<szfriends_core::wire::RouteMethod, f64>,
    pub route_delays: HashMap<szfriends_core::wire::RouteMethod, f64>,
    /// One profile on several computers: the join state and the sync engine.
    pub devices: devices::DeviceArea,
    /// Get again: giving friends files again, and copying files again from them.
    pub again: again::AgainArea,
    /// A file pulled from every device that holds it at once (`pulls.rs`).
    pub pulls: pulls::PullArea,
    /// System notifications: what was seen, focus, this device's switches, the notifier.
    pub notify: notifications::NotifyArea,
    /// The files the open conversations show, looked at for moves and deletions (`shown_files.rs`).
    pub shown_files: shown_files::ShownFiles,
    /// File previews being drawn, and received files looked at for one (`thumbnails.rs`).
    pub(crate) thumbnails: thumbnails::ThumbnailArea,
    /// Something changed since the views were last brought up to date.
    pub dirty: bool,
    /// The caller and tail conversation of the last linked text send awaiting a view pass.
    pub(super) linked_send_view: Option<(u64, String)>,
    /// When the views were last brought up to date: while a copy runs every PART marks them changed, and building
    /// every view's snapshot after each one took most of a phone core (LAN copies held near 15 MB/s), so they are
    /// brought up to date at most every VIEWS_EVERY while a copy moves.
    pub views_at: Option<std::time::Instant>,
    /// When the next view that was changed too soon after its last one is due (`State::update_views`).
    pub views_due: Option<std::time::Instant>,
    /// The sessions moving file bytes when the views last heard (the route meter's): the route icons are coloured
    /// while they move, and turn grey once they stop, without waiting for another change.
    pub moving_shown: Vec<(u64, usize)>,
    /// The sessions carrying file bytes or acknowledgements when the views last heard: their links are drawn carrying,
    /// and idle once they stop (`live_routes`), without waiting for another change.
    pub carrying_shown: Vec<(u64, usize)>,
    /// The links settled enough to be drawn when the views last heard (`route_view.rs`, `note_settled`).
    pub settled_shown: Vec<u64>,
    /// Which paths of each iroh session carry, as drawn (`path_meter.rs`).
    pub(crate) path_meter: path_meter::PathMeter,
    /// The transfers waiting when the views last heard (nothing moved for a few seconds): their cards say so, and
    /// drop the speed and time left, without waiting for another change.
    pub waiting_shown: Vec<String>,
    /// Whether the host was reached when the views were last made: what waits says why (`cut_off`).
    pub host_shown: bool,
    /// Periodic work that runs again only once its inputs changed (`timers.rs`).
    pub(crate) gates: timers::Gates,
    /// What the periodic work did, logged once a minute (`idle_report.rs`).
    pub(crate) idle: idle_report::IdleReport,
    pub(super) group_files: group_files::Area,
    pub(super) group_members: group_members::Area,
    /// What a phone app in the background lets go of.
    pub(crate) rest: rest::Rest,
    /// Answered once the thread has closed the store (shutdown).
    stopped: Option<Sender<()>>,
}

/// How often the views are brought up to date at most (`State::views_at`).
const VIEWS_EVERY: Duration = Duration::from_millis(100);
/// Calls of the apps that wait are answered one after the other for this long before anything else has its turn.
const ASKED_TOGETHER: Duration = Duration::from_millis(100);
/// The loop's shortest wait after a pass that received nothing: a time left in the past by mistake costs at most 200
/// passes a second, never a core (`run`).
const FLOOR: Duration = Duration::from_millis(5);
/// How often holding the loop at `FLOOR` is logged at most, and after how many passes in a row (one alone is a time
/// met exactly as the pass ran, cleared by the next).
const FLOOR_LOG_EVERY: Duration = Duration::from_secs(60);
const FLOOR_LOG_AFTER: u32 = 10;

// A form waits for its local commit as well as its initial request. Both get the same
// turn, ahead of incoming file chunks. Network replies stay in their usual order.
fn for_app(input: &Input) -> bool {
    match input {
        Input::Intent(..) | Input::Connected(_) | Input::Disconnected(_) => true,
        #[cfg(feature = "feedback")]
        Input::FeedbackSaved(_) => true,
        _ => false,
    }
}

/// Takes everything that waits out of `inbox` and answers the apps' calls in it, in their order (with an app's coming
/// and going among them) and past what came over the links: the pieces of an arriving file are many, and a call behind them waited for a whole pass after each batch.
/// Before those, because they open a batch in the store. Whether there was a call.
fn answer_apps(state: &mut State, inbox: &Receiver<Input>, later: &mut std::collections::VecDeque<Input>) -> bool {
    let since = std::time::Instant::now();
    let (mut at, mut answered) = (0, false);
    loop {
        later.extend(inbox.try_iter());
        while let Some(input) = later.get(at) {
            match input {
                _ if for_app(input) => {
                    if since.elapsed() >= ASKED_TOGETHER {
                        return answered;
                    }
                    if let Some(input) = later.remove(at) {
                        state.handle(input);
                        answered = true;
                    }
                }
                Input::Shutdown(_) => return answered,
                _ => at += 1,
            }
        }
        match inbox.try_recv() {
            Ok(input) => later.push_back(input),
            Err(_) => return answered,
        }
    }
}

fn run(mut state: State, inbox: Receiver<Input>) {
    #[cfg(feature = "online")]
    state.refresh_links();
    state.boost_launched();
    state.start_nearby();
    plugins::resume(&mut state);
    state.resume_group_distribution();
    let mut later = std::collections::VecDeque::new();
    let mut ticked = std::time::Instant::now();
    // The last pass received nothing (its wait ran out): due again at once means a time nothing clears.
    let mut woke_by_time = false;
    let (mut floored, mut floor_logged): (u32, Option<std::time::Instant>) = (0, None);
    let mut in_a_row = 0u32;
    loop {
        // What the apps ask for is answered before the views are made again, which with many chats takes longer than all
        // the answers together.
        let answered = answer_apps(&mut state, &inbox, &mut later);
        // The next deadline any timer has, or the periodic work's next turn (four times a second while anything moves,
        // once a second while idle: `State::tick_every`).
        let tick_every = state.tick_every();
        let mut wait = state.next_wakeup().min(tick_every.saturating_sub(ticked.elapsed()));
        if let Some(delay) = state.group_wakeup() {
            wait = wait.min(delay);
        }
        if state.dirty {
            let since = state.views_at.map_or(VIEWS_EVERY, |at| at.elapsed());
            wait = wait.min(VIEWS_EVERY.saturating_sub(since));
        }
        if let Some(due) = state.views_due {
            wait = wait.min(due.saturating_duration_since(std::time::Instant::now()));
        }
        if woke_by_time && !answered && later.is_empty() && wait.is_zero() {
            wait = FLOOR;
            floored += 1;
            in_a_row += 1;
            if in_a_row >= FLOOR_LOG_AFTER && floor_logged.is_none_or(|at| at.elapsed() >= FLOOR_LOG_EVERY) {
                crate::log!(
                    "service loop: due again at once with nothing received, {in_a_row} passes in a row ({floored} \
                     since last said); waiting {} ms each time; past due: {}",
                    FLOOR.as_millis(),
                    state.past_due()
                );
                floor_logged = Some(std::time::Instant::now());
                floored = 0;
            }
        } else {
            in_a_row = 0;
        }
        let next = match later.pop_front() {
            Some(input) => Ok(input),
            None if answered => inbox.recv_timeout(Duration::ZERO),
            None => inbox.recv_timeout(wait),
        };
        woke_by_time = !answered && matches!(next, Err(RecvTimeoutError::Timeout));
        match next {
            Ok(input) => {
                let link = matches!(input, Input::Link(_));
                let asked = matches!(input, Input::Intent(..));
                if !state.handle(input) {
                    break;
                }
                if asked {
                    answer_apps(&mut state, &inbox, &mut later);
                }
                // Bytes already read from the links are handled before the sessions run, so what they carry (a
                // burst of small files) shares one store batch and one flush per session (ADR 0018 § 9.3).
                for _ in 0..64 {
                    if !link {
                        break;
                    }
                    match later.pop_front().map_or_else(|| inbox.try_recv(), Ok) {
                        Ok(Input::Link(event)) => state.link_event(event),
                        Ok(other) => {
                            later.push_front(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        state.idle.pass();
        state.pump_groups_if_due();
        // Also while a copy's bytes never let the inbox time out (staged dials, reconsider).
        if ticked.elapsed() >= state.tick_every() || state.tick_due() {
            ticked = std::time::Instant::now();
            state.tick();
        }
        state.service_sessions();
        state.call_news();
        let moving_now = state.meter.borrow().moving_sessions(szfriends_core::session::monotonic_now().as_secs_f64());
        if moving_now != state.moving_shown {
            state.moving_shown = moving_now;
            state.changed();
        }
        let carrying_now =
            state.meter.borrow().carrying_sessions(szfriends_core::session::monotonic_now().as_secs_f64());
        if carrying_now != state.carrying_shown {
            state.carrying_shown = carrying_now;
            state.changed();
        }
        if state.note_settled() {
            state.changed();
        }
        if state.read_paths(szfriends_core::session::monotonic_now().as_secs_f64()) {
            state.changed();
        }
        let waiting_now = state.meter.borrow().waiting(szfriends_core::session::monotonic_now().as_secs_f64());
        if waiting_now != state.waiting_shown {
            state.waiting_shown = waiting_now;
            state.changed();
        }
        #[cfg(feature = "online")]
        if state.mailbox.takes_mail() != state.host_shown {
            state.host_shown = !state.host_shown;
            state.changed();
        }
        state.look_at_shown_files();
        plugins::pass(&mut state);
        state.group_files_pass();
        folders::carry::pass(&mut state);
        stickers::pass(&mut state);
        #[cfg(feature = "feedback")]
        state.channels_carried();
        #[cfg(feature = "translate")]
        state.translate_pass();
        state.notify_pass(state.dirty);
        if state.dirty {
            state.thumbnails_pass();
        }
        // Only while a copy moves; otherwise every change shows at once. (The 40 s stall once blamed on the throttle
        // in szfriends-interop's pulls test was the friend's Get again slot, held for a minute after a serve by
        // blocks: AgainServer::finished_serving. The throttle only moved the timing that let the friend serve.)
        let moving = state.sessions.moving();
        if state.dirty && (!moving || state.views_at.is_none_or(|at| at.elapsed() >= VIEWS_EVERY)) {
            state.dirty = false;
            state.views_at = Some(std::time::Instant::now());
            state.schedule_sync_capture();
            state.update_views(true);
        } else if state.views_due.is_some_and(|due| due <= std::time::Instant::now()) {
            state.update_views(false);
        }
        state.busy.store(moving, Ordering::SeqCst);
    }
    // The store is closed before shutdown is answered, so whoever waited may reopen or remove it at once.
    let stopped = state.stopped.take();
    drop(state);
    if let Some(done) = stopped {
        let _ = done.send(());
    }
}

/// The platform's key store, behind the generic manager.
struct Keys(Box<dyn KeyStore>);

impl KeyStore for Keys {
    fn secret(&self, name: &str) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, szfriends_identity::IdentityError> {
        self.0.secret(name)
    }

    fn store(&self, name: &str, secret: &[u8]) -> Result<(), szfriends_identity::IdentityError> {
        self.0.store(name, secret)
    }

    fn delete(&self, name: &str) -> Result<(), szfriends_identity::IdentityError> {
        self.0.delete(name)
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

#[path = "state.rs"]
mod state;
