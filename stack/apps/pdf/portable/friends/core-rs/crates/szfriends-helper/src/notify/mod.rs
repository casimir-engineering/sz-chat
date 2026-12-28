//! System notifications (ADR 0017, PROTOCOL.md § Notifications): the service decides, a [`Notifier`] posts. On
//! Windows, Linux and macOS the helper process posts (toasts, org.freedesktop.Notifications, the notification centre
//! under the helper's bundle); on phones the Tauri plugin's
//! native code does, through its own `Notifier`; in a test home every request goes to the JSON-lines [`FileSink`].

#[cfg(target_os = "linux")]
pub mod freedesktop;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod prefs;
pub mod toast;
#[cfg(windows)]
pub mod windows;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The name notifications come from on Windows and Linux.
pub const APP_NAME: &str = "Shenzhen Friends";
/// Windows: the AppUserModelID toasts are posted under, registered under HKCU with [`APP_NAME`] and the icon.
pub const APP_USER_MODEL_ID: &str = "com.intuition.shenzhenfriends";
/// The icon notifications show (written next to the state on first use).
pub const ICON_PNG: &[u8] = include_bytes!("../../resources/notify-icon.png");

/// How a platform notifier hands a click or a reply back to the service (Linux's ActionInvoked, a phone's response).
pub type Responder = Arc<dyn Fn(Response) + Send + Sync>;

/// Where a click goes: `url` is `<scheme>://friends/conversation/<id>` (or `<scheme>://friends`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub url: String,
    pub app_id: String,
    /// The app's executable or bundle when known (Linux, Windows); `None` on phones.
    pub app_path: Option<String>,
}

/// Inline reply labels (messages only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub label: String,
    pub placeholder: String,
    pub send: String,
}

/// One notification, as ADR 0017 § The request gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// `message:<item id>`, `missed_call:<item id>`, `file:<transfer id>`, `request:<conversation id>:<n>`, `join:<join id>`, `link:<id>`.
    pub key: String,
    /// `message`, `file`, `request`, `link`, `join`, `needs_you`, `history_import`.
    pub kind: &'static str,
    /// `messages`, `files`, `requests`.
    pub channel: &'static str,
    pub conversation_id: Option<String>,
    pub thread: String,
    pub title: String,
    pub body: String,
    /// RFC 3339 UTC.
    pub time: String,
    pub reply: Option<Reply>,
    pub open: Open,
    /// With `needs_you`: the request as the chat list has it.
    pub needs_you: Option<serde_json::Value>,
    /// With `history_import`: the app's row as the chat list has it.
    pub import: Option<serde_json::Value>,
    /// In a linked app's group: who wrote the newest message, as `sender_id` of its item.
    pub sender_id: Option<String>,
}

impl Request {
    pub fn to_json(&self) -> serde_json::Value {
        let mut request=serde_json::json!({
            "key": self.key, "kind": self.kind, "channel": self.channel,
            "conversation_id": self.conversation_id, "thread": self.thread,
            "title": self.title, "body": self.body, "time": self.time,
            "reply": self.reply.as_ref().map(|r| serde_json::json!({
                "label": r.label, "placeholder": r.placeholder, "send": r.send })),
            "open": { "url": self.open.url, "app_id": self.open.app_id, "app_path": self.open.app_path },
        });
        if self.kind=="group" {
            if let Some(seq)=self.key.strip_prefix(&self.thread).and_then(|v|v.strip_prefix(':'))
                .and_then(|s|s.split_once(':')).and_then(|(n,_)|n.parse::<i64>().ok()){
                request["history_id"]=serde_json::json!(format!("h{seq}"));
            }
        }
        // Its kind is `message`, as for every app from before: this tells one that writes its own words.
        if self.key.starts_with("missed_call:") {
            request["event"] = serde_json::json!("missed_call");
        }
        if let Some(id) = &self.sender_id {
            request["sender_id"] = serde_json::json!(id);
        }
        if let Some(row) = &self.needs_you {
            request["needs_you"] = row.clone();
        }
        if let Some(row) = &self.import {
            request["history_import"] = row.clone();
        }
        request
    }
}

/// What the system allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    NotAsked,
    /// Windows, Linux: nothing to ask.
    NotNeeded,
    /// Linux with no notification service on the session bus.
    Unavailable,
}

impl From<Permission> for szfriends_core::presentation::NotifyPermission {
    fn from(permission: Permission) -> Self {
        match permission {
            Permission::Granted => Self::Granted,
            Permission::Denied => Self::Denied,
            Permission::NotAsked => Self::NotAsked,
            Permission::NotNeeded => Self::NotNeeded,
            Permission::Unavailable => Self::Unavailable,
        }
    }
}

impl Permission {
    /// Whether a request may be posted now.
    pub fn allows_posting(self) -> bool {
        matches!(self, Self::Granted | Self::NotNeeded)
    }
}

/// A click or a reply, from the system or `test_notification_response`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Open { key: String },
    Reply { key: String, text: String },
}

/// Posts what the service decided. Implementations never block the service for long.
pub trait Notifier: Send + Sync {
    fn post(&self, request: &Request);
    /// Remove delivered notifications of one conversation (read here or elsewhere).
    fn withdraw(&self, thread: &str);
    /// A message was taken back: the notifications `keys` of `thread` go, and `left` is all that its notifications
    /// still say, in order. Never a sound, and nothing the person dismissed comes back.
    fn withdraw_some(&self, thread: &str, keys: &[String], left: &[Request]) {
        let _ = (keys, left);
        self.withdraw(thread);
    }
    fn permission(&self) -> Permission;
    /// Ask the system (`allow_notifications`); a no-op where nothing can be asked.
    fn ask(&self);
    /// Route a click the platform does not route by itself (Linux, the sink): open `open.url` in `open.app_path`.
    fn open(&self, open: &Open);
    /// Whether the system took all it was given to post. Waits for it until the oldest is `within` old.
    fn taken(&self, within: Duration) -> bool {
        let _ = within;
        true
    }
}

type Job = Box<dyn FnOnce(&dyn Notifier) + Send>;

/// A notifier that waits for the system's answer (iOS), on a thread of its own: the service's carries calls and lines.
pub struct Apart {
    inner: Arc<dyn Notifier>,
    jobs: Mutex<mpsc::Sender<Job>>,
    /// When each of those not taken yet was given, oldest first.
    given: Arc<(Mutex<std::collections::VecDeque<Instant>>, Condvar)>,
}

impl Apart {
    pub fn new(inner: Arc<dyn Notifier>) -> Arc<dyn Notifier> {
        let (jobs, waiting) = mpsc::channel::<Job>();
        let posts = inner.clone();
        let run = move || waiting.into_iter().for_each(|job| job(&*posts));
        if std::thread::Builder::new().name("friends-notify".into()).spawn(run).is_err() {
            return inner;
        }
        Arc::new(Self { inner, jobs: Mutex::new(jobs), given: Arc::default() })
    }

    fn give(&self, job: Job) {
        let _ = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(job);
    }
}

impl Notifier for Apart {
    fn post(&self, request: &Request) {
        let (request, given) = (request.clone(), self.given.clone());
        given.0.lock().unwrap_or_else(|e| e.into_inner()).push_back(Instant::now());
        self.give(Box::new(move |inner| {
            inner.post(&request);
            given.0.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            given.1.notify_all();
        }));
    }
    fn withdraw(&self, thread: &str) {
        let thread = thread.to_owned();
        self.give(Box::new(move |inner| inner.withdraw(&thread)));
    }
    fn withdraw_some(&self, thread: &str, keys: &[String], left: &[Request]) {
        let (thread, keys, left) = (thread.to_owned(), keys.to_vec(), left.to_vec());
        self.give(Box::new(move |inner| inner.withdraw_some(&thread, &keys, &left)));
    }
    fn permission(&self) -> Permission {
        self.inner.permission()
    }
    fn ask(&self) {
        self.give(Box::new(|inner| inner.ask()));
    }
    fn open(&self, open: &Open) {
        self.inner.open(open);
    }
    fn taken(&self, within: Duration) -> bool {
        let mut given = self.given.0.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(oldest) = given.front() {
            let left = within.saturating_sub(oldest.elapsed());
            if left.is_zero() {
                return false;
            }
            given = self.given.1.wait_timeout(given, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }
}

/// The test home's sink: `<state dir>/notifications.jsonl`, one JSON object per line. Never touches the system.
#[derive(Debug)]
pub struct FileSink {
    path: PathBuf,
    permission: Permission,
    lock: Mutex<()>,
}

impl FileSink {
    /// `SZFRIENDS_NOTIFY_PERMISSION`: `granted` (default), `denied`, `not_asked`.
    pub fn new(state_dir: &std::path::Path) -> Self {
        let permission = match std::env::var("SZFRIENDS_NOTIFY_PERMISSION").as_deref() {
            Ok("denied") => Permission::Denied,
            Ok("not_asked") => Permission::NotAsked,
            _ => Permission::Granted,
        };
        Self { path: state_dir.join("notifications.jsonl"), permission, lock: Mutex::new(()) }
    }

    fn append(&self, value: serde_json::Value) {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = writeln!(file, "{value}");
        }
    }
}

impl Notifier for FileSink {
    fn post(&self, request: &Request) {
        self.append(request.to_json());
    }
    fn withdraw(&self, thread: &str) {
        self.append(serde_json::json!({ "withdraw": { "thread": thread } }));
    }
    fn withdraw_some(&self, thread: &str, keys: &[String], left: &[Request]) {
        let left: Vec<_> = left.iter().map(Request::to_json).collect();
        self.append(serde_json::json!({ "withdraw": { "thread": thread, "keys": keys, "left": left } }));
    }
    fn permission(&self) -> Permission {
        self.permission
    }
    fn ask(&self) {
        self.append(serde_json::json!({ "asked": true }));
    }
    fn open(&self, open: &Open) {
        self.append(serde_json::json!({ "opened": {
            "url": open.url, "app_id": open.app_id, "app_path": open.app_path } }));
    }
}

impl Response {
    pub fn key(&self) -> &str {
        match self {
            Self::Open { key } | Self::Reply { key, .. } => key,
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
static DESKTOP_SILENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Dedicated desktop processes without OS notifications opt out before opening a store, including after resets.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub(crate) fn disable_desktop_notifications() {
    DESKTOP_SILENT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The notifier this desktop posts with: the test home's sink, Windows toasts, freedesktop notifications on Linux, the
/// notification centre on macOS (for a bundled helper); None elsewhere (a phone's host installs its own, `Service::install_notifier`).
pub fn platform_notifier(state_dir: &Path, test_home: bool, responder: Responder) -> Option<Arc<dyn Notifier>> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    if DESKTOP_SILENT.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if test_home {
        return Some(Arc::new(FileSink::new(state_dir)));
    }
    let _ = &responder;
    #[cfg(target_os = "linux")]
    return Some(Arc::new(freedesktop::FreedesktopNotifier::start(state_dir, responder)));
    #[cfg(windows)]
    return Some(Arc::new(windows::ToastNotifier::new(state_dir)));
    #[cfg(target_os = "macos")]
    return macos::CenterNotifier::start(responder).map(|n| Arc::new(n) as Arc<dyn Notifier>);
    #[allow(unreachable_code)]
    None
}

/// The icon's file, written into the state directory when missing; None when it cannot be.
pub fn icon_file(state_dir: &Path) -> Option<PathBuf> {
    let path = state_dir.join("notify-icon.png");
    if std::fs::metadata(&path).map(|m| m.len() == ICON_PNG.len() as u64).unwrap_or(false) {
        return Some(path);
    }
    std::fs::write(&path, ICON_PNG).ok()?;
    Some(path)
}
