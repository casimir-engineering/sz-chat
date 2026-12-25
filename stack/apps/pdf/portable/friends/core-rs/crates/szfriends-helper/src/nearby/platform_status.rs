//! What a phone's platform says about its networks for the route planner's STATUS (ADR 0027 § 1): Wi-Fi, cable or
//! mobile data, whether the system validated the Internet, the VPN and what it allows this app, the LAN's IPv4
//! network and global /64 (hashed per session before they leave the device), power and screen. The plugin's Kotlin and
//! Swift answer `directWifiConnectivity` with a `route` object; [`PlatformStatus::from_json`] reads it. Anything the
//! platform does not say stays `None` and is left out of STATUS.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::Value;
use szfriends_core::routes::status::NetworkFacts;
use szfriends_core::wire::status::{vpn_flag, Vpn, VpnKind};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlatformStatus {
    pub wifi: Option<bool>,
    pub ethernet: Option<bool>,
    pub cellular: Option<bool>,
    /// The system's default network is mobile data (Android): none other, or a Wi-Fi it does not use for the Internet.
    pub default_cellular: Option<bool>,
    /// The system validated the default network's Internet.
    pub validated: Option<bool>,
    pub metered: Option<bool>,
    /// Roaming, data saver or low data mode: the person wants nothing fetched unasked. Never sent.
    pub limited: Option<bool>,
    pub low_power: Option<bool>,
    /// The app in the background, or the screen off.
    pub background: Option<bool>,
    pub charging: Option<bool>,
    pub battery: Option<u8>,
    pub vpn: Option<Vpn>,
    pub vpn_interfaces: Option<String>,
    pub network: NetworkFacts,
    /// The physical interface beneath a VPN this app may bind to go around it, by index (a Mac's; never sent).
    pub around_index: Option<u32>,
    /// The interfaces holding the IPv4 and IPv6 routes toward the Internet (never sent).
    pub route_holders: [Option<String>; 2],
}

impl PlatformStatus {
    /// The plugin's `route` object: `{"wifi", "ethernet", "cellular", "defaultCellular", "validated", "metered",
    /// "lowPower", "background", "charging": bool, "battery": 0-100, "vpn": {"kind": "full"|"split"|"proxy",
    /// "bypassable", "lanBlocked", "excluded": bool, "interfaces": "tun0", "around": "en0", "aroundIndex": 4},
    /// "lan4": {"address", "prefix", "gateway"}, "lan6": "2001:db8::1", "ssid": hex, "route4", "route6": "utun6"}`.
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let flag = |key: &str| object.get(key).and_then(Value::as_bool);
        let vpn = object.get("vpn").filter(|v| v.is_object()).map(|v| {
            let kind = match v["kind"].as_str() {
                Some("full") => VpnKind::Full,
                Some("split") => VpnKind::Split,
                Some("proxy") => VpnKind::Proxy,
                _ => VpnKind::None,
            };
            let bit = |key: &str, bit: u8| if v[key].as_bool() == Some(true) { bit } else { 0 };
            let flags = bit("bypassable", vpn_flag::BYPASSABLE)
                | bit("lanBlocked", vpn_flag::LAN_BLOCKED)
                | bit("excluded", vpn_flag::EXCLUDED);
            Vpn { kind, flags }
        });
        let vpn_interfaces = object
            .get("vpn")
            .and_then(|v| v["interfaces"].as_str())
            .filter(|names| !names.is_empty())
            .map(|names| names.chars().take(64).collect());
        let lan4 = object.get("lan4").and_then(|lan| {
            let address: Ipv4Addr = lan["address"].as_str()?.parse().ok()?;
            let prefix = u8::try_from(lan["prefix"].as_u64()?).ok().filter(|p| *p <= 32)?;
            let gateway: Ipv4Addr =
                lan["gateway"].as_str().and_then(|g| g.parse().ok()).unwrap_or(Ipv4Addr::UNSPECIFIED);
            Some((network_of(address, prefix), prefix, gateway.octets()))
        });
        // The Wi-Fi network's name as hex, where the system lets the app read it (a Mac's CoreWLAN).
        let ssid = object.get("ssid").and_then(Value::as_str).and_then(|hex| {
            let bytes: Option<Vec<u8>> =
                (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
            bytes.filter(|b| !b.is_empty() && b.len() <= 32)
        });
        let lan6 = object.get("lan6").and_then(Value::as_str).and_then(|a| a.parse::<Ipv6Addr>().ok()).map(prefix64);
        let status = Self {
            wifi: flag("wifi"),
            ethernet: flag("ethernet"),
            cellular: flag("cellular"),
            default_cellular: flag("defaultCellular"),
            validated: flag("validated"),
            metered: flag("metered"),
            limited: flag("limited"),
            low_power: flag("lowPower"),
            background: flag("background"),
            charging: flag("charging"),
            battery: object.get("battery").and_then(Value::as_u64).map(|b| b.min(100) as u8),
            vpn,
            vpn_interfaces,
            network: NetworkFacts { ssid, lan4, lan6 },
            around_index: object
                .get("vpn")
                .and_then(|v| v["aroundIndex"].as_u64())
                .and_then(|i| u32::try_from(i).ok())
                .filter(|i| *i != 0),
            route_holders: ["route4", "route6"].map(|key| object.get(key).and_then(Value::as_str).map(str::to_owned)),
        };
        // A test build's dropped Wi-Fi hides it here, below the planner (`crate::netsim`).
        #[cfg(feature = "netsim")]
        let status = crate::netsim::mask_status(status);
        Some(status)
    }
}

/// The network address of `address` under `prefix`.
pub fn network_of(address: Ipv4Addr, prefix: u8) -> [u8; 4] {
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - u32::from(prefix)) };
    (u32::from(address) & mask).to_be_bytes()
}

/// The first 64 bits of a global address: its /64.
pub fn prefix64(address: Ipv6Addr) -> [u8; 8] {
    let mut out = [0u8; 8];
    out.copy_from_slice(&address.octets()[..8]);
    out
}
