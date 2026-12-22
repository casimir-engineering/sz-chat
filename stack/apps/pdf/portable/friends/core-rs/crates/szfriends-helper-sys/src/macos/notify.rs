//! System notifications on macOS (glue.h; notify.m): UserNotifications under this process's bundle, as the
//! Objective-C helper's SZFriendsNotifySystemPoster posts. Only for a bundled helper outside a test home.

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub type ResponseFn =
        extern "C" fn(context: *mut c_void, key: *const c_char, action: *const c_char, text: *const c_char);
    pub type PermissionFn = extern "C" fn(context: *mut c_void);
    pub type LaunchFn =
        extern "C" fn(context: *mut c_void, action: *const c_char, text: *const c_char, request: *const c_char);

    extern "C" {
        pub fn szf_mac_notify_start(
            on_response: ResponseFn,
            on_permission: PermissionFn,
            context: *mut c_void,
        ) -> c_int;
        pub fn szf_mac_notify_permission() -> c_int;
        pub fn szf_mac_notify_ask();
        pub fn szf_mac_notify_post(request_json: *const c_char);
        pub fn szf_mac_notify_withdraw(thread: *const c_char);
        pub fn szf_mac_notify_open(url: *const c_char, app_path: *const c_char);
        pub fn szf_mac_notify_open_now(url: *const c_char, app_path: *const c_char);
        pub fn szf_mac_notify_launch_response(seconds: f64, on_launch: LaunchFn, context: *mut c_void) -> c_int;
    }
}

/// A click ("open") or a reply ("reply" with its text) on the notification with this key.
pub type OnResponse = Box<dyn Fn(String, &str, Option<String>) + Send + Sync>;
/// The system's answer changed.
pub type OnPermission = Box<dyn Fn() + Send + Sync>;

struct Callbacks {
    response: OnResponse,
    permission: OnPermission,
}

static CALLBACKS: OnceLock<Callbacks> = OnceLock::new();

fn text(pointer: *const c_char) -> Option<String> {
    // SAFETY: the glue passes NUL-terminated strings, or NULL, valid for the call.
    (!pointer.is_null()).then(|| unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned())
}

extern "C" fn response(_: *mut c_void, key: *const c_char, action: *const c_char, reply: *const c_char) {
    if let (Some(callbacks), Some(key), Some(action)) = (CALLBACKS.get(), text(key), text(action)) {
        (callbacks.response)(key, &action, text(reply));
    }
}

extern "C" fn permission_changed(_: *mut c_void) {
    if let Some(callbacks) = CALLBACKS.get() {
        (callbacks.permission)();
    }
}

/// Starts the poster once per process; false when this process has no bundle to post under.
pub fn start(on_response: OnResponse, on_permission: OnPermission) -> bool {
    if CALLBACKS.set(Callbacks { response: on_response, permission: on_permission }).is_err() {
        return false;
    }
    // SAFETY: the callbacks are plain functions reading a process-wide OnceLock; the context is unused.
    unsafe { ffi::szf_mac_notify_start(response, permission_changed, std::ptr::null_mut()) == 1 }
}

/// 0 not asked, 1 denied, 2 granted.
pub fn permission() -> i32 {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_notify_permission() }
}

pub fn ask() {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_notify_ask() }
}

pub fn post(request_json: &str) {
    let Ok(json) = CString::new(request_json) else { return };
    // SAFETY: NUL-terminated; the glue copies it before returning.
    unsafe { ffi::szf_mac_notify_post(json.as_ptr()) }
}

pub fn withdraw(thread: &str) {
    let Ok(thread) = CString::new(thread) else { return };
    // SAFETY: as in post.
    unsafe { ffi::szf_mac_notify_withdraw(thread.as_ptr()) }
}

pub fn open(url: &str, app_path: Option<&str>) {
    let Ok(url) = CString::new(url) else { return };
    let app = app_path.and_then(|p| CString::new(p).ok());
    // SAFETY: as in post; NULL for no app.
    unsafe { ffi::szf_mac_notify_open(url.as_ptr(), app.as_ref().map_or(std::ptr::null(), |a| a.as_ptr())) }
}

/// [`open`], done before it returns: for a process about to exit.
pub fn open_now(url: &str, app_path: Option<&str>) {
    let Ok(url) = CString::new(url) else { return };
    let app = app_path.and_then(|p| CString::new(p).ok());
    // SAFETY: as in post; NULL for no app. The glue returns once LaunchServices answered.
    unsafe { ffi::szf_mac_notify_open_now(url.as_ptr(), app.as_ref().map_or(std::ptr::null(), |a| a.as_ptr())) }
}

/// The click or reply that made macOS launch this process, as [`launch_response`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchResponse {
    /// `open` or `reply`.
    pub action: String,
    /// The reply's text.
    pub text: Option<String>,
    /// The notification's request JSON, as [`post`] gave it.
    pub request: Option<String>,
}

extern "C" fn launch_response_read(
    context: *mut c_void,
    action: *const c_char,
    reply: *const c_char,
    request: *const c_char,
) {
    // SAFETY: the context is the `Option<LaunchResponse>` launch_response lends for the duration of the call.
    let slot = unsafe { &mut *context.cast::<Option<LaunchResponse>>() };
    if let Some(action) = text(action) {
        *slot = Some(LaunchResponse { action, text: text(reply), request: text(request) });
    }
}

/// Waits up to `seconds`, on this thread's run loop (the main thread's), for the notification response that launched
/// this process: a helper launched by macOS for a click or a reply while another helper holds the lock. `None` when
/// none came or this process has no bundle. Never in a process that started the poster ([`start`]).
pub fn launch_response(seconds: f64) -> Option<LaunchResponse> {
    let mut slot: Option<LaunchResponse> = None;
    // SAFETY: the callback runs at most once, before the call returns, and writes only into `slot`, which outlives it.
    unsafe { ffi::szf_mac_notify_launch_response(seconds, launch_response_read, (&raw mut slot).cast()) };
    slot
}
