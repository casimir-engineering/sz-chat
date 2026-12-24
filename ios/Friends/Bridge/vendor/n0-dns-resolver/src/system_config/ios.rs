//! System DNS configuration on iOS, through the public `<resolv.h>`.
//!
//! SystemConfiguration's dynamic store, which `apple.rs` reads, is not public on iOS: its header marks it
//! `API_UNAVAILABLE(ios)` and App Store Connect can refuse an app that imports it.

use std::{
    ffi::{CStr, c_char, c_int},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6},
};

use super::{Config, DnsProtocol, Hosts, Nameserver};

/// `MAXNS` in `<resolv.h>`.
const MAX_SERVERS: usize = 3;
/// Room for the six search domains `<resolv.h>` keeps.
const SEARCH_LEN: usize = 6 * 256 + 1;

/// `struct sockaddr_storage`, read as the bytes of the Darwin `sockaddr_in` or `sockaddr_in6` in it.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Storage([u8; 128]);

unsafe extern "C" {
    fn n0_dns_ios_read(
        servers: *mut Storage,
        max: c_int,
        search: *mut c_char,
        search_len: usize,
        ndots: *mut c_int,
    ) -> c_int;
}

/// Reads the nameservers and search domains the system resolver uses now.
///
/// Also reads the hosts file.
pub(super) fn read_system_dns() -> Result<Config, std::io::Error> {
    let mut servers = [Storage([0; 128]); MAX_SERVERS];
    let mut search = [0u8; SEARCH_LEN];
    let mut ndots: c_int = 0;
    // SAFETY: the buffers are live and as long as the lengths passed; the function keeps no pointer to them.
    let count = unsafe {
        n0_dns_ios_read(
            servers.as_mut_ptr(),
            MAX_SERVERS as c_int,
            search.as_mut_ptr().cast(),
            SEARCH_LEN,
            &mut ndots,
        )
    };
    let count = usize::try_from(count)
        .map_err(|_| std::io::Error::other("the system resolver has no configuration"))?;
    let nameservers = servers
        .iter()
        .take(count)
        .filter_map(address)
        .map(|addr| Nameserver::new(addr, DnsProtocol::Udp))
        .collect();
    let search_domains = search
        .split_inclusive(|byte| *byte == 0)
        .map_while(|name| CStr::from_bytes_with_nul(name).ok()?.to_str().ok())
        .take_while(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(Config {
        nameservers,
        search_domains,
        ndots: usize::try_from(ndots).ok(),
        hosts: Hosts::from_system(),
    })
}

/// The address in `storage`; `None` for an empty one, which the system resolver gives when there is no network.
fn address(storage: &Storage) -> Option<SocketAddr> {
    let bytes = &storage.0;
    let port = match u16::from_be_bytes([bytes[2], bytes[3]]) {
        0 => DnsProtocol::Udp.port(),
        port => port,
    };
    let addr = match c_int::from(bytes[1]) {
        // AF_INET: length, family, port, address
        2 => SocketAddr::new(IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&bytes[4..8]).ok()?)), port),
        // AF_INET6: length, family, port, flow, address, scope (which a link-local server needs)
        30 => SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::from(<[u8; 16]>::try_from(&bytes[8..24]).ok()?),
            port,
            0,
            u32::from_ne_bytes(<[u8; 4]>::try_from(&bytes[24..28]).ok()?),
        )),
        _ => return None,
    };
    (!addr.ip().is_unspecified()).then_some(addr)
}
