//! Same phone service and transport used by the Android plugin, with native Swift command dispatch.
#![allow(dead_code)]
#[path = "../../../../stack/apps/pdf/portable/friends/tauri/src/link/mod.rs"]
mod link;
#[path = "../../../../stack/apps/pdf/portable/friends/tauri/src/nearby.rs"]
mod nearby;
#[path = "../../../../stack/apps/pdf/portable/friends/tauri/src/phone/mod.rs"]
mod phone;
#[path = "../../../../stack/apps/pdf/portable/friends/tauri/src/streams.rs"]
mod streams;

use link::{embedded::EmbeddedConnector, Connector};
use phone::native::{Native, NativeHalf};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::{c_char, CStr, CString},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, LazyLock, Mutex, OnceLock,
    },
    time::Duration,
};
use szfriends_helper::transport::Duplex;

type Event = Arc<dyn Fn(Value) + Send + Sync>;
static IDS: AtomicU64 = AtomicU64::new(1);
static COMMANDS: LazyLock<Mutex<HashMap<u64, mpsc::Sender<Value>>>> =
    LazyLock::new(Default::default);
static CHANNELS: LazyLock<Mutex<HashMap<u64, Event>>> = LazyLock::new(Default::default);
static CONNECTOR: OnceLock<EmbeddedConnector> = OnceLock::new();
static STREAM: Mutex<Option<Arc<dyn Duplex>>> = Mutex::new(None);

extern "C" {
    fn friends_to_swift(payload: *const c_char);
}

fn emit(value: Value) {
    let data = CString::new(value.to_string()).expect("escaped JSON");
    // SAFETY: Swift copies the string before returning. It never retains or frees this pointer.
    unsafe { friends_to_swift(data.as_ptr()) }
}

struct Swift;
impl NativeHalf for Swift {
    fn call(&self, command: &str, payload: Value) -> Result<Value, String> {
        let (sender, receiver) = mpsc::channel();
        let id = IDS.fetch_add(1, Ordering::Relaxed);
        COMMANDS.lock().unwrap().insert(id, sender);
        emit(json!({"command":command, "payload":payload,"id":id}));
        let answer = receiver.recv_timeout(Duration::from_secs(60));
        COMMANDS.lock().unwrap().remove(&id);
        answer
            .ok()
            .filter(|v| !v.is_null())
            .ok_or_else(|| format!("{command} unavailable"))
    }

    fn channel(&self, action: Box<dyn Fn(Value) + Send + Sync>) -> Value {
        let id = IDS.fetch_add(1, Ordering::Relaxed);
        CHANNELS.lock().unwrap().insert(id, Arc::from(action));
        json!(id)
    }
}

/// # Safety
/// Swift supplies a valid NUL-terminated UTF-8 JSON string for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn friends_reply(id: u64, data: *const c_char) {
    if data.is_null() {
        return;
    }
    let Ok(value) = serde_json::from_slice::<Value>(CStr::from_ptr(data).to_bytes()) else {
        return;
    };
    if let Some(sender) = COMMANDS.lock().unwrap().remove(&id) {
        let _ = sender.send(value);
        return;
    }
    let event = CHANNELS.lock().unwrap().get(&id).cloned();
    if let Some(event) = event {
        event(value)
    }
}

/// # Safety
/// Swift supplies a valid NUL-terminated UTF-8 JSON string for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn friends_send(data: *const c_char) -> bool {
    if data.is_null() {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<Value>(CStr::from_ptr(data).to_bytes()) else {
        return false;
    };
    let Ok(frame) = szfriends_contract::framing::encode(&value) else {
        return false;
    };
    let stream = STREAM.lock().unwrap().clone();
    stream.is_some_and(|s| s.write_all(&frame).is_ok())
}

#[no_mangle]
pub extern "C" fn friends_foreground(active: bool) {
    std::thread::spawn(move || {
        if let Some(connector) = CONNECTOR.get() {
            connector.foreground(active)
        }
    });
}

#[no_mangle]
pub extern "C" fn friends_start() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        // The embedded service and phone link share this sink. Disable it
        // before any worker can start, independently of the UI debug toggle.
        szfriends_helper::log::disable_diagnostics();
        std::thread::spawn(|| {
            let swift = Arc::new(Swift);
            nearby::install(swift.clone());
            let mut told = false;
            let home = loop {
                if let Some(home) = private_home(Native::new(swift.clone())) {
                    break home;
                }
                if !std::mem::replace(&mut told, true) {
                    emit(json!({"type":"unavailable"}));
                }
                std::thread::sleep(Duration::from_secs(1));
            };
            let connector = CONNECTOR.get_or_init(|| home);
            loop {
                let Ok(mut client) = connector.connect() else {
                    if !std::mem::replace(&mut told, true) {
                        emit(json!({"type":"unavailable"}));
                    }
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                };
                told = false;
                *STREAM.lock().unwrap() = Some(client.stream());
                emit(json!({"type":"connected"}));
                while let Ok(Some(frame)) = client.next_frame() {
                    emit(frame);
                }
                STREAM.lock().unwrap().take();
                emit(json!({"type":"disconnected"}));
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    });
}

// Keep incoming files beside the private store. The general plugin's iOS default is a Files-visible Documents folder.
fn private_home(native: Native) -> Option<EmbeddedConnector> {
    use szfriends_core::store::{PhoneFolder, ReceivedDefaults};
    let (base, _, _) = native.dirs()?;
    let state = base.join("Friends");
    phone::keys::private_directory(&state).ok()?;
    if !native.exclude_from_backup(&state) {
        return None;
    }
    szfriends_helper::service::set_home_app("SZ Chat");
    let keys = phone::native::key_store(&native, &base);
    let received = ReceivedDefaults {
        folder: Some(state.join("received")),
        external: None,
        phone: Some(PhoneFolder::App),
    };
    let notifier = phone::notify::PhoneNotifier::start(native.half(), "szmessenger", "SZ Chat");
    let notify = Arc::new(phone::notify::Notifications(notifier));
    Some(EmbeddedConnector::new(state, keys, received).with_notify(notify))
}
