//! Acting on a pair's plan (ADR 0027 § 2): a route to try has its backoffs ended and is tried now (nearby: the
//! person's dial backoffs end and the candidates are looked at again; online: a direct try now); the LAN's discovery
//! looks again when both say the same network and no LAN sighting exists; a Bluetooth lane opens beside any live
//! session unless the other side is the one that can dial it (every route at once); the relay opens when the plan says (rule 5), through the online
//! order, which opens it as its spent budget would and keeps its own rules for leaving it (ADR 0020). One log line per
//! plan change per pair.

use std::time::{Duration, Instant};

use szfriends_core::nearby::Method;
use szfriends_core::routes::{Dialer, Path, Plan, Work};
use szfriends_core::store::unix_now;
use szfriends_core::wire::RouteMethod;

use super::inputs::Context;
use super::PENDING;
use crate::service::State;

/// The LAN's discovery looks again at most this often.
const LAN_REFRESH_EVERY: Duration = Duration::from_secs(2);
/// Bluetooth scans afresh at most this often.
const BLUETOOTH_REFRESH_EVERY: Duration = Duration::from_secs(1);
/// While the plan wants the relay and nothing carries the session, the online driver is asked again this often.
const RELAY_ASK_EVERY: Duration = Duration::from_secs(5);

/// A route's name in the planner's log lines (the fixtures' names).
pub(crate) fn route_name(route: RouteMethod) -> &'static str {
    match route {
        RouteMethod::Lan => "lan",
        RouteMethod::PeerToPeerWifi => "p2p_wifi",
        RouteMethod::Internet => "internet",
        RouteMethod::Bluetooth => "bluetooth",
        RouteMethod::Relay => "relay",
        RouteMethod::None => "none",
    }
}

fn names(routes: &[RouteMethod]) -> String {
    routes.iter().map(|r| route_name(*r)).collect::<Vec<_>>().join(", ")
}

/// Why a route is blocked, for the log.
fn blocked_why(why: szfriends_core::routes::Blocked) -> &'static str {
    use szfriends_core::routes::Blocked::*;
    match why {
        OurVpnLan => "our VPN keeps apps off the LAN",
        PeerVpnLan => "peer VPN keeps apps off the LAN",
        DirectWifiRule => "direct Wi-Fi not allowed on both",
        HostUnreachable => "the Friends host is not reachable",
        NoInternetHere => "no Internet here",
        NoInternetThere => "no Internet there",
        BtOffHere => "Bluetooth off here",
        BtOffThere => "Bluetooth off there",
        MobileDataOff => "this phone is on mobile data alone, and Use mobile data is off",
    }
}

/// A pair as the log names it: `friend 05f65912`, `own device 1a2b3c4d`.
pub(super) fn pair_name(key: &str) -> String {
    match super::own_device(key) {
        Some(device) => format!("own device {}", &crate::service::hex(&device)[..8]),
        None => format!("friend {}", crate::service::nearby::short(key)),
    }
}

/// How long the path stays through this side's VPN after going around failed, before a plan may try around again.
const AROUND_AGAIN_AFTER: Duration = Duration::from_secs(600);

impl State {
    pub(super) fn act_on_plan(&mut self, key: &str, context: &Context, plan: &Plan, work: Work, now: Instant) {
        // Rule 6: around again a while after going around failed, while a plan still asks for it (another network
        // forgets the failures at once: local.rs). Not at the next plan that says around: that undid the path that
        // worked for one device as soon as another device's plan was made.
        let failed = crate::nearby::around::around_failures() >= crate::nearby::around::around_failures_max();
        if !failed {
            self.routes.around_failed_at = None;
        } else if plan.path == Some(Path::Around) {
            let at = *self.routes.around_failed_at.get_or_insert(now);
            if now.duration_since(at) >= AROUND_AGAIN_AFTER {
                self.routes.around_failed_at = None;
                crate::nearby::around::forget_around_failures(false);
            }
        }
        let relayed = plan.carried == [RouteMethod::Relay];
        for &route in &plan.try_now {
            // Connected over the relay, and the last search ended there too (nearby/doubled.rs): no try, no failure.
            #[cfg(feature = "online")]
            if route == RouteMethod::Internet && context.device.is_some_and(|device| self.doubled(&device)) {
                continue;
            }
            if let Some(pair) = self.routes.pairs.get_mut(key) {
                let track = pair.tracks.entry(route as u8).or_default();
                track.pending_until = Some(now + PENDING);
                if !track.trying {
                    track.relayed_at_start = relayed;
                }
                track.trying = true;
            }
            match route {
                RouteMethod::Internet => self.planner_try_online(context),
                RouteMethod::Lan | RouteMethod::PeerToPeerWifi | RouteMethod::Bluetooth => {
                    self.planner_try_nearby(key, context, route, now)
                }
                _ => {}
            }
        }
        self.planner_relay(key, context, plan.relay, now);
        let refreshed = self.routes.lan_refreshed_at.is_some_and(|at| now.duration_since(at) < LAN_REFRESH_EVERY);
        if plan.refresh.contains(&RouteMethod::Lan) && !refreshed {
            self.routes.lan_refreshed_at = Some(now);
            for adapter in self.nearby.adapters.iter_mut().filter(|a| a.method() == Method::Network) {
                adapter.refresh();
            }
        }
        if plan.lanes.contains(&RouteMethod::Bluetooth) && plan.lane_dialer != Some(Dialer::Them) {
            if let Some(head) = context.head {
                if context.own {
                    // Every route at once, always (own_lanes.rs). With a peer that races, an own device's lanes carry
                    // copies only and close 30 s unused: one while a copy moves.
                    if self.runs_all_routes(head) {
                        self.open_own_lane(head, "the route planner: every route at once");
                    } else if work == Work::Moving {
                        self.open_own_lane(head, "the route planner: a copy moves");
                    }
                } else {
                    self.open_lane(head, RouteMethod::Bluetooth);
                }
            }
        }
    }

    /// The person's nearby backoffs end (not the loop breakers: a session kept with another of our devices, repeated
    /// dials) and the candidates are looked at again soon, so the route is dialed if it is seen.
    fn planner_try_nearby(&mut self, key: &str, context: &Context, route: RouteMethod, now: Instant) {
        self.nearby.racer.end_backoffs(key, unix_now());
        if !self.nearby.kept_elsewhere.contains_key(key) {
            self.nearby.retry_after.remove(key);
        }
        if let (true, Some(device)) = (context.own, context.device) {
            self.devices.dial_after.remove(&device);
        }
        let fresh =
            self.routes.bluetooth_refreshed_at.is_some_and(|at| now.duration_since(at) < BLUETOOTH_REFRESH_EVERY);
        if route == RouteMethod::Bluetooth && !fresh {
            // A device coming back into range is reported only by a new scan.
            self.routes.bluetooth_refreshed_at = Some(now);
            for adapter in self.nearby.adapters.iter_mut().filter(|a| a.method() == Method::Bluetooth) {
                adapter.refresh();
            }
        }
        self.schedule_reconsider();
    }

    /// Rule 5: the relay opens now when the plan says so, through the online driver's attempt (ADR 0020's relay, as
    /// its spent budget opens it), asked once when the plan starts wanting it and again every RELAY_ASK_EVERY while it
    /// still does and nothing carries the session. The order keeps its own rules for leaving the relay.
    fn planner_relay(&mut self, key: &str, context: &Context, wanted: bool, now: Instant) {
        let Some(pair) = self.routes.pairs.get_mut(key) else { return };
        if !wanted {
            pair.relay_asked_at = None;
            return;
        }
        if pair.relay_asked_at.is_some_and(|at| now.duration_since(at) < RELAY_ASK_EVERY) {
            return;
        }
        pair.relay_asked_at = Some(now);
        if let (Some(online), Some(device)) = (self.online.as_ref(), context.device) {
            online.open_relay_now(device);
        }
    }

    /// A file starts or stops moving with nothing faster than Bluetooth between the two: the online driver hears that
    /// Bluetooth does not do for it, so the relay opens beside it once direct failed, and closes after (ADR 0032).
    pub(super) fn note_heavy(&mut self, key: &str, context: &Context) {
        let heavy = context.head.is_some_and(|head| {
            let moving = self.pair_sessions(key, context).iter().filter_map(|id| self.sessions.map.get(id)).any(|s| {
                !s.senders.is_empty()
                    || !s.receivers.is_empty()
                    || !s.block_senders.is_empty()
                    || !s.block_receivers.is_empty()
            });
            let faster = [RouteMethod::Lan, RouteMethod::PeerToPeerWifi, RouteMethod::Internet]
                .into_iter()
                .any(|route| self.group_has_route(head, route));
            moving && !faster
        });
        let Some(pair) = self.routes.pairs.get_mut(key) else { return };
        if std::mem::replace(&mut pair.heavy, heavy) != heavy {
            #[cfg(feature = "online")]
            self.reach_online();
        }
    }

    /// Whether a file moves between this device and the one session `id` is with, with nothing faster than Bluetooth.
    #[cfg_attr(not(feature = "online"), allow(dead_code))]
    pub(crate) fn heavy_on(&self, id: u64) -> bool {
        let head = self.head_of(id);
        self.routes.pairs.iter().any(|(key, pair)| {
            pair.heavy && self.pair_context(key).is_some_and(|context| context.head == Some(head))
        })
    }

    /// A direct online try now: the attempt standing by tries at once, or a new one starts.
    fn planner_try_online(&mut self, context: &Context) {
        if let (Some(online), Some(device)) = (self.online.as_ref(), context.device) {
            online.try_direct_now(device);
        }
    }

    /// One line per plan change per pair: `plan friend 05f65912: carried [internet, bluetooth], try [lan], blocked lan
    /// (peer VPN keeps apps off the LAN), vpn theirs`.
    pub(super) fn say_plan(&mut self, key: &str, plan: &Plan) {
        let who = pair_name(key);
        let mut parts = vec![format!("carried [{}]", names(&plan.carried))];
        if !plan.try_now.is_empty() {
            parts.push(format!("try [{}]", names(&plan.try_now)));
        }
        for (route, why) in &plan.blocked {
            parts.push(format!("blocked {} ({})", route_name(*route), blocked_why(*why)));
        }
        if !plan.lanes.is_empty() {
            let dialer = match plan.lane_dialer {
                Some(Dialer::Us) => "we dial",
                Some(Dialer::Them) => "they dial",
                _ => "either dials",
            };
            parts.push(format!("lanes [{}] ({dialer})", names(&plan.lanes)));
        }
        if !plan.refresh.is_empty() {
            parts.push(format!("refresh [{}]", names(&plan.refresh)));
        }
        if plan.relay {
            parts.push("relay".to_owned());
        }
        if let Some(path) = plan.path {
            parts.push(format!("path {}", if path == Path::Around { "around" } else { "through" }));
        }
        if let Some(vpn) = plan.vpn.filter(|v| v.ours || v.theirs) {
            let whose = match (vpn.ours, vpn.theirs) {
                (true, true) => "ours and theirs",
                (true, false) => "ours",
                _ => "theirs",
            };
            parts.push(format!("vpn {whose}"));
        }
        if let Some(same) = plan.same_network {
            parts.push(format!("same network {}", if same { "yes" } else { "no" }));
        }
        let line = format!("plan {who}: {}", parts.join(", "));
        let Some(pair) = self.routes.pairs.get_mut(key) else { return };
        if pair.said == line {
            return;
        }
        pair.said = line.clone();
        self.nearby.trace.say(&format!("plan|{key}"), line);
    }
}
