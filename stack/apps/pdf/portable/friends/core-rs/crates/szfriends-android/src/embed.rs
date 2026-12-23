//! The app's connection to the embedded core: what the Tauri plugin's `setup` and embedded link do, for an app that
//! speaks the client protocol itself. `start` installs the platform's Nearby and mobile data, locates Friends as the
//! plugin does on Android (`phone::start`) and opens one in-memory connection to the core's protocol server; the
//! app's frames go in as they are, and every frame out goes to the bridge's `frame`.
//!
//! The app says hello on each `connected` (PROTOCOL.md § Handshake). The core closes every connection when Friends is
//! reset (Start again, Reset Friends), so a closed connection is opened again at once and `connected` comes again:
//! the app then says hello and subscribes anew. Frames sent while no connection is open are dropped, since a new
//! connection must begin with hello.
//!
//! The phone's Friends home (ADR 0030) also serves the other apps: `boot` locates Friends without opening the app's
//! own connection (HomeService, started by a guest's bind, with no activity), `serve` adds a guest's socket as one
//! more connection, and `halt` stops the core for good in this process when its account moves to another app or is
//! retired.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::Deserialize;
use szfriends_helper::transport::Duplex;

use crate::half::JniHalf;
use crate::link::embedded::EmbeddedConnector;
use crate::link::{log, Connector};
use crate::phone::native::{Native, NativeHalf};

/// What the app's `SZFriends.Config` sends.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    app_name: String,
    link_scheme: String,
    /// A development or test run's Friends home, honoured only in debug builds and with the `test-homes` feature, so
    /// a release library always serves the person's own Friends.
    #[serde(default)]
    test_home: Option<PathBuf>,
}

struct Embedded {
    half: Arc<JniHalf>,
    /// Set once Friends is located (None inside when Friends cannot run on this phone).
    connector: OnceLock<Option<EmbeddedConnector>>,
    /// The open connection's stream, while there is one.
    stream: Mutex<Option<Arc<dyn Duplex>>>,
    stopped: AtomicBool,
    /// A thread holds the connection (so a second `start` after `stop` opens no second one).
    running: AtomicBool,
    /// The core was stopped for good (`halt`): nothing connects again in this process.
    halted: AtomicBool,
}

static EMBEDDED: OnceLock<Arc<Embedded>> = OnceLock::new();

/// The process's one Friends, located on a thread of its own the first time (the caller may be the main thread,
/// which the locating's Kotlin calls need); then `then` runs on that thread.
fn ensure(config: &str, half: Arc<JniHalf>, then: impl FnOnce(&Arc<Embedded>) + Send + 'static) -> bool {
    let Ok(config) = serde_json::from_str::<Config>(config) else { return false };
    // Both normal launches and background restores go through this point.
    // Disable output before starting any worker or locating the profile.
    if config.link_scheme == "szmessenger" || config.app_name == "SZ Chat" {
        szfriends_helper::log::disable_diagnostics();
    }
    let mut first = false;
    let embedded = EMBEDDED.get_or_init(|| {
        first = true;
        Arc::new(Embedded {
            half,
            connector: OnceLock::new(),
            stream: Mutex::new(None),
            stopped: AtomicBool::new(false),
            running: AtomicBool::new(false),
            halted: AtomicBool::new(false),
        })
    });
    if embedded.halted.load(Ordering::SeqCst) {
        return false;
    }
    let embedded = embedded.clone();
    // Locating asks the Kotlin half (dirs, the Keystore), whose commands run on the main thread: never on the
    // caller's, which may be that thread.
    let spawned = std::thread::Builder::new().name("szfriends-link".into()).spawn(move || {
        if first {
            locate(&embedded, &config);
        }
        then(&embedded);
    });
    spawned.is_ok()
}

/// See the module documentation. False when the config cannot be read or the core was halted.
pub fn start(config: &str, half: Arc<JniHalf>) -> bool {
    if let Some(embedded) = EMBEDDED.get() {
        embedded.stopped.store(false, Ordering::SeqCst);
    }
    ensure(config, half, |embedded| connect(embedded))
}

/// Locates Friends without opening the app's own connection: a home started for a guest, with no activity.
pub fn boot(config: &str, half: Arc<JniHalf>) -> bool {
    ensure(config, half, |_| {})
}

/// The located connector, waiting up to `limit` for a start or boot still locating.
fn located(limit: Duration) -> Option<(Arc<Embedded>, &'static EmbeddedConnector)> {
    let embedded = EMBEDDED.get()?;
    let deadline = std::time::Instant::now() + limit;
    loop {
        match embedded.connector.get() {
            Some(Some(connector)) => return Some((embedded.clone(), connector)),
            Some(None) => return None,
            None if std::time::Instant::now() >= deadline => return None,
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// A guest app's socket (ADR 0030 § 4), served as one more connection once Friends is located; closed at once when
/// Friends cannot run or was halted. Returns at once.
pub fn serve(stream: std::os::unix::net::UnixStream) -> bool {
    let spawned = std::thread::Builder::new().name("szfriends-serve".into()).spawn(move || {
        match located(Duration::from_secs(60)) {
            Some((embedded, connector)) if !embedded.halted.load(Ordering::SeqCst) => {
                connector.serve(Arc::new(stream));
            }
            _ => {
                log("a guest's connection was refused: Friends is not running here");
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    });
    spawned.is_ok()
}

/// Stops the core for good in this process (ADR 0030 § 3): the app's connection and every guest's close, the
/// service shuts down and its store is closed. Blocks until it has (a few seconds at most).
pub fn halt() {
    let Some(embedded) = EMBEDDED.get() else { return };
    embedded.halted.store(true, Ordering::SeqCst);
    stop();
    if let Some((_, connector)) = located(Duration::from_secs(10)) {
        connector.halt();
    }
    log("Friends stopped in this app: another app on this phone holds it now");
}

/// The home takes another app's account while its core runs (ADR 0030 § 3): `swap` (the Kotlin half's import) runs
/// with the store closed, then the core opens the account now in the folder and every connection, the app's own and
/// each guest's, reconnects. Before Friends was located, or once halted, `swap` alone. Blocks: never on the main
/// thread.
pub fn reopen(swap: impl FnOnce()) {
    match located(Duration::from_secs(10)) {
        Some((embedded, connector)) if !embedded.halted.load(Ordering::SeqCst) => connector.reopen(swap),
        _ => swap(),
    }
}

fn locate(embedded: &Embedded, config: &Config) {
    let half: Arc<dyn NativeHalf> = embedded.half.clone();
    // Nearby's discovery and radio, and mobile data beside Wi-Fi, before the core starts (as the plugin's setup).
    crate::nearby::install(half.clone());
    let allowed = cfg!(debug_assertions) || cfg!(feature = "test-homes");
    let embedding = crate::phone::start::Embedding {
        link_scheme: &config.link_scheme,
        app_name: &config.app_name,
        test_home: config.test_home.clone().filter(|p| allowed && p.is_absolute()),
        animals: None,
    };
    let located = crate::phone::start::locate(&Native::new(half), embedding);
    if located.is_none() {
        log("Friends cannot run on this phone");
    }
    let _ = embedded.connector.set(located.map(|e| e.connector));
}

/// Holds the app's connection until `stop`, opening it again whenever the core closed it.
fn connect(embedded: &Embedded) {
    let connector = match embedded.connector.get() {
        Some(Some(connector)) => connector,
        Some(None) => return embedded.half.notify("unavailable", &[]),
        // Still being located: the first start's thread connects once it is.
        None => return,
    };
    loop {
        if embedded.running.swap(true, Ordering::SeqCst) {
            return;
        }
        while !embedded.stopped.load(Ordering::SeqCst) && !embedded.halted.load(Ordering::SeqCst) {
            let Ok(connection) = connector.connect() else { break };
            hold(embedded, connection);
        }
        embedded.running.store(false, Ordering::SeqCst);
        // A start that came while this thread was leaving found it still running: stay for it.
        if embedded.stopped.load(Ordering::SeqCst) || embedded.halted.load(Ordering::SeqCst) {
            return;
        }
    }
}

/// One connection, from `connected` until the core or `stop` closes it.
fn hold(embedded: &Embedded, mut connection: szfriends_helper::client::ClientConnection) {
    *embedded.stream.lock().unwrap_or_else(|e| e.into_inner()) = Some(connection.stream());
    // A stop that came while this connection opened closes it here.
    if embedded.stopped.load(Ordering::SeqCst) {
        connection.close();
    } else {
        embedded.half.notify("connected", &[]);
    }
    while let Ok(Some(frame)) = connection.next_frame() {
        embedded.half.notify("frame", &[&frame.to_string()]);
    }
    embedded.stream.lock().unwrap_or_else(|e| e.into_inner()).take();
    if !embedded.stopped.load(Ordering::SeqCst) && !embedded.halted.load(Ordering::SeqCst) {
        log("the core closed the app's connection: connecting again");
        // A core that closes every connection at once must not spin this thread.
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Writes one frame (a JSON object, newline added) to the open connection.
pub fn send(frame: &str) -> bool {
    let Some(stream) = EMBEDDED.get().and_then(|e| e.stream.lock().unwrap_or_else(|e| e.into_inner()).clone()) else {
        return false;
    };
    // One line per frame: a frame carrying its own newline would end early.
    let Ok(value) = serde_json::from_str::<serde_json::Value>(frame) else { return false };
    let Ok(bytes) = szfriends_contract::framing::encode(&value) else { return false };
    // The stream takes whole writes under its own lock, so frames from several threads never interleave.
    stream.write_all(&bytes).is_ok()
}

/// The app came to the foreground or left it: the core's grace period and Wake (`phone::PhoneService`).
pub fn foreground(in_front: bool) {
    let Some(embedded) = EMBEDDED.get().cloned() else { return };
    // The service may call the Kotlin half while it wakes, and the caller may be the main thread those calls run on.
    let _ = std::thread::Builder::new().name("szfriends-lifecycle".into()).spawn(move || {
        if let Some(Some(connector)) = embedded.connector.get() {
            connector.foreground(in_front);
        }
    });
}

/// Closes the app's connection and opens no other until the next `start`. The core lives as long as the process,
/// as it does in a Tauri app.
pub fn stop() {
    let Some(embedded) = EMBEDDED.get() else { return };
    embedded.stopped.store(true, Ordering::SeqCst);
    if let Some(stream) = embedded.stream.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stream.close();
    }
}
