//! Sessions (`service/session/`, ADR 0001): the Noise secure channel above every route, the replay cache, and the
//! windowed chunk flow of file transfers.
//!
//! The channel is sans-IO: it never touches a socket, a thread or a clock. Its driver feeds it the bytes the route
//! delivered ([`SecureChannel::receive`]) and the time ([`SecureChannel::handle_timeout`] at
//! [`SecureChannel::poll_timeout`]), writes what [`SecureChannel::poll_transmit`] (or [`SecureChannel::poll_write`],
//! sealing on its writer's thread) hands out in order, reports each
//! write done ([`SecureChannel::write_completed`]), and reads [`Event`]s. The same state machine then runs over TCP,
//! L2CAP, a data channel or a test's memory pipe, and every timer is testable without waiting. It mirrors
//! `SZFriendsSecureChannel` rule for rule, and the transcripts the helper exports (`objc-session.json`) replay through
//! it byte for byte.
//!
//! Time is a [`Duration`] since an arbitrary origin that keeps counting while the device sleeps
//! ([`monotonic_now`]), so a session that slept through the night is old.

mod channel;
mod chunk;
mod closing;
mod code;
mod handshake;
pub mod lanes;
mod liveness;
mod packed;
mod replay;
mod transport;

use std::fmt;
use std::time::Duration;

use szfriends_identity::Identity;
use szfriends_wire::consts;
use szfriends_wire::{Fields, Frame};
use zeroize::Zeroizing;

pub use channel::{
    HandshakeOptions, LinkWrite, ListenerHooks, ProfileDecision, RemoteKeyPolicy, SecureChannel, Transmit,
};
pub use chunk::{
    chunk_bytes_for_route, send_window_for_route, transfer_liveness, ChunkReceiver, ChunkSender, FlowError,
};
pub use replay::ReplayCache;

/// Why a channel closed (`SZFriendsSessionError`). None of these are shown to people; the service maps them to
/// retries and logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    /// Codec: bad length, duplicate tag, over a limit, unknown type.
    FrameInvalid,
    /// A well-formed frame out of place (before HELLO, wrong direction, a second Add by ID frame).
    Protocol,
    /// Did not authenticate: wrong key, bad certificate, tampering, no minor version in common.
    HandshakeFailed,
    /// The key policy refused the remote, a hidden listener got XX, or the admission rate is full.
    Rejected,
    /// A transport message failed authentication: tampered, replayed, reordered or truncated.
    DecryptFailed,
    /// The link ended without CLOSE.
    StreamClosed,
    /// The peer sent CLOSE with this reason (`CloseReason` values, unknown ones kept as numbers).
    PeerClosed(u8),
    /// Older than the maximum session age, or out of nonces: redial.
    Expired,
    /// The comparison-code commitment did not verify.
    CodeMismatch,
    /// The handshake did not go live within the handshake timeout.
    TimedOut,
    /// Message 1 repeated an initiator ephemeral key seen within the replay window.
    Replayed,
    /// While a transfer ran, nothing arrived for the silence limit: the route went quiet (out of range, a dead path).
    Silent,
}

impl SessionError {
    /// The helper's `SZFriendsSessionError` code, for logs and the exported transcripts.
    pub fn code(self) -> u8 {
        match self {
            Self::FrameInvalid => 1,
            Self::Protocol => 2,
            Self::HandshakeFailed => 3,
            Self::Rejected => 4,
            Self::DecryptFailed => 5,
            Self::StreamClosed => 6,
            Self::PeerClosed(_) => 7,
            Self::Expired => 8,
            Self::CodeMismatch => 9,
            Self::TimedOut => 10,
            Self::Replayed => 11,
            Self::Silent => 12,
        }
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SessionError {}

/// What a channel reports, in order, through [`SecureChannel::poll_event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Initiator: the handshake completed. Responder: the initiator's HELLO arrived (IK message 1 can be replayed, so
    /// nothing acts on a handshake before HELLO).
    Established,
    /// An application frame. Channel frames (HELLO, CODE_*, REKEY, PING, CLOSE) never appear here.
    Frame(Frame),
    /// The comparison-code exchange finished: six ASCII digits, or why not.
    Code(Result<String, SessionError>),
    /// Once, last. `None` when this side closed deliberately (`close`, browse-only, a profile declined).
    Closed(Option<SessionError>),
}

/// Randomness for ephemeral keys, comparison-code nonces and the dummy work that equalises refusals. Production uses
/// the system's secure source ([`SystemRandom`]); the transcript replays inject the draws the helper made.
pub trait SessionRandom: Send {
    fn fill(&mut self, out: &mut [u8]);
}

/// The system's secure random source.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRandom;

impl SessionRandom for SystemRandom {
    fn fill(&mut self, out: &mut [u8]) {
        szfriends_crypto::random_bytes(out);
    }
}

/// The numbers a channel runs by. Production uses [`ChannelConfig::default`], ADR 0001's; tests shorten them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelConfig {
    /// Per direction: send REKEY after this many plaintext bytes, or this long, since that direction's last rekey.
    pub rekey_after_bytes: u64,
    pub rekey_after: Duration,
    /// A session older than this closes (CLOSE Expired) and is redialed for a fresh Diffie-Hellman.
    pub max_age: Duration,
    /// A handshake not live this long after `start` closes.
    pub handshake_timeout: Duration,
    /// Every refusal before a responder's first reply closes exactly this long after the deciding bytes arrived.
    pub refusal_delay: Duration,
    /// The route's efficient write size; the bytes handed to the link stay under four times it (at least 4 KiB), so
    /// a message queued now can still overtake file chunks.
    pub preferred_write_size: usize,
    /// Beside a call: a file's next part is handed to the link only once nothing is in flight, so sound, pictures and
    /// messages never wait behind more than one.
    pub bulk_yields: bool,
    /// While [`SecureChannel::set_liveness`] asks for it: PING after this long without sending anything, or after
    /// `keepalive_idle` once nothing but PINGs went either way for that long and nothing is watched or queued.
    pub keepalive: Duration,
    pub keepalive_idle: Duration,
    /// While [`SecureChannel::set_liveness`] watches: close after hearing nothing this long; on a session whose
    /// initiator declared Bluetooth, `silence_bluetooth`; on a fast session over the LAN or direct Wi-Fi,
    /// `silence_fast`.
    pub silence: Duration,
    pub silence_bluetooth: Duration,
    pub silence_fast: Duration,
    /// The handshake's capability bits this side sets (`szfriends_wire::consts::CAPABILITY_*`): fast transfers, unless
    /// the helper switches them off (ADR 0018 § 1; a test home plays a peer without them).
    pub capabilities: u32,
    /// Bulk frames sealed, and complete messages opened, together on several cores (ADR 0018 § 9.2); off seals and
    /// opens one at a time (the measurement's before).
    pub crypto_batches: bool,
    /// The highest session minor this side offers: [`consts::SESSION_MINOR`]; a test plays an older peer with less.
    pub minor_max: u16,
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self {
            rekey_after_bytes: consts::REKEY_AFTER_BYTES,
            rekey_after: Duration::from_secs(consts::REKEY_AFTER_SECONDS),
            max_age: Duration::from_secs(consts::SESSION_MAX_AGE_SECONDS),
            handshake_timeout: Duration::from_secs(consts::HANDSHAKE_TIMEOUT_SECONDS),
            refusal_delay: Duration::from_millis(consts::REFUSAL_DELAY_MILLISECONDS),
            preferred_write_size: 65_536,
            bulk_yields: false,
            keepalive: Duration::from_millis(consts::KEEPALIVE_MILLISECONDS),
            keepalive_idle: Duration::from_millis(consts::KEEPALIVE_IDLE_MILLISECONDS),
            silence: Duration::from_millis(consts::SILENCE_MILLISECONDS),
            silence_bluetooth: Duration::from_millis(consts::SILENCE_BLUETOOTH_MILLISECONDS),
            silence_fast: Duration::from_millis(consts::SILENCE_FAST_MILLISECONDS),
            capabilities: consts::CAPABILITY_FAST_TRANSFERS,
            crypto_batches: true,
            minor_max: consts::SESSION_MINOR,
        }
    }
}

/// The keys a channel needs from an identity: the X25519 static private key, its public half and the certificate
/// that binds it to the identity key. Debug never prints the private key.
#[derive(Clone)]
pub struct ChannelIdentity {
    pub(crate) static_private: Zeroizing<[u8; 32]>,
    pub(crate) static_public: [u8; 32],
    pub(crate) certificate: [u8; 96],
}

impl ChannelIdentity {
    pub fn new(identity: &Identity) -> Self {
        Self {
            static_private: identity.static_private_key(),
            static_public: identity.static_public_key(),
            certificate: identity.static_certificate(),
        }
    }
}

impl fmt::Debug for ChannelIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelIdentity").field("static_public", &self.static_public).finish_non_exhaustive()
    }
}

/// PROFILE fields served in XX message 2 while a listener's public entry is on.
pub type PublicProfile = Fields;

/// Time since an arbitrary origin that keeps counting while the device sleeps: `CLOCK_BOOTTIME` on Linux and
/// Android, `CLOCK_MONOTONIC` on Apple systems (which counts sleep there), the performance counter on Windows.
/// The capability bits this build sets in its handshakes (ADR 0018 § 1): none without fast transfers; with them, bit 0,
/// bit 8 (Friends protocol 2, ADR 0024), bit 9 (piece asks in pulls, § 9.6), bit 12 (shared folders, ADR 0029), bits 1 and 7 where this processor has hardware AES (§ 9.2), bit 3, pieces
/// (§ 3), and the compressed parts it reads (§ 9.4): bit 2 (zstd) and bit 4 (LZ4), or bit 4 alone on Android. A test home plays a peer without AES lanes, AES
/// sessions or compression with `SZFRIENDS_TEST_AES_LANES=0`, `SZFRIENDS_TEST_AES_SESSION=0` or
/// `SZFRIENDS_TEST_COMPRESSED_PARTS=0`, and a holder from before piece asks with `SZFRIENDS_TEST_PIECE_ASKS=0`: the helper and the interop peer read them and clear those bits in
/// [`ChannelConfig::capabilities`].
pub fn local_capabilities(fast_transfers: bool) -> u32 {
    if !fast_transfers {
        return 0;
    }
    let mut bits = consts::CAPABILITY_FAST_TRANSFERS
        | consts::CAPABILITY_PIECES
        | consts::CAPABILITY_PROTOCOL_2
        | consts::CAPABILITY_PIECE_ASKS
        | consts::CAPABILITY_ALL_ROUTES
        | consts::CAPABILITY_SHARED_FOLDERS
        | consts::CAPABILITY_GROUPS
        | crate::transfer::compress::capabilities();
    if szfriends_crypto::noise::hardware_aes() {
        bits |= consts::CAPABILITY_AES_LANES | consts::CAPABILITY_AES_SESSION;
    }
    bits
}

pub fn monotonic_now() -> Duration {
    clock::now()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod clock {
    pub fn now() -> std::time::Duration {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
mod clock {
    pub fn now() -> std::time::Duration {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
}

#[cfg(not(unix))]
mod clock {
    use std::sync::OnceLock;
    use std::time::Instant;

    pub fn now() -> std::time::Duration {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed()
    }
}
