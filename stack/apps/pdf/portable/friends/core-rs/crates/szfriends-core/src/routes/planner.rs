//! The planner's evaluation (ADR 0027 § 2): inputs in, a plan out, no I/O. `friends/fixtures/routes/planner.json`'s
//! `about` states every rule exactly; this follows it line by line, and `tests/planner_scenarios.rs` runs its
//! scenarios.

use std::collections::BTreeMap;

use szfriends_wire::status::{flag, vpn_flag, Status};
use szfriends_wire::RouteMethod;

/// The work between the two devices, which sets how often the plan is evaluated and how soon a failed route is tried
/// again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Work {
    /// A transfer or pull moving, an offer or Download here waiting for bytes, things queued to deliver.
    Moving,
    /// Their conversation open in a view.
    Open,
    /// Nothing: an idle session, a sighting.
    #[default]
    Idle,
}

impl Work {
    /// How long until the next evaluation, in milliseconds.
    pub fn period_ms(self) -> i64 {
        match self {
            Self::Moving => 500,
            Self::Open => 1000,
            Self::Idle => 10_000,
        }
    }

    /// How long after a route's last try ended it is tried again, after `failures` tries in a row that failed: 1 s
    /// after one, doubling with each further failure up to the work's most (moving 1 s, open 5 s, idle 60 s); direct
    /// Wi-Fi 30 s whatever the work. An upgrade starts as soon as its inputs say it can work, and only a route that
    /// keeps failing is tried less often.
    pub fn retry_gap_ms(self, route: RouteMethod, failures: u32) -> i64 {
        if route == RouteMethod::PeerToPeerWifi {
            return 30_000;
        }
        let most = match self {
            Self::Moving => 1000,
            Self::Open => 5000,
            Self::Idle => 60_000,
        };
        let doublings = failures.saturating_sub(1).min(16);
        (1000_i64 << doublings).min(most)
    }
}

/// The session carrying the pair now: its route and its lanes', with measured rates (Mbit/s; `None` until
/// measured).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub route: Option<RouteMethod>,
    pub mbit: Option<f64>,
    pub lanes: Vec<(RouteMethod, Option<f64>)>,
    /// A carrying Internet or relay path's own answer: whether it goes into this side's VPN (the peer's address on a
    /// direct path, the relay connection's interface; `None`: not known, and the VPN's flags decide).
    pub through_our_vpn: Option<bool>,
}

/// A route's tries: whether one runs, when the last one ended, failures, and whether its inputs changed since.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TryState {
    pub trying: bool,
    pub ended_ms: Option<i64>,
    pub failures: u32,
    pub changed: bool,
    /// The Internet only: tries around this side's VPN that failed on this network.
    pub around_failures: u32,
}

#[derive(Clone, Debug, Default)]
pub struct PlannerInput {
    pub now_ms: i64,
    pub local: Status,
    /// `None`: a released helper that sends no STATUS.
    pub peer: Option<Status>,
    /// Fresh nearby sightings: among LAN, direct Wi-Fi and Bluetooth.
    pub sightings: Vec<RouteMethod>,
    pub work: Work,
    pub live: Live,
    /// Per route; a route absent was never tried.
    pub tries: BTreeMap<u8, TryState>,
    /// The Friends host reachable.
    pub host: bool,
    /// When the last Bluetooth lane dial ended.
    pub bluetooth_lane_ended_ms: Option<i64>,
    /// The scheduler asked for a lane (this evaluation's event). Rule 4 opens Bluetooth beside any live session now,
    /// asked or not; kept for the fixtures' `lane_wanted` event.
    pub lane_wanted: bool,
    /// A phone whose only network is mobile data, with "Use mobile data" off: no Internet or relay route.
    pub mobile_data_off: bool,
}

impl PlannerInput {
    pub fn tries_of(&self, route: RouteMethod) -> Option<&TryState> {
        self.tries.get(&(route as u8))
    }

    /// How long a route rests after its last try ended, in milliseconds. While the relay carries and the conversation
    /// is in use, once a second (ADR 0032).
    pub fn retry_gap_ms(&self, route: RouteMethod) -> i64 {
        let work = match self.work {
            Work::Open if self.live.route == Some(RouteMethod::Relay) => Work::Moving,
            work => work,
        };
        work.retry_gap_ms(route, self.tries_of(route).map_or(0, |t| t.failures))
    }
}

/// Why a candidate route cannot work now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blocked {
    OurVpnLan,
    PeerVpnLan,
    DirectWifiRule,
    HostUnreachable,
    NoInternetHere,
    NoInternetThere,
    BtOffHere,
    BtOffThere,
    /// This phone is on mobile data alone, and its owner turned "Use mobile data" off.
    MobileDataOff,
}

impl Blocked {
    /// The fixture's name, and what the helper's log says.
    pub fn name(self) -> &'static str {
        match self {
            Self::OurVpnLan => "our_vpn_lan",
            Self::PeerVpnLan => "peer_vpn_lan",
            Self::DirectWifiRule => "direct_wifi_rule",
            Self::HostUnreachable => "host_unreachable",
            Self::NoInternetHere => "no_internet_here",
            Self::NoInternetThere => "no_internet_there",
            Self::BtOffHere => "bt_off_here",
            Self::BtOffThere => "bt_off_there",
            Self::MobileDataOff => "mobile_data_off",
        }
    }
}

/// Which side dials a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialer {
    Us,
    Them,
    Either,
}

/// How a direct Internet connection leaves this side when it has an active VPN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    Around,
    Through,
}

/// Whether the carried Internet or relay route goes through this side's VPN, the other side's, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RouteVpn {
    pub ours: bool,
    pub theirs: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub next_eval_ms: i64,
    pub same_network: Option<bool>,
    /// The blocked candidates, in rank order.
    pub blocked: Vec<(RouteMethod, Blocked)>,
    /// Routes to try now, in rank order.
    pub try_now: Vec<RouteMethod>,
    /// Routes whose discovery looks again at once.
    pub refresh: Vec<RouteMethod>,
    /// Lanes to open now.
    pub lanes: Vec<RouteMethod>,
    pub lane_dialer: Option<Dialer>,
    /// Open the relay now.
    pub relay: bool,
    pub path: Option<Path>,
    /// The routes carrying data now: the session's, then its lanes'.
    pub carried: Vec<RouteMethod>,
    pub vpn: Option<RouteVpn>,
}

impl Plan {
    pub fn blocked_reason(&self, route: RouteMethod) -> Option<Blocked> {
        self.blocked.iter().find(|(r, _)| *r == route).map(|(_, why)| *why)
    }
}

/// The routes the planner considers, best first. The relay is never tried by rule 3: rule 5 opens it.
const ROUTES: [RouteMethod; 5] =
    [RouteMethod::Lan, RouteMethod::PeerToPeerWifi, RouteMethod::Internet, RouteMethod::Bluetooth, RouteMethod::Relay];

/// `true`, `false` or unknown: any of `wifi`, `lan`, `lan6` known on both sides and equal; all such pairs differ.
pub fn same_network(local: &Status, peer: Option<&Status>) -> Option<bool> {
    let peer = peer?;
    let pairs = [(local.wifi, peer.wifi), (local.lan, peer.lan), (local.lan6, peer.lan6)];
    let known: Vec<bool> = pairs.iter().filter_map(|(a, b)| Some(a.as_ref()? == b.as_ref()?)).collect();
    if known.is_empty() {
        None
    } else {
        Some(known.iter().any(|same| *same))
    }
}

/// Evaluates the plan (planner.json `about`).
pub fn evaluate(input: &PlannerInput) -> Plan {
    let local = &input.local;
    let peer = input.peer.as_ref();
    let sighted = |route: RouteMethod| input.sightings.contains(&route);
    let peer_has = |bit: u32| peer.is_some_and(|p| p.has(bit));
    let peer_lacks = |bit: u32| peer.is_some_and(|p| !p.has(bit));
    let same = same_network(local, peer);
    // A device that says it is on cellular with neither Wi-Fi nor a cable is on no LAN: a LAN sighting of it is stale.
    let off_lan = |s: &Status| s.has(flag::CELLULAR) && !s.has(flag::WIFI) && !s.has(flag::ETHERNET);
    let lan_possible = !off_lan(local) && !peer.is_some_and(off_lan);
    let lan_vpn_block = || {
        let keeps_off = |s: &Status| {
            let vpn = s.vpn();
            vpn.has(vpn_flag::LAN_BLOCKED) && !vpn.has(vpn_flag::EXCLUDED)
        };
        if keeps_off(local) {
            Some(Blocked::OurVpnLan)
        } else if peer.is_some_and(keeps_off) {
            Some(Blocked::PeerVpnLan)
        } else {
            None
        }
    };

    // Rule 1: candidates, blocked reasons, feasible routes.
    let mut blocked = Vec::new();
    let mut feasible = Vec::new();
    for route in ROUTES {
        let (candidate, why) = match route {
            RouteMethod::Lan => ((sighted(route) || same == Some(true)) && lan_possible, lan_vpn_block()),
            RouteMethod::PeerToPeerWifi => {
                let allowed = local.has(flag::DIRECT_WIFI) && peer_has(flag::DIRECT_WIFI);
                (sighted(route), if allowed { lan_vpn_block() } else { Some(Blocked::DirectWifiRule) })
            }
            RouteMethod::Internet => {
                let why = if input.mobile_data_off {
                    Some(Blocked::MobileDataOff)
                } else if !input.host {
                    Some(Blocked::HostUnreachable)
                } else if !local.has(flag::INTERNET) {
                    Some(Blocked::NoInternetHere)
                } else if peer_lacks(flag::INTERNET) {
                    Some(Blocked::NoInternetThere)
                } else {
                    None
                };
                (true, why)
            }
            RouteMethod::Bluetooth => {
                let why = if !local.has(flag::BT_ON) {
                    Some(Blocked::BtOffHere)
                } else if peer_lacks(flag::BT_ON) {
                    Some(Blocked::BtOffThere)
                } else {
                    None
                };
                (sighted(route) || peer_has(flag::BT_ADV), why)
            }
            RouteMethod::Relay => (true, input.mobile_data_off.then_some(Blocked::MobileDataOff)),
            _ => (true, None),
        };
        if !candidate {
            continue;
        }
        if let Some(why) = why {
            blocked.push((route, why));
            continue;
        }
        let ok = match route {
            RouteMethod::Lan | RouteMethod::PeerToPeerWifi => sighted(route),
            RouteMethod::Bluetooth => sighted(route) || (peer_has(flag::BT_ADV) && local.has(flag::BT_SCAN)),
            _ => true,
        };
        if ok {
            feasible.push(route);
        }
    }
    let is_feasible = |route: RouteMethod| feasible.contains(&route);
    let lan_blocked = blocked.iter().any(|(r, _)| *r == RouteMethod::Lan);
    let internet_blocked = blocked.iter().any(|(r, _)| *r == RouteMethod::Internet);

    // Rules 2 and 3: every route at once. Every feasible route that carries nothing yet (neither the session's nor a
    // lane's) is opened beside the others; none is tried to replace the one carrying. Bluetooth beside a live session
    // is rule 4's lane; the relay is rule 5's.
    let live_route = input.live.route.filter(|r| *r != RouteMethod::None);
    let carries = |route: RouteMethod| live_route == Some(route) || input.live.lanes.iter().any(|(r, _)| *r == route);
    let mut try_now = Vec::new();
    // When the next of the routes not tried now falls due: the plan is evaluated again then.
    let mut retry_at: Option<i64> = None;
    for &route in feasible.iter().filter(|r| **r != RouteMethod::Relay) {
        if carries(route) || (route == RouteMethod::Bluetooth && live_route.is_some()) {
            continue;
        }
        let due = match input.tries_of(route) {
            None => true,
            Some(t) if t.trying => false,
            Some(t) => match t.ended_ms {
                _ if t.changed => true,
                Some(ended) => {
                    let at = ended + input.retry_gap_ms(route);
                    if at > input.now_ms {
                        retry_at = Some(retry_at.map_or(at, |r: i64| r.min(at)));
                    }
                    at <= input.now_ms
                }
                None => true,
            },
        };
        if due {
            try_now.push(route);
        }
    }

    // Rule 4: a Bluetooth lane beside any live session that is not on Bluetooth, whatever its rate or work.
    let mut lanes = Vec::new();
    let has_bluetooth_lane = input.live.lanes.iter().any(|(r, _)| *r == RouteMethod::Bluetooth);
    let lane_gap_passed = input.bluetooth_lane_ended_ms.is_none_or(|ended| input.now_ms - ended >= 2000);
    if live_route.is_some_and(|r| r != RouteMethod::Bluetooth)
        && is_feasible(RouteMethod::Bluetooth)
        && !has_bluetooth_lane
        && lane_gap_passed
    {
        lanes.push(RouteMethod::Bluetooth);
    }
    // Whoever dials a Bluetooth link sets its interval: a phone that dials gets 15 ms, a Mac's own dial 30 ms
    // (+PhoneDials). So the side that says it dials (a phone) does, and the other waits for it while it sees us.
    let peer_has = |bit: u32| peer.is_some_and(|p| p.has(bit));
    let lane_dialer = Some(if !local.has(flag::BT_SCAN) {
        Dialer::Them
    } else if peer.is_none() {
        Dialer::Either
    } else if peer_lacks(flag::BT_SCAN) {
        Dialer::Us
    } else if local.has(flag::BT_DIALS) && !peer_has(flag::BT_DIALS) {
        Dialer::Us
    } else if peer_has(flag::BT_DIALS) && !local.has(flag::BT_DIALS) {
        if peer_has(flag::BT_SEES_YOU) {
            Dialer::Them
        } else {
            Dialer::Us
        }
    } else {
        Dialer::Either
    });

    let refresh =
        if same == Some(true) && !lan_blocked && !sighted(RouteMethod::Lan) { vec![RouteMethod::Lan] } else { vec![] };

    // Rule 5: the relay, last resort.
    let direct: Vec<RouteMethod> = feasible.iter().copied().filter(|r| *r != RouteMethod::Relay).collect();
    let relay = live_route.is_none()
        && !internet_blocked
        && direct.iter().all(|&r| input.tries_of(r).is_none_or(|t| !t.trying))
        && direct.iter().all(|&r| input.tries_of(r).is_some_and(|t| t.failures >= 1 && !t.changed));

    // Rule 6: around or through this side's VPN.
    let local_vpn = local.vpn();
    let path = ((try_now.contains(&RouteMethod::Internet) || live_route == Some(RouteMethod::Internet))
        && local_vpn.active())
    .then(|| {
        let failed_around = input.tries_of(RouteMethod::Internet).is_some_and(|t| t.around_failures >= 2 && !t.changed);
        if !local_vpn.has(vpn_flag::BYPASSABLE) || failed_around {
            Path::Through
        } else {
            Path::Around
        }
    });

    // Rule 7: what the views show.
    let carried: Vec<RouteMethod> = match live_route {
        Some(route) => std::iter::once(route).chain(input.live.lanes.iter().map(|(r, _)| *r)).collect(),
        None => Vec::new(),
    };
    let vpn = carried.iter().find(|r| matches!(r, RouteMethod::Internet | RouteMethod::Relay)).map(|&route| {
        let internet = route == RouteMethod::Internet;
        // The carrying path's own answer when this side knows it (a direct path's address, the relay connection's
        // interface); the peer says its own in STATUS (AROUND).
        let ours = local_vpn.active()
            && match input.live.through_our_vpn {
                Some(through) => through,
                None => !(internet && path == Some(Path::Around)),
            };
        let theirs = peer.is_some_and(|p| {
            let vpn = p.vpn();
            vpn.active() && !vpn.has(vpn_flag::AROUND)
        });
        RouteVpn { ours, theirs }
    });

    let period = input.work.period_ms();
    Plan {
        next_eval_ms: retry_at.map_or(period, |at| (at - input.now_ms).clamp(100, period)),
        same_network: same,
        blocked,
        try_now,
        refresh,
        lanes,
        lane_dialer,
        relay,
        path,
        carried,
        vpn,
    }
}
