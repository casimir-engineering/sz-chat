//! Where an embedded Friends lives on a phone, and what serves it: the same steps for a Tauri app (`crate::locate`)
//! and for a plain Android app that loads the core as a JNI library (`core-rs/crates/szfriends-android`), so both
//! keep their files, key and received files in the same places.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::native::Native;
use crate::link::embedded::EmbeddedConnector;

/// What the app says about itself for an embedded start.
#[derive(Debug)]
pub struct Embedding<'a> {
    /// The app's URL scheme: a notification's tap opens `<scheme>://friends/…`.
    pub link_scheme: &'a str,
    /// The app's name, in the background notification's words, and where other apps' words name the app that holds
    /// Friends' permissions.
    pub app_name: &'a str,
    /// A development or test run's Friends home, already checked against what the caller's build allows.
    pub test_home: Option<PathBuf>,
    /// The animal set's directory; None writes the built-in set beside Friends' files.
    pub animals: Option<PathBuf>,
}

/// An embedded Friends ready to serve its first connection.
pub struct Embedded {
    pub connector: EmbeddedConnector,
    pub state_dir: PathBuf,
    pub animals: Option<PathBuf>,
    /// The private folder Friends lives in (Android's no-backup directory, iOS's Application Support), where the
    /// setting and staged files go too.
    pub base: PathBuf,
}

/// Where Friends' pieces are on this phone, or None when Friends cannot run here.
pub fn locate(native: &Native, embedding: Embedding<'_>) -> Option<Embedded> {
    // Android's no-backup directory, or iOS's Application Support with Friends excluded from backups.
    let (base, sdk, log_dirs) = native.dirs()?;
    szfriends_helper::service::set_home_app(embedding.app_name);
    let testing = embedding.test_home.is_some();
    let (state_dir, keys): (PathBuf, super::Keys) = match embedding.test_home {
        // A test home keeps its key in a file of its own, as the befriend tool seeds it.
        Some(home) => {
            let keys = home.join("keys");
            (home, Arc::new(move || Box::new(szfriends_identity::keystore::FileKeyStore::new(keys.clone()))))
        }
        None => (base.join("Friends"), super::native::key_store(native, &base)),
    };
    super::keys::private_directory(&state_dir).ok()?;
    keep_log(&log_dirs, &state_dir);
    if cfg!(target_os = "ios") && !native.exclude_from_backup(&state_dir) {
        crate::link::log("Friends could not be kept out of backups; it stays off");
        return None;
    }
    // Received files: Android's public Downloads, iOS's Documents (the Files app), a test home's own folder.
    #[cfg(target_os = "android")]
    let received = {
        let downloads: Arc<dyn szfriends_core::store::ExternalPublisher> =
            Arc::new(super::native::MediaStoreDownloads(native.clone()));
        super::received::defaults(
            super::received::Phone::Android(sdk.unwrap_or(0)),
            &state_dir,
            testing,
            None,
            Some(downloads),
        )
    };
    #[cfg(target_os = "ios")]
    let received = {
        let _ = sdk;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        super::received::defaults(super::received::Phone::Ios, &state_dir, testing, home, None)
    };
    // Notifications: the core decides, the platform half posts (ADR 0017); real ones in a test home too, on the
    // emulator or simulator the test runs in.
    let notifier = super::notify::PhoneNotifier::start(native.half(), embedding.link_scheme, embedding.app_name);
    let notify: Arc<dyn super::PhoneNotify> = Arc::new(super::notify::Notifications(notifier));
    let connector = EmbeddedConnector::new(state_dir.clone(), keys, received).with_notify(notify);
    let animals = embedding.animals.or_else(|| super::animals::unpack(&base));
    Some(Embedded { connector, state_dir, animals, base })
}

/// Friends log file: Android keeps it in the first of the app's external folders it can write to, which `adb pull`
/// reads and other apps cannot; elsewhere, and if none can be written, in `fallback`.
pub fn keep_log(log_dirs: &[PathBuf], fallback: &Path) {
    let log_dir = log_dirs.iter().find_map(|dir| writable_log_dir(dir)).unwrap_or_else(|| fallback.to_path_buf());
    szfriends_helper::log::keep_on_phone(&log_dir);
    crate::link::log(&format!("log file in {}", log_dir.display()));
}

/// `<dir>/friends`, made if needed, when a file can be created in it: a folder `adb shell` made belongs to the shell
/// and refuses the app.
fn writable_log_dir(dir: &Path) -> Option<PathBuf> {
    let dir = dir.join("friends");
    std::fs::create_dir_all(&dir).ok()?;
    let probe = dir.join(".probe");
    std::fs::write(&probe, b"").ok()?;
    let _ = std::fs::remove_file(&probe);
    Some(dir)
}
