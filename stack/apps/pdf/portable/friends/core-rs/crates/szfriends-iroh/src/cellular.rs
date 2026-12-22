//! A second endpoint for a phone's mobile data beside its Wi-Fi (owner's design 2026-12-05: every usable route carries
//! together; cellular carries like any other). With Wi-Fi up, Android sends every socket of the app over Wi-Fi, and
//! iroh 1.6's multipath keeps one path per peer in use (the others are backups, carrying nothing while it works), so a
//! cellular path inside the session's own connection would never carry beside Wi-Fi. This endpoint is a connection of
//! its own instead, one more lane of the session's group (`szfriends-helper/src/service/cellular.rs`):
//!
//! - It has a key of its own, made fresh for each start and never shown: iroh picks one path for all connections to one
//!   endpoint id, so on the peer's side a lane from the main endpoint's id would be moved onto the session's path. The
//!   lane is authenticated by its Noise handshake and the group's lane token, not by this id.
//! - Its UDP sockets take one fixed port on both families (iroh binds them again at that port on a network change),
//!   which the helper binds to the cellular network after the fact (`Network`'s handle, `android_setsocknetwork`),
//!   again at each status pass: iroh has no hook on its sockets. Its relay connection, only a meeting point for the
//!   hole punch, stays on the system's default network.
//! - It only dials: it takes no connection ([`connect`] waits for a direct path before the session's stream opens, so
//!   no session bytes go through the relay; the relay is for when no direct route delivers, and the session's own
//!   connection has it).

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iroh::endpoint::{presets, BindOpts, ConnectOptions};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, SecretKey, TransportAddr};

use crate::stream::via_of;
use crate::{config, other, relay_mode, runtime, PeerAddr, QuicStream, Via, ALPN, OPENING};

/// How often a new connection's path is looked at while it waits for a direct one.
const DIRECT_POLL: Duration = Duration::from_millis(50);

struct Cellular {
    handle: tokio::runtime::Handle,
    endpoint: Endpoint,
    port: u16,
}

static CELLULAR: Mutex<Option<Arc<Cellular>>> = Mutex::new(None);

fn running_one() -> io::Result<Arc<Cellular>> {
    CELLULAR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "no endpoint for mobile data"))
}

async fn bind(secret: &[u8; 32], port: u16) -> io::Result<Endpoint> {
    let v6 = BindOpts::default().set_is_required(false);
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(secret))
        // Dials only: an endpoint with no protocol takes no connection.
        .alpns(Vec::new())
        .transport_config(config::transport(true))
        .relay_mode(relay_mode())
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::UNSPECIFIED, port))
        .map_err(other)?
        .bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), v6)
        .map_err(other)?
        .bind()
        .await
        .map_err(other)
}

/// Starts the endpoint (once; again after [`stop`]) with `secret`, a fresh key. Returns its UDP port, which the
/// caller binds to the cellular network at once and at every pass after ([`port`]).
pub fn start(secret: [u8; 32]) -> io::Result<u16> {
    if let Ok(running) = running_one() {
        return Ok(running.port);
    }
    let handle = runtime()?;
    // A fixed port, so iroh binds the same one again after a network change and the helper finds its sockets by it.
    let wanted = crate::free_port(0, false);
    let endpoint = handle.block_on(bind(&secret, wanted))?;
    let port = endpoint.bound_sockets().first().map_or(wanted, SocketAddr::port);
    *CELLULAR.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(Cellular { handle, endpoint, port }));
    Ok(port)
}

/// Stops the endpoint: its connections (the lanes over mobile data) end at once.
pub fn stop() {
    let Some(cellular) = CELLULAR.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let endpoint = cellular.endpoint.clone();
    let _ =
        cellular.handle.block_on(async move { tokio::time::timeout(Duration::from_secs(1), endpoint.close()).await });
}

/// Whether the endpoint runs.
pub fn running() -> bool {
    CELLULAR.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// The UDP port of the endpoint's sockets, while it runs.
pub fn port() -> Option<u16> {
    running_one().ok().map(|c| c.port)
}

/// The sockets were bound to the cellular network (again): iroh learns its addresses there afresh (what it found
/// before the binding went out over the default network).
pub fn network_changed() {
    let Ok(cellular) = running_one() else { return };
    let endpoint = cellular.endpoint.clone();
    cellular.handle.spawn(async move { endpoint.network_change().await });
}

/// Uses `relay` as the main endpoint does ([`crate::set_relay`]).
pub(crate) fn set_relays(previous: Vec<RelayUrl>, wanted: Vec<RelayUrl>) {
    let Ok(cellular) = running_one() else { return };
    let endpoint = cellular.endpoint.clone();
    cellular.handle.spawn(async move { crate::apply_relays(&endpoint, previous, wanted).await });
}

/// Where `peer` is, as plain IP addresses (never a test build's own transport) and the relay.
fn endpoint_addr(peer: &PeerAddr) -> io::Result<EndpointAddr> {
    let id = PublicKey::from_bytes(&peer.id).map_err(other)?;
    let mut addrs: Vec<TransportAddr> = peer.direct.iter().map(|a| TransportAddr::Ip(*a)).collect();
    if let Some(url) = peer.relay.as_deref().and_then(|u| u.parse::<RelayUrl>().ok()) {
        addrs.push(TransportAddr::Relay(url));
    }
    Ok(EndpointAddr::from_parts(id, addrs))
}

/// Connects to `peer` over mobile data and opens the session's stream once the connection takes a direct path, all
/// within `timeout`; a connection that found no direct path in time is closed.
pub fn connect(peer: &PeerAddr, timeout: Duration) -> io::Result<QuicStream> {
    let cellular = running_one()?;
    let addr = endpoint_addr(peer)?;
    let endpoint = cellular.endpoint.clone();
    let handle = cellular.handle.clone();
    let deadline = Instant::now() + timeout;
    cellular.handle.block_on(async move {
        let options = ConnectOptions::new().with_transport_config(config::transport(true));
        let connecting =
            async { endpoint.connect_with_opts(addr, ALPN, options).await.map_err(other)?.await.map_err(other) };
        let connection = tokio::time::timeout(timeout, connecting)
            .await
            .unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "no connection in time")))?;
        while !matches!(via_of(&connection), Some(Via::Direct(_))) {
            if Instant::now() >= deadline {
                connection.close(iroh::endpoint::VarInt::from_u32(0), b"");
                return Err(io::Error::new(io::ErrorKind::TimedOut, "no direct path in time"));
            }
            tokio::time::sleep(DIRECT_POLL).await;
        }
        let (mut send, recv) = connection.open_bi().await.map_err(other)?;
        send.write_all(&[OPENING]).await.map_err(other)?;
        Ok(QuicStream::new(handle, connection, send, recv))
    })
}
