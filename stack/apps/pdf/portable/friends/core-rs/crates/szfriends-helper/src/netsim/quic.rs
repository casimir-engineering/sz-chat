//! What the iroh endpoint's IP sockets ask about each datagram (`szfriends-iroh`'s `netsim`): its kind (from its peer's
//! address), then that kind's conditions in its direction; and, at a network change, whether a path's kind went with
//! it (a dropped Wi-Fi), so iroh abandons that path at once.

use std::net::SocketAddr;
use std::sync::Arc;

use szfriends_iroh::netsim::{Shaper, Verdict};

use super::{count, datagram, gate, kind_of_address, Dir, Gate, Kind};

struct Conditions;

impl Shaper for Conditions {
    fn active(&self) -> bool {
        super::active()
    }

    fn datagram(&self, peer: SocketAddr, outgoing: bool, len: usize) -> Verdict {
        let dir = if outgoing { Dir::Up } else { Dir::Down };
        match datagram(kind_of_address(peer), dir, len) {
            super::Verdict::Pass => Verdict::Pass,
            super::Verdict::Drop => Verdict::Drop,
            super::Verdict::At(at) => Verdict::At(at),
        }
    }

    fn passed(&self, peer: SocketAddr, outgoing: bool, bytes: usize) {
        count(kind_of_address(peer), if outgoing { Dir::Up } else { Dir::Down }, bytes);
    }

    fn recoverable(&self, peer: SocketAddr) -> bool {
        gate(kind_of_address(peer)) != Gate::Down
    }

    fn relay(&self, outgoing: bool, len: usize) -> bool {
        count(Kind::Relay, if outgoing { Dir::Up } else { Dir::Down }, len);
        gate(Kind::Relay) == Gate::Open
    }
}

pub(super) fn install() {
    szfriends_iroh::netsim::install(Arc::new(Conditions));
}
