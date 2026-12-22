//! The plugin's Kotlin (`android/`) and Swift (`ios/`) side, called from Rust: where the app's private files are,
//! the key store, the share sheet and links. The same native class answers Nearby's calls (`crate::nearby`), which
//! ask for their permissions when the core powers Bluetooth up (on `activate`). Each call blocks its thread until the
//! platform answers, so none is made on the main thread.
//!
//! Rust reaches that side through [`NativeHalf`], so the same code serves two hosts: a Tauri app (the plugin's handle,
//! `crate::mobile`) and a plain Android app that loads the core as a JNI library (`core-rs/crates/szfriends-android`),
//! where the same Kotlin classes answer through a small stand-in for Tauri's Android API.

use std::path::PathBuf;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;
#[cfg(target_os = "ios")]
use zeroize::Zeroizing;

use super::keys::{hex, unhex};
#[cfg(target_os = "android")]
use super::keys::{Sealer, Unsealed};

/// How Rust reaches the platform half: commands by name with a JSON payload, and channels the platform reports on.
pub trait NativeHalf: Send + Sync + 'static {
    /// Runs `command` and blocks until the platform resolves or rejects it (it may answer later, from another
    /// thread), so it is never called on the app's main thread.
    fn call(&self, command: &str, payload: Value) -> Result<Value, String>;
    /// A channel whose JSON messages go to `on_event`, as the value a command's payload carries it in.
    fn channel(&self, on_event: Box<dyn Fn(Value) + Send + Sync>) -> Value;
}

/// The platform half of the plugin, registered when the app starts (it only answers calls; it starts nothing).
#[derive(Clone)]
pub struct Native(Arc<dyn NativeHalf>);

impl std::fmt::Debug for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Native")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dirs {
    base: String,
    /// Android's SDK version; none on iOS.
    #[serde(default)]
    sdk: Option<u32>,
    /// The device's name as its system shows it ("Pixel 9", "iPhone"): what the person's other computers call it.
    #[serde(default)]
    name: Option<String>,
    /// Android: the app's external folders, where its log file may go, best first.
    #[serde(default)]
    logs: Vec<String>,
}

/// A MediaStore item's size now (`downloadSize`), and a readable copy of it (`downloadCopy`).
#[derive(Deserialize)]
#[cfg_attr(target_os = "ios", allow(dead_code))]
struct MediaItem {
    size: Option<u64>,
    path: Option<String>,
}

/// Where `publishDownload` put a received file: a path or a content URI, and the name it got.
#[derive(Deserialize)]
#[cfg_attr(target_os = "ios", allow(dead_code))]
struct Published {
    location: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Secret {
    secret: Option<String>,
    #[serde(default)]
    #[cfg_attr(target_os = "ios", allow(dead_code))]
    key_gone: bool,
}

#[derive(Deserialize)]
#[cfg_attr(target_os = "ios", allow(dead_code))]
struct Sealed {
    sealed: String,
}

#[derive(Deserialize)]
struct Done {
    #[serde(default)]
    done: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item<'a> {
    alias: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
}

impl Native {
    pub fn new(half: Arc<dyn NativeHalf>) -> Self {
        Self(half)
    }

    /// The registered half, which answers Nearby's commands too (`crate::nearby::install`).
    pub fn half(&self) -> Arc<dyn NativeHalf> {
        self.0.clone()
    }

    fn call<T: DeserializeOwned>(&self, command: &str, payload: impl Serialize) -> Result<T, String> {
        let payload = serde_json::to_value(payload).map_err(|e| e.to_string())?;
        serde_json::from_value(self.0.call(command, payload)?).map_err(|e| e.to_string())
    }

    /// The private directory Friends keeps its files in (Android's no-backup directory, iOS's Application Support),
    /// and Android's SDK version.
    /// The private base folder, Android's SDK version, and the folders the log file may go in (Android).
    pub fn dirs(&self) -> Option<(PathBuf, Option<u32>, Vec<PathBuf>)> {
        let dirs: Dirs = self.call("dirs", json!({})).ok()?;
        if let Some(name) = dirs.name.as_deref() {
            szfriends_helper::service::set_local_device_name(name);
        }
        let logs = dirs.logs.iter().map(PathBuf::from).filter(|p| p.is_absolute()).collect();
        Some((PathBuf::from(dirs.base), dirs.sdk, logs)).filter(|(p, _, _)| p.is_absolute())
    }

    /// Keeps `path` out of backups (iOS); checked at every start. Android's no-backup directory needs nothing.
    pub fn exclude_from_backup(&self, path: &std::path::Path) -> bool {
        let answer: Result<Done, _> = self.call("excludeFromBackup", json!({"path": path.to_string_lossy()}));
        answer.is_ok_and(|d| d.done)
    }

    /// The system's share sheet for a received file (Save to Files is one of its choices on iOS; Android offers
    /// saving and sharing).
    pub fn share(&self, path: &str) -> bool {
        let answer: Result<Done, _> = self.call("share", json!({"path": path}));
        answer.is_ok_and(|d| d.done)
    }

    /// Attach files (`pickFiles`: the system's document picker, any type, several at once) or a share from another app
    /// (`sharedFiles`): the platform half copies each file into a subfolder of `folder` as it reads it, never whole in
    /// memory, and answers `[{"path": …}]`; None when the person cancelled or nothing was shared.
    pub fn copy_files(&self, command: &str, folder: &std::path::Path) -> Option<serde_json::Value> {
        #[derive(Deserialize)]
        struct Copied {
            #[serde(default)]
            files: Option<serde_json::Value>,
        }
        let answer: Copied = self.call(command, json!({"folder": folder.to_string_lossy()})).ok()?;
        answer.files
    }

    pub fn open_url(&self, url: &str) -> bool {
        let answer: Result<Done, _> = self.call("openUrl", json!({"url": url}));
        answer.is_ok_and(|d| d.done)
    }

    #[cfg(target_os = "ios")]
    pub fn keychain_read(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let answer: Secret = self.call("keychainRead", Item { alias: account, data: None })?;
        match answer.secret {
            Some(text) => unhex(&text).map(Some).ok_or_else(|| "not hex".into()),
            None => Ok(None),
        }
    }

    #[cfg(target_os = "ios")]
    pub fn keychain_add(&self, account: &str, secret: &[u8]) -> Result<(), String> {
        let done: Done = self.call("keychainAdd", Item { alias: account, data: Some(hex(secret)) })?;
        done.done.then_some(()).ok_or_else(|| "not added".into())
    }

    #[cfg(target_os = "ios")]
    pub fn keychain_delete(&self, account: &str) -> Result<(), String> {
        let done: Done = self.call("keychainDelete", Item { alias: account, data: None })?;
        done.done.then_some(()).ok_or_else(|| "not deleted".into())
    }
}

/// Android's public Downloads, through the Kotlin side's MediaStore (`publishDownload`).
#[cfg(target_os = "android")]
pub struct MediaStoreDownloads(pub Native);

#[cfg(target_os = "android")]
impl szfriends_core::store::ExternalPublisher for MediaStoreDownloads {
    fn publish(&self, staged: &std::path::Path, name: &str) -> std::io::Result<(String, String)> {
        let answer: Published = self
            .0
            .call("publishDownload", json!({"path": staged.to_string_lossy(), "name": name}))
            .map_err(std::io::Error::other)?;
        Ok((answer.location, answer.name))
    }

    fn size(&self, location: &str) -> Option<u64> {
        let answer: MediaItem = self.0.call("downloadSize", json!({"location": location})).ok()?;
        answer.size
    }

    fn copy_out(&self, location: &str) -> Option<std::path::PathBuf> {
        let answer: MediaItem = self.0.call("downloadCopy", json!({"location": location})).ok()?;
        answer.path.map(std::path::PathBuf::from)
    }
}

#[cfg(target_os = "android")]
impl Sealer for Native {
    fn seal(&self, alias: &str, secret: &[u8]) -> Result<Vec<u8>, String> {
        let sealed: Sealed = self.call("seal", Item { alias, data: Some(hex(secret)) })?;
        unhex(&sealed.sealed).map(|v| v.to_vec()).ok_or_else(|| "not hex".into())
    }

    fn unseal(&self, alias: &str, sealed: &[u8]) -> Result<Unsealed, String> {
        let answer: Secret = self.call("unseal", Item { alias, data: Some(hex(sealed)) })?;
        if answer.key_gone {
            return Ok(Unsealed::KeyGone);
        }
        let text = answer.secret.ok_or("no secret")?;
        unhex(&text).map(Unsealed::Secret).ok_or_else(|| "not hex".into())
    }

    fn forget(&self, alias: &str) -> Result<(), String> {
        let done: Done = self.call("forget", Item { alias, data: None })?;
        done.done.then_some(()).ok_or_else(|| "not forgotten".into())
    }
}

#[cfg(target_os = "ios")]
impl super::keys::Keychain for Native {
    fn read(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        self.keychain_read(account)
    }

    fn add(&self, account: &str, secret: &[u8]) -> Result<(), String> {
        self.keychain_add(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.keychain_delete(account)
    }
}

/// The person's own key store on this phone.
pub fn key_store(native: &Native, base: &std::path::Path) -> super::Keys {
    let native = Arc::new(native.clone());
    #[cfg(target_os = "android")]
    {
        let directory = base.join("FriendsKeys");
        Arc::new(move || Box::new(super::keys::SealedFileKeyStore::new(directory.clone(), native.clone())))
    }
    #[cfg(target_os = "ios")]
    {
        let _ = base;
        Arc::new(move || Box::new(super::keys::KeychainKeyStore::new(native.clone())))
    }
}
