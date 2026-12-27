//! This computer's networks for the route planner's STATUS (ADR 0027 § 1), best effort, read without sending a byte:
//! on Linux from the kernel's route table (`/proc/net/route`), its IPv6 addresses (`/proc/net/if_inet6`) and
//! `/sys/class/net`; on Windows only what feeds the computer. What isn't said here STATUS leaves out. A phone's
//! platform says it instead (`platform_status.rs`).

use super::platform_status::PlatformStatus;

/// Interface names that are tunnels: VPN clients and proxies' TUN devices.
const TUNNELS: &[&str] =
    &["tun", "tap", "wg", "utun", "ppp", "ipsec", "zt", "tailscale", "nordlynx", "proton", "singbox"];

fn is_tunnel(name: &str) -> bool {
    TUNNELS.iter().any(|prefix| name.starts_with(prefix))
}

/// What the desktop can tell, as a platform would (`None` where it cannot read anything).
pub fn read() -> Option<PlatformStatus> {
    #[cfg(target_os = "linux")]
    {
        let status = linux::read();
        // A test build's dropped Wi-Fi hides it here, below the planner (`crate::netsim`).
        #[cfg(feature = "netsim")]
        let status = status.map(crate::netsim::mask_status);
        status
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = is_tunnel;
        // A test build's dropped Wi-Fi is the one fact a desktop that reads none says: no Wi-Fi, no Internet.
        #[cfg(feature = "netsim")]
        {
            let c = crate::netsim::conditions();
            if c.wifi_dropped {
                return Some(PlatformStatus { wifi: Some(false), validated: Some(false), ..PlatformStatus::default() });
            }
            // So are a VPN that keeps the app off the LAN, and a LAN elsewhere (`vpn-lan`, `lan-elsewhere`).
            if c.vpn_lan || c.lan_elsewhere {
                drop(c);
                return Some(crate::netsim::mask_status(PlatformStatus::default()));
            }
        }
        #[cfg(windows)]
        return szfriends_helper_sys::windows::power::power().map(|power| PlatformStatus {
            charging: power.mains,
            battery: power.battery,
            low_power: Some(power.saver),
            ..PlatformStatus::default()
        });
        #[cfg(not(windows))]
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::net::Ipv4Addr;

    use szfriends_core::routes::status::NetworkFacts;
    use szfriends_core::wire::status::{Vpn, VpnKind};

    use super::super::platform_status::{network_of, PlatformStatus};
    use super::is_tunnel;

    struct Route {
        interface: String,
        destination: u32,
        gateway: u32,
        mask: u32,
        metric: u32,
    }

    /// `/proc/net/route`'s numbers are hexadecimal in the kernel's byte order (little-endian here).
    fn address(hex: &str) -> Option<u32> {
        u32::from_str_radix(hex, 16).ok().map(u32::from_be)
    }

    fn routes() -> Option<Vec<Route>> {
        let text = std::fs::read_to_string("/proc/net/route").ok()?;
        Some(
            text.lines()
                .skip(1)
                .filter_map(|line| {
                    let f: Vec<&str> = line.split_whitespace().collect();
                    Some(Route {
                        interface: f.first()?.to_string(),
                        destination: address(f.get(1)?)?,
                        gateway: address(f.get(2)?)?,
                        metric: f.get(6)?.parse().ok()?,
                        mask: address(f.get(7)?)?,
                    })
                })
                .collect(),
        )
    }

    pub(super) fn read() -> Option<PlatformStatus> {
        let routes = routes()?;
        let mut defaults: Vec<&Route> = routes.iter().filter(|r| r.destination == 0 && r.mask == 0).collect();
        defaults.sort_by_key(|r| r.metric);
        let tunnels: Vec<String> = {
            let mut names: Vec<String> =
                routes.iter().map(|r| r.interface.clone()).filter(|name| is_tunnel(name)).collect();
            names.sort();
            names.dedup();
            names
        };
        // The physical interface: the best default route not through a tunnel.
        let physical = defaults.iter().find(|r| !is_tunnel(&r.interface)).map(|r| (r.interface.clone(), r.gateway));
        let mut status = PlatformStatus::default();
        status.route_holders[0] = defaults.first().map(|r| r.interface.clone());
        if let Some((interface, gateway)) = &physical {
            let wireless = std::path::Path::new("/sys/class/net").join(interface).join("wireless").exists();
            status.wifi = Some(wireless);
            status.ethernet = Some(!wireless);
            let connected = routes.iter().find(|r| r.interface == *interface && r.gateway == 0 && r.mask != 0);
            let lan4 = connected.map(|r| {
                let prefix = r.mask.count_ones() as u8;
                (network_of(Ipv4Addr::from(r.destination), prefix), prefix, Ipv4Addr::from(*gateway).octets())
            });
            status.network = NetworkFacts { ssid: None, lan4, lan6: global_64(interface) };
        }
        if !tunnels.is_empty() {
            let full = defaults.first().is_some_and(|r| is_tunnel(&r.interface))
                || routes.iter().any(|r| is_tunnel(&r.interface) && r.mask.count_ones() <= 1);
            // This helper binds no interface of its own: its connections follow the system's routes (no "around").
            status.vpn = Some(Vpn { kind: if full { VpnKind::Full } else { VpnKind::Split }, flags: 0 });
            status.vpn_interfaces = Some(tunnels.join(",").chars().take(64).collect());
        } else {
            status.vpn = Some(Vpn::default());
        }
        Some(status)
    }

    /// The first global unicast IPv6 address of `interface`, as its /64.
    fn global_64(interface: &str) -> Option<[u8; 8]> {
        let text = std::fs::read_to_string("/proc/net/if_inet6").ok()?;
        text.lines().find_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (hex, scope, name) = (f.first()?, f.get(3)?, f.get(5)?);
            if *name != interface || *scope != "00" || hex.len() != 32 {
                return None;
            }
            let first = u8::from_str_radix(&hex[..2], 16).ok()?;
            // Global unicast only: not unique-local (fc00::/7).
            if first & 0xfe == 0xfc || first & 0xe0 != 0x20 {
                return None;
            }
            let mut out = [0u8; 8];
            for (i, byte) in out.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
            }
            Some(out)
        })
    }
}
