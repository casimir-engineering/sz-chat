//! Dialing the addresses a device was last known at (ADR 0032): a friend something waits for, one whose link an app in
//! front shows (plugins/link.rs), or another of our devices, with no session or one that leaves our messages unanswered. Every address it said over an authenticated
//! session (LAN and public, IPv4 and IPv6) is asked at once over iroh, without waiting for the LAN's discovery or the
//! Friends host, and never over a relay (`known.rs` dials addresses a code or a request gave). Whoever holds the address now cannot answer unless it holds the device's iroh key, and IK then proves the Friends
//! identity. Both sides do it, so a phone a push just woke reaches the computer, or the computer the phone.
//!
//! A try is a few datagrams within [`WITHIN`]. While something waits it is made again after 1, 2, 4, then every 5 s; from
//! the [`EAGER`]th in a row that met nobody, ever later, up to every 5 minutes (30 s while the person looks at the
//! conversation). For our own devices otherwise: up to every 10 minutes, and never from a phone app in the background,
//! where even something waiting is tried once a minute at most. At once after a wake or a network change, and when the
//! app is in front again.
//!
//! Never from a phone to a released computer whose online attempt it is answering: that attempt takes the first
//! connection that comes for its own, whichever of our dials made it (`szfriends_iroh::connecting`).

use std::collections::{HashMap, HashSet};
#[cfg(feature = "quic")]
use std::net::SocketAddr;
use std::time::Duration;

use szfriends_core::nearby::Method;
use szfriends_core::store::{unix_now, Relation};
use szfriends_core::wire::RouteMethod;

use super::{DialPlan, Purpose};
use crate::nearby::quic::book;
#[cfg(feature = "quic")]
use crate::nearby::quic::is_local;
use crate::nearby::stream::LinkStream;
use crate::service::routes::own_key;
use crate::service::State;

/// How long one try lasts.
const WITHIN: Duration = Duration::from_secs(3);
/// How many tries in a row that met nobody still come every [`WAITING_MOST`] at least (about a minute's).
const EAGER: u32 = 12;
/// The longest wait between tries while something waits: at first, then with the person looking on, and without.
const WAITING_MOST: f64 = 5.0;
const LOOKING_MOST: f64 = 30.0;
const UNSEEN_MOST: f64 = 300.0;
/// The shortest in a phone app in the background, unless a push just woke it.
const BACKGROUND_LEAST: f64 = 60.0;
/// The longest with nothing waiting (our own devices).
const IDLE_MOST: f64 = 600.0;
/// The endpoint such a dial names (no adapter knows it).
pub(super) const ENDPOINT: &str = "known addresses";
/// A push that says nothing of who wrote wakes toward this many friends, the latest first.
const WOKEN_FOR: usize = 8;
/// For how long after such a push.
const WOKEN: f64 = 10.0;
/// An app that is back goes to its latest friends this often at most, and to this many of their devices over the
/// Internet, for as long as the Friends host may take to answer.
const GREET_APART: f64 = 30.0;
#[cfg(feature = "online")]
const GREET_DEVICES: usize = 8;
#[cfg(feature = "online")]
const GREET_WITHIN: f64 = 20.0;
/// A lost connection is asked for again at once this often at most: their side may close each one.
#[cfg(feature = "online")]
const ASK_APART: f64 = 10.0;

#[derive(Clone, Copy, Debug)]
struct Tried {
    at: f64,
    failures: u32,
    generation: u64,
}

#[derive(Debug, Default)]
pub struct LastKnown {
    tried: HashMap<[u8; 32], Tried>,
    /// When to look again (`None`: when something changes).
    pub(super) due: Option<f64>,
    /// Until when a push that says nothing of who wrote has the latest friends tried.
    woken_until: f64,
    /// Until when a push has this app try as if it were in front.
    awake_until: f64,
    /// When this app last told its friends that it is back, and until when it still does over the Internet.
    greeted_at: f64,
    greet_until: f64,
    /// The devices it went to for that alone.
    greeted: HashSet<[u8; 32]>,
    /// When a lost Internet connection to each device was last asked for again at once.
    asked_again: HashMap<[u8; 32], f64>,
}

struct Target {
    device: [u8; 32],
    waiting: bool,
    /// The person has the conversation in front of them.
    looking: bool,
    plan: DialPlan,
}

/// How long after the last of `failures` tries in a row that met nobody the next one comes.
fn pause(target: &Target, failures: u32, background: bool) -> f64 {
    let doubled = |from: u32| 2f64.powi(failures.saturating_sub(from).min(16) as i32);
    let wait = match (target.waiting, failures <= EAGER) {
        (true, true) => doubled(1).min(WAITING_MOST),
        (true, false) => (WAITING_MOST * doubled(EAGER)).min(if target.looking { LOOKING_MOST } else { UNSEEN_MOST }),
        (false, _) => doubled(1).min(IDLE_MOST),
    };
    if background { wait.max(BACKGROUND_LEAST) } else { wait }
}

fn plan(purpose: Purpose, name: String, options: szfriends_core::session::HandshakeOptions) -> DialPlan {
    let device = options.expected_identity.unwrap_or_default();
    DialPlan {
        method: Method::Network,
        endpoint: ENDPOINT.to_owned(),
        route: RouteMethod::Lan,
        purpose,
        options,
        conversation: Some(name),
        probe: true,
        request_token: None,
        attempt_key: None,
        dial_key: format!("last-known|{}", crate::service::hex(&device)),
        lane: None,
    }
}

impl State {
    /// Something new waits, or a device may have come back: look at the next beat of the loop.
    pub(crate) fn last_known_soon(&mut self) {
        self.nearby.last_known.due = Some(0.0);
    }

    /// The app is in front again: every wait starts over.
    pub(crate) fn last_known_again(&mut self) {
        self.nearby.last_known.tried.clear();
        #[cfg(feature = "online")]
        self.nearby.doubled.clear();
        self.last_known_soon();
        self.known_again();
    }

    /// The app started, or is in front again: its latest friends hear of it now, not when somebody writes or calls. Until
    /// then a friend may still hold the connection of its last run, or find nobody and wait.
    pub(crate) fn greet_friends(&mut self) {
        let now = unix_now();
        if (now - self.nearby.last_known.greeted_at).abs() < GREET_APART {
            return;
        }
        self.nearby.last_known.greeted_at = now;
        self.nearby.last_known.woken_until = now + WOKEN;
        self.last_known_soon();
        #[cfg(feature = "online")]
        {
            // Woken by a push, not opened by its person: that one message or call is what it is up for.
            if crate::service::routes::phone() && self.nearby.last_known.awake_until > now {
                return;
            }
            self.nearby.last_known.greet_until = now + GREET_WITHIN;
            self.greet_online();
        }
    }

    /// The same over the Internet, once the Friends host is there.
    #[cfg(feature = "online")]
    pub(crate) fn greet_online(&mut self) {
        let Some(online) = self.online.as_ref().filter(|o| o.is_available()) else { return };
        if self.nearby.last_known.greet_until < unix_now() || self.mobile_data_off() || self.phone_in_background() {
            return;
        }
        self.nearby.last_known.greet_until = 0.0;
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        let friends = people.into_iter().filter(|p| p.relation == Relation::Friend && !p.key_change_pending);
        let away = friends.take(WOKEN_FOR).filter(|p| self.sessions.live_for(&p.conversation_id).is_none());
        let devices = away.flat_map(|p| {
            let others = self.friend_other_devices(&p);
            p.identity_key.into_iter().chain(others.into_iter().map(|d| d.device_key))
        });
        let devices: Vec<_> = devices.take(GREET_DEVICES).collect();
        for device in &devices {
            online.online.reach_now(*device);
        }
        self.nearby.last_known.greeted = devices.into_iter().collect();
    }

    /// Whether an attempt with `device` that met nobody was only this app's greeting, or one a call has replaced: neither
    /// says to the person that a friend was not reached.
    #[cfg(feature = "online")]
    pub(crate) fn only_greeted(&mut self, person: &szfriends_core::store::Person, device: &[u8; 32]) -> bool {
        let greeted = self.nearby.last_known.greeted.remove(device);
        let conversation = &person.conversation_id;
        self.calls.dialing(conversation)
            || (greeted && !self.has_deliverable(person) && !self.link_shown(conversation) && !self.notify_focused(conversation))
    }

    #[cfg(feature = "online")]
    pub(crate) fn ask_again(&mut self, device: &[u8; 32]) -> bool {
        let now = unix_now();
        let last = self.nearby.last_known.asked_again.get(device);
        let due = last.is_none_or(|at| (now - at).abs() >= ASK_APART);
        if due {
            self.nearby.last_known.asked_again.insert(*device, now);
        }
        due
    }

    /// Retry known addresses for pending work and our other devices. Only a wake from an
    /// unidentified sender also searches recent friends with nothing pending.
    #[cfg_attr(not(feature = "online"), allow(dead_code))]
    pub(crate) fn last_known_wake(&mut self, targeted: bool) {
        self.rest_interrupted();
        self.nearby.last_known.tried.clear();
        self.nearby.last_known.awake_until = unix_now() + WOKEN;
        if crate::service::routes::phone() {
            self.nearby.last_known.greet_until = 0.0;
        }
        if !targeted {
            self.nearby.last_known.woken_until = unix_now() + WOKEN;
        }
        self.last_known_tick(unix_now());
    }

    pub(super) fn last_known_tick(&mut self, now: f64) {
        if self.nearby.last_known.due.is_some_and(|due| due > now) && self.nearby.last_known.woken_until < now {
            return;
        }
        self.nearby.last_known.due = None;
        if self.nearby.shut_down || super::dial::TEST_BLUETOOTH_ONLY || crate::nearby::quic::port().is_none() {
            return;
        }
        let generation = self.routes.generation();
        let background = self.phone_in_background() && self.nearby.last_known.awake_until < now;
        for target in self.last_known_targets(now) {
            if background && !target.waiting {
                continue;
            }
            #[cfg(feature = "quic")]
            if szfriends_iroh::connecting(&target.device) {
                self.last_known_due(now + 1.0);
                continue;
            }
            let next = self
                .nearby
                .last_known
                .tried
                .get(&target.device)
                .filter(|t| t.generation == generation)
                .map_or(now, |t| t.at + pause(&target, t.failures, background));
            if next > now {
                self.last_known_due(next);
            } else if !self.nearby.dialing.contains(&target.plan.dial_key) && self.last_known_dial(target.plan) {
                let tried = self.nearby.last_known.tried.entry(target.device).or_insert(Tried { at: now, failures: 0, generation });
                *tried = Tried { at: now, failures: if tried.generation == generation { tried.failures } else { 0 }, generation };
            }
        }
    }

    fn last_known_due(&mut self, at: f64) {
        self.nearby.last_known.due = Some(self.nearby.last_known.due.map_or(at, |due| due.min(at)));
    }

    /// Who to reach now: friends with no session and something waiting, our own devices with none.
    fn last_known_targets(&self, now: f64) -> Vec<Target> {
        let mut out = Vec::new();
        let woken = self.nearby.last_known.woken_until > now;
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        let friends = people.into_iter().filter(|p| p.relation == Relation::Friend && !p.key_change_pending);
        for (index, person) in friends.enumerate() {
            let conversation = &person.conversation_id;
            let answers = self.sessions.live_for(conversation).is_some_and(|id| !self.unanswered(id));
            if answers || self.nearby.kept_elsewhere.contains_key(conversation) {
                continue;
            }
            let waiting = self.calls.dialing(conversation)
                || (self.has_deliverable(&person) && !self.left_to_mailbox(&person))
                || !self.store.unfinished_incoming_transfers(conversation).unwrap_or_default().is_empty()
                || self.link_shown(conversation);
            if !waiting && !(woken && index < WOKEN_FOR) {
                continue;
            }
            let looking = self.notify_focused(conversation) || self.link_shown(conversation);
            if let (Some(device), true) = (person.identity_key, person.static_key.is_some()) {
                let options = self.ik_options(&person, RouteMethod::Lan);
                let plan = plan(Purpose::Friend, conversation.clone(), options);
                out.push(Target { device, waiting: true, looking, plan });
            }
            for other in self.friend_other_devices(&person) {
                let device = other.device_key;
                if let Some(options) = self.friend_device_options(&person, &device, RouteMethod::Lan) {
                    let plan = plan(Purpose::Friend, conversation.clone(), options);
                    out.push(Target { device, waiting: true, looking, plan });
                }
            }
        }
        if self.sync_active() {
            for device in self.devices.engine.other_device_keys(&self.store) {
                if self.own_device_live_link(&device).is_some() || self.left_alone(&device, None) {
                    continue;
                }
                if let Some(options) = self.own_device_options(&device, RouteMethod::Lan) {
                    let plan = plan(Purpose::OwnDevice, own_key(&device), options);
                    out.push(Target { device, waiting: woken, looking: false, plan });
                }
            }
        }
        out
    }

    /// Where `device` was last known, without what this side cannot or must not use now. A private address counts only
    /// on the network this side is on: elsewhere it is somebody else's device, or nobody's.
    #[cfg(feature = "quic")]
    fn last_known_addresses(&self, key: &str, addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
        let lan = !self.lan_blocked_for(Some(key)) && !super::super::routes::off_lan(&self.routes.local);
        #[cfg(feature = "online")]
        let internet = !self.mobile_data_off();
        #[cfg(not(feature = "online"))]
        let internet = true;
        let usable = |at: &SocketAddr| match (at.ip().is_loopback(), is_local(at.ip())) {
            // Only a test home's.
            (true, _) => true,
            (_, true) => lan && self.on_this_network(*at),
            (_, false) => internet,
        };
        addresses.into_iter().filter(|a| a.port() != 0 && usable(a)).collect()
    }

    #[cfg(feature = "quic")]
    fn on_this_network(&self, at: SocketAddr) -> bool {
        if szfriends_iroh::on_local_network(at.ip()) {
            return true;
        }
        // A link-local address reads as on every LAN: it says nothing of which one it was.
        let anywhere = match at.ip() {
            std::net::IpAddr::V4(v4) => v4.is_link_local(),
            std::net::IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
        };
        match self.path_route(Some(at)) {
            RouteMethod::PeerToPeerWifi => true,
            route => route == RouteMethod::Lan && !anywhere,
        }
    }

    /// `false`: nothing to dial.
    #[cfg(feature = "quic")]
    fn last_known_dial(&mut self, plan: DialPlan) -> bool {
        let Some(device) = plan.options.expected_identity else { return false };
        let Some(peer) = book::get(&device) else { return false };
        let addresses = self.last_known_addresses(plan.conversation.as_deref().unwrap_or_default(), peer.addrs);
        if addresses.is_empty() {
            return false;
        }
        let dial = self.nearby.next_dial_id();
        self.nearby.dialing.insert(plan.dial_key.clone());
        self.trace_dial(&plan, Some(dial), &format!("opening: {} address(es) it was last known at", addresses.len()));
        crate::service::path_log::try_begins(&dial.to_be_bytes(), plan.route);
        self.nearby.dials.insert(dial, plan);
        let input = self.input.clone();
        std::thread::spawn(move || {
            let stream = szfriends_iroh::connect_direct(&device, peer.id, addresses, WITHIN).ok().map(LinkStream::Quic);
            let _ = input.send(crate::service::Input::Nearby(crate::nearby::Event::Dialed { dial, stream }));
        });
        true
    }

    #[cfg(not(feature = "quic"))]
    fn last_known_dial(&mut self, _plan: DialPlan) -> bool {
        let _ = (WITHIN, book::get);
        false
    }

    /// Such a dial ended: the route it runs on when it connected, by the address that answered. `None`: a session came
    /// up meanwhile, and it is not needed.
    pub(super) fn last_known_dialed(&mut self, plan: &mut DialPlan, stream: Option<&LinkStream>) -> bool {
        let Some(device) = plan.options.expected_identity else { return false };
        // Our online attempt with it began meanwhile: this connection says nothing on its stream and goes, and the try
        // counts for nothing.
        #[cfg(feature = "quic")]
        if szfriends_iroh::connecting(&device) {
            self.last_known_soon();
            return false;
        }
        if let Some(tried) = self.nearby.last_known.tried.get_mut(&device) {
            tried.failures = if stream.is_some() { 0 } else { tried.failures + 1 };
            tried.at = unix_now();
        }
        self.last_known_soon();
        #[cfg(feature = "quic")]
        if let Some(LinkStream::Quic(stream)) = stream {
            let lan = match stream.via() {
                Some(crate::nearby::quic::Via::Direct(address)) => is_local(address.ip()),
                _ => false,
            };
            #[cfg(feature = "netsim")]
            let lan = lan && !crate::netsim::lan_elsewhere();
            plan.route = if lan { RouteMethod::Lan } else { RouteMethod::Internet };
            plan.options.route = plan.route;
        }
        let live = match plan.purpose {
            Purpose::OwnDevice => self.own_device_live_link(&device),
            _ => plan.conversation.as_deref().and_then(|c| self.sessions.live_for(c)),
        };
        if let Some(id) = live {
            if stream.is_none() || !self.unanswered(id) {
                return false;
            }
            // The device answers here and not there: what waits on the old session goes on this one, which joins its
            // group, or takes its place when it runs on the same route: once it is up, and if the old one still does
            // not answer then (`attach`). What the old one still brings until then counts.
            if !self.runs_all_routes(id) || self.group_has_route(id, plan.route) {
                if let Some(s) = self.sessions.map.get_mut(&id) {
                    s.meta.replaceable = true;
                }
            }
        }
        stream.is_some()
    }
}
