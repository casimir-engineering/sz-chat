//! A Mac's other local networks (ADR 0028 § 2, amended 2026-12-07): while this side goes around its VPN, the
//! endpoint's unspecified sockets are bound to the physical interface the VPN runs over (`around.rs`), so they can
//! neither send to nor hear from a device on another of the Mac's local networks (Ethernet beside Wi-Fi, a virtual
//! machine's bridge, a Thunderbolt bridge). Each such network gets a socket of its own, on its own address and the
//! same port: iroh sends to an address of that subnet through it, a device that dials the port there reaches it, and
//! the helper never binds it to an interface (it binds only unspecified sockets). macOS only; elsewhere none.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Mutex;

/// The networks the running endpoint has a socket on.
static BOUND: Mutex<Vec<(Ipv4Addr, u8)>> = Mutex::new(Vec::new());

/// At most this many networks get a socket.
#[cfg(target_os = "macos")]
const MAX: usize = 8;

/// Interfaces that are tunnels, loopback or peer-to-peer links, by name prefix: no socket of their own.
#[cfg(target_os = "macos")]
const SKIPPED: &[&str] = &["lo", "utun", "ipsec", "ppp", "tun", "tap", "gif", "stf", "awdl", "llw", "anpi"];

/// This Mac's private IPv4 networks now, as (its address there, the prefix length).
pub(crate) fn local() -> Vec<(Ipv4Addr, u8)> {
    #[cfg(target_os = "macos")]
    {
        let Ok(interfaces) = if_addrs::get_if_addrs() else { return Vec::new() };
        let mut found: Vec<(Ipv4Addr, u8)> = Vec::new();
        for interface in interfaces {
            let if_addrs::IfAddr::V4(v4) = &interface.addr else { continue };
            let skipped = SKIPPED.iter().any(|prefix| interface.name.starts_with(prefix));
            let usable = v4.ip.is_private() && (8..=30).contains(&v4.prefixlen) && !interface.is_p2p;
            if !skipped && usable && !found.iter().any(|(ip, _)| *ip == v4.ip) {
                found.push((v4.ip, v4.prefixlen));
            }
        }
        found.truncate(MAX);
        found
    }
    #[cfg(not(target_os = "macos"))]
    Vec::new()
}

/// The endpoint binds a socket on each of `subnets` (replacing what an earlier endpoint had).
pub(crate) fn set_bound(subnets: &[(Ipv4Addr, u8)]) {
    *BOUND.lock().unwrap_or_else(|e| e.into_inner()) = subnets.to_vec();
}

/// Whether `ip` is on one of this Mac's local networks that has a socket of its own.
pub fn on_local_network(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip.to_canonical() else { return false };
    let bound = BOUND.lock().unwrap_or_else(|e| e.into_inner());
    bound.iter().any(|(ours, prefix)| {
        let mask = u32::MAX.checked_shl(32 - u32::from(*prefix)).unwrap_or(0);
        u32::from(*ours) & mask == u32::from(ip) & mask
    })
}
