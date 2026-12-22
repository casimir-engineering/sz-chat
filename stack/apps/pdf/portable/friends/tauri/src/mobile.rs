//! Phones: the plugin's Kotlin or Swift half registered with Tauri, as the [`NativeHalf`] the phone code calls
//! (`phone::native`, `nearby`). The phone code itself names no Tauri type, so a plain Android app reuses it over JNI.

use serde::de::DeserializeOwned;
use serde_json::Value;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::Runtime;

use crate::phone::native::{Native, NativeHalf};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_szfriends);

/// The Kotlin class's package and name.
#[cfg(target_os = "android")]
const ANDROID_PACKAGE: &str = "com.shenzhen.friends";

struct TauriHalf<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> NativeHalf for TauriHalf<R> {
    fn call(&self, command: &str, payload: Value) -> Result<Value, String> {
        self.0.run_mobile_plugin::<Value>(command, payload).map_err(|e| e.to_string())
    }

    fn channel(&self, on_event: Box<dyn Fn(Value) + Send + Sync>) -> Value {
        // Tauri keeps a phone's channel registered once made, so its serialized id stays valid after this drops.
        let channel: Channel = Channel::new(move |body| {
            if let InvokeResponseBody::Json(text) = body {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    on_event(value);
                }
            }
            Ok(())
        });
        serde_json::to_value(&channel).unwrap_or_default()
    }
}

/// Registers the platform half once (Tauri keeps one per plugin); it only answers calls and starts nothing.
pub fn register<R: Runtime, C: DeserializeOwned>(api: &PluginApi<R, C>) -> Result<Native, String> {
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin(ANDROID_PACKAGE, "FriendsPlugin");
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_szfriends);
    let handle = handle.map_err(|e| e.to_string())?;
    Ok(Native::new(std::sync::Arc::new(TauriHalf(handle))))
}
