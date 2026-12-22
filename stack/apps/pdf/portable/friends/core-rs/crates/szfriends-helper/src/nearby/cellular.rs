//! Mobile data beside Wi-Fi on Android (owner's design 2026-12-05; Settings' "Use mobile data"): the platform's half.
//! The Tauri plugin's Kotlin (`CellularPath.kt`) holds a request for the phone's cellular network while the core wants
//! it, and says the network's handle and interface; the core binds its second iroh endpoint's UDP sockets to that
//! network (`szfriends_helper_sys::bound_if::bind_udp_to_network`), never the whole app. `service/cellular.rs` decides.

use std::sync::Mutex;

/// The phone's cellular network as the platform gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellularNetwork {
    /// `Network.getNetworkHandle()`.
    pub handle: u64,
    /// Its interface ("rmnet_data0"), for the log.
    pub interface: Option<String>,
}

/// What the platform says after the core wanted mobile data (or not).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The system gave the network.
    Up(CellularNetwork),
    /// None yet (no mobile data, or it is coming up), or not wanted.
    None,
    /// The request could not be made (why, for the log).
    Refused(String),
}

/// The platform's hook: holds the request (`true`) or releases it, and answers where mobile data is now. Called on the
/// service's thread at most once a second; it must return at once.
pub type Hook = Box<dyn Fn(bool) -> Answer + Send + Sync>;

static HOOK: Mutex<Option<Hook>> = Mutex::new(None);

/// The phone's plugin installs its hook (Android) before the core starts.
pub fn install(hook: Hook) {
    *HOOK.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
}

/// Wants mobile data (or not): the platform's answer, `None` where no platform hook is installed.
#[cfg_attr(not(feature = "quic"), allow(dead_code))]
pub(crate) fn want(on: bool) -> Option<Answer> {
    HOOK.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|hook| hook(on))
}

/// Whether Settings shows "Use mobile data": on an Android phone, the one platform that carries over mobile data
/// beside Wi-Fi.
pub fn switch_shown() -> bool {
    cfg!(all(target_os = "android", feature = "quic"))
}

/// Binds the UDP sockets on `port` to the cellular network `handle`: how many, or the refusal's errno.
#[cfg_attr(not(feature = "quic"), allow(dead_code))]
pub(crate) fn bind(port: u16, handle: u64) -> Result<usize, i32> {
    szfriends_helper_sys::bound_if::bind_udp_to_network(&[port], handle)
}

/// `EPERM`: what Android answers a socket bound to another network while a VPN keeps the app in.
#[cfg_attr(not(feature = "quic"), allow(dead_code))]
pub(crate) const REFUSED_BY_VPN: i32 = 1;
