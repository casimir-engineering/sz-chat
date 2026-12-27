//! What a session runs over: a TCP connection the core opened or accepted itself, or a byte stream the platform owns
//! (a Bluetooth L2CAP channel, a phone's own network connection), whose bytes cross into the core through channels,
//! or a data channel online opened to a friend, or one QUIC stream on LAN and direct Wi-Fi (ADR 0028 § 2). Either way
//! the session sees an ordered byte stream (ADR 0001: the same Noise sessions on every route).

use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender};

/// Bytes the platform hands the core, in order; an empty piece is the end.
pub type Incoming = Receiver<Vec<u8>>;
/// Bytes the core hands the platform, in order; `None` is the end (everything before it still goes).
pub type Outgoing = Box<dyn FnMut(Option<Vec<u8>>) + Send>;

/// A stream the platform owns.
pub struct PlatformStream {
    /// Set only by the native LAN TCP adapter, never a radio or migrating stream.
    pub direct_tcp: bool,
    pub peer_addr: Option<std::net::SocketAddr>,
    pub incoming: Incoming,
    pub outgoing: Outgoing,
}

impl std::fmt::Debug for PlatformStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PlatformStream")
    }
}

impl PlatformStream {
    /// A stream and the platform's end of it: what the platform reads arrives through the sender, what the core
    /// writes reaches `outgoing`.
    pub fn new(outgoing: Outgoing) -> (Self, Sender<Vec<u8>>) {
        let (sender, incoming) = channel();
        (Self { incoming, outgoing, direct_tcp: false, peer_addr: None }, sender)
    }

    /// Two streams joined back to back, for tests: what one writes the other reads.
    pub fn pair() -> (Self, Self) {
        let (to_b, from_a) = channel::<Vec<u8>>();
        let (to_a, from_b) = channel::<Vec<u8>>();
        let a = Self {
            direct_tcp: false,
            peer_addr: None,
            incoming: from_b,
            outgoing: Box::new(move |bytes| {
                let _ = to_b.send(bytes.unwrap_or_default());
            }),
        };
        let b = Self {
            direct_tcp: false,
            peer_addr: None,
            incoming: from_a,
            outgoing: Box::new(move |bytes| {
                let _ = to_a.send(bytes.unwrap_or_default());
            }),
        };
        (a, b)
    }
}

/// An iroh connection's datagrams, for a call's media.
#[derive(Clone)]
pub struct Datagrams {
    pub send: std::sync::Arc<dyn Fn(&[u8]) -> bool + Send + Sync>,
    pub receive: std::sync::Arc<dyn Fn() -> Option<Vec<u8>> + Send + Sync>,
    /// The name of the way they take now.
    pub way: std::sync::Arc<dyn Fn() -> Option<String> + Send + Sync>,
    /// So many bytes wait for the line.
    pub waiting: std::sync::Arc<dyn Fn() -> usize + Send + Sync>,
}

impl std::fmt::Debug for Datagrams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Datagrams")
    }
}

/// Counts the datagrams a session's iroh connection received.
#[derive(Clone)]
pub struct RxWatch(pub std::sync::Arc<dyn Fn() -> u64 + Send + Sync>);

impl std::fmt::Debug for RxWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RxWatch")
    }
}

/// Ends an iroh session's connection at once: nothing waits for a peer that is gone.
#[derive(Clone)]
pub struct Closer(pub std::sync::Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for Closer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Closer")
    }
}

/// Reads every path an iroh session's connection has now: the peer's address on it (`None` on the relay) and the bytes
/// it carried so far.
#[derive(Clone)]
pub struct PathsWatch(pub std::sync::Arc<dyn Fn() -> Vec<(Option<std::net::SocketAddr>, u64)> + Send + Sync>);

impl std::fmt::Debug for PathsWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PathsWatch")
    }
}

/// Reads how good every path of an iroh session's connection is: the peer's address on it, the round trip, the packets
/// sent and lost so far, and whether it is the chosen one.
#[derive(Clone)]
pub struct QualityWatch(pub std::sync::Arc<dyn Fn() -> Vec<Measured> + Send + Sync>);
pub type Measured = (Option<std::net::SocketAddr>, std::time::Duration, u64, u64, bool);

impl std::fmt::Debug for QualityWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QualityWatch")
    }
}

/// Reads the peer's address on the path a session's connection takes now.
#[derive(Clone)]
pub struct PathWatch(pub std::sync::Arc<dyn Fn() -> Option<std::net::SocketAddr> + Send + Sync>);

impl std::fmt::Debug for PathWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PathWatch")
    }
}

#[derive(Clone)]
pub struct DestinationWatch(pub std::sync::Arc<dyn Fn()->Vec<(bool,String)>+Send+Sync>);
impl std::fmt::Debug for DestinationWatch {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{ f.write_str("DestinationWatch") }
}

/// One session's transport.
#[derive(Debug)]
pub enum LinkStream {
    Tcp(TcpStream),
    Platform(PlatformStream),
    /// A data channel the online driver opened.
    #[cfg(feature = "online")]
    Online(szfriends_online::transport::ChannelStream),
    /// One bidirectional stream of an iroh connection (Friends protocol 3, ADR 0028).
    #[cfg(feature = "quic")]
    Quic(szfriends_iroh::QuicStream),
}

impl LinkStream {
    /// The socket of a TCP stream, for its kernel counters (`service/tcp_health.rs`); valid while the link runs.
    pub fn tcp_fd(&self) -> Option<i32> {
        match self {
            #[cfg(unix)]
            Self::Tcp(stream) => Some(std::os::fd::AsRawFd::as_raw_fd(stream)),
            _ => None,
        }
    }

    /// The iroh endpoint id the peer of an iroh connection proved.
    pub fn iroh_peer(&self) -> Option<[u8; 32]> {
        match self {
            #[cfg(feature = "quic")]
            Self::Quic(stream) => Some(stream.remote_id()),
            _ => None,
        }
    }

    /// What reads the peer's address on the direct path an iroh connection or a data channel takes now (`None` over a
    /// relay), for whether that path goes into this side's VPN (`service/routes/local.rs`).
    pub fn path_watch(&self) -> Option<PathWatch> {
        match self {
            #[cfg(feature = "online")]
            Self::Online(stream) => Some(PathWatch(std::sync::Arc::new(stream.writer.remote_watcher()))),
            #[cfg(feature = "quic")]
            Self::Quic(stream) => {
                let via = stream.watcher();
                Some(PathWatch(std::sync::Arc::new(move || match via() {
                    Some(szfriends_iroh::Via::Direct(address)) => Some(address),
                    _ => None,
                })))
            }
            _ => None,
        }
    }

    /// What reads every path of an iroh connection and the bytes each carried, for the routes drawn.
    pub fn paths_watch(&self) -> Option<PathsWatch> {
        match self {
            #[cfg(feature = "quic")]
            Self::Quic(stream) => Some(PathsWatch(std::sync::Arc::new(stream.paths_watcher()))),
            _ => None,
        }
    }

    /// What reads how good every path of an iroh connection is, for the log of connections.
    pub fn quality_watch(&self) -> Option<QualityWatch> {
        match self {
            #[cfg(feature = "quic")]
            Self::Quic(stream) => Some(QualityWatch(std::sync::Arc::new(stream.quality_watcher()))),
            _ => None,
        }
    }

    pub fn datagrams(&self) -> Option<Datagrams> {
        match self {
            #[cfg(feature = "quic")]
            Self::Quic(stream) => {
                let (out, back, ways) = (stream.datagrams(), stream.datagrams(), stream.datagrams());
                let waits = stream.datagrams();
                Some(Datagrams {
                    send: std::sync::Arc::new(move |data| out.send(data)),
                    receive: std::sync::Arc::new(move || back.receive()),
                    way: std::sync::Arc::new(move || ways.way()),
                    waiting: std::sync::Arc::new(move || waits.waiting()),
                })
            }
            _ => None,
        }
    }

    /// What counts the datagrams an iroh connection received, for probing a session the peer may have lost.
    pub fn rx_watch(&self) -> Option<RxWatch> {
        match self {
            #[cfg(feature = "quic")]
            Self::Quic(stream) => Some(RxWatch(std::sync::Arc::new(stream.received()))),
            _ => None,
        }
    }

    /// What ends an iroh connection at once, for a session whose peer is gone.
    pub fn closer(&self) -> Option<Closer> {
        match self {
            #[cfg(feature = "quic")]
            Self::Quic(stream) => Some(Closer(std::sync::Arc::new(stream.closer()))),
            _ => None,
        }
    }

    /// The IP transport carrying the session, for the log ("LAN over QUIC"); `None` for a platform's stream or a data
    /// channel, which their route already names.
    pub fn transport(&self) -> Option<&'static str> {
        match self {
            Self::Tcp(_) => Some("TCP"),
            #[cfg(feature = "quic")]
            Self::Quic(_) => Some("iroh"),
            _ => None,
        }
    }
}

impl From<TcpStream> for LinkStream {
    fn from(stream: TcpStream) -> Self {
        Self::Tcp(stream)
    }
}
