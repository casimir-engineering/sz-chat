//! The host connection around this side's VPN (ADR 0011 § VPN and tunnels, Revised 2026-12-25). It follows the
//! system's route, so through the VPN: whoever has one on chose it, and a slow one stays in use. Only when it has brought
//! no connection for [`THROUGH_FIRST`], a second one is opened on the physical interface beside it, and the first that
//! is up carries. Only on a computer, and only where its
//! VPN lets apps use that interface: the helper names it then for the relay too, whose operator is the host's. On a
//! phone nothing is tried. A host that refuses for now is not asked again on the way it refused on, only once around.
//! A connection that went around goes back through the VPN once that way gives a connection again, slow or not.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::client::{HostClient, HostInput, HostSink};
use super::websocket::{Endpoint, Roots, Socket, SocketEvent, Way};

/// How long the VPN's way has for itself: more than a slow one needs. One that fails at once is tried again meanwhile.
const THROUGH_FIRST: Duration = Duration::from_secs(6);
const THROUGH_AGAIN: Duration = Duration::from_secs(1);
/// How often a connection that went around looks whether the VPN's way gives one again.
const LOOK_EVERY: f64 = 300.0;
/// How long that one may take. A slower one leaves no time to check in before a try is over.
const LOOK_WITHIN: Duration = Duration::from_secs(8);

/// When a connection that goes around this side's VPN looks for the way through it again.
pub(super) struct Look {
    pub(super) at: f64,
    /// The VPN's way has just given a connection: the next try is its alone.
    returning: bool,
    /// It gave one, but something was being arranged over this connection: back once that is over, without asking again.
    works: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { at: f64::INFINITY, returning: false, works: false }
    }
}

/// What a connection says before the owner has it is kept until then. What one that is not taken says is dropped.
enum Heard {
    Kept(Vec<SocketEvent>),
    Taken,
    Dropped,
}

type Ear = Arc<Mutex<Heard>>;
type Tried = (std::io::Result<Socket>, Ear, Way);

fn listen(ear: &Ear, sink: &HostSink, generation: u64, event: SocketEvent) {
    let mut heard = ear.lock().unwrap_or_else(PoisonError::into_inner);
    match &mut *heard {
        Heard::Kept(kept) => kept.push(event),
        Heard::Taken => sink(HostInput::Socket(generation, event)),
        Heard::Dropped => {}
    }
}

/// Opens the connection and hands it to the owner with [`HostInput::Connected`]; its reader's words follow. Blocks. The
/// error of the last way that failed, when none came up.
pub(super) fn connect(
    endpoint: &Endpoint,
    roots: &Roots,
    timeout: Duration,
    generation: u64,
    may_go_around: bool,
    sink: &HostSink,
) -> Option<std::io::Error> {
    let (done, tried) = channel::<Tried>();
    let start = |way: Way| {
        let (endpoint, roots, sink, done) = (endpoint.clone(), roots.clone(), sink.clone(), done.clone());
        std::thread::spawn(move || {
            let ear: Ear = Arc::new(Mutex::new(Heard::Kept(Vec::new())));
            let own = ear.clone();
            let events = move |event| listen(&own, &sink, generation, event);
            let socket = Socket::connect_by(&endpoint, &roots, events, timeout, way);
            // Nobody waits for it any more: it closes here, unheard.
            if let Err(late) = done.send((socket, ear, way)) {
                *late.0 .1.lock().unwrap_or_else(PoisonError::into_inner) = Heard::Dropped;
            }
        });
    };
    let may_go_around = may_go_around && super::websocket::can_go_around();
    let began = Instant::now();
    start(Way::System);
    let (mut running, mut around, mut error, mut refused) = (1, false, None, false);
    while running > 0 {
        let next = if around || !may_go_around {
            tried.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            tried.recv_timeout(THROUGH_FIRST.saturating_sub(began.elapsed()))
        };
        match next {
            Ok((Ok(socket), ear, way)) => {
                if way == Way::Around {
                    crate::transport::log_line("online: the connection to the Friends host goes around this device's VPN");
                    sink(HostInput::Around(generation));
                }
                sink(HostInput::Connected(generation, Some(socket)));
                let mut heard = ear.lock().unwrap_or_else(PoisonError::into_inner);
                if let Heard::Kept(kept) = std::mem::replace(&mut *heard, Heard::Taken) {
                    kept.into_iter().for_each(|event| sink(HostInput::Socket(generation, event)));
                }
                return None;
            }
            Ok((Err(why), _, _)) => {
                running -= 1;
                refused |= super::websocket::refused(&why);
                error = Some(why);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if around || !may_go_around {
            continue;
        }
        let left = THROUGH_FIRST.saturating_sub(began.elapsed());
        if running == 0 && !left.is_zero() {
            std::thread::sleep(if refused { left } else { left.min(THROUGH_AGAIN) });
        }
        around = began.elapsed() >= THROUGH_FIRST;
        if around || running == 0 {
            start(if around { Way::Around } else { Way::System });
            running += 1;
        }
    }
    sink(if refused { HostInput::Refused(generation) } else { HostInput::Connected(generation, None) });
    error
}

impl HostClient {
    /// The connection that comes now goes around.
    pub(super) fn went_around(&mut self) {
        self.look.at = self.now() + LOOK_EVERY;
        self.look.works = false;
    }

    /// Whether the next try may go around: not the one that goes back through the VPN.
    pub(super) fn may_go_around(&mut self) -> bool {
        !std::mem::take(&mut self.look.returning)
    }

    /// While the connection goes around: whether the VPN's way works again.
    pub(super) fn look_through(&mut self, now: f64) {
        if self.look.at > now {
            return;
        }
        if self.look.works {
            return self.through_works();
        }
        self.look.at = now + LOOK_EVERY;
        let Some(endpoint) = self.connected_url().and_then(Endpoint::parse) else { return };
        let (sink, roots, generation) = (self.sink.clone(), self.tls_roots.clone(), self.generation);
        std::thread::spawn(move || {
            // A whole connection, as many VPNs accept one whose other end they do not reach.
            let began = Instant::now();
            if Socket::connect(&endpoint, &roots, |_| {}, LOOK_WITHIN).is_ok() && began.elapsed() < LOOK_WITHIN {
                sink(HostInput::ThroughWorks(generation));
            }
        });
    }

    /// The VPN's way works again: back to it, once nothing is being arranged over this connection.
    pub(super) fn through_works(&mut self) {
        if self.arranging() {
            self.look.works = true;
            self.look.at = self.now() + 5.0;
            return;
        }
        crate::transport::log_line("online: the connection to the Friends host goes back through this device's VPN");
        self.look.returning = true;
        self.restart();
    }
}
