//! The Kotlin half over JNI: what the Tauri plugin's `run_mobile_plugin` and `Channel` do for the same Kotlin
//! classes, here through the facade's bridge object (`friends/android/embed/…/Bridge.kt`).
//!
//! - A command calls `Bridge.call(command, payload)`, which runs the `@Command` method on the app's main thread, as
//!   Tauri does, and returns once the method resolves or rejects (perhaps later, from another thread). A command
//!   that answers later needs the main thread free, so the core's calls come from threads of its own: the JNI entry
//!   points that the main thread may call (`embed.rs`) never wait on a command.
//! - A channel is a callback registered here under an id; its payload value is `"__CHANNEL__:<id>"`, the form Tauri
//!   gives a channel, which the Kotlin stand-in turns back into a `Channel` whose `send` calls
//!   `SZFriendsNative.channel`.
//!
//! Rust's threads attach to the VM once and stay attached; each call runs in a local frame of its own, so no local
//! reference outlives it. The bridge is a global reference taken in `start`: a class looked up from a thread Rust
//! made would not see the app's classes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use jni::objects::{GlobalRef, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use serde_json::Value;

use crate::phone::native::NativeHalf;

type Listener = Arc<dyn Fn(Value) + Send + Sync>;

/// Every channel handed to Kotlin, by id. Channels live as long as the process, as Tauri keeps a phone's.
fn channels() -> &'static Mutex<HashMap<u64, Listener>> {
    static CHANNELS: OnceLock<Mutex<HashMap<u64, Listener>>> = OnceLock::new();
    CHANNELS.get_or_init(Mutex::default)
}

static NEXT_CHANNEL: AtomicU64 = AtomicU64::new(1);

/// What Kotlin sent on channel `id`; anything for an unknown channel, or not JSON, is dropped.
pub fn channel_data(id: u64, data: &str) {
    let listener = channels().lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned();
    if let (Some(listener), Ok(value)) = (listener, serde_json::from_str::<Value>(data)) {
        listener(value);
    }
}

/// The facade's bridge object, reached from any thread.
pub struct JniHalf {
    vm: JavaVM,
    bridge: GlobalRef,
}

impl std::fmt::Debug for JniHalf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JniHalf")
    }
}

const STRING_STRING_TO_STRING: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";

impl JniHalf {
    pub fn new(vm: JavaVM, bridge: GlobalRef) -> Arc<Self> {
        Arc::new(Self { vm, bridge })
    }

    /// Runs `body` on this thread's environment, in a local frame; a Java exception it raised is cleared (and
    /// printed to the log) and answers an error, since a pending exception would end the process at the next call.
    fn with_env<T>(&self, body: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Result<T, String> {
        let mut env = self.vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
        let bridge = self.bridge.as_obj();
        let result = env.with_local_frame(8, |env| body(env, bridge));
        if result.is_err() && env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        result.map_err(|e| e.to_string())
    }

    /// Calls a bridge method that takes strings and returns nothing.
    pub fn notify(&self, method: &str, arguments: &[&str]) {
        let signature = format!("({})V", "Ljava/lang/String;".repeat(arguments.len()));
        let _ = self.with_env(|env, bridge| {
            let mut strings = Vec::with_capacity(arguments.len());
            for argument in arguments {
                strings.push(env.new_string(argument)?);
            }
            let values: Vec<JValue> = strings.iter().map(JValue::from).collect();
            env.call_method(bridge, method, &signature, &values)?;
            Ok(())
        });
    }
}

impl NativeHalf for JniHalf {
    fn call(&self, command: &str, payload: Value) -> Result<Value, String> {
        let answer = self.with_env(|env, bridge| {
            let command = env.new_string(command)?;
            let payload = env.new_string(payload.to_string())?;
            let arguments = [JValue::from(&command), JValue::from(&payload)];
            let answer = env.call_method(bridge, "call", STRING_STRING_TO_STRING, &arguments)?.l()?;
            let answer: String = env.get_string(&JString::from(answer))?.into();
            Ok(answer)
        })?;
        // "r" and the resolved JSON, or "e" and the rejection's message (Bridge.kt).
        match answer.split_at_checked(1) {
            Some(("r", json)) => serde_json::from_str(json).map_err(|e| e.to_string()),
            Some(("e", message)) => Err(message.to_owned()),
            _ => Err(format!("no answer to {command}")),
        }
    }

    fn channel(&self, on_event: Box<dyn Fn(Value) + Send + Sync>) -> Value {
        let id = NEXT_CHANNEL.fetch_add(1, Ordering::Relaxed);
        channels().lock().unwrap_or_else(|e| e.into_inner()).insert(id, Arc::from(on_event));
        Value::String(format!("__CHANNEL__:{id}"))
    }
}
