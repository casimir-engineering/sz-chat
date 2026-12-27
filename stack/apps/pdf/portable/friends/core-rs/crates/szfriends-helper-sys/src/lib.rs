//! The system calls the desktop helper needs that safe Rust cannot make (ADR 0015 § 7, § 8, § 16), behind a narrow
//! safe interface, so `szfriends-helper` itself keeps the workspace's `forbid(unsafe_code)`:
//!
//! - [`lock`]: one byte of `helper.lock` locked with `LockFileEx`, so the holder's process id stays readable.
//! - [`pipe`]: the helper's named pipe (a DACL and owner for the user alone, the first instance claimed, remote
//!   clients rejected), the client's open with identification-only impersonation, overlapped reads and writes that
//!   one thread can cancel while another waits, and what Windows reports about the other end.
//! - [`token`]: a process's token user, integrity level and AppContainer flag, and its executable's path.
//! - [`dpapi`]: `CryptProtectData` for the current user, the identity key's protection.
//! - [`events`]: sleep and wake (`PowerRegisterSuspendResumeNotification`, the same `PBT_*` events a window gets as
//!   `WM_POWERBROADCAST`, without a window) and network changes (`NotifyIpInterfaceChange`,
//!   `NotifyUnicastIpAddressChange`).
//! - [`dnssd`]: the system's DNS-SD (`DnsServiceBrowse`, `DnsServiceResolve`, `DnsServiceRegister`) for nearby
//!   discovery, served by the DNS client with its own mDNS rules (ADR 0015 § 15).
//! - [`firewall`]: what Defender Firewall would do with a listener, read through `INetFwPolicy2` (§ 15).
//! - [`known_folders`]: the person's Downloads folder (`SHGetKnownFolderPath`), where received files go.
//! - [`power`]: whether the computer runs on mains or its battery, and how full that is (`GetSystemPowerStatus`).
//!
//! The decisions over these facts are pure functions in `szfriends-contract::pipe`. On macOS, [`macos`]: the
//! Objective-C glue for signatures, the Keychain, sleep, wake and network changes (build.rs compiles it). Everywhere,
//! [`local_time`]: the computer's own time zone for the words about time; [`tcp_info`]: a TCP connection's counters
//! from the kernel. Otherwise Linux needs no `unsafe` (rustix covers it).

/// UDP sockets bound to the physical interface around a VPN after the fact (Apple platforms).
pub mod bound_if;
pub mod local_time;
#[cfg(target_os = "macos")]
pub mod macos;
/// A TCP connection's sent and retransmitted counters (Unix).
pub mod tcp_info;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{dnssd, dpapi, events, firewall, known_folders, lock, pipe, power, token};

#[cfg(all(windows, feature = "testing"))]
pub use windows::testing;
