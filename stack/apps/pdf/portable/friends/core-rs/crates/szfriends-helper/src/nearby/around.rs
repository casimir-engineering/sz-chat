//! Around this side's VPN (ADR 0027 rule 6; ADR 0011 § VPN and tunnels, Revised): on a Mac whose VPN or TUN proxy
//! lets the app bind the physical interface, iroh's relay connection and UDP sockets go out there
//! (`szfriends_iroh::set_around_interface`, `szfriends_helper_sys::bound_if`), until going around failed twice since
//! the planner's inputs last changed. Without protocol 3 nothing goes around.

#[cfg(feature = "quic")]
use std::sync::Mutex;

#[cfg(feature = "quic")]
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Around this side's VPN (ADR 0027 rule 6): the endpoint's relay connection and UDP sockets go out on the physical
/// interface `index` (`None`: the system's routes), until going around failed twice since the planner's inputs last
/// changed. Read at every status pass. Whether they go around now.
pub fn go_around(index: Option<u32>) -> bool {
    #[cfg(feature = "quic")]
    {
        let around = szfriends_iroh::set_around_interface(index);
        let bound = szfriends_iroh::around_index();
        let before = std::mem::replace(&mut *lock(&UDP_BOUND), bound);
        let set = if around || before.is_some() {
            szfriends_helper_sys::bound_if::bind_udp(&szfriends_iroh::udp_ports(), bound)
        } else {
            0
        };
        if bound != before {
            // The sockets go out another way now: iroh looks for its direct paths again at once, not on its next
            // report.
            szfriends_iroh::network_changed();
            match bound {
                Some(i) => crate::log!("iroh: direct paths and the relay go around this device's VPN on interface {i} ({set} UDP socket(s) bound)"),
                None => crate::log!("iroh: direct paths go through this device's VPN ({set} UDP socket(s) unbound)"),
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
        let _ = index;
        false
    }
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

/// Tries kept around this side's VPN that failed since its inputs last changed (rule 6).
pub fn around_failures() -> u32 {
    #[cfg(feature = "quic")]
    return szfriends_iroh::around_failures();
    #[cfg(not(feature = "quic"))]
    0
}

/// Direct tries failed around after which the path goes through the VPN.
pub fn around_failures_max() -> u32 {
    #[cfg(feature = "quic")]
    return szfriends_iroh::AROUND_FAILURES_MAX;
    #[cfg(not(feature = "quic"))]
    1
}

/// Around is tried afresh (the plan says around again; on another network, for the relay too).
pub fn forget_around_failures(network_moved: bool) {
    #[cfg(feature = "quic")]
    szfriends_iroh::forget_around_failures(network_moved);
    #[cfg(not(feature = "quic"))]
    let _ = network_moved;
}

/// A direct Internet try ended: it connected, or it did not (counted while it went around this side's VPN).
pub fn note_around_try(connected: bool) {
    #[cfg(feature = "quic")]
    szfriends_iroh::note_around_try(connected);
    #[cfg(not(feature = "quic"))]
    let _ = connected;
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
