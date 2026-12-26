//! Around this side's VPN (ADR 0027 rule 6; ADR 0011 § VPN and tunnels, Revised): on a Mac whose VPN or TUN proxy
//! lets the app bind the physical interface, iroh's relay connection and UDP sockets go out there
//! (`szfriends_iroh::set_around_interface`, `szfriends_helper_sys::bound_if`), but for short turns through the VPN
//! while the relay carries alone (`szfriends-iroh/src/around.rs`). Without protocol 3 nothing goes around.

#[cfg(feature = "quic")]
use std::sync::Mutex;

#[cfg(feature = "quic")]
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Around this side's VPN (ADR 0027 rule 6): the endpoint's relay connection and UDP sockets go out on the physical
/// interface `index` (`None`: the system's routes), but for turns through the VPN while the relay carries alone
/// (`relayed`) and no direct path works (`direct`). Read at every status pass. Whether they go around now.
pub fn go_around(index: Option<u32>, direct: bool, relayed: bool) -> bool {
    #[cfg(feature = "quic")]
    {
        szfriends_iroh::settle_around(direct, relayed);
        let around = szfriends_iroh::set_around_interface(index);
        let bound = szfriends_iroh::around_index();
        let before = std::mem::replace(&mut *lock(&UDP_BOUND), bound);
        let moved = if around || before.is_some() {
            szfriends_helper_sys::bound_if::bind_udp(&szfriends_iroh::udp_ports(), bound)
        } else {
            0
        };
        if moved > 0 {
            // They go out another way now (these, or fresh ones iroh bound after a network change): iroh has to look
            // its outside addresses up again, or a direct try has no address of ours, or a wrong one, to give.
            szfriends_iroh::sockets_moved();
        }
        if bound != before {
            match bound {
                Some(i) => crate::log!("iroh: direct paths and the relay go around this device's VPN on interface {i} ({moved} UDP socket(s) bound)"),
                None => crate::log!("iroh: direct paths go through this device's VPN ({moved} UDP socket(s) unbound)"),
            }
        }
        if let Some(around) = szfriends_iroh::relay_news() {
            crate::log!(
                "iroh: the relay connection opened {} this device's VPN",
                if around { "around" } else { "through" }
            );
        }
        around
    }
    #[cfg(not(feature = "quic"))]
    {
        let _ = (index, direct, relayed);
        false
    }
}

/// Whether the relay is still there is asked now, and a connection opened beside one that says nothing.
pub fn ask_relay() {
    #[cfg(feature = "quic")]
    szfriends_iroh::ask_relays();
}

/// Whether this build and platform can bind iroh's sockets to an interface (protocol 3 on an Apple platform).
pub fn can_go_around() -> bool {
    #[cfg(feature = "quic")]
    return szfriends_iroh::CAN_GO_AROUND && szfriends_iroh::running();
    #[cfg(not(feature = "quic"))]
    false
}

/// The interface the UDP sockets were bound to last.
#[cfg(feature = "quic")]
static UDP_BOUND: Mutex<Option<u32>> = Mutex::new(None);

/// Whether direct paths have their turn through this side's VPN, while the relay carries alone (1), or not (0).
pub fn around_failures() -> u32 {
    #[cfg(feature = "quic")]
    return szfriends_iroh::around_failures();
    #[cfg(not(feature = "quic"))]
    0
}

/// Another network: around is tried afresh.
pub fn forget_around_failures() {
    #[cfg(feature = "quic")]
    szfriends_iroh::forget_around_failures();
}

/// Whether the relay connection goes around this side's VPN (`None`: it has not opened, or no protocol 3).
pub fn relay_around() -> Option<bool> {
    #[cfg(feature = "quic")]
    return szfriends_iroh::relay_around();
    #[cfg(not(feature = "quic"))]
    None
}

/// Whether direct paths go around this side's VPN now.
pub fn going_around() -> bool {
    #[cfg(feature = "quic")]
    return szfriends_iroh::going_around();
    #[cfg(not(feature = "quic"))]
    false
}
