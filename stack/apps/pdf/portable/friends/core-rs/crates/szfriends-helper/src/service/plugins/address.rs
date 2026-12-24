//! Where an app's source is reachable: what its code says of itself, and what of a scanned code is dialled.
use super::*;
use crate::nearby::quic::{self, PeerAddr};
use std::net::SocketAddr;
use szfriends_core::presentation::mentions::{key_from_string, key_string};

const DIRECT_MAX: usize = 6;

/// Loopback only in a test home, and there nothing else.
#[cfg(feature = "online")]
fn rank(address: &SocketAddr, test: bool) -> Option<u8> {
    use szfriends_online::transport::candidate::{classify_address, AddressClass};
    if address.port() == 0 {
        return None;
    }
    match classify_address(address.ip()) {
        AddressClass::Loopback => test.then_some(0),
        AddressClass::Unusable => None,
        _ if test => None,
        AddressClass::Private => Some(if address.is_ipv4() { 0 } else { 3 }),
        AddressClass::PublicIpv4 => Some(1),
        AddressClass::GlobalIpv6 => Some(2),
    }
}
#[cfg(not(feature = "online"))]
fn rank(_: &SocketAddr, _: bool) -> Option<u8> {
    None
}

#[cfg(feature = "online")]
fn relay_allowed(url: &str, test: bool) -> bool {
    url.len() <= 200
        && szfriends_online::host::list::relay_url_allowed(url)
        && (test || url.to_ascii_lowercase().starts_with("https://"))
}
#[cfg(not(feature = "online"))]
fn relay_allowed(_: &str, _: bool) -> bool {
    false
}

/// `endpoint`, `relay` and `direct` of `plugin_connect`: all absent, or an endpoint with at least one way to it.
/// Addresses this device may not dial are left out.
pub(super) fn read(req: &Value, test: bool) -> Result<Option<PeerAddr>> {
    let given = |name: &str| req.get(name).filter(|v| !v.is_null());
    let bad = |name: &str| IntentError::field("invalid_field", name);
    let relay = match given("relay") {
        Some(v) => Some(v.as_str().filter(|url| relay_allowed(url, test)).ok_or_else(|| bad("relay"))?.to_owned()),
        None => None,
    };
    let mut direct = vec![];
    if let Some(list) = given("direct") {
        for item in list.as_array().filter(|l| (1..=DIRECT_MAX).contains(&l.len())).ok_or_else(|| bad("direct"))? {
            let address = item.as_str().and_then(|a| a.parse().ok()).ok_or_else(|| bad("direct"))?;
            if rank(&address, test).is_some() && !direct.contains(&address) {
                direct.push(address);
            }
        }
    }
    let id = match given("endpoint") {
        Some(v) => Some(v.as_str().and_then(key_from_string).ok_or_else(|| bad("endpoint"))?),
        None => None,
    };
    if id.is_some() != (given("relay").is_some() || given("direct").is_some()) {
        return Err(bad("endpoint"));
    }
    Ok(id.filter(|_| relay.is_some() || !direct.is_empty()).map(|id| PeerAddr { id, direct, relay }))
}

/// `plugin_source`: this device's own address for a code. `again` lets someone who asked within the hour ask again.
pub(super) fn own(state: &mut State, req: &Value) -> Answer {
    if req["again"].as_bool().unwrap_or(false) {
        state.nearby.by_id_senders.clear();
    }
    let test = state.notify.test_home;
    quic::keep_port();
    let Some((id, addresses)) = quic::local() else { return Ok(json!({})) };
    let mut direct: Vec<_> = addresses.into_iter().filter_map(|a| Some((rank(&a, test)?, a))).collect();
    direct.sort();
    direct.dedup();
    let direct: Vec<String> = direct.into_iter().take(DIRECT_MAX).map(|(_, a)| a.to_string()).collect();
    let relay = quic::relay().filter(|url| relay_allowed(url, test));
    Ok(json!({"endpoint":key_string(&id),"relay":relay,"direct":direct}))
}
