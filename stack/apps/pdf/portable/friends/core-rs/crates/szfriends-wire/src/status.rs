//! STATUS, what two devices tell each other for the route planner (ADR 0027 § 1): PING's field 57, a nested
//! tag-length-value list in the frame fields' encoding (`tag:u8 len:u16be value`) with its own tag space. Unknown
//! inner tags are skipped, duplicates refused, known tags must have their size; at most [`STATUS_MAX`] bytes.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::error::WireError;

/// The most a STATUS field holds.
pub const STATUS_MAX: usize = 512;
/// The most `measured` holds: six routes.
pub const MEASURED_MAX: usize = 6;
/// The most `vpn_interfaces` holds, in bytes.
pub const VPN_INTERFACES_MAX: usize = 64;
/// The most `endpoint_addrs` holds.
pub const ENDPOINT_ADDRS_MAX: usize = 8;

/// The inner tags. Wire values, never renumbered.
pub mod inner {
    pub const SEQ: u8 = 1;
    pub const FLAGS: u8 = 2;
    pub const WIFI: u8 = 3;
    pub const LAN: u8 = 4;
    pub const LAN6: u8 = 5;
    pub const VPN: u8 = 6;
    pub const NAT: u8 = 7;
    pub const PUBLIC4: u8 = 8;
    pub const MEASURED: u8 = 9;
    pub const BATTERY: u8 = 10;
    pub const VPN_INTERFACES: u8 = 11;
    /// Friends protocol 3 (ADR 0028 § 2): this device's iroh endpoint id, 32 bytes.
    pub const ENDPOINT: u8 = 12;
    /// Friends protocol 3: the UDP addresses its iroh endpoint is reached at directly, each `family:u8` (4 or 6),
    /// the address's bytes and `port:u16be`.
    pub const ENDPOINT_ADDRS: u8 = 13;
    /// Optional SZ Chat public release pair (Android, macOS), two big-endian u32s.
    pub const SZCHAT_RELEASE: u8 = 14;
    /// The person's devices all take part in groups: a digest of which they are, 8 bytes.
    pub const GROUP_DEVICES: u8 = 15;
    /// What all of those take in groups besides messages, 1 byte: 2 is files.
    pub const GROUP_LEVEL: u8 = 16;
    /// What this device's app shows (`shows`).
    pub const SHOWS: u8 = 17;
    /// The oldest SZ Chat release (Android) whose messages this app reads, a big-endian u32; left out when it reads all.
    pub const SZCHAT_READS_FROM: u8 = 18;
}

/// `flags` bits.
pub mod flag {
    pub const WIFI: u32 = 1 << 0;
    pub const ETHERNET: u32 = 1 << 1;
    pub const INTERNET: u32 = 1 << 2;
    pub const BT_ON: u32 = 1 << 3;
    pub const BT_ADV: u32 = 1 << 4;
    pub const BT_SCAN: u32 = 1 << 5;
    pub const METERED: u32 = 1 << 6;
    pub const CELLULAR: u32 = 1 << 7;
    pub const LOW_POWER: u32 = 1 << 8;
    pub const BACKGROUND: u32 = 1 << 9;
    pub const DIRECT_WIFI: u32 = 1 << 10;
    pub const CHARGING: u32 = 1 << 11;
    /// This device sees the STATUS's recipient over Bluetooth now (a fresh sighting); sent by devices that set
    /// `BT_DIALS`.
    pub const BT_SEES_YOU: u32 = 1 << 12;
    /// This device dials Bluetooth lanes itself, at a faster connection interval than the other side gets (a phone).
    pub const BT_DIALS: u32 = 1 << 13;
}

/// `vpn` kinds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum VpnKind {
    #[default]
    None = 0,
    Full = 1,
    Split = 2,
    /// A proxy's TUN (sing-box, Hiddify).
    Proxy = 3,
}

impl VpnKind {
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            1 => Self::Full,
            2 => Self::Split,
            3 => Self::Proxy,
            _ => Self::None,
        }
    }
}

/// `shows` bits.
pub mod shows {
    /// Words with a file, and albums.
    pub const CAPTIONS: u32 = 1 << 0;
    /// Read, typing and last seen: PRESENCE goes to nobody else.
    pub const PRESENCE: u32 = 1 << 1;
    /// What a linked app says of the moment: NOTE goes to nobody else.
    pub const NOTES: u32 = 1 << 2;
    /// Messages of a linked app go away at their end. Said for this one device, whatever its others can.
    pub const ENDS: u32 = 1 << 3;
    /// Comparing by scan and by three words: COMPARE goes to nobody else.
    pub const COMPARE: u32 = 1 << 4;
    /// Leaves out translation and voice to text where a linked app wants neither, and passes its messages on only to
    /// devices that say the same.
    pub const APART: u32 = 1 << 5;
}

/// `vpn` flag bits.
pub mod vpn_flag {
    /// This app may bind the physical interface (bypass the tunnel).
    pub const BYPASSABLE: u8 = 1 << 0;
    /// The tunnel keeps this app off the LAN.
    pub const LAN_BLOCKED: u8 = 1 << 1;
    /// This app's direct Internet connections go around the tunnel.
    pub const AROUND: u8 = 1 << 2;
    /// This app is excluded from the tunnel.
    pub const EXCLUDED: u8 = 1 << 3;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Vpn {
    pub kind: VpnKind,
    pub flags: u8,
}

impl Vpn {
    pub fn has(&self, bit: u8) -> bool {
        self.flags & bit != 0
    }

    /// Holds this app's traffic: a full or proxy tunnel the app is not excluded from (ADR 0027 rule 7).
    pub fn active(&self) -> bool {
        matches!(self.kind, VpnKind::Full | VpnKind::Proxy) && !self.has(vpn_flag::EXCLUDED)
    }
}

/// `nat`: class (0 unknown, 1 endpoint-independent, 2 per destination) and the port step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Nat {
    pub class: u8,
    pub step: i16,
}

/// One route's measurement over the scheduler's last 10 s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Measured {
    /// The route's wire class ([`crate::RouteMethod`]).
    pub route: u8,
    pub sent_per_second: u32,
    pub received_per_second: u32,
    pub rtt_ms: u16,
}

/// A STATUS, decoded. Absent fields are `None` (unknown); `flags` absent reads as no bit set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Status {
    pub seq: u32,
    pub flags: u32,
    pub wifi: Option<[u8; 8]>,
    pub lan: Option<[u8; 8]>,
    pub lan6: Option<[u8; 8]>,
    pub vpn: Option<Vpn>,
    pub nat: Option<Nat>,
    pub public4: Option<[u8; 4]>,
    pub measured: Vec<Measured>,
    pub battery: Option<u8>,
    pub vpn_interfaces: Option<String>,
    pub endpoint: Option<[u8; 32]>,
    pub endpoint_addrs: Vec<SocketAddr>,
    pub szchat_release: Option<[u32; 2]>,
    /// The oldest release whose messages it reads; 0: all.
    pub szchat_reads_from: u32,
    /// What this device's app shows ([`shows`]); an older one says nothing.
    pub shows: u32,
    pub group_devices: Option<[u8; 8]>,
    pub group_level: Option<u8>,
}

impl Status {
    pub fn has(&self, bit: u32) -> bool {
        self.flags & bit != 0
    }

    /// The VPN, `None` kind when absent.
    pub fn vpn(&self) -> Vpn {
        self.vpn.unwrap_or_default()
    }

    /// The same STATUS as the person's friends get it: without the own-device fields (`public4`, `battery`,
    /// `vpn_interfaces`).
    pub fn for_friend(&self) -> Self {
        Self { public4: None, battery: None, vpn_interfaces: None, ..self.clone() }
    }

    /// Whether `other` says the same, `seq` and measurements aside: a change worth telling the peer at once.
    pub fn same_facts(&self, other: &Self) -> bool {
        Self { seq: 0, measured: Vec::new(), ..self.clone() } == Self { seq: 0, measured: Vec::new(), ..other.clone() }
    }

    /// The field's bytes. Fails only when `measured` or `vpn_interfaces` exceed their limits.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut out = Vec::with_capacity(96);
        let mut put = |tag: u8, value: &[u8]| {
            out.push(tag);
            out.extend_from_slice(&(value.len() as u16).to_be_bytes());
            out.extend_from_slice(value);
        };
        put(inner::SEQ, &self.seq.to_be_bytes());
        put(inner::FLAGS, &self.flags.to_be_bytes());
        if let Some(v) = self.wifi {
            put(inner::WIFI, &v);
        }
        if let Some(v) = self.lan {
            put(inner::LAN, &v);
        }
        if let Some(v) = self.lan6 {
            put(inner::LAN6, &v);
        }
        if let Some(v) = self.vpn {
            put(inner::VPN, &[v.kind as u8, v.flags]);
        }
        if let Some(n) = self.nat {
            let step = n.step.to_be_bytes();
            put(inner::NAT, &[n.class, step[0], step[1]]);
        }
        if let Some(v) = self.public4 {
            put(inner::PUBLIC4, &v);
        }
        if !self.measured.is_empty() {
            if self.measured.len() > MEASURED_MAX {
                return Err(WireError::FieldOutOfLimits { tag: inner::MEASURED, length: self.measured.len() * 11 });
            }
            let mut value = Vec::with_capacity(self.measured.len() * 11);
            for m in &self.measured {
                value.push(m.route);
                value.extend_from_slice(&m.sent_per_second.to_be_bytes());
                value.extend_from_slice(&m.received_per_second.to_be_bytes());
                value.extend_from_slice(&m.rtt_ms.to_be_bytes());
            }
            put(inner::MEASURED, &value);
        }
        if let Some(v) = self.battery {
            put(inner::BATTERY, &[v]);
        }
        if let Some(names) = &self.vpn_interfaces {
            if names.len() > VPN_INTERFACES_MAX {
                return Err(WireError::FieldOutOfLimits { tag: inner::VPN_INTERFACES, length: names.len() });
            }
            put(inner::VPN_INTERFACES, names.as_bytes());
        }
        if let Some(v) = self.endpoint {
            put(inner::ENDPOINT, &v);
        }
        if !self.endpoint_addrs.is_empty() {
            let mut value = Vec::with_capacity(self.endpoint_addrs.len() * 19);
            for address in self.endpoint_addrs.iter().take(ENDPOINT_ADDRS_MAX) {
                match address.ip() {
                    IpAddr::V4(ip) => {
                        value.push(4);
                        value.extend_from_slice(&ip.octets());
                    }
                    IpAddr::V6(ip) => {
                        value.push(6);
                        value.extend_from_slice(&ip.octets());
                    }
                }
                value.extend_from_slice(&address.port().to_be_bytes());
            }
            put(inner::ENDPOINT_ADDRS, &value);
        }
        if let Some([phone, mac]) = self.szchat_release {
            let mut builds = [0; 8];
            builds[..4].copy_from_slice(&phone.to_be_bytes());
            builds[4..].copy_from_slice(&mac.to_be_bytes());
            put(inner::SZCHAT_RELEASE, &builds);
        }
        if self.szchat_reads_from != 0 {
            put(inner::SZCHAT_READS_FROM, &self.szchat_reads_from.to_be_bytes());
        }
        if let Some(devices) = &self.group_devices {
            put(inner::GROUP_DEVICES, devices);
        }
        if self.shows != 0 {
            put(inner::SHOWS, &self.shows.to_be_bytes());
        }
        if let Some(level) = self.group_level {
            put(inner::GROUP_LEVEL, &[level]);
        }
        if out.len() > STATUS_MAX {
            return Err(WireError::FieldOutOfLimits { tag: crate::tag::STATUS, length: out.len() });
        }
        Ok(out)
    }

    /// Reads a STATUS field: every length checked before anything is copied; unknown inner tags skipped, a
    /// duplicate (known or not) or a known tag of the wrong size refused.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        if data.len() > STATUS_MAX {
            return Err(WireError::FieldOutOfLimits { tag: crate::tag::STATUS, length: data.len() });
        }
        let mut seen = [0u8; 32];
        let mut status = Status::default();
        let mut position = 0;
        while position < data.len() {
            if data.len() - position < 3 {
                return Err(WireError::TruncatedField);
            }
            let t = data[position];
            let length = usize::from(u16::from_be_bytes([data[position + 1], data[position + 2]]));
            position += 3;
            if length > data.len() - position {
                return Err(WireError::FieldOverrun(t));
            }
            let (byte, bit) = (usize::from(t >> 3), 1u8 << (t & 7));
            if seen[byte] & bit != 0 {
                return Err(WireError::DuplicateField(t));
            }
            seen[byte] |= bit;
            let value = &data[position..position + length];
            position += length;
            let bad = || WireError::FieldOutOfLimits { tag: t, length };
            let eight = || <[u8; 8]>::try_from(value).map_err(|_| bad());
            match t {
                inner::SEQ => status.seq = u32::from_be_bytes(value.try_into().map_err(|_| bad())?),
                inner::FLAGS => status.flags = u32::from_be_bytes(value.try_into().map_err(|_| bad())?),
                inner::WIFI => status.wifi = Some(eight()?),
                inner::LAN => status.lan = Some(eight()?),
                inner::LAN6 => status.lan6 = Some(eight()?),
                inner::VPN => {
                    let [kind, flags] = <[u8; 2]>::try_from(value).map_err(|_| bad())?;
                    status.vpn = Some(Vpn { kind: VpnKind::from_byte(kind), flags });
                }
                inner::NAT => {
                    let [class, a, b] = <[u8; 3]>::try_from(value).map_err(|_| bad())?;
                    status.nat = Some(Nat { class, step: i16::from_be_bytes([a, b]) });
                }
                inner::PUBLIC4 => status.public4 = Some(value.try_into().map_err(|_| bad())?),
                inner::MEASURED => {
                    if length % 11 != 0 || length / 11 > MEASURED_MAX {
                        return Err(bad());
                    }
                    status.measured = value
                        .chunks_exact(11)
                        .map(|m| Measured {
                            route: m[0],
                            sent_per_second: u32::from_be_bytes([m[1], m[2], m[3], m[4]]),
                            received_per_second: u32::from_be_bytes([m[5], m[6], m[7], m[8]]),
                            rtt_ms: u16::from_be_bytes([m[9], m[10]]),
                        })
                        .collect();
                }
                inner::BATTERY => status.battery = Some(<[u8; 1]>::try_from(value).map_err(|_| bad())?[0]),
                inner::VPN_INTERFACES => {
                    if length > VPN_INTERFACES_MAX {
                        return Err(bad());
                    }
                    status.vpn_interfaces = Some(String::from_utf8_lossy(value).into_owned());
                }
                inner::ENDPOINT => status.endpoint = Some(value.try_into().map_err(|_| bad())?),
                inner::SZCHAT_RELEASE => {
                    let [a, b, c, d, e, f, g, h] = eight()?;
                    let builds = [u32::from_be_bytes([a, b, c, d]), u32::from_be_bytes([e, f, g, h])];
                    if builds.iter().all(|v| (1..=i32::MAX as u32).contains(v)) {
                        status.szchat_release = Some(builds);
                    }
                }
                inner::GROUP_DEVICES => status.group_devices = Some(eight()?),
                inner::GROUP_LEVEL => status.group_level = Some(<[u8; 1]>::try_from(value).map_err(|_| bad())?[0]),
                inner::SHOWS => status.shows = u32::from_be_bytes(value.try_into().map_err(|_| bad())?),
                inner::SZCHAT_READS_FROM => {
                    status.szchat_reads_from = u32::from_be_bytes(value.try_into().map_err(|_| bad())?)
                }
                inner::ENDPOINT_ADDRS => status.endpoint_addrs = endpoint_addrs(value).ok_or_else(bad)?,
                _ => {}
            }
        }
        Ok(status)
    }
}

/// `endpoint_addrs`' entries, or `None` when one is cut short, of an unknown family, or there are too many.
fn endpoint_addrs(mut value: &[u8]) -> Option<Vec<SocketAddr>> {
    let mut addrs = Vec::new();
    while let Some((&family, rest)) = value.split_first() {
        let length = match family {
            4 => 4,
            6 => 16,
            _ => return None,
        };
        if rest.len() < length + 2 || addrs.len() == ENDPOINT_ADDRS_MAX {
            return None;
        }
        let ip = match family {
            4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&rest[..4]).ok()?)),
            _ => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&rest[..16]).ok()?)),
        };
        addrs.push(SocketAddr::new(ip, u16::from_be_bytes([rest[length], rest[length + 1]])));
        value = &rest[length + 2..];
    }
    Some(addrs)
}

#[test]
fn release_hint_is_optional_bounded_and_does_not_expose_device_platform() {
    let plain = Status::default().encode().unwrap();
    assert_eq!(Status::decode(&plain).unwrap().szchat_release, None);
    let status = Status { szchat_release: Some([29, 31]), ..Status::default() };
    let encoded = status.for_friend().encode().unwrap();
    assert_eq!(encoded.len(), plain.len() + 11);
    assert_eq!(Status::decode(&encoded).unwrap(), status);
    assert!(Status::decode(&encoded[..encoded.len() - 1]).is_err());
    let invalid = Status { szchat_release: Some([u32::MAX, 0]), ..Status::default() };
    assert_eq!(Status::decode(&invalid.encode().unwrap()).unwrap().szchat_release, None);
}
