//! Mobile data (owner's design 2026-12-05: every usable route stays open and carries together; cellular carries like
//! any other route; the relay only when no direct route delivers). Settings' "Use mobile data", phones only, on by
//! default (`notify::prefs`):
//!
//! - **On, Android, with Wi-Fi or a cable up**: the plugin holds a request for the phone's cellular network
//!   (`CellularPath.kt`), a second iroh endpoint runs with its UDP sockets bound to that network
//!   (`szfriends_iroh::cellular`), and each friend's group with a file moving gets one more lane over it, dialed by
//!   this phone to the friend's iroh endpoint (the addresses its STATUS gave, the relay only to meet for the hole
//!   punch). The lane carries only while its path is direct; it closes once nothing has moved for a while, and is
//!   dialed again (later each time in a row it did not stand) while a file moves. Android refuses the binding while a
//!   VPN keeps the app in, unless that VPN allows going around it: said once, and nothing is tried again until the VPN
//!   changes.
//! - **Off**: no request, no second endpoint, its lanes closed at once (the transfer goes on over the rest of the
//!   group). While mobile data is the phone's only network, the Internet and relay routes are blocked (the planner's
//!   `MobileDataOff`), nothing is asked of the online driver, and a session on either is closed as it comes. Bluetooth,
//!   the LAN and direct Wi-Fi carry as before.

#[cfg(feature = "quic")]
use std::collections::HashMap;
#[cfg(feature = "quic")]
use std::time::Duration;
use std::time::Instant;

use szfriends_core::wire::status::flag;
#[cfg(feature = "quic")]
use szfriends_core::wire::status::vpn_flag;
use szfriends_core::wire::{CloseReason, RouteMethod};

use super::State;
use crate::log;

/// How often the platform is asked and the sockets bound again (iroh binds them anew after a network change).
#[cfg(feature = "quic")]
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// A lane over mobile data connects, and finds its direct path, within this.
#[cfg(feature = "quic")]
const DIAL_WITHIN: Duration = Duration::from_secs(10);
/// The wait before dialing a group's lane again, doubled each time in a row it did not stand, up to the most.
#[cfg(feature = "quic")]
const REDIAL_FIRST: Duration = Duration::from_secs(5);
#[cfg(feature = "quic")]
const REDIAL_MOST: Duration = Duration::from_secs(120);
/// A lane over mobile data closes once nothing moved in its group for this long.
#[cfg(feature = "quic")]
const IDLE_FOR: Duration = Duration::from_secs(30);
/// The dial key of a group's lane over mobile data, before its first session's id.
const DIAL_KEY: &str = "cellular|";

const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// One group's lane over mobile data.
#[cfg(feature = "quic")]
#[derive(Debug)]
struct Group {
    /// When it may be dialed next.
    next_dial: Instant,
    /// Dials in a row that did not stand.
    failures: u32,
    /// When something last moved in the group.
    moving_at: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct CellularArea {
    /// When the platform was last asked.
    #[cfg(feature = "quic")]
    looked_at: Option<Instant>,
    /// The network the endpoint's sockets are bound to, and its interface.
    #[cfg(feature = "quic")]
    bound: Option<(u64, String)>,
    /// The VPN (as the platform describes it) that refused the binding: not tried again while it stays.
    #[cfg(feature = "quic")]
    refused_by_vpn: Option<String>,
    /// The network whose binding failed otherwise: not tried again while it stays.
    #[cfg(feature = "quic")]
    failed_on: Option<u64>,
    /// The platform's refusal of the request, as last said.
    #[cfg(feature = "quic")]
    request_refused: Option<String>,
    /// Whether the platform was last told to hold the request (it is not told again to release it).
    #[cfg(feature = "quic")]
    asked: bool,
    /// By group (its first session's id).
    #[cfg(feature = "quic")]
    groups: HashMap<u64, Group>,
    /// Whether the Internet and relay routes were blocked at the last pass.
    blocked: bool,
}

/// Whether this phone's only network is mobile data: neither Wi-Fi nor a cable, or the system's default network is
/// mobile data (a Wi-Fi without the Internet).
fn cellular_only(state: &State) -> bool {
    let local = &state.routes.local;
    let alone = local.has(flag::CELLULAR) && !local.has(flag::WIFI) && !local.has(flag::ETHERNET);
    alone || state.routes.platform.default_cellular == Some(true)
}

impl State {
    /// "Use mobile data" is off and mobile data is this phone's only network: no Internet or relay route.
    pub(crate) fn mobile_data_off(&self) -> bool {
        PHONE && !self.notify.prefs.mobile_data && cellular_only(self)
    }

    /// Whether session `id` is a lane over mobile data.
    pub(crate) fn is_cellular_lane(&self, id: u64) -> bool {
        self.sessions.map.get(&id).and_then(|s| s.meta.dial_key.as_deref()).is_some_and(|k| k.starts_with(DIAL_KEY))
    }

    /// At every routes pass: the block while mobile data is off and alone, and the lanes over mobile data.
    pub(crate) fn mobile_data_pass(&mut self, now: Instant) {
        let blocked = self.mobile_data_off();
        if blocked != self.cellular.blocked {
            self.cellular.blocked = blocked;
            log!(
                "mobile data: {}",
                if blocked {
                    "the only network, and Use mobile data is off: no Internet or relay route"
                } else {
                    "the Internet and relay routes may carry again"
                }
            );
            self.reach_online();
        }
        if blocked {
            let carrying: Vec<u64> = self
                .sessions
                .map
                .iter()
                .filter(|(_, s)| !s.channel.is_closed())
                .filter(|(_, s)| matches!(s.meta.race_route(&s.channel), RouteMethod::Internet | RouteMethod::Relay))
                .map(|(id, _)| *id)
                .collect();
            for id in carrying {
                log!("session #{id} closed: Use mobile data is off, and mobile data is this phone's only network");
                self.close(id, CloseReason::Normal);
            }
        }
        #[cfg(feature = "quic")]
        self.cellular_beside(now);
        #[cfg(not(feature = "quic"))]
        let _ = now;
    }

    /// The switch was turned: at once, not at the next look.
    pub(crate) fn mobile_data_switched(&mut self) {
        log!("mobile data: Use mobile data turned {}", if self.notify.prefs.mobile_data { "on" } else { "off" });
        #[cfg(feature = "quic")]
        {
            self.cellular.looked_at = None;
            self.cellular.failed_on = None;
        }
        self.mobile_data_pass(Instant::now());
    }

    /// Friends stops: the second endpoint and the request with it.
    pub(crate) fn mobile_data_stop(&mut self) {
        #[cfg(feature = "quic")]
        {
            self.cellular_close("Friends stopped");
            let _ = crate::nearby::cellular::want(false);
            self.cellular.asked = false;
        }
    }
}

#[cfg(feature = "quic")]
impl State {
    /// What the platform's VPN looks like now, to know when one that refused us changed.
    fn vpn_now(&self) -> String {
        format!("{:?} {:?}", self.routes.platform.vpn, self.routes.platform.vpn_interfaces)
    }

    fn cellular_beside(&mut self, now: Instant) {
        let due = self.cellular.looked_at.is_none_or(|at| now.saturating_duration_since(at) >= LOOK_EVERY);
        if !due {
            return;
        }
        self.cellular.looked_at = Some(now);
        let vpn = self.vpn_now();
        if self.cellular.refused_by_vpn.as_ref().is_some_and(|refused| *refused != vpn) {
            self.cellular.refused_by_vpn = None;
        }
        let local = &self.routes.local;
        let beside = (local.has(flag::WIFI) || local.has(flag::ETHERNET)) && !cellular_only(self);
        // A VPN that holds this app and says it may not go around it refuses any other network: not even tried.
        let platform_vpn = self.routes.platform.vpn;
        let vpn_refuses = platform_vpn.is_some_and(|v| v.active() && !v.has(vpn_flag::BYPASSABLE));
        let switched_on = crate::nearby::cellular::switch_shown() && self.notify.prefs.mobile_data;
        if vpn_refuses && beside && switched_on && self.cellular.refused_by_vpn.is_none() {
            log!("cellular beside Wi-Fi: not allowed by this phone's VPN");
            self.cellular.refused_by_vpn = Some(vpn.clone());
        }
        let wanted = switched_on
            && !self.nearby.shut_down
            && szfriends_iroh::running()
            && self.cellular.refused_by_vpn.is_none()
            && !self.rests_from_connections();
        let answer = if wanted || self.cellular.asked {
            let Some(answer) = crate::nearby::cellular::want(wanted) else { return };
            self.cellular.asked = wanted;
            answer
        } else {
            crate::nearby::cellular::Answer::None
        };
        let network = match answer {
            crate::nearby::cellular::Answer::Up(network) if wanted && beside => Some(network),
            crate::nearby::cellular::Answer::Refused(why) => {
                if self.cellular.request_refused.as_deref() != Some(why.as_str()) {
                    log!("cellular beside Wi-Fi: the system refused the request for mobile data ({why})");
                    self.cellular.request_refused = Some(why);
                }
                None
            }
            _ => None,
        };
        let why = if !self.notify.prefs.mobile_data {
            "Use mobile data is off"
        } else if self.cellular.refused_by_vpn.is_some() {
            "not allowed by this phone's VPN"
        } else if self.rests_from_connections() {
            "the phone rests"
        } else if !beside {
            "no Wi-Fi beside it"
        } else {
            "mobile data is gone"
        };
        match network.filter(|n| self.cellular.failed_on != Some(n.handle)) {
            Some(network) => self.cellular_open(network, &vpn),
            None => self.cellular_close(why),
        }
        if self.cellular.bound.is_some() {
            self.cellular_lanes(now);
        }
    }

    /// The second endpoint runs with its sockets on `network` (started, and bound again: iroh binds them anew after a
    /// network change).
    fn cellular_open(&mut self, network: crate::nearby::cellular::CellularNetwork, vpn: &str) {
        let port = match szfriends_iroh::cellular::port() {
            Some(port) => port,
            None => {
                let mut secret = [0u8; 32];
                szfriends_core::crypto::random_bytes(&mut secret);
                match szfriends_iroh::cellular::start(secret) {
                    Ok(port) => port,
                    Err(error) => {
                        log!("cellular beside Wi-Fi: the endpoint did not start ({error})");
                        self.cellular.failed_on = Some(network.handle);
                        return;
                    }
                }
            }
        };
        let interface = network.interface.clone().unwrap_or_else(|| "mobile data".to_owned());
        match crate::nearby::cellular::bind(port, network.handle) {
            Ok(sockets) => {
                if self.cellular.bound.as_ref().map(|(handle, _)| *handle) != Some(network.handle) {
                    log!("cellular path open on {interface} beside Wi-Fi: UDP port {port}, {sockets} socket(s) bound");
                    self.cellular.bound = Some((network.handle, interface));
                    // What iroh found before the binding went out over Wi-Fi: it looks again from mobile data.
                    szfriends_iroh::cellular::network_changed();
                }
            }
            Err(errno) => {
                szfriends_iroh::cellular::stop();
                if errno == crate::nearby::cellular::REFUSED_BY_VPN {
                    log!("cellular beside Wi-Fi: not allowed by this phone's VPN");
                    self.cellular.refused_by_vpn = Some(vpn.to_owned());
                } else {
                    log!("cellular beside Wi-Fi: the sockets could not be bound to {interface} (errno {errno})");
                    self.cellular.failed_on = Some(network.handle);
                }
                self.cellular_close("the binding was refused");
            }
        }
    }

    /// The lanes over mobile data close at once and the second endpoint stops.
    fn cellular_close(&mut self, why: &str) {
        let lanes: Vec<u64> = self.sessions.map.keys().copied().filter(|id| self.is_cellular_lane(*id)).collect();
        for id in lanes {
            self.close(id, CloseReason::Normal);
        }
        self.cellular.groups.clear();
        if szfriends_iroh::cellular::running() {
            szfriends_iroh::cellular::stop();
        }
        if let Some((_, interface)) = self.cellular.bound.take() {
            log!("cellular path closed on {interface}: {why}");
        }
    }

    /// Each friend's group with a file moving gets a lane over mobile data; one idle for a while, or whose path left
    /// mobile data for the relay, closes.
    fn cellular_lanes(&mut self, now: Instant) {
        // The lanes over mobile data standing now, by group.
        let mut standing: HashMap<u64, Vec<u64>> = HashMap::new();
        for (id, session) in &self.sessions.map {
            if session.channel.is_closed() || !self.is_cellular_lane(*id) {
                continue;
            }
            // Over the relay its bytes would leave on Wi-Fi (closed below): the relay is for when no direct route
            // delivers.
            let direct = session.meta.iroh_path.as_ref().is_none_or(|path| (path.0)().is_some());
            if session.channel.is_established() && !direct {
                continue;
            }
            standing.entry(self.head_of(*id)).or_default().push(*id);
        }
        for (id, session) in &self.sessions.map {
            if session.channel.is_established() && !session.channel.is_closed() && self.is_cellular_lane(*id) {
                if let Some(group) = self.cellular.groups.get_mut(&self.head_of(*id)) {
                    group.failures = 0;
                }
            }
        }
        let gone: Vec<u64> = self
            .sessions
            .map
            .iter()
            .filter(|(id, s)| {
                self.is_cellular_lane(**id)
                    && s.channel.is_established()
                    && !s.channel.is_closed()
                    && s.meta.iroh_path.as_ref().is_some_and(|path| (path.0)().is_none())
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            log!("session #{id}: the lane over mobile data lost its direct path: closed");
            self.close(id, CloseReason::Normal);
        }
        let heads: Vec<u64> = self
            .sessions
            .groups
            .by_head
            .iter()
            .filter(|(_, group)| group.device.is_none())
            .map(|(head, _)| *head)
            .collect();
        self.cellular.groups.retain(|head, _| heads.contains(head));
        for head in heads {
            let moving = self.group_moving(head);
            let group =
                self.cellular.groups.entry(head).or_insert(Group { next_dial: now, failures: 0, moving_at: now });
            if moving {
                group.moving_at = now;
            }
            let idle = now.saturating_duration_since(group.moving_at) >= IDLE_FOR;
            let lanes = standing.remove(&head).unwrap_or_default();
            let dialing = self.nearby.dialing.contains(&format!("{DIAL_KEY}{head}"));
            if idle {
                for lane in lanes {
                    self.close(lane, CloseReason::Normal);
                }
                continue;
            }
            if moving && lanes.is_empty() && !dialing && now >= group.next_dial {
                let wait = REDIAL_FIRST.saturating_mul(1 << group.failures.min(5)).min(REDIAL_MOST);
                group.next_dial = now + wait;
                group.failures += 1;
                self.dial_cellular_lane(head);
            }
        }
    }

    /// Whether a file moves within the group of first session `head`, either way.
    fn group_moving(&self, head: u64) -> bool {
        let mut ids = vec![head];
        if let Some(group) = self.sessions.groups.by_head.get(&head) {
            ids.extend(group.lanes.live().map(|(lane, ..)| lane));
        }
        ids.iter().filter_map(|id| self.sessions.map.get(id)).any(|s| {
            !s.senders.is_empty()
                || !s.receivers.is_empty()
                || s.block_senders.keys().any(|t| self.still_moving(t))
                || !s.block_receivers.is_empty()
        })
    }

    /// One more lane of `head`'s group, over mobile data, to the friend's iroh endpoint.
    fn dial_cellular_lane(&mut self, head: u64) {
        use super::nearby::{DialPlan, Purpose};
        let Some(session) = self.sessions.map.get(&head) else { return };
        if !session.channel.is_established() || session.channel.is_closed() || session.meta.superseded {
            return;
        }
        let (Some(conversation), Some(remote_static)) =
            (session.conversation.clone(), session.channel.remote_static().copied())
        else {
            return;
        };
        if self.head_quiet(head, super::lanes::QUIET) {
            return;
        }
        let aes = session.channel.aes_lanes();
        let Some(person) = self.store.person_with_conversation(&conversation).ok().flatten() else { return };
        let Some(group) = self.sessions.groups.by_head.get(&head) else { return };
        let identity = *group.lanes.identity();
        // The friend's iroh endpoint and where it said it is (protocol 3 only).
        let Some(peer) = crate::nearby::quic::book::get(&identity) else { return };
        let target = szfriends_iroh::PeerAddr { id: peer.id, direct: peer.addrs, relay: szfriends_iroh::relay() };
        if target.direct.is_empty() && target.relay.is_none() {
            return;
        }
        let provisional = self.sessions.groups.provisional();
        let Some(group) = self.sessions.groups.by_head.get_mut(&head) else { return };
        let Some((_, token)) = group.lanes.reserve(provisional, RouteMethod::Internet) else { return };
        let mut options = self.ik_options(&person, RouteMethod::Internet);
        options.remote_static = Some(remote_static);
        options.expected_identity = Some(identity);
        options.request_token = None;
        options.lane = Some(token);
        if aes {
            options.cipher = szfriends_core::wire::NoiseCipher::AesGcm;
        }
        let plan = DialPlan {
            method: szfriends_core::nearby::Method::Network,
            endpoint: "mobile data".to_owned(),
            route: RouteMethod::Internet,
            purpose: Purpose::Lane,
            options,
            conversation: None,
            probe: false,
            request_token: None,
            attempt_key: None,
            dial_key: format!("{DIAL_KEY}{head}"),
            lane: Some((head, provisional)),
        };
        self.sessions.groups.head_of.insert(provisional, head);
        let dial = self.nearby.next_dial_id();
        self.nearby.dialing.insert(plan.dial_key.clone());
        self.trace_dial(&plan, Some(dial), "opening a lane over mobile data");
        self.nearby.dials.insert(dial, plan);
        let input = self.input.clone();
        std::thread::spawn(move || {
            let stream = match szfriends_iroh::cellular::connect(&target, DIAL_WITHIN) {
                Ok(stream) => Some(crate::nearby::stream::LinkStream::Quic(stream)),
                Err(error) => {
                    log!("lane over mobile data (dial #{dial}): {} address(es), no lane: {error}", target.direct.len());
                    None
                }
            };
            let _ = input.send(super::Input::Nearby(crate::nearby::Event::Dialed { dial, stream }));
        });
    }
}
