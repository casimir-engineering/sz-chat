//! The Shenzhen Friends helper for Windows, Linux and (ADR 0028, stage 1a: in test homes so far) macOS desktops
//! (ADR 0015 § 3, § 8, § 14, § 16): one process per
//! person, shared by every app that hosts Friends, speaking PROTOCOL.md over a Unix socket or a named pipe, with the
//! Objective-C helper's lifecycle (single instance by lock, connect-or-spawn from a versioned per-user copy, exit
//! after the last client, handover to a newer build). The library is also the client an app's bridge uses.
//!
//! | Module | What |
//! |---|---|
//! | [`server`], [`lifecycle`] | the protocol server and the exit rules, transport-independent |
//! | [`presentation`] | what the server asks of the Friends service; the stub served when it cannot start |
//! | [`client`], [`copy`] | connect (checks first), connect-or-spawn, `--handover`; the per-user copy and spawn |
//! | [`stamp`] | the version and build every helper binary carries |
//! | [`events`] | sleep, wake and network changes |
//! | [`nearby`] | discovery's adapters: listeners, DNS-SD backends, the firewall's word (ADR 0015 § 9, § 15) |
//! | `netsim` | test builds only: network conditions set at run time (rate, delay, loss, blocks, Wi-Fi, cellular) |
//! | `linux`, `windows`, `macos` | the platform's lock, socket or pipe, peer checks, and key store |

pub mod client;
pub mod copy;
pub mod events;
pub mod lifecycle;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod log;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod nearby;
#[cfg(feature = "netsim")]
pub mod netsim;
pub mod notify;
pub mod presentation;
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub mod run;
pub mod server;
pub mod service;
pub mod stamp;
pub mod state;
pub mod transport;
#[cfg(windows)]
pub mod windows;

/// The key store the identity lives in on this desktop (ADR 0015 § 7): DPAPI files on Windows; on Linux the Secret
/// Service, or 0600 files where none runs, as recorded in the state directory; on a Mac the Objective-C helper's
/// Keychain item. A test home (`$SZFRIENDS_STATE_DIR`) on Linux and macOS keeps its key in a 0600 file of its own,
/// never in the person's keyring or keychain; so does an unsigned Mac build told `SZFRIENDS_KEY_STORE=file`.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub fn key_store(state: &state::StateDir) -> Box<dyn szfriends_identity::keystore::KeyStore> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if std::env::var_os(state::ENV_STATE_DIR).is_some() && test_homes_allowed() {
        return Box::new(szfriends_identity::keystore::FileKeyStore::new(state.path.join("keys")));
    }
    #[cfg(target_os = "macos")]
    let store = {
        let file = std::env::var("SZFRIENDS_KEY_STORE").is_ok_and(|choice| choice.eq_ignore_ascii_case("file"));
        if file && test_homes_allowed() {
            return Box::new(szfriends_identity::keystore::FileKeyStore::new(state.path.join("keys")));
        }
        macos::keystore::KeychainKeyStore
    };
    #[cfg(target_os = "linux")]
    let store = {
        let scope = format!("{:016x}", szfriends_contract::socket::fnv1a64(state.canonical.as_bytes()));
        linux::keystore::LinuxKeyStore::new(state.path.clone(), scope)
    };
    #[cfg(windows)]
    let store = windows::keystore::DpapiKeyStore::new(state.path.join("keys"));
    Box::new(store)
}

/// Whether `SZFRIENDS_*` overrides count: always on Linux; on a Mac only in a build no team signed (a team-signed
/// helper also dropped them from its environment at start, `macos::signing`).
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn test_homes_allowed() -> bool {
    #[cfg(target_os = "macos")]
    return macos::signing::overrides_allowed();
    #[cfg(not(target_os = "macos"))]
    true
}
