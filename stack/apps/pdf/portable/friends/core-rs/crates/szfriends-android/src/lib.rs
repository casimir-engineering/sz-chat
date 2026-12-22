//! Shenzhen Friends in a plain Android app (no Tauri): the same embedded phone service the Tauri plugin runs on
//! Android (ADR 0015 § 3), loaded as `libszfriends_android.so`, with the app speaking PROTOCOL.md's frames itself.
//!
//! The phone code is the plugin's own files (`tauri/src/phone/`, `link/`, `nearby.rs`, `streams.rs`), compiled here
//! through `#[path]` in the same module layout, so `crate::phone` and `crate::link::log` resolve as in the plugin and
//! one source serves both. Where the plugin reaches its Kotlin half through Tauri, this library reaches the same
//! Kotlin classes (FriendsPlugin, NearbyPlugin) through `half.rs`; the Kotlin side is `friends/android/`, whose
//! facade, `app.shenzhen.friends.embed.SZFriends`, is what the app calls (docs/android-embedding.md).
//!
//! The JNI surface, on `app.shenzhen.friends.embed.SZFriendsNative`, is called by that facade only:
//! `start(config, bridge)`, `send(frame)`, `foreground(inFront)`, `stop()`, and `channel(id, data)`, which carries
//! what the Kotlin classes report on a channel back to Rust; and for the phone's Friends home (ADR 0030)
//! `boot(config, bridge)`, `serve(fd)` and `halt()`.

#[cfg(target_os = "android")]
mod embed;
#[cfg(target_os = "android")]
mod half;

// The plugin's phone files. Tauri's commands use parts of them this library has no use for (the share sheet, links,
// picked files), so what is unused here is not an error.
#[cfg(target_os = "android")]
#[allow(dead_code)]
#[path = "../../../../tauri/src/link/mod.rs"]
mod link;
#[cfg(target_os = "android")]
#[path = "../../../../tauri/src/nearby.rs"]
mod nearby;
#[cfg(target_os = "android")]
#[allow(dead_code)]
#[path = "../../../../tauri/src/phone/mod.rs"]
mod phone;
#[cfg(target_os = "android")]
#[path = "../../../../tauri/src/streams.rs"]
mod streams;

#[cfg(target_os = "android")]
#[allow(unsafe_code)] // `#[no_mangle]`: JNI finds the app's native methods by these names.
mod exports {
    use jni::objects::{JClass, JObject, JString};
    use jni::sys::{jboolean, jint, jlong, JNI_FALSE, JNI_TRUE};
    use jni::JNIEnv;

    fn text(env: &mut JNIEnv, value: &JString) -> Option<String> {
        env.get_string(value).ok().map(Into::into)
    }

    /// Gives `ndk_context` the JavaVM and the application, once: crates the core uses read them on Android (iroh's
    /// DNS resolver, netdev's interfaces) and abort without them. Tauri's runtime sets them in a Tauri app.
    fn android_context(env: &mut JNIEnv) -> Option<()> {
        static SET: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if SET.get().is_some() {
            return Some(());
        }
        let vm = env.get_java_vm().ok()?;
        let app = env
            .call_static_method("android/app/ActivityThread", "currentApplication", "()Landroid/app/Application;", &[])
            .and_then(|v| v.l())
            .ok()
            .filter(|o| !o.is_null())?;
        let app = env.new_global_ref(app).ok()?;
        SET.get_or_init(|| {
            // SAFETY: both pointers stay valid for the life of the process: the VM, and a global reference to the
            // application that is never released.
            unsafe { ndk_context::initialize_android_context(vm.get_java_vm_pointer().cast(), app.as_obj().as_raw().cast()) };
            std::mem::forget(app);
        });
        Some(())
    }

    /// Starts Friends once per process (later calls after `stop` connect again); answers at once, the core starts on
    /// a thread of its own. `config`: `{"appName", "linkScheme", "testHome"?}`; `bridge`: the facade's bridge object.
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_start<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        config: JString<'local>,
        bridge: JObject<'local>,
    ) -> jboolean {
        let Some(config) = text(&mut env, &config) else { return JNI_FALSE };
        if android_context(&mut env).is_none() {
            return JNI_FALSE;
        }
        let started = (|| {
            let vm = env.get_java_vm().ok()?;
            let bridge = env.new_global_ref(bridge).ok()?;
            crate::embed::start(&config, crate::half::JniHalf::new(vm, bridge)).then_some(())
        })();
        if started.is_some() {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    /// Locates Friends without opening the app's own connection (a home started for a guest); as `start` otherwise.
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_boot<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        config: JString<'local>,
        bridge: JObject<'local>,
    ) -> jboolean {
        let Some(config) = text(&mut env, &config) else { return JNI_FALSE };
        if android_context(&mut env).is_none() {
            return JNI_FALSE;
        }
        let booted = (|| {
            let vm = env.get_java_vm().ok()?;
            let bridge = env.new_global_ref(bridge).ok()?;
            crate::embed::boot(&config, crate::half::JniHalf::new(vm, bridge)).then_some(())
        })();
        if booted.is_some() {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    /// A guest app's socket (a detached file descriptor, which Rust owns from now on): one more connection to the
    /// core's protocol server, newline-delimited frames both ways. False when it could not be taken (then closed).
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_serve<'local>(
        _env: JNIEnv<'local>,
        _class: JClass<'local>,
        fd: jint,
    ) -> jboolean {
        use std::os::fd::FromRawFd;
        if fd < 0 {
            return JNI_FALSE;
        }
        // SAFETY: the facade detached this descriptor from its ParcelFileDescriptor and hands it over: nothing else
        // owns or closes it.
        let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
        if crate::embed::serve(stream) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    /// Stops the core for good in this process (its account moved to another app, or was retired).
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_halt<'local>(
        _env: JNIEnv<'local>,
        _class: JClass<'local>,
    ) {
        crate::embed::halt();
    }

    /// The home takes another app's account while its core runs: `swap` (a Runnable: the Kotlin half's import) runs
    /// on this thread with the store closed, then the core opens the account now in the folder and every connection
    /// reconnects. Blocks: never on the main thread.
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_reopen<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        swap: JObject<'local>,
    ) {
        crate::embed::reopen(|| {
            if env.call_method(&swap, "run", "()V", &[]).is_err() {
                // The Runnable catches its own failures; an exception that got through ends here, not in the core.
                let _ = env.exception_clear();
            }
        });
    }

    /// One client-protocol frame from the app; false when no connection is open (it is dropped).
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_send<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        frame: JString<'local>,
    ) -> jboolean {
        match text(&mut env, &frame) {
            Some(frame) if crate::embed::send(&frame) => JNI_TRUE,
            _ => JNI_FALSE,
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_foreground<'local>(
        _env: JNIEnv<'local>,
        _class: JClass<'local>,
        in_front: jboolean,
    ) {
        crate::embed::foreground(in_front != JNI_FALSE);
    }

    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_stop<'local>(
        _env: JNIEnv<'local>,
        _class: JClass<'local>,
    ) {
        crate::embed::stop();
    }

    /// What a Kotlin `Channel` sent: JSON for the Rust callback registered under `id`.
    #[no_mangle]
    pub extern "system" fn Java_app_shenzhen_friends_embed_SZFriendsNative_channel<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        id: jlong,
        data: JString<'local>,
    ) {
        if let Some(data) = text(&mut env, &data) {
            crate::half::channel_data(id as u64, &data);
        }
    }
}
