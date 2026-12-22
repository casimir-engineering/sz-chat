//! macOS (ADR 0028 § 1): what the helper needs of Apple's frameworks, the Objective-C glue in `glue.m` (compiled by
//! build.rs with ARC) behind a safe interface, and the few libc calls Rust cannot make safely.
//!
//! - [`own_team`]: this process's signing Team ID (environment overrides and the peer check depend on it).
//! - [`peer`]: the uid, pid and audit token of a socket's other end; whether its code satisfies a requirement; its
//!   executable.
//! - [`embedded_helper_builds`]: the builds an app's embedded helper bundle names in its `Info.plist`.
//! - [`keychain`]: the login keychain's generic password, read, added and deleted without ever prompting.
//! - [`events`]: sleep and wake (IOKit) and network path changes (`nw_path_monitor`).
//! - [`nearby`]: Bonjour and AWDL (Network.framework), the CoreBluetooth radio, their streams and this Mac's STATUS
//!   facts (nearby.m, bluetooth.m, status.m).
//! - [`media`]: file previews (QuickLook) and pictures (ImageIO) (media.m).
//! - [`notify`]: system notifications (UserNotifications) for a bundled helper (notify.m).
//! - [`user_temp_dir`], [`home_directory`]: `confstr(_CS_DARWIN_USER_TEMP_DIR)` and the user's home from the password
//!   database.
//! - [`own_executable_path`]: this process's executable as the kernel names it now (`proc_pidpath`).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::path::{Path, PathBuf};

pub mod media;
pub mod nearby;
pub mod notify;

mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub type EventFn = extern "C" fn(context: *mut c_void, event: c_int);

    extern "C" {
        pub fn szf_mac_own_team(out: *mut c_char, cap: usize) -> c_int;
        pub fn szf_mac_peer_credentials(
            fd: c_int,
            uid: *mut u32,
            pid: *mut i32,
            token: *mut u32,
            has_token: *mut c_int,
        ) -> c_int;
        pub fn szf_mac_peer_satisfies(token: *const u32, requirement: *const c_char) -> c_int;
        pub fn szf_mac_peer_path(token: *const u32, has_token: c_int, pid: i32, out: *mut c_char, cap: usize) -> c_int;
        pub fn szf_mac_plist_builds(path: *const c_char, out: *mut u64) -> c_int;
        pub fn szf_mac_keychain_read(
            service: *const c_char,
            account: *const c_char,
            out: *mut u8,
            cap: usize,
            length: *mut usize,
        ) -> i32;
        pub fn szf_mac_keychain_add(
            service: *const c_char,
            account: *const c_char,
            bytes: *const u8,
            length: usize,
        ) -> i32;
        pub fn szf_mac_keychain_delete(service: *const c_char, account: *const c_char) -> i32;
        pub fn szf_mac_power_watch(callback: EventFn, context: *mut c_void) -> *mut c_void;
        pub fn szf_mac_power_unwatch(watch: *mut c_void);
        pub fn szf_mac_network_watch(callback: EventFn, context: *mut c_void) -> *mut c_void;
        pub fn szf_mac_network_unwatch(watch: *mut c_void);
    }
}

/// This process's signing Team ID: any non-empty team its signature carries (a release); `None` for an ad hoc or
/// unsigned build (development, tests).
pub fn own_team() -> Option<String> {
    let mut buffer = [0 as c_char; 64];
    // SAFETY: the glue writes at most `buffer.len()` bytes, NUL included, and returns the length it wrote.
    let length = unsafe { ffi::szf_mac_own_team(buffer.as_mut_ptr(), buffer.len()) };
    if length <= 0 {
        // -1 (a team too long for 64 bytes) still means signed: no valid team, so every rule fails closed.
        return (length < 0).then(|| "unreadable".to_owned());
    }
    // SAFETY: the glue NUL-terminated what it wrote.
    let team = unsafe { CStr::from_ptr(buffer.as_ptr()) };
    Some(team.to_string_lossy().into_owned())
}

/// The other end of a connected Unix socket.
pub mod peer {
    use super::*;

    /// What the kernel says about the process at the other end.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Credentials {
        pub uid: Option<u32>,
        pub pid: Option<u32>,
        /// `LOCAL_PEERTOKEN`: unlike a pid, it cannot name another process later.
        pub token: Option<[u32; 8]>,
    }

    /// `getpeereid`, `LOCAL_PEERPID` and `LOCAL_PEERTOKEN` of `fd`.
    pub fn credentials(fd: BorrowedFd<'_>) -> Credentials {
        let (mut uid, mut pid, mut token, mut has_token) = (0u32, 0i32, [0u32; 8], 0 as c_int);
        // SAFETY: the descriptor is open for the call (borrowed); every out-pointer is valid, the token 8 words.
        let has_uid = unsafe {
            ffi::szf_mac_peer_credentials(fd.as_raw_fd(), &mut uid, &mut pid, token.as_mut_ptr(), &mut has_token)
        };
        Credentials {
            uid: (has_uid != 0).then_some(uid),
            pid: u32::try_from(pid).ok().filter(|p| *p > 0),
            token: (has_token != 0).then_some(token),
        }
    }

    /// Whether the code of the process the audit token names satisfies `requirement` (no network access). `false`
    /// when anything cannot be read.
    pub fn satisfies(token: &[u32; 8], requirement: &str) -> bool {
        let Ok(text) = CString::new(requirement) else { return false };
        // SAFETY: the token is 8 words; the requirement is NUL-terminated.
        unsafe { ffi::szf_mac_peer_satisfies(token.as_ptr(), text.as_ptr()) == 1 }
    }

    /// The executable of the process at the other end, by its audit token where there is one.
    pub fn executable(credentials: &Credentials) -> Option<PathBuf> {
        let token = credentials.token.unwrap_or_default();
        let pid = credentials.pid.and_then(|p| i32::try_from(p).ok()).unwrap_or(0);
        let mut buffer = vec![0 as c_char; 4096];
        // SAFETY: the token is 8 words; the glue writes at most `buffer.len()` bytes, NUL included.
        let length = unsafe {
            ffi::szf_mac_peer_path(token.as_ptr(), credentials.token.is_some() as c_int, pid, buffer.as_mut_ptr(), 4096)
        };
        if length <= 0 {
            return None;
        }
        // SAFETY: NUL-terminated by the glue.
        let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(text.to_bytes())))
    }
}

/// `SZFriendsBuildNumber` and `CFBundleVersion` of the property list at `plist` (an app's embedded helper bundle),
/// read only when it is a small regular file; zeros and unreadable values left out.
pub fn embedded_helper_builds(plist: &Path) -> Vec<u64> {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = CString::new(plist.as_os_str().as_bytes()) else { return Vec::new() };
    let mut builds = [0u64; 2];
    // SAFETY: the path is NUL-terminated; the glue writes at most two values.
    let count = unsafe { ffi::szf_mac_plist_builds(path.as_ptr(), builds.as_mut_ptr()) };
    builds[..count.clamp(0, 2) as usize].to_vec()
}

/// The login keychain's generic password `<service, account>`, as the Objective-C helper's key store keeps it.
pub mod keychain {
    use super::*;

    pub const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
    pub const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;

    fn names(service: &str, account: &str) -> Result<(CString, CString), i32> {
        const ERR_SEC_PARAM: i32 = -50;
        Ok((CString::new(service).map_err(|_| ERR_SEC_PARAM)?, CString::new(account).map_err(|_| ERR_SEC_PARAM)?))
    }

    /// Copies the secret into `out`: `Ok(Some(length))`, `Ok(None)` when there is no such item, `Err(OSStatus)`
    /// otherwise (refused, locked, larger than `out`), which means the item may well exist.
    pub fn read(service: &str, account: &str, out: &mut [u8]) -> Result<Option<usize>, i32> {
        let (service, account) = names(service, account)?;
        let mut length = 0usize;
        // SAFETY: the names are NUL-terminated; the glue writes at most `out.len()` bytes and their count.
        let status = unsafe {
            ffi::szf_mac_keychain_read(service.as_ptr(), account.as_ptr(), out.as_mut_ptr(), out.len(), &mut length)
        };
        match status {
            0 => Ok(Some(length.min(out.len()))),
            ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            other => Err(other),
        }
    }

    /// Adds the item; never replaces one (`Err(ERR_SEC_DUPLICATE_ITEM)`).
    pub fn add(service: &str, account: &str, secret: &[u8]) -> Result<(), i32> {
        let (service, account) = names(service, account)?;
        // SAFETY: the names are NUL-terminated; the secret is `secret.len()` readable bytes.
        let status =
            unsafe { ffi::szf_mac_keychain_add(service.as_ptr(), account.as_ptr(), secret.as_ptr(), secret.len()) };
        if status == 0 {
            Ok(())
        } else {
            Err(status)
        }
    }

    /// Deletes every item of that name, by reference; `Ok` when none is left, none having been there included.
    pub fn delete(service: &str, account: &str) -> Result<(), i32> {
        let (service, account) = names(service, account)?;
        // SAFETY: the names are NUL-terminated.
        let status = unsafe { ffi::szf_mac_keychain_delete(service.as_ptr(), account.as_ptr()) };
        if status == 0 || status == ERR_SEC_ITEM_NOT_FOUND {
            Ok(())
        } else {
            Err(status)
        }
    }
}

/// Sleep, wake and network changes.
pub mod events {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Event {
        WillSleep,
        Woke,
        NetworkChanged,
    }

    type Callback = Box<dyn Fn(Event) + Send + Sync>;

    extern "C" fn deliver(context: *mut c_void, event: c_int) {
        // SAFETY: `context` is the `Callback` a live `Watch` owns; the glue never calls once unwatch returned.
        let callback = unsafe { &*(context as *const Callback) };
        let event = match event {
            0 => Event::WillSleep,
            1 => Event::Woke,
            _ => Event::NetworkChanged,
        };
        callback(event);
    }

    /// A registration; dropping it stops the events before the callback goes.
    pub struct Watch {
        handle: *mut c_void,
        callback: *mut Callback,
        unwatch: unsafe extern "C" fn(*mut c_void),
    }

    // SAFETY: the handle is only passed back to the glue's unwatch, which may run on any thread; the callback is
    // Send + Sync.
    unsafe impl Send for Watch {}
    // SAFETY: as above; a shared Watch exposes nothing.
    unsafe impl Sync for Watch {}

    impl std::fmt::Debug for Watch {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Watch").finish_non_exhaustive()
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: the handle came from the matching watch call and is unwatched once; after that the glue never
            // touches the callback, which was leaked from a Box and is taken back here.
            unsafe {
                (self.unwatch)(self.handle);
                drop(Box::from_raw(self.callback));
            }
        }
    }

    fn watch(
        callback: Callback,
        start: unsafe extern "C" fn(ffi::EventFn, *mut c_void) -> *mut c_void,
        unwatch: unsafe extern "C" fn(*mut c_void),
    ) -> std::io::Result<Watch> {
        let callback = Box::into_raw(Box::new(callback));
        // SAFETY: `deliver` matches the glue's callback type; the context stays valid until the Watch drops.
        let handle = unsafe { start(deliver, callback.cast()) };
        if handle.is_null() {
            // SAFETY: the glue kept nothing; the Box is ours again.
            drop(unsafe { Box::from_raw(callback) });
            return Err(std::io::Error::other("not available"));
        }
        Ok(Watch { handle, callback, unwatch })
    }

    /// Before sleep ([`Event::WillSleep`], after which the system goes on sleeping) and after wake.
    pub fn watch_power(callback: impl Fn(Event) + Send + Sync + 'static) -> std::io::Result<Watch> {
        watch(Box::new(callback), ffi::szf_mac_power_watch, ffi::szf_mac_power_unwatch)
    }

    /// Every change of the network path after the first report.
    pub fn watch_network(callback: impl Fn(Event) + Send + Sync + 'static) -> std::io::Result<Watch> {
        watch(Box::new(callback), ffi::szf_mac_network_watch, ffi::szf_mac_network_unwatch)
    }
}

/// This process's executable as the kernel names it now (`proc_pidpath`), which follows the file through renames
/// (an updater moving the old app aside) and fails with `NotFound` once the file has no name left (deleted).
pub fn own_executable_path() -> std::io::Result<PathBuf> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most buffer.len() bytes into the buffer we own and returns how many.
    let length = unsafe { libc::proc_pidpath(libc::getpid(), buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return Err(std::io::Error::last_os_error());
    }
    buffer.truncate(length as usize);
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(buffer)))
}

/// The user's temporary directory (`confstr(_CS_DARWIN_USER_TEMP_DIR)`), where the socket falls back to when the
/// state directory's own path is too long for `sun_path`.
pub fn user_temp_dir() -> Option<String> {
    let mut buffer = vec![0u8; 1024];
    // SAFETY: confstr writes at most buffer.len() bytes, NUL-terminated, into the buffer we own.
    let needed = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buffer.as_mut_ptr().cast(), buffer.len()) };
    if needed == 0 || needed > buffer.len() {
        return None;
    }
    CStr::from_bytes_until_nul(&buffer).ok()?.to_str().ok().map(str::to_owned)
}

/// The user's home directory from the password database, for when `$HOME` is missing or not absolute.
pub fn home_directory() -> Option<PathBuf> {
    let mut entry: libc::passwd = unsafe_zeroed_passwd();
    let mut buffer = vec![0 as c_char; 4096];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call; the strings in `entry` point into `buffer`, which outlives them.
    let status = unsafe { libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if status != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir is a NUL-terminated string inside `buffer`.
    let directory = unsafe { CStr::from_ptr(entry.pw_dir) };
    use std::os::unix::ffi::OsStrExt;
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(directory.to_bytes()));
    path.is_absolute().then_some(path)
}

fn unsafe_zeroed_passwd() -> libc::passwd {
    // SAFETY: passwd is plain data (integers and pointers); all zeros is a valid value that getpwuid_r overwrites.
    unsafe { std::mem::zeroed() }
}
