//! Nearby on macOS (glue.h; nearby.m, bluetooth.m, status.m): Bonjour and AWDL through Network.framework, the
//! CoreBluetooth radio, the streams both open, and this Mac's STATUS facts, behind safe calls. Everything the glue
//! reports goes to the one sink [`set_sink`] installs, from the glue's own queues and threads.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::OnceLock;
use std::time::Duration;

mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub type SinkFn =
        extern "C" fn(context: *mut c_void, kind: c_int, id: u64, text: *const c_char, bytes: *const u8, length: usize);

    extern "C" {
        pub fn szf_mac_nearby_set_sink(sink: SinkFn, context: *mut c_void);
        pub fn szf_mac_net_register(
            service_type: *const c_char,
            name: *const c_char,
            keys: *const *const c_char,
            values: *const *const c_char,
            count: usize,
        ) -> c_int;
        pub fn szf_mac_net_withdraw(name: *const c_char);
        pub fn szf_mac_net_unregister(name: *const c_char);
        pub fn szf_mac_net_browse(service_type: *const c_char);
        pub fn szf_mac_net_stop();
        pub fn szf_mac_net_connect(name: *const c_char, dial: u64);
        pub fn szf_mac_net_resolve(name: *const c_char, timeout_ms: c_int, out: *mut c_char, cap: usize) -> c_int;
        pub fn szf_mac_net_on_wifi() -> c_int;
        pub fn szf_mac_stream_write(id: u64, bytes: *const u8, length: usize);
        pub fn szf_mac_stream_close(id: u64);
        pub fn szf_mac_local_status(out: *mut c_char, cap: usize) -> c_int;
        pub fn szf_mac_bt_authorization() -> c_int;
        pub fn szf_mac_bt_power_up();
        pub fn szf_mac_bt_power_down();
        pub fn szf_mac_bt_start_scanning();
        pub fn szf_mac_bt_stop_scanning();
        pub fn szf_mac_bt_advertise(
            presence: *const u8,
            presence_length: usize,
            public_value: *const u8,
            public_length: usize,
            has_public: c_int,
        );
        pub fn szf_mac_bt_stop_advertising();
        pub fn szf_mac_bt_publish(public_entry: c_int);
        pub fn szf_mac_bt_unpublish(psm: u16);
        pub fn szf_mac_bt_read(peripheral: *const c_char, public_entry: c_int);
        pub fn szf_mac_bt_open(peripheral: *const c_char, psm: u16, dial: u64);
    }
}

/// What the glue reports (glue.h's `SZF_*` kinds; the text's shape is said there).
pub mod kind {
    pub const NET_READY: i32 = 1;
    pub const NET_DENIED: i32 = 2;
    pub const NET_FAILED: i32 = 3;
    pub const NET_FOUND: i32 = 4;
    pub const NET_LOST: i32 = 5;
    pub const NET_ACCEPTED: i32 = 6;
    pub const NET_OPENED: i32 = 7;
    pub const NET_RADIO: i32 = 8;
    pub const LOG: i32 = 9;
    pub const BT_POWER: i32 = 20;
    pub const BT_DISCOVERED: i32 = 21;
    pub const BT_READ: i32 = 22;
    pub const BT_PUBLISHED: i32 = 23;
    pub const BT_ACCEPTED: i32 = 24;
    pub const BT_OPENED: i32 = 25;
    pub const STREAM_BYTES: i32 = 40;
    pub const STREAM_CLOSED: i32 = 41;
}

/// One report: its kind (see [`kind`]), the stream, dial, PSM or flag it is about, its text and a stream's bytes.
#[derive(Debug)]
pub struct Report<'a> {
    pub kind: i32,
    pub id: u64,
    pub text: Option<&'a str>,
    pub bytes: &'a [u8],
}

type Sink = Box<dyn Fn(Report<'_>) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

extern "C" fn deliver(
    _context: *mut c_void,
    kind: c_int,
    id: u64,
    text: *const c_char,
    bytes: *const u8,
    length: usize,
) {
    let Some(sink) = SINK.get() else { return };
    // SAFETY: the glue passes a NUL-terminated string or NULL, valid for this call.
    let text = (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }).and_then(|t| t.to_str().ok());
    let bytes = if bytes.is_null() || length == 0 {
        &[][..]
    } else {
        // SAFETY: the glue passes `length` readable bytes, valid for this call.
        unsafe { std::slice::from_raw_parts(bytes, length) }
    };
    sink(Report { kind, id, text, bytes });
}

/// Installs the process-wide sink, once: a second call keeps the first. Before anything below starts.
pub fn set_sink(sink: impl Fn(Report<'_>) + Send + Sync + 'static) -> bool {
    if SINK.set(Box::new(sink)).is_err() {
        return false;
    }
    // SAFETY: `deliver` matches the glue's sink type and reads only the static sink.
    unsafe { ffi::szf_mac_nearby_set_sink(deliver, std::ptr::null_mut()) };
    true
}

fn text(value: &str) -> Option<CString> {
    CString::new(value).ok()
}

/// Advertises `name` of `service_type` with `txt` on a listener of its own (registering again replaces the TXT).
pub fn net_register(service_type: &str, name: &str, txt: &[(String, String)]) -> bool {
    let (Some(service_type), Some(name)) = (text(service_type), text(name)) else { return false };
    let pairs: Vec<(CString, CString)> = txt.iter().filter_map(|(k, v)| Some((text(k)?, text(v)?))).collect();
    let keys: Vec<*const c_char> = pairs.iter().map(|(k, _)| k.as_ptr()).collect();
    let values: Vec<*const c_char> = pairs.iter().map(|(_, v)| v.as_ptr()).collect();
    // SAFETY: every pointer is a NUL-terminated string alive for the call; `keys` and `values` hold `pairs.len()`.
    unsafe {
        ffi::szf_mac_net_register(service_type.as_ptr(), name.as_ptr(), keys.as_ptr(), values.as_ptr(), pairs.len())
            == 1
    }
}

/// Takes `name` off the air; its listener keeps accepting until [`net_unregister`].
pub fn net_withdraw(name: &str) {
    if let Some(name) = text(name) {
        // SAFETY: a NUL-terminated string alive for the call.
        unsafe { ffi::szf_mac_net_withdraw(name.as_ptr()) }
    }
}

pub fn net_unregister(name: &str) {
    if let Some(name) = text(name) {
        // SAFETY: as above.
        unsafe { ffi::szf_mac_net_unregister(name.as_ptr()) }
    }
}

pub fn net_browse(service_type: &str) {
    if let Some(service_type) = text(service_type) {
        // SAFETY: as above.
        unsafe { ffi::szf_mac_net_browse(service_type.as_ptr()) }
    }
}

/// Ends browsing and every listener.
pub fn net_stop() {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_net_stop() }
}

/// TCP to a found instance; [`kind::NET_OPENED`] with `dial` answers within 10 s.
pub fn net_connect(name: &str, dial: u64) -> bool {
    let Some(name) = text(name) else { return false };
    // SAFETY: a NUL-terminated string alive for the call.
    unsafe { ffi::szf_mac_net_connect(name.as_ptr(), dial) };
    true
}

/// A found instance's LAN addresses (not AWDL), resolved within `timeout`: "192.168.1.5", "fe80::1%4". Blocks.
pub fn net_resolve(name: &str, timeout: Duration) -> Vec<String> {
    let Some(name) = text(name) else { return Vec::new() };
    let mut buffer = vec![0 as c_char; 4096];
    let timeout = c_int::try_from(timeout.as_millis()).unwrap_or(c_int::MAX);
    // SAFETY: the glue writes at most `buffer.len()` bytes, NUL included.
    let length = unsafe { ffi::szf_mac_net_resolve(name.as_ptr(), timeout, buffer.as_mut_ptr(), buffer.len()) };
    if length <= 0 {
        return Vec::new();
    }
    // SAFETY: the glue NUL-terminated what it wrote.
    let found = unsafe { CStr::from_ptr(buffer.as_ptr()) };
    found.to_string_lossy().lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

/// Whether this Mac is on a Wi-Fi network (the owner's direct Wi-Fi rule's side).
pub fn net_on_wifi() -> bool {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_net_on_wifi() == 1 }
}

/// A stream's bytes, in order; an empty slice writes nothing.
pub fn stream_write(id: u64, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    // SAFETY: `bytes` is readable for the call; the glue copies it.
    unsafe { ffi::szf_mac_stream_write(id, bytes.as_ptr(), bytes.len()) }
}

/// A stream's end, after everything written before it.
pub fn stream_close(id: u64) {
    // SAFETY: plain values.
    unsafe { ffi::szf_mac_stream_close(id) }
}

/// This Mac's networks, VPN and power as JSON (`nearby::platform_status`'s shape). Takes up to half a second the
/// first time, while the path monitors give their first answer.
pub fn local_status() -> Option<String> {
    let mut buffer = vec![0 as c_char; 8192];
    // SAFETY: the glue writes at most `buffer.len()` bytes, NUL included.
    let length = unsafe { ffi::szf_mac_local_status(buffer.as_mut_ptr(), buffer.len()) };
    if length <= 0 {
        return None;
    }
    // SAFETY: the glue NUL-terminated what it wrote.
    let json = unsafe { CStr::from_ptr(buffer.as_ptr()) };
    json.to_str().ok().map(str::to_owned)
}

/// Bluetooth access, read without a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authorization {
    NotDetermined,
    Restricted,
    Denied,
    Allowed,
}

pub fn bt_authorization() -> Authorization {
    // SAFETY: no arguments.
    match unsafe { ffi::szf_mac_bt_authorization() } {
        3 => Authorization::Allowed,
        2 => Authorization::Denied,
        1 => Authorization::Restricted,
        _ => Authorization::NotDetermined,
    }
}

/// Creates the radio's managers ([`kind::BT_POWER`] answers).
pub fn bt_power_up() {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_bt_power_up() }
}

/// Releases everything; returns once done.
pub fn bt_power_down() {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_bt_power_down() }
}

pub fn bt_scan(on: bool) {
    // SAFETY: no arguments.
    unsafe {
        if on {
            ffi::szf_mac_bt_start_scanning()
        } else {
            ffi::szf_mac_bt_stop_scanning()
        }
    }
}

/// Advertises the service (and the public entry with `public`), answering reads with these values.
pub fn bt_advertise(presence: &[u8], public: Option<&[u8]>) {
    let (pointer, length) = public.map_or((std::ptr::null(), 0), |p| (p.as_ptr(), p.len()));
    // SAFETY: both slices are readable for the call; the glue copies them.
    unsafe {
        ffi::szf_mac_bt_advertise(presence.as_ptr(), presence.len(), pointer, length, c_int::from(public.is_some()))
    }
}

pub fn bt_stop_advertising() {
    // SAFETY: no arguments.
    unsafe { ffi::szf_mac_bt_stop_advertising() }
}

/// Publishes one L2CAP channel ([`kind::BT_PUBLISHED`] answers).
pub fn bt_publish(public: bool) {
    // SAFETY: a plain value.
    unsafe { ffi::szf_mac_bt_publish(c_int::from(public)) }
}

pub fn bt_unpublish(psm: u16) {
    // SAFETY: a plain value.
    unsafe { ffi::szf_mac_bt_unpublish(psm) }
}

/// Reads a discovered peripheral's presence (and public value) ([`kind::BT_READ`] answers).
pub fn bt_read(peripheral: &str, public: bool) {
    if let Some(peripheral) = text(peripheral) {
        // SAFETY: a NUL-terminated string alive for the call.
        unsafe { ffi::szf_mac_bt_read(peripheral.as_ptr(), c_int::from(public)) }
    }
}

/// Opens an L2CAP channel to a discovered peripheral ([`kind::BT_OPENED`] with `dial` answers).
pub fn bt_open(peripheral: &str, psm: u16, dial: u64) {
    let peripheral = text(peripheral).unwrap_or_default();
    // SAFETY: a NUL-terminated string alive for the call (an empty one fails the open at once).
    unsafe { ffi::szf_mac_bt_open(peripheral.as_ptr(), psm, dial) }
}

/// The name of the interface with this index ("en0", "awdl0"), as a link-local address's scope names it.
pub fn interface_name(index: u32) -> Option<String> {
    let mut buffer = [0 as c_char; libc::IF_NAMESIZE];
    // SAFETY: if_indextoname writes at most IF_NAMESIZE bytes, NUL included, into the buffer we own.
    let name = unsafe { libc::if_indextoname(index, buffer.as_mut_ptr()) };
    if name.is_null() {
        return None;
    }
    // SAFETY: on success the buffer holds a NUL-terminated name.
    Some(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned())
}
