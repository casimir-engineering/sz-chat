//! When a Mac helper gives way without a successor (`SZFriendsHelperLifecycle.m`, `SZFriendsOwnExecutableChange`):
//! an update deleted or replaced the app it came from, so no app carries it any more and the apps' own signature check
//! of it fails, and nobody would ever ask it for a handover. It looks every 2 s and steps aside the way a handover
//! goes, minus the successor (the lifecycle's [`Event::StepAside`]); the apps start their own helper as soon as the
//! socket is gone. The other reason, its clients' signature checks stalling, comes from the socket's listener.

use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

use szfriends_helper_sys::macos::own_executable_path;

use crate::lifecycle::Event;
use crate::log;

/// How often to ask whether this helper should step aside.
const CHECK_EVERY: Duration = Duration::from_secs(2);

/// The helper's own executable as it was at launch: where it started from and which file that was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnExecutable {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl OwnExecutable {
    /// Read first thing after the lock, before anything else could delete the bundle; `None` when the kernel cannot
    /// say (the helper then never steps aside for this reason).
    pub fn at_launch() -> Option<Self> {
        let path = own_executable_path().ok()?;
        let metadata = std::fs::metadata(&path).ok()?;
        Some(Self { path, device: metadata.dev(), inode: metadata.ino() })
    }

    /// `None` while this process still runs the file it started from, where it started from or moved with its bundle
    /// (an updater moving the old app aside). Otherwise why not: the file was deleted, or another file now sits where
    /// it started (an update or an install put another app there).
    pub fn change(&self) -> Option<&'static str> {
        match own_executable_path() {
            // The kernel follows the file through renames and fails once no name is left: deleted.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some("its executable was deleted"),
            Err(_) => return None,
            Ok(_) => {}
        }
        match std::fs::metadata(&self.path) {
            Ok(now) if (now.dev(), now.ino()) != (self.device, self.inode) => {
                Some("another app was put where it started from")
            }
            _ => None,
        }
    }

    /// Looks every 2 s on a thread of its own and tells the lifecycle once, when the helper should step aside.
    pub fn watch(self, events: Sender<Event>) {
        let spawned = std::thread::Builder::new().name("szfriends-own-executable".into()).spawn(move || loop {
            std::thread::sleep(CHECK_EVERY);
            if let Some(reason) = self.change() {
                let _ = events.send(Event::StepAside(reason));
                return;
            }
        });
        if let Err(error) = spawned {
            log!("own executable not watched: {error}");
        }
    }
}
