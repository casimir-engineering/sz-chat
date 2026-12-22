//! The control listener: TCP on 127.0.0.1 only, one command per line, one reply line (`command.rs`), for
//! `tools/netsim` on the Mac. A desktop helper listens on `$SZFRIENDS_NETSIM_PORT`, or on any free port it writes to
//! `netsim.port` in its state directory; a phone on [`PHONE_PORT`], which the Mac reaches with
//! `adb -s <serial> forward tcp:47300 tcp:47300`. One listener per process: a service started again (Reset Friends)
//! takes over the network-change hook.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::log;

/// A desktop helper's port, when set.
pub const ENV_PORT: &str = "SZFRIENDS_NETSIM_PORT";
/// The file in the state directory that names a desktop helper's port.
pub const PORT_FILE: &str = "netsim.port";
/// A phone's fixed port.
pub const PHONE_PORT: u16 = 47300;

const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));

type Hook = Box<dyn Fn() + Send>;
type Cellular = Box<dyn Fn(bool) -> Result<String, String> + Send>;
type Service = Box<dyn Fn(&str, &str) -> Result<String, String> + Send>;

/// What fires the service's network-change path, as a system notification does.
static NETWORK_CHANGED: Mutex<Option<Hook>> = Mutex::new(None);
/// The platform's real cellular network (Android test builds: the plugin's `netsimCellular`).
static CELLULAR: Mutex<Option<Cellular>> = Mutex::new(None);
static LISTENING: OnceLock<u16> = OnceLock::new();
/// The service's hook for `send`, `nearby`, `request`, `accept` and `intent`.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
/// What hands the service one synthetic Bluetooth sighting, always the same (`repeat-sighting`).
static SIGHTING: Mutex<Option<Hook>> = Mutex::new(None);
/// While set, the STATUS this helper sends flips its "sees you on Bluetooth" bit (`flap-status`).
static STATUS_FLAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Each running `repeat-sighting` or `flap-status` thread checks its generation and ends once a later command
/// replaced it.
static REPEAT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FLAP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The service's hook for `repeat-sighting`.
pub fn set_sighting(hook: Hook) {
    *SIGHTING.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
}

/// The sighting `repeat-sighting` repeats: a Bluetooth device nobody here knows, seen again and again as it was.
pub fn synthetic_sighting() -> szfriends_core::nearby::Sighting {
    szfriends_core::nearby::Sighting {
        method: szfriends_core::nearby::Method::Bluetooth,
        route: szfriends_core::wire::RouteMethod::Bluetooth,
        endpoint: "netsim-repeat".into(),
        presence_tag: Some([0x5a; szfriends_crypto::presence::TAG_LEN]),
        callback_tags: Vec::new(),
        public: false,
        seen_at: szfriends_core::store::unix_now(),
    }
}

pub fn status_flap() -> bool {
    STATUS_FLAP.load(std::sync::atomic::Ordering::SeqCst)
}

fn sight() {
    if let Some(hook) = SIGHTING.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        hook();
    }
}

/// `repeat-sighting <ms>|off`: the same sighting every `every`, as a Bluetooth advertisement repeats.
pub(super) fn repeat_sighting(every: Option<std::time::Duration>) {
    use std::sync::atomic::Ordering;
    let generation = REPEAT.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(every) = every else { return };
    let _ = std::thread::Builder::new().name("szfriends-netsim-sighting".into()).spawn(move || {
        while REPEAT.load(Ordering::SeqCst) == generation {
            sight();
            std::thread::sleep(every);
        }
    });
}

/// `flap-status <period> <hold>|off`: every `period`, the bit is set for `hold` and cleared again; the service is
/// woken at each change (by the repeated sighting, which costs it nothing).
pub(super) fn flap_status(times: Option<(std::time::Duration, std::time::Duration)>) {
    use std::sync::atomic::Ordering;
    let generation = FLAP.fetch_add(1, Ordering::SeqCst) + 1;
    STATUS_FLAP.store(false, Ordering::SeqCst);
    let Some((period, hold)) = times else { return };
    let _ = std::thread::Builder::new().name("szfriends-netsim-flap".into()).spawn(move || {
        while FLAP.load(Ordering::SeqCst) == generation {
            STATUS_FLAP.store(true, Ordering::SeqCst);
            sight();
            std::thread::sleep(hold);
            STATUS_FLAP.store(false, Ordering::SeqCst);
            sight();
            std::thread::sleep(period.saturating_sub(hold));
        }
    });
}

/// The service's hook for those commands: the verb and the rest of the line, answered on the service's thread.
pub fn set_service(hook: Service) {
    *SERVICE.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
}

/// What a person does with the app's buttons, so a check on a phone needs neither a file picker nor a tap:
/// `send <friend> <path>` offers a file, `nearby` lists who is nearby, `request <name or Friends ID>` asks someone
/// nearby to be friends, `accept <name>` accepts their request, and `intent <json>` runs any client intent.
fn service(verb: &str, rest: &str) -> Result<String, String> {
    match SERVICE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(hook) => hook(verb, rest.trim()),
        None => Err(format!("{verb}: no service yet")),
    }
}

/// The plugin's hook for `cellular on|off`: binds this process to the phone's cellular network, or unbinds it.
pub fn set_cellular(handler: Cellular) {
    *CELLULAR.lock().unwrap_or_else(|e| e.into_inner()) = Some(handler);
}

pub(super) fn cellular(on: bool) -> Result<String, String> {
    match CELLULAR.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(handler) => handler(on),
        None => Err("cellular: not on this platform (Android test builds only)".into()),
    }
}

fn network_changed() {
    if let Some(hook) = NETWORK_CHANGED.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        hook();
    }
}

/// Starts the listener once per process (later calls only replace the hook) and says so in the log.
pub fn start(state_dir: &Path, on_network_change: Hook) {
    *NETWORK_CHANGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(on_network_change);
    if LISTENING.get().is_some() {
        return;
    }
    super::install();
    let port = if PHONE { PHONE_PORT } else { std::env::var(ENV_PORT).ok().and_then(|p| p.parse().ok()).unwrap_or(0) };
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Ok(listener) => listener,
        Err(error) => {
            log!("netsim compiled in (test build): no control on 127.0.0.1:{port}: {error}");
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    let _ = LISTENING.set(port);
    if !PHONE {
        let _ = std::fs::write(state_dir.join(PORT_FILE), format!("{port}\n"));
    }
    log!("netsim compiled in (test build, never a release): control on 127.0.0.1:{port}");
    let _ = std::thread::Builder::new().name("szfriends-netsim".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = std::thread::Builder::new().name("szfriends-netsim-client".into()).spawn(move || serve(stream));
        }
    });
}

fn serve(stream: TcpStream) {
    let Ok(mut out) = stream.try_clone() else { return };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let outcome = match verb {
            "send" | "intent" | "nearby" | "request" | "accept" => {
                service(verb, rest).map(|said| (said, super::command::Effect::default()))
            }
            _ => super::command::run(line),
        };
        let reply = match outcome {
            Ok((said, effect)) => {
                if line != "status" {
                    log!("netsim: {line}: {said}");
                }
                if effect.network_changed {
                    network_changed();
                }
                format!("ok {said}\n")
            }
            Err(why) => format!("error {why}\n"),
        };
        if out.write_all(reply.as_bytes()).is_err() {
            return;
        }
    }
}
