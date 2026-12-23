//! One session's stream as blocking halves for the link's two threads: the reader takes what arrived in order, the
//! writer waits while QUIC's flow and congestion control hold its bytes. Finishing sends everything, waits (a short
//! while) for the peer to acknowledge it and to end its side, then closes the connection, as a TCP link sends FIN
//! and reads on for two seconds.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::endpoint::{Connection, RecvStream, SendStream, VarInt, WriteError};
use iroh::TransportAddr;
use tokio::runtime::Handle;

use crate::EndpointId;

/// Which path a connection's datagrams take now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// Straight to the peer's address (a LAN, direct Wi-Fi, or a hole punched through the Internet).
    Direct(SocketAddr),
    /// Through a relay server.
    Relay,
}

/// A session's stream over an iroh connection, both directions.
pub struct QuicStream {
    handle: Handle,
    connection: Connection,
    send: SendStream,
    recv: RecvStream,
}

impl std::fmt::Debug for QuicStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuicStream")
    }
}

/// The connection's first selected path (it sends on every open one: `select.rs`), else its first open one.
pub(crate) fn via_of(connection: &Connection) -> Option<Via> {
    let paths = connection.paths();
    let mut chosen = None;
    for path in paths.iter() {
        let via = match path.remote_addr() {
            TransportAddr::Ip(address) => Via::Direct(*address),
            TransportAddr::Relay(_) => Via::Relay,
            _ => continue,
        };
        if path.is_selected() {
            return Some(via);
        }
        chosen.get_or_insert(via);
    }
    chosen
}

impl QuicStream {
    pub(crate) fn new(handle: Handle, connection: Connection, send: SendStream, recv: RecvStream) -> Self {
        Self { handle, connection, send, recv }
    }

    /// The peer's iroh endpoint id, which iroh's handshake proved.
    pub fn remote_id(&self) -> EndpointId {
        *self.connection.remote_id().as_bytes()
    }

    /// The path the connection takes now.
    pub fn via(&self) -> Option<Via> {
        via_of(&self.connection)
    }

    /// The peer's address on the direct path the connection takes now; the unspecified address over a relay.
    pub fn remote_address(&self) -> SocketAddr {
        match self.via() {
            Some(Via::Direct(address)) => address,
            _ => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
        }
    }

    /// What closes the connection at once (a route that went away, a binding that does not hold).
    pub fn closer(&self) -> impl Fn() + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || connection.close(VarInt::from_u32(0), b"")
    }

    /// What reads the path the connection takes now, while the halves run.
    pub fn watcher(&self) -> impl Fn() -> Option<Via> + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || via_of(&connection)
    }

    /// Selected transports at the time a frame arrives. Multiple selected paths
    /// are parallel alternatives, so they must never be counted as serial hops.
    pub fn selected_destinations(&self) -> impl Fn() -> Vec<(bool,String)> + Send + Sync + 'static {
        let connection=self.connection.clone();
        move || {
            connection.paths().iter().filter(|p|p.is_selected()).filter_map(|p| match p.remote_addr() {
                TransportAddr::Ip(addr)=>Some((false,addr.to_string())),
                TransportAddr::Relay(url)=>Some((true,url.to_string())),
                _=>None
            }).collect()
        }
    }

    /// What reads every path the connection has now: the peer's address on it (`None` on the relay) and the bytes it
    /// carried both ways so far (several carry at once, ADR 0028 § 2).
    pub fn paths_watcher(&self) -> impl Fn() -> Vec<(Option<SocketAddr>, u64)> + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || {
            let paths = connection.paths();
            let mut out = Vec::new();
            for path in paths.iter() {
                let at = match path.remote_addr() {
                    TransportAddr::Ip(address) => Some(*address),
                    TransportAddr::Relay(_) => None,
                    _ => continue,
                };
                let stats = path.stats();
                out.push((at, stats.udp_tx.bytes + stats.udp_rx.bytes));
            }
            out
        }
    }

    /// What counts the datagrams the connection has received so far: a live peer acknowledges whatever we send
    /// within a round trip, so a count that stands still after we sent something means the peer is gone.
    pub fn received(&self) -> impl Fn() -> u64 + Send + Sync + 'static {
        let connection = self.connection.clone();
        move || connection.stats().udp_rx.datagrams
    }

    /// Calls `ended` (on the runtime's thread, so it must return at once) when the connection ends, whatever ends it.
    pub fn when_closed(&self, ended: impl FnOnce() + Send + 'static) {
        let connection = self.connection.clone();
        self.handle.spawn(async move {
            connection.closed().await;
            ended();
        });
    }

    /// The reading and writing halves, for a thread each.
    pub fn split(self) -> (QuicReader, QuicWriter) {
        let ended = Arc::new(AtomicBool::new(false));
        let reader = QuicReader {
            handle: self.handle.clone(),
            recv: self.recv,
            ended: ended.clone(),
            buffer: vec![0; READ_MAX],
        };
        let writer =
            QuicWriter { handle: self.handle, connection: self.connection, send: self.send, peer_ended: ended };
        (reader, writer)
    }
}

/// At most this much per read, as a TCP link reads: everything that has arrived goes up in one piece, never one QUIC
/// packet's chunk at a time (each read is a trip into the runtime and an event for the helper's one thread).
const READ_MAX: usize = 262_144;

/// The reading half.
pub struct QuicReader {
    handle: Handle,
    recv: RecvStream,
    ended: Arc<AtomicBool>,
    buffer: Vec<u8>,
}

impl std::fmt::Debug for QuicReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuicReader")
    }
}

impl QuicReader {
    /// The next bytes in order, as they arrived; `None` once the peer finished, reset the stream, or the connection
    /// ended (closed, timed out, lost).
    pub fn read(&mut self) -> Option<Vec<u8>> {
        match self.handle.block_on(self.recv.read(&mut self.buffer)) {
            Ok(Some(n)) if n > 0 => Some(self.buffer[..n].to_vec()),
            _ => {
                self.ended.store(true, Ordering::SeqCst);
                None
            }
        }
    }
}

impl Drop for QuicReader {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
    }
}

/// The writing half; finishing it (or dropping it) ends the connection.
pub struct QuicWriter {
    handle: Handle,
    connection: Connection,
    send: SendStream,
    peer_ended: Arc<AtomicBool>,
}

impl std::fmt::Debug for QuicWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuicWriter")
    }
}

impl QuicWriter {
    /// Writes all of `bytes`, waiting while flow or congestion control hold them.
    pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.handle.block_on(self.send.write_all(bytes)).map_err(|error| match error {
            WriteError::ConnectionLost(why) => io::Error::other(format!("connection lost: {why}")),
            other => io::Error::other(other.to_string()),
        })
    }

    /// The smoothed round trip of the path the connection sends on now.
    pub fn rtt(&self) -> Duration {
        let paths = self.connection.paths();
        let selected = paths.iter().find(|p| p.is_selected()).map(|p| p.rtt());
        selected.or_else(|| paths.iter().map(|p| p.rtt()).min()).unwrap_or(Duration::ZERO)
    }

    /// Everything written goes out, then the end of the stream; waits up to `linger` for the peer to acknowledge it,
    /// and up to `linger` more for the peer to end its side, then closes the connection.
    pub fn finish(mut self, linger: Duration) {
        if self.send.finish().is_ok() {
            let stopped = self.send.stopped();
            let _ = self.handle.block_on(async { tokio::time::timeout(linger, stopped).await });
        }
        let deadline = Instant::now() + linger;
        while !self.peer_ended.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.connection.close(VarInt::from_u32(0), b"");
    }
}
