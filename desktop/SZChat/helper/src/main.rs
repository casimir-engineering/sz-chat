#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(all(any(target_os = "macos", windows), any(feature = "online", feature = "device-qa")))]
mod alerts;
mod downloads;

use std::env;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use szfriends_contract::lifecycle::LifecyclePolicy;
use szfriends_helper::run::{serve_private_child, Outcome};
use szfriends_helper::service::reset::{KeyStores, Resettable};
use szfriends_helper::state::{StateDir, ENV_STATE_DIR};

const PROFILE: &str = if cfg!(feature = "online") { "SZChat/Friends" } else { "SZChat-Local/Friends" };

fn profile(path: PathBuf) -> Option<StateDir> {
    if !path.is_absolute() || !path.ends_with(PROFILE) || path.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    let state = StateDir::new(path);
    if state.is_platform_default() || !Path::new(&state.canonical).ends_with(PROFILE) {
        return None;
    }
    Some(state)
}

/// The Mac's name as its owner knows it, for the list of their devices and where they approve it.
#[cfg(target_os = "macos")]
fn name_device() {
    let answer = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output();
    if let Ok(answer) = answer {
        szfriends_helper::service::set_local_device_name(String::from_utf8_lossy(&answer.stdout).trim());
    }
}

fn main() -> ExitCode {
    if let Some(action) = env::args_os().nth(1) {
        if action == "--version" {
            let mode = if cfg!(feature = "online") { "online" } else { "local-only" };
            println!("szchat-helper {} {mode}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        return ExitCode::from(64);
    }
    let Some(state) = env::var_os(ENV_STATE_DIR).map(PathBuf::from).and_then(profile) else {
        eprintln!("SZ Chat requires a private profile directory.");
        return ExitCode::from(64);
    };
    #[cfg(not(feature = "device-qa"))]
    szfriends_helper::log::disable_diagnostics();
    // The shared service treats SZFRIENDS_STATE_DIR as a switch for test adapters.
    for (key, _) in env::vars_os() {
        if key.to_string_lossy().starts_with("SZFRIENDS_") {
            env::remove_var(key);
        }
    }
    if !cfg!(feature = "online") {
        env::set_var(ENV_STATE_DIR, &state.path);
    }
    #[cfg(all(feature = "device-qa", not(feature = "online")))]
    {
        // Only the QA executable has this feature. Never take arbitrary network
        // paths from a caller, or start discovery outside its isolated profile.
        let registry = state.path.join("qa-network");
        if !registry.is_dir() || registry.is_symlink() {
            return ExitCode::from(64);
        }
        env::set_var("SZFRIENDS_TEST_LOOPBACK", registry);
    }
    let policy = LifecyclePolicy {
        grace: Duration::from_millis(200),
        first_client: Duration::from_secs(10),
        ..LifecyclePolicy::default()
    };
    #[cfg(target_os = "macos")]
    name_device();
    let start = || {
        let path = state.path.join("keys");
        #[cfg(not(windows))]
        let keys: KeyStores = Arc::new(move || Box::new(szfriends_identity::keystore::FileKeyStore::new(path.clone())));
        // Protected by Windows for this person's account: the files open nowhere else.
        #[cfg(windows)]
        let keys: KeyStores = Arc::new(move || Box::new(szfriends_helper::windows::keystore::DpapiKeyStore::new(path.clone())));
        let service = Resettable::start(state.path.clone(), keys, downloads::defaults(&state));
        #[cfg(all(any(target_os = "macos", windows), any(feature = "online", feature = "device-qa")))]
        let service = Arc::new(alerts::Desktop(service));
        service as Arc<dyn szfriends_helper::presentation::Presentation>
    };
    match serve_private_child(&state, start, policy) {
        Ok(Outcome::Exited(_)) => ExitCode::SUCCESS,
        Ok(Outcome::AlreadyRunning) => ExitCode::from(75),
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_explicit_and_mode_specific() {
        let root = env::temp_dir();
        assert!(profile(root.join(PROFILE)).is_some());
        assert!(profile(PathBuf::from(PROFILE)).is_none());
        assert!(profile(root.join("other")).is_none());
        assert!(profile(root.join("wrong/../").join(PROFILE)).is_none());
        let other = if cfg!(feature = "online") { "SZChat-Local/Friends" } else { "SZChat/Friends" };
        assert!(profile(root.join(other)).is_none());
        if let Some(default) = StateDir::platform() {
            assert!(profile(default.path).is_none());
        }
    }
}
