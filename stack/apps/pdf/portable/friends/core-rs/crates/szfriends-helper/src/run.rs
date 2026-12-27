//! The helper's start, in the Mac helper's order (`SZFriendsHelperMain.m`): the lock before anything else, so a
//! duplicate spawn costs nothing and never disturbs the running helper's files (nor opens its store); the log; the
//! service; then listen and serve; events last. The lock is released after the socket or pipe is gone, so a successor
//! never listens beside it.

use std::io;
use std::sync::mpsc::channel;
use std::sync::Arc;

use szfriends_contract::handshake::HelperFacts;
use szfriends_contract::lifecycle::{LifecyclePolicy, PROTOCOL};

use crate::lifecycle::{self, Exit};
use crate::presentation::Presentation;
use crate::server::Server;
use crate::state::{StateDir, ENV_STATE_DIR};
use crate::transport::Listener;
use crate::{copy, events, log, stamp};

/// How a helper run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Another helper holds the lock: this one never started (exit status 0).
    AlreadyRunning,
    Exited(Exit),
}

/// The lifecycle's timings, shortened by `$SZFRIENDS_HELPER_TIME_SCALE` (0.01 to 1) only while
/// `$SZFRIENDS_STATE_DIR` names a test directory, as the Mac helper does.
pub fn policy_from_environment() -> LifecyclePolicy {
    let mut policy = LifecyclePolicy::default();
    if std::env::var_os(ENV_STATE_DIR).is_none() {
        return policy;
    }
    let scale: f64 = std::env::var("SZFRIENDS_HELPER_TIME_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    if scale > 0.0 {
        let scale = scale.clamp(0.01, 1.0);
        policy.grace = policy.grace.mul_f64(scale);
        policy.first_client = policy.first_client.mul_f64(scale);
        policy.handover_deadline = policy.handover_deadline.mul_f64(scale);
    }
    policy
}

/// Runs the helper for `state` until the lifecycle says to leave. `presentation` makes the Friends service once the
/// lock is held.
pub fn serve(
    state: &StateDir,
    presentation: impl FnOnce() -> Arc<dyn Presentation>,
    policy: LifecyclePolicy,
) -> io::Result<Outcome> {
    ended(serve_with_listener(state, presentation, policy, |listener| listener))
}

/// A dedicated child accepts only its spawning process, as identified by the kernel after the platform checks.
/// It keeps OS notifications off even if an identity reset starts a new service.
#[cfg(any(unix, windows))]
pub fn serve_private_child(
    state: &StateDir,
    presentation: impl FnOnce() -> Arc<dyn Presentation>,
    policy: LifecyclePolicy,
) -> io::Result<Outcome> {
    struct ParentOnly(Arc<dyn Listener>, u32);

    impl Listener for ParentOnly {
        fn accept(&self) -> io::Result<Option<(Arc<dyn crate::transport::Duplex>, crate::transport::PeerInfo)>> {
            while let Some((stream, peer)) = self.0.accept()? {
                if peer.pid == Some(self.1) && parent_pid() == peer.pid {
                    return Ok(Some((stream, peer)));
                }
                stream.close();
            }
            Ok(None)
        }

        fn stop(&self) {
            self.0.stop();
        }
    }

    // Windows keeps the number of a parent that has gone, so only one that is older than this process counts.
    #[cfg(windows)]
    fn parent_pid() -> Option<u32> {
        szfriends_helper_sys::token::parent_process_id()
    }

    #[cfg(unix)]
    fn parent_pid() -> Option<u32> {
        rustix::process::getppid().map(|pid| pid.as_raw_nonzero().get() as u32).filter(|pid| *pid > 1)
    }

    let pid = parent_pid().ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?;
    crate::notify::disable_desktop_notifications();
    ended(serve_with_listener(state, presentation, policy, move |listener| Arc::new(ParentOnly(listener, pid))))
}

/// The process ends next. The connections' stack stops first: returning from `main` destroys tables its threads still
/// read, and with a connection still held it would never end. The lock is free by now, so a helper that takes over
/// need not wait for this.
fn ended(outcome: io::Result<Outcome>) -> io::Result<Outcome> {
    #[cfg(feature = "online")]
    if !szfriends_online::end_before_exit() && matches!(outcome, Ok(Outcome::Exited(_))) {
        szfriends_online::leave_now();
    }
    outcome
}

fn serve_with_listener(
    state: &StateDir,
    presentation: impl FnOnce() -> Arc<dyn Presentation>,
    policy: LifecyclePolicy,
    wrap: impl FnOnce(Arc<dyn Listener>) -> Arc<dyn Listener>,
) -> io::Result<Outcome> {
    state.prepare()?;
    let own = stamp::own();
    #[cfg(target_os = "linux")]
    let lock = crate::linux::ipc::acquire_lock(state)?;
    #[cfg(windows)]
    let lock = crate::windows::ipc::acquire_lock(state)?;
    #[cfg(target_os = "macos")]
    let lock = crate::macos::ipc::acquire_lock(state, own.build)?;
    // Dropped last (locals drop in reverse order): the lock outlives the socket or pipe.
    let Some(_lock) = lock else { return Ok(Outcome::AlreadyRunning) };
    // Before anything else can delete the bundle: what this helper runs, to notice when an update removes it.
    #[cfg(target_os = "macos")]
    let own_executable = crate::macos::step_aside::OwnExecutable::at_launch();
    log::open(&state.path);
    crate::service::path_log::open(&state.path);
    #[cfg(target_os = "macos")]
    if !crate::macos::signing::dropped().is_empty() {
        log!("signed build: ignoring {}", crate::macos::signing::dropped().join(", "));
    }
    let presentation = presentation();

    let helper = HelperFacts {
        version: own.version.clone(),
        build_number: own.build,
        protocol: PROTOCOL,
        pid: std::process::id(),
    };
    let (sender, receiver) = channel();
    #[cfg(not(target_os = "macos"))]
    let backs = Box::new(|peer: &crate::transport::PeerInfo, build: u64| {
        peer.executable.as_deref().is_some_and(|exe| copy::executable_carries_build(exe, build))
    });
    // An app's embedded helper bundle names its build in its Info.plist; a helper binary carries its stamp.
    #[cfg(target_os = "macos")]
    let backs = Box::new(crate::macos::ipc::backs_handover);
    let server = Server::new(presentation, helper, sender.clone(), backs);

    #[cfg(target_os = "linux")]
    let listener: Arc<dyn Listener> = {
        let path = crate::linux::ipc::helper_socket(state)?;
        Arc::new(crate::linux::ipc::SocketListener::bind(&path)?)
    };
    #[cfg(windows)]
    let listener: Arc<dyn Listener> = Arc::new(crate::windows::ipc::PipeServer::listen(state)?);
    #[cfg(target_os = "macos")]
    let listener: Arc<dyn Listener> = {
        let path = crate::macos::ipc::helper_socket(state)?;
        let listener = crate::macos::ipc::SocketListener::bind(&path, crate::macos::signing::peer_team())?;
        listener.step_aside_when_checks_stall(sender.clone());
        Arc::new(listener)
    };

    let listener = wrap(listener);
    copy::prune_stale_copies(state);
    let accept = server.serve(listener.clone());
    let _watchers = events::start(sender.clone());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    watch_signals(sender.clone());
    // An update deleted or replaced this helper's app: it gives way (SZFriendsHelperMain.m, shouldStepAside).
    #[cfg(target_os = "macos")]
    if let Some(own) = own_executable {
        own.watch(sender.clone());
    }
    log!("serving build {} ({})", own.build, own.version);

    let exit = lifecycle::run(&server, &listener, &receiver, policy);
    let _ = accept.join();
    Ok(Outcome::Exited(exit))
}

/// SIGTERM, SIGINT and SIGHUP (logout, shutdown, a client ending a helper that no longer answers) end the helper
/// with goodbye `shutdown` rather than silently.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn watch_signals(sender: std::sync::mpsc::Sender<lifecycle::Event>) {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    match signal_hook::iterator::Signals::new([SIGTERM, SIGINT, SIGHUP]) {
        Ok(mut signals) => {
            let _ = std::thread::Builder::new().name("szfriends-signals".into()).spawn(move || {
                if let Some(signal) = signals.forever().next() {
                    log!("signal {signal}");
                    let _ = sender.send(lifecycle::Event::Shutdown);
                }
            });
        }
        Err(error) => log!("signals not watched: {error}"),
    }
}
