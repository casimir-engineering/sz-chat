//! This device's own STATUS (ADR 0027 § 1): what the phone's platform says (`nearby::platform_status`) or what a
//! desktop can read (`nearby::netinfo`), read at once after a network change and otherwise once a second on a phone
//! (which gets no network events) or every 30 s on a computer (whose system announces each change); and at every
//! pass the Bluetooth adapter's state, whether the Friends host is checked in, the NAT class, port step and public
//! IPv4 address the online driver measured, and the owner's direct Wi-Fi rule. What
//! nobody can say stays out, and a reach nobody can say is counted as there (the planner reads a missing flag as
//! "no", so an unknown Internet or radio would block a route that works).

use std::time::{Duration, Instant};

use szfriends_core::nearby::Method;
use szfriends_core::presentation::AdapterState;
use szfriends_core::wire::status::{flag, vpn_flag, Status, Vpn, VpnKind};
use szfriends_core::wire::RouteMethod;

#[cfg(feature = "quic")]
use super::LAN_LEFT_FOR;
use crate::nearby::platform_status::{network_of, prefix64, PlatformStatus};
use crate::service::State;

/// How often this device's status is read while nothing says the network changed. A computer's system announces each
/// change (`events.rs`), so its read is only a safety net: on a Mac each one asked CoreWLAN for the Wi-Fi network over
/// XPC, a steady cost of an idle helper when it ran every second.
const GATHER_EVERY: Duration = Duration::from_secs(if PHONE { 1 } else { 30 });
/// How often the reachability probes run while the Friends host is out of reach.
const PROBE_EVERY: Duration = Duration::from_secs(1);
/// A move the phone's own status shows this soon after the system said the network changed is that same change,
/// which the system event handled already (the Friends host checked, the online driver gathering, the LAN restarted).
const SYSTEM_EVENT_COVERS: Duration = Duration::from_secs(3);

const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));

impl State {
    /// Reads this device's status when due; a change of any field is an input change for every pair.
    pub(super) fn gather_local_status(&mut self, now: Instant) {
        let routes = &self.routes;
        let first = routes.gathered_at.is_none();
        if routes.network_dirty || routes.gathered_at.is_none_or(|at| now.duration_since(at) >= GATHER_EVERY) {
            self.routes.gathered_at = Some(now);
            self.routes.network_dirty = false;
            self.routes.platform = crate::nearby::platform::installed()
                .and_then(|platform| platform.route_status())
                .or_else(crate::nearby::netinfo::read)
                .unwrap_or_default();
            // The direct Wi-Fi rule's side (on a Wi-Fi network or not) is read with it on a computer (`direct_wifi.rs`).
            if !PHONE {
                let standing = crate::nearby::platform::installed().and_then(|platform| platform.wifi_standing());
                self.routes.wifi_standing = Some(standing);
            }
        }
        let platform = self.routes.platform.clone();
        let checked_in = self.online.as_ref().is_some_and(|o| o.is_available());
        let set = |on: Option<bool>, bit: u32| if on == Some(true) { bit } else { 0 };
        let mut flags = set(platform.wifi, flag::WIFI)
            | set(platform.ethernet, flag::ETHERNET)
            | set(platform.validated.map(|v| v || checked_in).or(Some(true)), flag::INTERNET)
            | set(platform.metered, flag::METERED)
            | set(platform.cellular, flag::CELLULAR)
            | set(platform.low_power, flag::LOW_POWER)
            | set(platform.background, flag::BACKGROUND)
            | set(platform.charging, flag::CHARGING);
        let bluetooth = self.nearby.state_of(Method::Bluetooth);
        if !matches!(bluetooth, AdapterState::RadioOff | AdapterState::Denied | AdapterState::Unavailable) {
            flags |= flag::BT_ON | flag::BT_ADV;
            // A phone in the background has its scans held: the other side dials.
            if !(PHONE && platform.background == Some(true)) {
                flags |= flag::BT_SCAN;
                // A phone's own dial gets a 15 ms connection interval, a computer's 30 ms: the phone dials lanes.
                if PHONE {
                    flags |= flag::BT_DIALS;
                }
            }
        }
        if self.direct_wifi_capability() != 0 {
            flags |= flag::DIRECT_WIFI;
        }
        // The NAT as the online driver measured it on this network, and the address it was seen from (tags 7, 8).
        let (nat, public4) = self.online.as_ref().map(|o| o.nat()).unwrap_or_default();
        let endpoint = crate::nearby::quic::local().filter(|_| self.speaks_quic());
        let status = Status {
            flags,
            nat,
            public4,
            vpn: self.around_vpn(&platform),
            battery: platform.battery,
            vpn_interfaces: platform.vpn_interfaces,
            // Friends protocol 3: this device's iroh endpoint and where it is reached directly (tags 12 and 13).
            endpoint: endpoint.as_ref().map(|(id, _)| *id),
            endpoint_addrs: endpoint.map(|(_, addrs)| addrs).unwrap_or_default(),
            ..Status::default()
        };
        // Whether this side goes around its VPN is no move: its turn through one must not count as another network.
        let bare = |vpn: Option<Vpn>| vpn.map(|v| Vpn { flags: v.flags & !vpn_flag::AROUND, ..v });
        let network_moved = platform.network != self.routes.network
            || (status.flags ^ self.routes.local.flags) & (flag::WIFI | flag::ETHERNET | flag::CELLULAR) != 0
            || bare(status.vpn) != bare(self.routes.local.vpn)
            || status.vpn_interfaces != self.routes.local.vpn_interfaces;
        // Reachability probes: after a network move, and every second while the host is out of reach.
        // A host that refuses for now is not asked by these either.
        let offline = !checked_in && self.online.as_ref().is_some_and(|online| !online.host_refuses());
        let probe_due = self.routes.probed_at.is_none_or(|at| now.saturating_duration_since(at) >= PROBE_EVERY);
        if (network_moved && !first) || (offline && probe_due) {
            if let Some(online) = &self.online {
                let why = if network_moved { "network changed" } else { "no host connection" };
                crate::service::probe::start(online.probe_targets(), why, online.host_probed());
            }
            self.routes.probed_at = Some(now);
        }
        if status != self.routes.local || network_moved {
            if network_moved {
                if !first {
                    crate::service::path_log::network_changed();
                }
                self.routes.network_generation += 1;
                crate::nearby::around::forget_around_failures();
                crate::nearby::quic::network_changed();
            }
            // A phone gets no network events (a desktop's come from the system): this status is how it learns its
            // network moved, and it does what a desktop does then. The Friends host connection is checked at once
            // and the online driver gathers again, so the Internet route comes back within seconds.
            let handled =
                self.routes.system_network_at.is_some_and(|at| now.saturating_duration_since(at) < SYSTEM_EVENT_COVERS);
            if network_moved && PHONE && !first && !handled {
                crate::log!("this phone's network changed: checking the Friends host and gathering again");
                if let Some(online) = &self.online {
                    online.network_changed();
                }
                self.restart_lan_after_network_move();
            }
            #[cfg(feature = "translate")]
            let there = status.flags & (flag::WIFI | flag::ETHERNET | flag::CELLULAR) != 0;
            self.routes.local = status;
            self.routes.network = platform.network;
            self.routes.background = platform.background == Some(true);
            self.routes.told = true;
            self.routes.events += 1;
            // Only now, when it is known whether this is mobile data the person keeps for other things.
            #[cfg(feature = "translate")]
            if network_moved && PHONE && !first && !handled {
                self.translate_network_changed(there);
            }
        }
    }

    /// Whether this side's system routes session `id`'s Internet or relay path into its VPN, judged on the path its
    /// iroh connection or data channel takes now: a direct path kept around the VPN, or to the peer's address on this
    /// side's LAN or behind the interface holding that family's route; iroh's relay connection as it opened. `None` on
    /// another route, or where nothing here says (the VPN's flags decide then).
    pub(in crate::service) fn path_through_our_vpn(&self, id: u64) -> Option<bool> {
        let session = self.sessions.map.get(&id)?;
        let iroh = session.meta.transport == Some("iroh");
        let relay = || {
            let vpn = self.routes.platform.vpn?;
            if !vpn.active() {
                return Some(false);
            }
            crate::nearby::around::relay_around().map(|around| !around)
        };
        match session.meta.race_route(&session.channel) {
            RouteMethod::Internet => match (session.meta.iroh_path.as_ref()?.0)() {
                Some(_) if iroh && crate::nearby::around::going_around() => Some(false),
                Some(address) => through_vpn(&self.routes.platform, address.ip()),
                // An iroh connection with no direct path goes over the relay.
                None if iroh => relay(),
                None => None,
            },
            RouteMethod::Relay if iroh => relay(),
            _ => None,
        }
    }

    /// Each online iroh session's route follows the path its connection takes now: Internet once iroh moved it off
    /// the relay onto a direct path, Relay when it fell back. Without this a direct path stayed "Relay", and a
    /// Bluetooth dial counted as faster replaced it. A session dialed over the LAN whose path runs off this side's LAN
    /// and off any direct Wi-Fi link becomes Internet the same way (a VPN took the LAN address into its tunnel and iroh
    /// reached the peer's public address; both sides see a public address then, so both move), and the LAN is not
    /// dialed to that peer again for [`LAN_LEFT_FOR`]: it would only reach the same path and replace the session.
    #[cfg(feature = "quic")]
    pub(super) fn follow_online_paths(&mut self) {
        // Sessions with a path still on this LAN: iroh may select another path (the peer's public address through
        // the router), but the LAN carries beside it, so the session stays a LAN one.
        let shown = self.path_meter.shown.iter();
        let on_lan: Vec<u64> = shown.filter(|(_, route, _)| *route == RouteMethod::Lan).map(|(id, ..)| *id).collect();
        let platform = &self.routes.platform;
        let mut moved = false;
        let mut left_lan = Vec::new();
        for (id, session) in self.sessions.map.iter_mut() {
            let Some(path) = session.meta.iroh_path.as_ref() else { continue };
            if !session.channel.is_established() || session.channel.is_closed() {
                continue;
            }
            let address = (path.0)();
            let off_lan = address.filter(|a| {
                !on_lan.contains(id)
                    && !crate::nearby::quic::on_direct_link(*a)
                    && !szfriends_iroh::on_local_network(a.ip())
                    && off_our_lan(platform, a.ip())
            });
            if let Some(to) = off_lan.filter(|_| session.channel.initiator_route() == RouteMethod::Lan) {
                session.channel.leave_lan_for_internet();
                crate::log!("session #{id}: now on Internet (dialed over the LAN, its connection runs to {to})");
                left_lan.push(*id);
                moved = true;
            } else if session.channel.follow_online_path(address.is_some()) {
                crate::log!("session #{id}: now on {:?} (its connection moved)", session.channel.initiator_route());
                moved = true;
            }
        }
        if !left_lan.is_empty() {
            let now = Instant::now();
            self.routes.lan_left.retain(|_, at| now.duration_since(*at) < LAN_LEFT_FOR);
            for id in left_lan {
                let conversation = self.sessions.map.get(&id).and_then(|s| s.conversation.clone());
                let own = || self.devices.links.iter().find(|(_, link)| **link == id).map(|(d, _)| super::own_key(d));
                if let Some(key) = conversation.or_else(own) {
                    self.routes.lan_left.insert(key, now);
                }
            }
        }
        if moved {
            self.changed();
        }
    }

    /// Whether some session is carried by `route` now.
    pub(super) fn carried_by(&self, route: RouteMethod) -> bool {
        self.sessions
            .map
            .values()
            .any(|s| s.channel.is_established() && !s.channel.is_closed() && s.channel.initiator_route() == route)
    }

    /// The VPN as STATUS says it, and what iroh does about it (ADR 0027 rule 6): its relay connection and UDP sockets
    /// go around it on the physical interface where the platform says this app may bind it, but for short turns through
    /// it while the relay carries alone. A VPN nothing here can go around is not bypassable.
    fn around_vpn(&self, platform: &PlatformStatus) -> Option<Vpn> {
        let bypassable = platform.vpn.is_some_and(|v| v.active() && v.has(vpn_flag::BYPASSABLE));
        let index = platform.around_index.filter(|_| bypassable && crate::nearby::around::can_go_around());
        crate::nearby::around::go_around(
            index,
            self.carried_by(RouteMethod::Internet),
            self.carried_by(RouteMethod::Relay),
        );
        let keep = if index.is_some() { u8::MAX } else { !vpn_flag::BYPASSABLE };
        platform.vpn.map(|v| Vpn { flags: v.flags & keep, ..v })
    }
}

/// Whether traffic to `ip` goes into this side's VPN: not when `ip` is on this side's LAN (its IPv4 network or IPv6
/// /64, or link-local); otherwise when the interface holding that family's route is one of the VPN's. `None` without a
/// tunnel VPN or a route holder to judge by.
fn through_vpn(platform: &PlatformStatus, ip: std::net::IpAddr) -> Option<bool> {
    let vpn = platform.vpn?;
    if !vpn.active() {
        return Some(false);
    }
    if vpn.kind == VpnKind::Proxy {
        return None;
    }
    if on_our_lan(platform, ip) == Some(true) {
        return Some(false);
    }
    let holder = match ip.to_canonical() {
        std::net::IpAddr::V4(_) => &platform.route_holders[0],
        std::net::IpAddr::V6(_) => &platform.route_holders[1],
    };
    let (holder, tunnels) = (holder.as_deref()?, platform.vpn_interfaces.as_deref()?);
    Some(tunnels.split(',').any(|tunnel| tunnel == holder))
}

/// Whether `ip` is surely off this side's LAN: outside the IPv4 network or IPv6 /64 the platform names, or where it
/// names none (a phone's Wi-Fi between addresses), a public IPv4 address, which no LAN of ours hands out.
#[cfg(feature = "quic")]
fn off_our_lan(platform: &PlatformStatus, ip: std::net::IpAddr) -> bool {
    match (on_our_lan(platform, ip), ip.to_canonical()) {
        (Some(on), _) => !on,
        (None, std::net::IpAddr::V4(v4)) => {
            let [a, b, ..] = v4.octets();
            let shared = a == 100 && b & 0xc0 == 64; // carrier-grade NAT, 100.64.0.0/10
            !(v4.is_private()
                || shared
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation())
        }
        (None, std::net::IpAddr::V6(_)) => false,
    }
}

/// Whether `ip` is on this side's LAN: its IPv4 network or IPv6 /64, link-local or loopback. `None` when the platform
/// says nothing of that family's LAN.
fn on_our_lan(platform: &PlatformStatus, ip: std::net::IpAddr) -> Option<bool> {
    #[cfg(feature = "netsim")]
    if crate::netsim::lan_elsewhere() {
        return Some(false);
    }
    match ip.to_canonical() {
        std::net::IpAddr::V4(v4) => {
            if v4.is_link_local() || v4.is_loopback() {
                return Some(true);
            }
            platform.network.lan4.map(|(network, prefix, _)| network_of(v4, prefix) == network)
        }
        std::net::IpAddr::V6(v6) => {
            if v6.segments()[0] & 0xffc0 == 0xfe80 || v6.is_loopback() {
                return Some(true);
            }
            platform.network.lan6.map(|lan6| lan6 == prefix64(v6))
        }
    }
}

impl State {
    /// The route a path of an iroh connection is drawn as, by the peer's address on it (`path_meter.rs`): the relay,
    /// direct Wi-Fi on a direct link, the LAN on this side's LAN, the Internet otherwise.
    pub(crate) fn path_route(&self, at: Option<std::net::SocketAddr>) -> RouteMethod {
        let Some(at) = at else { return RouteMethod::Relay };
        #[cfg(feature = "quic")]
        if crate::nearby::quic::on_direct_link(at) {
            return RouteMethod::PeerToPeerWifi;
        }
        match on_our_lan(&self.routes.platform, at.ip()) {
            Some(true) => RouteMethod::Lan,
            _ => RouteMethod::Internet,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_ice_path_uses_the_reported_network_prefix() {
        let platform = PlatformStatus::from_json(&serde_json::json!({
            "wifi": true, "lan4": {"address": "10.0.2.15", "prefix": 24},
            "lan6": "2001:db8:1::15"
        }))
        .unwrap();
        for (address, local) in [
            ("10.0.2.16", true),
            ("::ffff:10.0.2.16", true),
            ("10.0.3.16", false),
            ("192.168.1.11", false),
            ("2001:db8:1::16", true),
            ("2001:db8:2::16", false),
        ] {
            assert_eq!(on_our_lan(&platform, address.parse().unwrap()), Some(local), "{address}");
        }
        assert_eq!(on_our_lan(&PlatformStatus::default(), "10.0.2.16".parse().unwrap()), None);
    }
}
