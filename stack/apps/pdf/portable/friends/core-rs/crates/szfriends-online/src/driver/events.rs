//! What the driver hears from its threads ([`Input`]), how it reaches the host ([`SignalHost`]), what an attempt
//! produces ([`Output`]) and what the helper hears ([`DriverEvent`]).

use szfriends_datachannel_sys::Event;

use super::Context;
use crate::nat::classifier::Classification;
use crate::nat::prober::ProberEvent;
use crate::transport::{ChannelStream, Role, Route};

/// What comes back to the online thread from the stack's, the prober's and the classifier's threads.
#[derive(Debug)]
pub enum Input {
    Connection(u64, Event),
    StreamClosed(u64),
    Prober(u64, ProberEvent),
    Classified(String, Option<Classification>),
    /// A QUIC path's report, by its connection id.
    #[cfg(feature = "quic")]
    Quic(u64, crate::quic::QuicInput),
}

/// The host's connection setup as attempts use it (`SZFriendsOnlineSignalChannel`); the host client implements it, and
/// the NAT emulator's peer passes the same over a socket pair.
pub trait SignalHost {
    /// `sig_open` to a rendezvous key; the answer comes back as [`Driver::sid_opened`].
    fn open(&mut self, attempt: u64, rdv_key: [u8; 32], payload: Vec<u8>);
    /// One payload; `false` once the sid ended or for the 65th.
    fn send(&mut self, sid: &str, payload: &[u8]) -> bool;
    fn close(&mut self, sid: &str);
    /// Relay credentials for this sid; the answer comes back as [`Driver::relay_credentials`].
    fn request_relay(&mut self, attempt: u64, sid: &str);
}

/// What the driver tells its owner.
#[derive(Debug)]
pub enum Output {
    /// A connected path: a new ADR 0001 session with this friend; the offerer's side is the initiator.
    Stream {
        attempt: u64,
        friend: [u8; 32],
        stream: ChannelStream,
        route: Route,
        initiator: bool,
    },
    /// The same over a QUIC path (Friends protocol 3).
    QuicStream {
        attempt: u64,
        friend: [u8; 32],
        stream: crate::QuicStream,
        route: Route,
        initiator: bool,
    },
    Ended(u64),
}

/// What a call into an attempt can reach.
pub struct Ctx<'a> {
    pub context: &'a mut Context,
    pub host: &'a mut dyn SignalHost,
    pub out: &'a mut Vec<Output>,
}

impl std::fmt::Debug for Ctx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ctx").field("outputs", &self.out.len()).finish()
    }
}

/// What the helper hears from the driver.
#[derive(Debug)]
pub enum DriverEvent {
    Stream {
        friend: [u8; 32],
        stream: ChannelStream,
        route: Route,
        initiator: bool,
    },
    QuicStream {
        friend: [u8; 32],
        stream: crate::QuicStream,
        route: Route,
        initiator: bool,
    },
    /// An attempt started or ended.
    ReachChanged([u8; 32]),
    /// Whether a direct try toward this friend runs now (ADR 0027: the planner's try state for the Internet), and when
    /// one ends whether direct carries the stream.
    DirectTry {
        friend: [u8; 32],
        trying: bool,
        direct: bool,
    },
    /// A friend opened toward us with another static key than the one we hold, certified by their identity key: the
    /// open got no answer, and the person has to hear of it.
    KeyChanged {
        friend: [u8; 32],
        static_key: [u8; 32],
    },
    /// An attempt ended; its technique log entry.
    AttemptEnded {
        friend: [u8; 32],
        role: Role,
        entry: crate::order::LogEntry,
    },
}
