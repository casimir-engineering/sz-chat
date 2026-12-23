//! The helper's log, `<state dir>/helper.log`, as the Mac helper keeps it: the spawner gives the helper no stderr
//! (so it never holds an app's pipe open), the lock holder writes here, and the previous log moves aside past 1 MiB.
//! Never keys, secrets or message contents.
//!
//! Phones run the service inside the app, where stderr is the system log (logcat), which a busy phone overwrites
//! within minutes. `keep_on_phone` adds a file there too: `<dir>/friends.log`, moved aside at 2 MiB with two
//! older files kept (about a day of a busy phone), so a past run can be read back from the device.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG: Mutex<Option<Sink>> = Mutex::new(None);
static DISABLED: AtomicBool = AtomicBool::new(false);

/// One-way opt-out for private hosts. Call before starting the service or
/// any worker. The user's in-app debug preference cannot re-enable logging.
pub fn disable_diagnostics() {
    DISABLED.store(true, Ordering::Release);
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn disabled() -> bool {
    DISABLED.load(Ordering::Acquire)
}

fn discard_old_logs(dir: &Path, names: &[&str]) {
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    for name in names {
        let path = dir.join(name);
        if path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

const ROTATE_AT: u64 = 1024 * 1024;
const PHONE_ROTATE_AT: u64 = 2 * 1024 * 1024;
const PHONE_KEPT: u32 = 2;

struct Sink {
    file: File,
    /// Set on phones: where the file lives, to move it aside while running, and lines also go to stderr.
    phone: Option<std::path::PathBuf>,
    written: u64,
}

fn open_append(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    options.open(path).ok()
}

fn shift_phone_logs(path: &Path) {
    for n in (1..PHONE_KEPT).rev() {
        let _ = std::fs::rename(path.with_extension(format!("log.{n}")), path.with_extension(format!("log.{}", n + 1)));
    }
    let _ = std::fs::rename(path, path.with_extension("log.1"));
}

/// On a phone: lines keep going to stderr (the system log) and also to `<dir>/friends.log`, rotated.
pub fn keep_on_phone(dir: &Path) {
    if disabled() {
        discard_old_logs(dir, &["friends.log", "friends.log.1", "friends.log.2"]);
        return;
    }
    let path = dir.join("friends.log");
    let written = std::fs::metadata(&path).map_or(0, |m| m.len());
    if let Some(file) = open_append(&path) {
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(Sink { file, phone: Some(path), written });
    }
}

/// Starts writing to `<state dir>/helper.log`. Until then, and if it cannot be opened, lines go to stderr.
pub fn open(state_dir: &Path) {
    if disabled() {
        discard_old_logs(state_dir, &["helper.log", "helper.log.1"]);
        return;
    }
    let path = state_dir.join("helper.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > ROTATE_AT) {
        let _ = std::fs::rename(&path, state_dir.join("helper.log.1"));
    }
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if log.as_ref().is_some_and(|sink| sink.phone.is_some()) {
        return;
    }
    if let Some(file) = open_append(&path) {
        *log = Some(Sink { file, phone: None, written: 0 });
    }
}

/// One line: seconds since 1970, the process id, the text.
pub fn write(args: std::fmt::Arguments<'_>) {
    if disabled() {
        return;
    }
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = format!("{seconds} [{}] {args}\n", std::process::id());
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    match log.as_mut() {
        Some(sink) => {
            if sink.phone.is_some() {
                let _ = std::io::stderr().write_all(line.as_bytes());
                if sink.written > PHONE_ROTATE_AT {
                    let path = sink.phone.clone().unwrap_or_default();
                    shift_phone_logs(&path);
                    if let Some(file) = open_append(&path) {
                        sink.file = file;
                        sink.written = 0;
                    }
                }
            }
            let _ = sink.file.write_all(line.as_bytes());
            sink.written += line.len() as u64;
        }
        None => {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }
}

/// `log!("format", args…)`: a line in the helper's log.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(format_args!($($arg)*)) };
}
