//! Test builds only (feature `netsim`, behind the helper's network-conditions tool, `szfriends-helper/src/netsim`):
//! once the helper installs a [`Shaper`], every datagram of the endpoint's IP sockets is judged by it, sent or
//! received: let through, dropped (loss, a blocked route, a full queue), or held until an instant (rate, delay,
//! jitter). The hook is iroh's own (`vendor/iroh/src/szf.rs`, change 2), so iroh's hole punching runs as in a release
//! and only the blocked kinds are blocked; QUIC's congestion control, loss recovery and idle timeout meet real loss
//! and delay on real datagrams. The relay is iroh's own transport: it is counted and can be blocked, not shaped.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};

pub use iroh::szf::Verdict;

/// The helper's conditions, asked about every datagram.
pub trait Shaper: Send + Sync + 'static {
    /// Whether anything is shaped now; when not, datagrams pass untouched.
    fn active(&self) -> bool;
    /// One datagram of `len` bytes to `peer` (`outgoing`) or from it; its kind follows the peer's address.
    fn datagram(&self, peer: SocketAddr, outgoing: bool, len: usize) -> Verdict;
    /// `bytes` went to or came from `peer` untouched while nothing was shaped (the tool's byte counts).
    fn passed(&self, peer: SocketAddr, outgoing: bool, bytes: usize);
    /// At a network change: whether a path to `peer` still works (else iroh abandons it at once).
    fn recoverable(&self, peer: SocketAddr) -> bool;
    /// One relay datagram of `len` bytes, sent or arriving: counted, and whether it passes (a blocked relay).
    fn relay(&self, outgoing: bool, len: usize) -> bool;
}

static INSTALLED: OnceLock<()> = OnceLock::new();

struct Hook(Arc<dyn Shaper>);

impl iroh::szf::IpShaper for Hook {
    fn active(&self) -> bool {
        self.0.active()
    }

    fn datagram(&self, peer: SocketAddr, outgoing: bool, len: usize) -> Verdict {
        self.0.datagram(peer, outgoing, len)
    }

    fn passed(&self, peer: SocketAddr, outgoing: bool, bytes: usize) {
        self.0.passed(peer, outgoing, bytes);
    }

    fn recoverable(&self, _local: Option<IpAddr>, remote: SocketAddr) -> bool {
        self.0.recoverable(remote)
    }

    fn relay_datagram(&self, outgoing: bool, len: usize) -> bool {
        self.0.relay(outgoing, len)
    }
}

/// Installs the shaper every datagram is judged by from now on (once per process, before the endpoint starts).
pub fn install(shaper: Arc<dyn Shaper>) {
    if INSTALLED.set(()).is_ok() {
        iroh::szf::install_ip_shaper(Arc::new(Hook(shaper)));
    }
}

/// Whether the endpoint's datagrams go through the shaper: a shaper is installed.
pub(crate) fn enabled() -> bool {
    INSTALLED.get().is_some()
}
