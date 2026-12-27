//! How a connection is tuned: throughput on a LAN and on long paths (receive windows of a few MB; CUBIC on near paths,
//! BBR on far ones, `congestion.rs`), one bidirectional stream per connection, a 30 s idle timeout (ADR 0028 § 2,
//! Risks). iroh's own path keep-alives and multipath settings (holepunching, migration) stay as iroh sets them.

use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::{IdleTimeout, QuicTransportConfig, VarInt};

use crate::congestion::ByPath;

/// One stream's receive window, which bounds what a sender keeps in flight: 4 MiB carries about 100 Mbit/s over
/// 300 ms, 2 GB/s at 1 ms (stage 2b's measurements with netsim found nothing more to gain on direct paths).
const STREAM_WINDOW: u32 = 4 * 1024 * 1024;
/// The connection's, a little more than its one stream's.
const CONNECTION_WINDOW: u32 = 6 * 1024 * 1024;
/// What this side keeps unacknowledged in flight at most.
const SEND_WINDOW: u64 = 8 * 1024 * 1024;
/// The first congestion window: 32 datagrams of 1,200 bytes, so a phone's Wi-Fi does not take a 240 kB burst before
/// the first round trip, and a long path fills within a few.
const INITIAL_WINDOW: u64 = 32 * 1200;
/// A call's media waiting to be sent, and to be read: the oldest goes first when it is full, as late media is of no use.
/// An app reads every 20 ms at best; a large picture that came while it was busy has to find room.
pub(crate) const DATAGRAMS: usize = 256 * 1024;
const DATAGRAMS_READ: usize = 1024 * 1024;
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const KEEP_ALIVE: Duration = Duration::from_secs(5);

/// The windows: stream, connection, send. Test builds (`netsim`) take `SZFRIENDS_TEST_QUIC_WINDOWS="<stream KiB>,
/// <connection KiB>,<send KiB>"` from the environment, to measure others on shaped paths.
fn windows() -> (u32, u32, u64) {
    #[cfg(feature = "netsim")]
    if let Ok(spec) = std::env::var("SZFRIENDS_TEST_QUIC_WINDOWS") {
        let kib: Vec<u64> = spec.split(',').filter_map(|p| p.trim().parse().ok()).collect();
        if let [stream, connection, send] = kib[..] {
            return ((stream * 1024) as u32, (connection * 1024) as u32, send * 1024);
        }
    }
    (STREAM_WINDOW, CONNECTION_WINDOW, SEND_WINDOW)
}

/// Every connection's: the peer may open the session's one stream (a dialler's peer opens none, so it never asks).
/// Each of its paths picks its congestion controller (`congestion.rs`); `far`: every path is far (a cellular endpoint).
pub(crate) fn transport(far: bool) -> QuicTransportConfig {
    let (stream, connection, send) = windows();
    QuicTransportConfig::builder()
        .congestion_controller_factory(Arc::new(ByPath::new(far, INITIAL_WINDOW)))
        .max_concurrent_bidi_streams(VarInt::from_u32(1))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .stream_receive_window(VarInt::from_u32(stream))
        .receive_window(VarInt::from_u32(connection))
        .send_window(send)
        .keep_alive_interval(KEEP_ALIVE)
        .max_idle_timeout(Some(IdleTimeout::try_from(IDLE_TIMEOUT).expect("30 s fits")))
        .datagram_receive_buffer_size(Some(DATAGRAMS_READ))
        .datagram_send_buffer_size(DATAGRAMS)
        .build()
}
