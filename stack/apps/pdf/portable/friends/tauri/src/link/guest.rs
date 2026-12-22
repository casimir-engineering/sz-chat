//! Android, one Friends per phone (ADR 0030 § 5): when another app on the phone is the Friends home, this app runs
//! no core. The page's frames go to the home's core over a socket the home hands this app (`HomeClient.connect` in
//! the Kotlin half, `app.shenzhen.friends.home`), as a desktop app's go to the helper. Paths cross apps through the
//! home: a file this app sends is staged into the home's folder first, and a received file (or a friend's picture)
//! is copied out of the home's folder before this app opens, shares or shows it.
//!
//! Shenzhen 3D is a guest-only app: when no home-capable app is installed it runs its own core as before
//! (standalone). [`PhoneConnector`] holds both, and moves from standalone to guest when the home took this app's
//! account (§ 3: the home stops this app's core through the hook below before it copies the folder).

use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Map, Value};
use szfriends_helper::client::ClientConnection;
use szfriends_helper::stamp::Stamp;

use super::embedded::EmbeddedConnector;
use super::{log, Connector, NotConnected};
use crate::phone::native::Native;

/// This app's role on the phone, as the Kotlin half computes it (`FriendsHome.role`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// Another app runs the core; its package, and its Friends folder.
    Guest { home: String, friends: Option<PathBuf> },
    /// No home-capable app on the phone (or this one is the home): the core runs here.
    Standalone,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoleAnswer {
    #[serde(default)]
    role: String,
    #[serde(default)]
    home: Option<String>,
    #[serde(default)]
    home_friends: Option<String>,
}

impl RoleAnswer {
    fn role(self) -> Role {
        match (self.role.as_str(), self.home) {
            ("guest", Some(home)) => {
                let friends = self.home_friends.map(PathBuf::from).filter(|p| p.is_absolute());
                Role::Guest { home, friends }
            }
            _ => Role::Standalone,
        }
    }
}

/// Asks the Kotlin half which role this app has now. A question it did not answer is asked again (for about ten
/// seconds): a guest that guessed standalone would run an account of its own beside the home's. If it never
/// answers, standalone; the Kotlin half checks again once the core's stop hook is in place and makes this app a
/// guest then if a home is installed (`TauriGuest.standalone`), before the core has started.
pub fn role(native: &Native) -> Role {
    let mut delay = std::time::Duration::from_millis(250);
    for attempt in 1.. {
        match native.half().call("homeRole", json!({})) {
            Ok(answer) => {
                return serde_json::from_value::<RoleAnswer>(answer).map_or(Role::Standalone, RoleAnswer::role)
            }
            Err(error) if attempt < 8 => {
                log(&format!("no Friends role from the platform half yet ({error}): asking again"));
                std::thread::sleep(delay);
                delay = (delay * 2).min(std::time::Duration::from_secs(3));
            }
            Err(error) => {
                log(&format!("no Friends role from the platform half ({error}): standalone until it says otherwise"));
                break;
            }
        }
    }
    Role::Standalone
}

/// The home's core, reached through the descriptor the home hands over.
pub struct GuestConnector {
    native: Native,
    /// The home's `Friends/` folder, once known: where its snapshots' pictures and previews are.
    home_state: Mutex<Option<PathBuf>>,
}

impl std::fmt::Debug for GuestConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestConnector").finish()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connected {
    #[serde(default)]
    fd: Option<i32>,
    #[serde(default)]
    home: Option<String>,
    #[serde(default)]
    home_friends: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct PathAnswer {
    #[serde(default)]
    path: Option<String>,
}

impl GuestConnector {
    pub fn new(native: Native, home_friends: Option<PathBuf>) -> Self {
        Self { native, home_state: Mutex::new(home_friends) }
    }

    fn path_call(&self, command: &str, payload: Value) -> Option<String> {
        let answer = self.native.half().call(command, payload).ok()?;
        serde_json::from_value::<PathAnswer>(answer).ok()?.path.filter(|p| Path::new(p).is_absolute())
    }
}

impl Connector for GuestConnector {
    fn connect(&self) -> Result<ClientConnection, NotConnected> {
        let answer = self.native.half().call("homeConnect", json!({})).map_err(NotConnected::because)?;
        let connected: Connected = serde_json::from_value(answer).map_err(|e| NotConnected::because(e.to_string()))?;
        if let Some(friends) = connected.home_friends.map(PathBuf::from).filter(|p| p.is_absolute()) {
            *self.home_state.lock().unwrap_or_else(|e| e.into_inner()) = Some(friends);
        }
        let home = connected.home.unwrap_or_default();
        let Some(fd) = connected.fd.filter(|fd| *fd >= 0) else {
            let why = connected.error.unwrap_or_else(|| "the home gave no connection".into());
            return Err(NotConnected::because(format!("Friends home {home}: {why}")));
        };
        // The Kotlin half detached the descriptor from its ParcelFileDescriptor: it is this side's from now on, and
        // closing the stream closes it.
        #[allow(unsafe_code)] // libszfriends_android.so compiles this file under deny(unsafe_code)
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        let stream = UnixStream::from(owned);
        Ok(ClientConnection::new(Arc::new(stream)))
    }

    fn embedded(&self) -> Option<Stamp> {
        None
    }

    fn foreground(&self, in_front: bool) {
        // Called on the main thread (window events); the platform call blocks until Kotlin answers.
        let native = self.native.clone();
        let _ = std::thread::Builder::new()
            .name("szfriends-home-foreground".into())
            .spawn(move || drop(native.half().call("homeForeground", json!({"inFront": in_front}))));
    }

    fn guest(&self) -> bool {
        true
    }

    fn stage_for_home(&self, path: &str) -> Option<String> {
        self.path_call("homeStage", json!({"path": path}))
    }

    fn fetch_from_home(&self, path: &str, folder: &Path) -> Option<PathBuf> {
        // A picture or a preview is read from the home's Friends folder; anything else is a received file, which the
        // home grants through a URI.
        let in_friends = self.state_dir().is_some_and(|friends| Path::new(path).starts_with(friends));
        let payload = json!({"path": path, "folder": folder.to_string_lossy(), "inFriends": in_friends});
        let copy = self.path_call("homeFetch", payload)?;
        let copy = PathBuf::from(copy);
        // Only a plain file the Kotlin half wrote inside `folder`.
        let inside = copy.parent() == Some(folder);
        let plain = std::fs::symlink_metadata(&copy).is_ok_and(|m| m.file_type().is_file());
        (inside && plain).then_some(copy)
    }

    fn state_dir(&self) -> Option<PathBuf> {
        self.home_state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Shenzhen 3D's connector on Android: its own core (standalone), or the home's (guest). A standalone app becomes a
/// guest as soon as a home is installed (the Kotlin half watches the packages) or takes its account, whichever comes
/// first; either stops its core through [`PhoneConnector::stop_for_move`]. The other way round, a guest whose home
/// was removed, waits for the next start (ADR 0030 § 1).
pub struct PhoneConnector {
    standalone: Option<EmbeddedConnector>,
    guest: GuestConnector,
    as_guest: AtomicBool,
}

impl std::fmt::Debug for PhoneConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhoneConnector").field("guest", &self.as_guest.load(Ordering::SeqCst)).finish()
    }
}

impl PhoneConnector {
    pub fn guest(native: Native, home_friends: Option<PathBuf>) -> Self {
        Self { standalone: None, guest: GuestConnector::new(native, home_friends), as_guest: AtomicBool::new(true) }
    }

    pub fn standalone(native: Native, embedded: EmbeddedConnector) -> Self {
        Self { standalone: Some(embedded), guest: GuestConnector::new(native, None), as_guest: AtomicBool::new(false) }
    }

    fn current(&self) -> &dyn Connector {
        match &self.standalone {
            Some(standalone) if !self.as_guest.load(Ordering::SeqCst) => standalone,
            _ => &self.guest,
        }
    }

    /// Another app on the phone is the Friends home now, or is about to copy this app's Friends folder (ADR 0030
    /// § 3): this app's core stops and closes its store (if it had started), every page's connection ends, and from
    /// now on the link reaches the home's core instead. Returns when the store is closed.
    pub fn stop_for_move(&self) {
        let Some(standalone) = &self.standalone else { return };
        if self.as_guest.swap(true, Ordering::SeqCst) {
            return;
        }
        log("another app on this phone is the Friends home: the core here stops, and Friends here is its guest");
        standalone.halt();
    }
}

impl Connector for PhoneConnector {
    fn connect(&self) -> Result<ClientConnection, NotConnected> {
        self.current().connect()
    }

    fn embedded(&self) -> Option<Stamp> {
        self.current().embedded()
    }

    fn foreground(&self, in_front: bool) {
        self.current().foreground(in_front)
    }

    fn guest(&self) -> bool {
        self.current().guest()
    }

    fn stage_for_home(&self, path: &str) -> Option<String> {
        self.current().stage_for_home(path)
    }

    fn fetch_from_home(&self, path: &str, folder: &Path) -> Option<PathBuf> {
        self.current().fetch_from_home(path, folder)
    }

    fn state_dir(&self) -> Option<PathBuf> {
        self.current().state_dir()
    }
}

/// Lets the Kotlin half stop this app's core (`TauriGuest.stopCore`): when a home is installed while this app runs
/// standalone, or when the home takes its account (`HomeService` calls it in this app's process). The Kotlin half
/// calls the channel and waits: the core is stopped when the call returns.
pub fn install_stop_hook(native: &Native, connector: &Arc<PhoneConnector>) {
    let weak = Arc::downgrade(connector);
    let channel = native.half().channel(Box::new(move |event| {
        if event["kind"] == "stop" {
            if let Some(connector) = weak.upgrade() {
                connector.stop_for_move();
            }
        }
    }));
    if let Err(error) = native.half().call("homeStopHook", json!({"channel": channel})) {
        log(&format!("the home cannot stop this app's core before a move: {error}"));
    }
}

/// The file objects' paths in an intent the page sends, staged into the home's folder (a guest): `send_files`'
/// files, `send_message`'s attachments, `make_download_link`'s file and `set_picture`'s picture. None when one could
/// not be staged.
pub fn stage_paths(connector: &dyn Connector, kind: &str, fields: &mut Map<String, Value>) -> Option<()> {
    let stage = |object: &mut Value| -> Option<()> {
        let Some(path) = object.get("path").and_then(Value::as_str) else { return Some(()) };
        let staged = connector.stage_for_home(path)?;
        object["path"] = Value::from(staged);
        Some(())
    };
    match kind {
        "send_files" | "send_message" => {
            let key = if kind == "send_files" { "files" } else { "attachments" };
            for file in fields.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
                stage(file)?;
            }
        }
        "make_download_link" => {
            if let Some(file) = fields.get_mut("file") {
                stage(file)?;
            }
        }
        "set_picture" => {
            if let Some(picture) = fields.get_mut("picture") {
                stage(picture)?;
            }
        }
        _ => {}
    }
    Some(())
}
