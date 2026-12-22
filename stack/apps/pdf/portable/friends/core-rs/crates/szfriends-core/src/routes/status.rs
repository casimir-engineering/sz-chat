//! The keyed network hashes STATUS carries (ADR 0027 § 1, Privacy): HMAC-SHA-256 under the session's handshake hash,
//! first 8 bytes, so a friend learns "same network as me, now" and nothing comparable across sessions.

use hmac::{Hmac, Mac};
use sha2::Sha256;

pub const LABEL_WIFI: &[u8] = b"szf-net-wifi";
pub const LABEL_LAN: &[u8] = b"szf-net-lan";
pub const LABEL_LAN6: &[u8] = b"szf-net-lan6";

/// HMAC-SHA-256(h, label ‖ value), first 8 bytes.
pub fn keyed(h: &[u8], label: &[u8], value: &[u8]) -> [u8; 8] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(h).expect("HMAC takes any key length");
    mac.update(label);
    mac.update(value);
    let out = mac.finalize().into_bytes();
    let mut first = [0u8; 8];
    first.copy_from_slice(&out[..8]);
    first
}

/// `wifi`, `lan` and `lan6` as one session's STATUS carries them.
pub type Hashed = (Option<[u8; 8]>, Option<[u8; 8]>, Option<[u8; 8]>);

/// The network facts this side hashes for each session: the raw values never leave the device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct NetworkFacts {
    /// The Wi-Fi network's name, when the system lets this app read it.
    pub ssid: Option<Vec<u8>>,
    /// The Wi-Fi or Ethernet interface's IPv4 network address, prefix length and gateway.
    pub lan4: Option<([u8; 4], u8, [u8; 4])>,
    /// That interface's first global /64.
    pub lan6: Option<[u8; 8]>,
}

impl NetworkFacts {
    /// `wifi`, `lan` and `lan6` for a session with handshake hash `h`.
    pub fn hashed(&self, h: &[u8]) -> Hashed {
        let wifi = self.ssid.as_ref().map(|ssid| keyed(h, LABEL_WIFI, ssid));
        let lan = self.lan4.map(|(network, prefix, gateway)| {
            let mut value = Vec::with_capacity(9);
            value.extend_from_slice(&network);
            value.push(prefix);
            value.extend_from_slice(&gateway);
            keyed(h, LABEL_LAN, &value)
        });
        let lan6 = self.lan6.map(|prefix| keyed(h, LABEL_LAN6, &prefix));
        (wifi, lan, lan6)
    }
}
