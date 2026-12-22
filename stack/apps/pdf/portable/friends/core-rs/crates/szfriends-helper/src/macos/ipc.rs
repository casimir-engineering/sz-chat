//! PROTOCOL.md § Transport on a Mac, as the Objective-C helper and `client/` apply it, so the apps' C client finds
//! and trusts this helper unchanged: `flock` on `helper.lock` with the owner's `<pid> <build>` recorded in it (the
//! client reads it before ending a helper whose app was updated); the socket at `<state dir>/ipc/helper.sock`, or
//! `szfriends-<16 hex>/helper.sock` in the user's temporary directory (`confstr`) when that is too long, in a 0700
//! directory of the user's; and the peer checks of `SZFriendsPeerCheck.m`: the same user always (`getpeereid`), and
//! for a team-signed helper a client whose code, named by its audit token, is signed by the same team. A signature
//! check runs on a thread of its own with a 1 s limit, so a stalled one refuses only its own connection.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fs::{FlockOperation, Mode, OFlags};
use szfriends_contract::socket::{socket_path, SUN_PATH_MAX};
use szfriends_helper_sys::macos::{embedded_helper_builds, peer, user_temp_dir};

use super::signing;
use crate::client::ConnectError;
use crate::lifecycle::Event;
use crate::log;
use crate::state::{create_private_dir, StateDir};
use crate::transport::{Duplex, Listener, PeerInfo};

/// A client's signature check still running after this long is abandoned and that connection refused.
const PEER_CHECK_LIMIT: Duration = Duration::from_secs(1);
/// Checks still running (each may hold a thread waiting on trustd); past this a new connection is refused at once.
const MAX_RUNNING_CHECKS: usize = 8;
/// This many checks over the limit in a row: this process cannot check its clients any more.
const STALLED_CHECKS: usize = 2;

fn own_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Held for the helper's lifetime; the kernel drops it on any exit, so a stale lock cannot exist.
#[derive(Debug)]
pub struct InstanceLock(#[allow(dead_code)] File);

/// `flock` on `<state dir>/helper.lock`, recording `<pid> <build>` in it once held: `Ok(None)` when another helper
/// holds it.
pub fn acquire_lock(state: &StateDir, build: u64) -> io::Result<Option<InstanceLock>> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
        .open(state.path.join("helper.lock"))?;
    match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {}
        Err(rustix::io::Errno::WOULDBLOCK) => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    // Best effort, as `-recordOwnerBuild:`: the lock is what counts.
    let record = format!("{} {build}\n", std::process::id());
    if file.set_len(0).is_ok() {
        use std::os::unix::fs::FileExt;
        let _ = file.write_all_at(record.as_bytes(), 0);
        let _ = file.flush();
    }
    Ok(Some(InstanceLock(file)))
}

/// Where the helper for `state` listens (`szfriends_socket_path`).
pub fn helper_socket(state: &StateDir) -> io::Result<PathBuf> {
    let temp = user_temp_dir().ok_or_else(|| io::Error::other("no user temporary directory"))?;
    socket_path(&state.canonical, &temp, SUN_PATH_MAX)
        .map(|(path, _)| PathBuf::from(path))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "no socket path fits"))
}

/// The socket's directory must be ours, a real directory, and closed to everyone else
/// (`szfriends_socket_directory_check`).
fn directory_is_safe(socket: &Path) -> io::Result<bool> {
    let directory = socket.parent().ok_or_else(|| io::Error::from(ErrorKind::InvalidInput))?;
    let metadata = std::fs::symlink_metadata(directory)?;
    Ok(metadata.is_dir() && metadata.uid() == own_uid() && metadata.permissions().mode() & 0o077 == 0)
}

/// Signature checks in flight and the connections they admitted.
#[derive(Debug, Default)]
struct Checks {
    running: AtomicUsize,
    stalled_in_row: AtomicUsize,
    admitted: Mutex<VecDeque<(UnixStream, PeerInfo)>>,
    /// Where to say that this process can no longer check its clients (the lifecycle steps aside).
    on_stalled: Mutex<Option<Sender<Event>>>,
}

/// The helper's listening socket.
#[derive(Debug)]
pub struct SocketListener {
    listener: UnixListener,
    path: PathBuf,
    stopped: Arc<AtomicBool>,
    /// The team every client must be signed by; `None`: the uid check alone.
    team: Option<String>,
    checks: Arc<Checks>,
}

impl SocketListener {
    /// Binds `path`. Only the lock holder calls this, so a socket file already there is a dead helper's.
    pub fn bind(path: &Path, team: Option<String>) -> io::Result<Self> {
        let directory = path.parent().ok_or_else(|| io::Error::from(ErrorKind::InvalidInput))?;
        create_private_dir(directory)?;
        if !directory_is_safe(path)? {
            return Err(io::Error::new(ErrorKind::PermissionDenied, "unsafe socket directory"));
        }
        let _ = std::fs::remove_file(path);
        // Created 0600 from the start, never chmod-ed after bind, so no other user can ever connect.
        let previous = rustix::process::umask(Mode::from_raw_mode(0o077));
        let bound = UnixListener::bind(path);
        rustix::process::umask(previous);
        Ok(Self {
            listener: bound?,
            path: path.to_owned(),
            stopped: Arc::new(AtomicBool::new(false)),
            team,
            checks: Arc::default(),
        })
    }

    /// Waits up to `timeout` for a connection to accept; `false` when none came.
    fn readable(&self, timeout: Duration) -> io::Result<bool> {
        let timeout = Timespec { tv_sec: 0, tv_nsec: timeout.as_nanos().min(999_999_999) as _ };
        let mut fds = [PollFd::new(&self.listener, PollFlags::IN)];
        match rustix::event::poll(&mut fds, Some(&timeout)) {
            Ok(count) => Ok(count > 0),
            Err(rustix::io::Errno::INTR) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Runs the signature check of a uid-checked client on threads of its own; the connection is admitted (picked up
    /// by `accept`) or closed when the verdict or the time limit comes, whichever is first.
    fn check_signature(&self, stream: UnixStream, credentials: peer::Credentials, team: &str) {
        let pid = credentials.pid.unwrap_or(0);
        // A team-signed helper never falls back to the uid check: no token, no admission.
        let Some(token) = credentials.token else {
            log!("refused a connection from pid {pid}: no audit token");
            return;
        };
        if self.checks.running.load(Ordering::SeqCst) >= MAX_RUNNING_CHECKS {
            log!("{MAX_RUNNING_CHECKS} peer checks still running; refused pid {pid}");
            return;
        }
        self.checks.running.fetch_add(1, Ordering::SeqCst);
        let (verdict, answer) = mpsc::channel();
        let (checks, requirement) = (self.checks.clone(), signing::requirement(team));
        let checker = std::thread::Builder::new().name("szfriends-peer-check".into()).spawn(move || {
            let _ = verdict.send(peer::satisfies(&token, &requirement));
            checks.running.fetch_sub(1, Ordering::SeqCst);
        });
        if checker.is_err() {
            self.checks.running.fetch_sub(1, Ordering::SeqCst);
            log!("no thread for a peer check; refused pid {pid}");
            return;
        }
        let (checks, stopped) = (self.checks.clone(), self.stopped.clone());
        let _ = std::thread::Builder::new().name("szfriends-peer-verdict".into()).spawn(move || {
            match answer.recv_timeout(PEER_CHECK_LIMIT) {
                Ok(true) => {
                    checks.stalled_in_row.store(0, Ordering::SeqCst);
                    // Stepping aside meanwhile: the client reconnects to the successor.
                    if !stopped.load(Ordering::SeqCst) {
                        let info = peer_info(&credentials);
                        checks.admitted.lock().unwrap_or_else(|e| e.into_inner()).push_back((stream, info));
                    }
                }
                Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    checks.stalled_in_row.store(0, Ordering::SeqCst);
                    log!("refused a connection from pid {pid}");
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let stalled = checks.stalled_in_row.fetch_add(1, Ordering::SeqCst) + 1;
                    log!("the signature check of pid {pid} took over 1 s; refused that connection");
                    if stalled == STALLED_CHECKS {
                        log!("{STALLED_CHECKS} signature checks in a row stalled");
                        // As the Objective-C helper does (onPeerChecksStalled): a successor started by the apps can
                        // check them again.
                        let lifecycle = checks.on_stalled.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        if let Some(lifecycle) = lifecycle {
                            let _ = lifecycle.send(Event::StepAside("its clients' signature checks stall"));
                        }
                    }
                }
            }
        });
    }

    /// Tells `lifecycle` when 2 signature checks in a row stalled, so the helper steps aside.
    pub fn step_aside_when_checks_stall(&self, lifecycle: Sender<Event>) {
        *self.checks.on_stalled.lock().unwrap_or_else(|e| e.into_inner()) = Some(lifecycle);
    }

    fn take_admitted(&self) -> Option<(UnixStream, PeerInfo)> {
        self.checks.admitted.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }
}

/// What a handover's build check needs: the client's pid and executable.
fn peer_info(credentials: &peer::Credentials) -> PeerInfo {
    PeerInfo { pid: credentials.pid, executable: peer::executable(credentials) }
}

impl Listener for SocketListener {
    fn accept(&self) -> io::Result<Option<(Arc<dyn Duplex>, PeerInfo)>> {
        loop {
            if self.stopped.load(Ordering::SeqCst) {
                return Ok(None);
            }
            if let Some((stream, info)) = self.take_admitted() {
                return Ok(Some((Arc::new(stream), info)));
            }
            // Short waits while a signature check may admit someone; otherwise a quarter second, so `stop` is seen.
            let checking = self.checks.running.load(Ordering::SeqCst) > 0;
            if !self.readable(Duration::from_millis(if checking { 20 } else { 250 }))? {
                continue;
            }
            if self.stopped.load(Ordering::SeqCst) {
                return Ok(None);
            }
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => continue,
                Err(e) => return Err(e),
            };
            let credentials = peer::credentials(stream.as_fd());
            if credentials.uid != Some(own_uid()) {
                // Closed without a word: a refused peer learns nothing about Friends.
                log!("refused a connection from pid {}", credentials.pid.unwrap_or(0));
                continue;
            }
            match &self.team {
                // Ad hoc and test builds check the uid only, which costs nothing: decided here.
                None => return Ok(Some((Arc::new(stream), peer_info(&credentials)))),
                Some(team) => self.check_signature(stream, credentials, team),
            }
        }
    }

    fn stop(&self) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            // Unlinked while the lock is still held: a client that comes now gets "no helper" and spawns, and the
            // spawned helper waits its turn on the lock instead of finding a socket nobody answers.
            let _ = std::fs::remove_file(&self.path);
            self.checks.admitted.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }
}

/// Connects to the helper for `state`, checking the socket's directory first and the helper (its uid, and in a
/// team-signed process its signature) before anything is sent.
pub fn connect(state: &StateDir) -> Result<UnixStream, ConnectError> {
    let path = helper_socket(state).map_err(ConnectError::Io)?;
    match directory_is_safe(&path) {
        Ok(true) => {}
        Ok(false) => return Err(ConnectError::Refused("unsafe_directory")),
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(ConnectError::NoHelper),
        Err(e) => return Err(ConnectError::Io(e)),
    }
    let stream = match UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return Err(ConnectError::NoHelper)
        }
        Err(e) => return Err(ConnectError::Io(e)),
    };
    checked(stream)
}

/// The client's checks of a connected socket (`szfriends_socket_open_connected`): the helper runs as this user and,
/// when this process is team-signed, is signed by the same team.
pub fn checked(stream: UnixStream) -> Result<UnixStream, ConnectError> {
    let credentials = peer::credentials(stream.as_fd());
    if credentials.uid != Some(own_uid()) {
        return Err(ConnectError::Refused("peer_uid"));
    }
    if !signing::overrides_allowed() {
        let allowed = signing::peer_team()
            .zip(credentials.token)
            .is_some_and(|(team, token)| peer::satisfies(&token, &signing::requirement(&team)));
        if !allowed {
            return Err(ConnectError::Refused("peer_signature"));
        }
    }
    Ok(stream)
}

/// The builds the app whose main executable is `executable` embeds as its Friends helper
/// (`<App>.app/Contents/Helpers/Shenzhen Friends.app`, `SZFriendsEmbeddedHelperBuildsOfApp`); empty for anything
/// that is not an app's main executable.
pub fn embedded_helper_builds_of_app(executable: &Path) -> Vec<u64> {
    let parts: Vec<_> = executable.components().collect();
    let n = parts.len();
    let named = |i: usize, name: &str| parts[i].as_os_str() == name;
    let is_app = |i: usize| Path::new(parts[i].as_os_str()).extension().is_some_and(|e| e == "app");
    if n < 4 || !named(n - 2, "MacOS") || !named(n - 3, "Contents") || !is_app(n - 4) {
        return Vec::new();
    }
    let contents: PathBuf = parts[..n - 2].iter().collect();
    embedded_helper_builds(&contents.join("Helpers/Shenzhen Friends.app/Contents/Info.plist"))
}

/// Whether the client may ask for a handover to `build`: its app embeds that helper build, or its executable (a
/// helper run with `--handover`) or a helper beside it carries that build's stamp.
pub fn backs_handover(peer: &PeerInfo, build: u64) -> bool {
    let Some(executable) = peer.executable.as_deref() else { return false };
    embedded_helper_builds_of_app(executable).contains(&build)
        || crate::copy::executable_carries_build(executable, build)
}
