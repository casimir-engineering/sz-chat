//! Received files go to the person's own Downloads folder, where "Saved to Downloads" says they are. The library
//! keeps the files of every home but its own apps' inside that home, which is right for a test one only.

use std::path::Path;

#[cfg(not(windows))]
use szfriends_core::paths::{downloads_dir, Platform};
use szfriends_core::store::ReceivedDefaults;
use szfriends_helper::state::StateDir;

/// The Downloads folder as Windows knows it, wherever the person moved it.
#[cfg(windows)]
pub fn defaults(state: &StateDir) -> ReceivedDefaults {
    let own = std::env::var("LOCALAPPDATA").is_ok_and(|home| Path::new(&home).is_absolute() && state.path.starts_with(home));
    match szfriends_helper::state::platform_downloads() {
        Some(folder) if own && cfg!(feature = "online") => published(folder),
        _ => state.received_defaults(),
    }
}

#[cfg(not(windows))]
pub fn defaults(state: &StateDir) -> ReceivedDefaults {
    let env = |key: &str| std::env::var(key).ok();
    let own = env("HOME").is_some_and(|home| Path::new(&home).is_absolute() && state.path.starts_with(home));
    let folder = downloads_dir(Platform::current(), env, |path| std::fs::read_to_string(path).ok());
    match folder {
        Some(folder) if own && cfg!(feature = "online") => published(folder),
        _ => state.received_defaults(),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn published(folder: std::path::PathBuf) -> ReceivedDefaults {
    ReceivedDefaults::folder(folder)
}

/// No `folder`: until the person allows it, or when they refuse, files stay in the app ("Received").
#[cfg(target_os = "macos")]
fn published(folder: std::path::PathBuf) -> ReceivedDefaults {
    let external = std::sync::Arc::new(mac::Downloads::new(folder));
    ReceivedDefaults { external: Some(external), ..ReceivedDefaults::default() }
}

#[cfg(windows)]
fn published(folder: std::path::PathBuf) -> ReceivedDefaults {
    ReceivedDefaults { external: Some(std::sync::Arc::new(win::Downloads(folder))), ..ReceivedDefaults::default() }
}

#[cfg(windows)]
mod win {
    use std::fs;
    use std::io::{self, ErrorKind};
    use std::path::{Path, PathBuf};

    use szfriends_core::store::ExternalPublisher;

    pub struct Downloads(pub PathBuf);

    /// As for any file that came from someone else, Windows asks before running it. Not every drive can keep the note.
    fn mark(path: &Path) {
        let mut zone = path.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        let _ = fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }

    fn numbered(name: &str, count: u32) -> String {
        if count == 1 {
            return name.to_owned();
        }
        match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({count}).{extension}"),
            _ => format!("{name} ({count})"),
        }
    }

    impl ExternalPublisher for Downloads {
        /// Copied under another name, marked, then shown whole under its own.
        fn publish(&self, staged: &Path, name: &str) -> io::Result<(String, String)> {
            fs::create_dir_all(&self.0)?;
            let hidden = staged.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let part = self.0.join(format!("{hidden}.szchat"));
            let placed = (|| {
                fs::copy(staged, &part)?;
                fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
                mark(&part);
                for count in 1..1000 {
                    let shown = numbered(name, count);
                    let path = self.0.join(&shown);
                    // Holds the name, so that nothing already there is ever replaced.
                    match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                        Ok(_) => {}
                        Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                        Err(error) => return Err(error),
                    }
                    if let Err(error) = fs::rename(&part, &path) {
                        let _ = fs::remove_file(&path);
                        return Err(error);
                    }
                    return Ok((path.to_string_lossy().into_owned(), shown));
                }
                Err(ErrorKind::AlreadyExists.into())
            })();
            if placed.is_err() {
                let _ = fs::remove_file(&part);
            }
            placed
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::fs;
    use std::io::{self, ErrorKind};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use rustix::fs::{setxattr, XattrFlags};
    use szfriends_core::store::ExternalPublisher;

    #[derive(Clone, Copy, PartialEq)]
    enum Access {
        Unknown,
        Asking,
        Allowed,
    }

    pub struct Downloads {
        folder: PathBuf,
        access: Arc<(Mutex<Access>, Condvar)>,
    }

    impl Downloads {
        pub fn new(folder: PathBuf) -> Self {
            Self { folder, access: Arc::new((Mutex::new(Access::Unknown), Condvar::new())) }
        }

        /// macOS asks the person at the first use and holds the caller until they answer. That wait is a thread's
        /// own, so messages go on meanwhile, and files stay in the app until the answer.
        fn allowed(&self) -> bool {
            let (state, changed) = &*self.access;
            let mut access = state.lock().unwrap_or_else(|e| e.into_inner());
            if *access == Access::Unknown {
                *access = Access::Asking;
                let (folder, shared) = (self.folder.clone(), self.access.clone());
                std::thread::spawn(move || {
                    let open = fs::create_dir_all(&folder).and_then(|()| fs::read_dir(&folder)).is_ok();
                    // Refused: asked again with the next file, as the person may have changed it in System Settings.
                    let answer = if open { Access::Allowed } else { Access::Unknown };
                    *shared.0.lock().unwrap_or_else(|e| e.into_inner()) = answer;
                    shared.1.notify_all();
                });
                access = changed
                    .wait_timeout_while(access, Duration::from_millis(500), |a| *a == Access::Asking)
                    .map_or_else(|e| e.into_inner().0, |(guard, _)| guard);
            }
            *access == Access::Allowed
        }
    }

    /// As for any file that came from someone else, the Mac asks before running it.
    fn mark(path: &Path) -> io::Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
        let value = format!("0081;{now:x};SZ Chat;");
        setxattr(path, "com.apple.quarantine", value.as_bytes(), XattrFlags::empty()).map_err(io::Error::from)
    }

    fn numbered(name: &str, count: u32) -> String {
        if count == 1 {
            return name.to_owned();
        }
        match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({count}).{extension}"),
            _ => format!("{name} ({count})"),
        }
    }

    impl ExternalPublisher for Downloads {
        fn publish(&self, staged: &Path, name: &str) -> io::Result<(String, String)> {
            if !self.allowed() {
                return Err(ErrorKind::PermissionDenied.into());
            }
            let result = self.place(staged, name);
            if result.is_err() {
                *self.access.0.lock().unwrap_or_else(|e| e.into_inner()) = Access::Unknown;
            }
            result
        }
    }

    impl Downloads {
        /// Copied (a clone on the same volume) under a hidden name, marked, then shown whole under its own.
        fn place(&self, staged: &Path, name: &str) -> io::Result<(String, String)> {
            let hidden = staged.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let part = self.folder.join(format!(".{hidden}.szchat"));
            match fs::remove_file(&part) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            let placed = (|| {
                fs::copy(staged, &part)?;
                mark(&part)?;
                fs::File::open(&part)?.sync_all()?;
                for count in 1..1000 {
                    let shown = numbered(name, count);
                    let path = self.folder.join(&shown);
                    match fs::hard_link(&part, &path) {
                        Ok(()) => return Ok((path.to_string_lossy().into_owned(), shown)),
                        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error),
                    }
                }
                Err(ErrorKind::AlreadyExists.into())
            })();
            let _ = fs::remove_file(&part);
            placed
        }
    }
}
