//! Session constants (`SZFriendsSession.h`, `SZFriendsSessionLimits.m`). Times are in seconds.

/// The preamble's major version.
pub const SESSION_MAJOR: u8 = 1;
/// The highest session minor this build speaks: 1 added THUMBNAIL, 2 CHAIN (and JOIN, SYNC), 3 AGAIN, 4 fast transfers
/// (HASHES, WANT, PART, HAVE; ADR 0018), used only when both sides also set [`CAPABILITY_FAST_TRANSFERS`].
pub const SESSION_MINOR: u16 = 4;
/// The minor that brought fast transfers.
pub const FAST_TRANSFERS_MINOR: u16 = 4;

/// Handshake capability bits (field 26). A side uses what a bit names only when both set it and the negotiated minor
/// knows it; unknown bits are ignored.
/// Bit 0: this side runs ADR 0018's transfers (blocks, the tree, WANT and HAVE).
pub const CAPABILITY_FAST_TRANSFERS: u32 = 1 << 0;
/// Bit 1: AES-GCM lanes (ADR 0018 § 9.2): this side has hardware AES; lanes of a group whose two sides set it run
/// `Noise_IK_25519_AESGCM_BLAKE2b`.
pub const CAPABILITY_AES_LANES: u32 = 1 << 1;
/// Bit 7: an AES session (ADR 0018 § 9.2 (c)): this side has hardware AES; a fast session whose two sides set it runs
/// AES-256-GCM from the second transport message in each direction (`szfriends_crypto::noise::Transport::
/// aes_from_second_message`). A side that does not set it (a Friends protocol 1 helper, or one without hardware AES)
/// keeps ChaChaPoly throughout.
pub const CAPABILITY_AES_SESSION: u32 = 1 << 7;
/// Bit 2: compressed parts, zstd (ADR 0018 § 9.4): this side reads PARTs with Codec 1.
pub const CAPABILITY_COMPRESSED_PARTS: u32 = 1 << 2;
/// Bit 3: Pieces (field 47) in WANT and HAVE (ADR 0018 § 3). Sent only to a peer that sets it, so helpers built before
/// pieces (minor 4 never shipped without them, but development builds did) keep working with whole blocks.
pub const CAPABILITY_PIECES: u32 = 1 << 3;
/// Bit 4: compressed parts, LZ4 block format (ADR 0018 § 9.4): this side reads PARTs with Codec 2. Phones whose
/// library has no room for zstd set this one alone.
pub const CAPABILITY_LZ4_PARTS: u32 = 1 << 4;
/// Bit 5: the Wi-Fi Direct boost (ADR 0019): this side understands BOOST (frame 32) and may host or join a direct
/// Wi-Fi link for a transfer that would otherwise crawl over Bluetooth. BOOST is sent only to a peer that sets it.
pub const CAPABILITY_DIRECT_WIFI_BOOST: u32 = 1 << 5;
/// Bit 6: direct Wi-Fi allowed here, under the owner's rule (ADR 0022): when this handshake was made, this device was
/// on no Wi-Fi network, or it is a phone that stays online over mobile data. A session or lane on the peer-to-peer
/// Wi-Fi route stays open only when both handshakes set it (a boost's lane is judged by BOOST's Abilities instead).
/// Unlike the bits above it says how the device is now, so each handshake reads it afresh; a peer that never sets it
/// (a Friends protocol 1 helper, ADR 0024) never gets direct Wi-Fi.
pub const CAPABILITY_DIRECT_WIFI_ALLOWED: u32 = 1 << 6;
/// Bit 8: Friends protocol 2 (ADR 0024): this helper knows bits 6 and 7 and BOOST's Abilities bit 4, so a peer can
/// tell that a missing bit 6 or 7 means "not now" or "no hardware AES" rather than "a released app from before them".
/// Set in every handshake with fast transfers. A peer without it speaks Friends protocol 1 (every release up to
/// ShenzhenPDF and Shenzhen Files 26.11.19-1 and Shenzhen 3D 0.2.10). An Android phone that sets it asks for the ATT
/// MTU as it dials Bluetooth (full-size packets), so a Mac that knows it from an earlier session leaves the dial to it
/// (`SZFriendsNearbyService+PhoneDials.m`); to a phone without it, the Mac dials at once.
pub const CAPABILITY_PROTOCOL_2: u32 = 1 << 8;
/// Bit 9: piece asks in pulls (ADR 0018 § 9.6): this helper serves a frame-29 WANT, and a HAVE's Pieces, naming a copy
/// it serves on that session or lane by blocks (Get again, a copy for another of the person's devices): it sends
/// exactly the pieces asked, and drops pieces a HAVE names. A pull asks a holder that sets it for 256 KiB slices; one
/// without it is asked for whole blocks (WANT BLOCKS) as before. Set with fast transfers.
pub const CAPABILITY_PIECE_ASKS: u32 = 1 << 9;
/// Bit 10: Friends protocol 3 (ADR 0028 § 4): this side takes QUIC (ALPN `szf/1`) on the UDP port its DNS-SD entry
/// advertises (`q=`), and on a direct Wi-Fi lane on the same port number as its TCP listener. A peer is dialled over
/// QUIC only after it said so (this bit, or `q=` in its entry); a helper without it (protocol 1 or 2) is dialled over
/// TCP exactly as before, and ignores the bit as unknown.
pub const CAPABILITY_PROTOCOL_3: u32 = 1 << 10;
/// Bit 11: every route at once (the owner's rule): this side keeps every working session with a device open beside the
/// one carrying the conversation, as a member of its lane group, instead of racing it by route rank; when the carrying
/// session ends, the group's first live member by index carries on (`session::lanes`). Only where both set it on a
/// fast session; a helper without it races a second session as before (ADR 0001 § Session race), and this side then
/// races it the same way. Set with fast transfers.
pub const CAPABILITY_ALL_ROUTES: u32 = 1 << 11;
/// Bit 12: shared folders (ADR 0029): this side browses and serves folders a person shares with a friend. SHARE
/// (frame 33) and OFFER's SHARE field go only to a peer that sets it; a helper without it is never asked. Set with fast
/// transfers.
pub const CAPABILITY_SHARED_FOLDERS: u32 = 1 << 12;
/// Optional encrypted group events on a pairwise Friends session.
pub const CAPABILITY_GROUPS: u32 = 1 << 14;
/// Owner-distributed, signed group events require this bit in addition to CAPABILITY_GROUPS.
pub const CAPABILITY_OWNER_GROUPS: u32 = 1 << 16;
/// Bit 13: independent LZ4 content frames inside the authenticated transport.
pub const CAPABILITY_CONTENT_LZ4: u32 = 1 << 13;

/// Every Noise message, handshake or transport, including the 16-byte tag.
pub const NOISE_MESSAGE_MAX: usize = 65_535;
/// The AEAD tag Noise adds to every encrypted payload.
pub const NOISE_TAG_LEN: usize = 16;
/// One frame per transport message: the message limit minus the tag.
pub const FRAME_PLAINTEXT_MAX: usize = NOISE_MESSAGE_MAX - NOISE_TAG_LEN;
/// A responder refuses a longer handshake message on its length prefix, before buffering it (ADR 0001 amendment 8).
pub const RESPONDER_HANDSHAKE_MAX: usize = 1_024;

/// `"SZFriends session"` and its terminating NUL: the prologue's fixed first 18 bytes.
pub const PROLOGUE_LABEL: &[u8; 18] = b"SZFriends session\0";

pub const FRAME_TEXT_MAX: usize = 32_768;
pub const FRAME_PICTURE_MAX: usize = 49_152;
pub const FRAME_THUMBNAIL_MAX: usize = 64_000;
pub const FRAME_CHAIN_MAX: usize = 64_000;
pub const FRAME_JOIN_MAX: usize = 1_000;
pub const FRAME_SYNC_MAX: usize = 64_000;
pub const FRAME_AGAIN_MAX: usize = 64_000;
/// SHARE's JSON body (ADR 0029), and the smaller one an OFFER of a copy carries.
pub const FRAME_SHARE_MAX: usize = 64_000;
pub const OFFER_SHARE_MAX: usize = 4_096;
pub const ATTESTATION_MAX: usize = 512;

/// Data per CHUNK on LAN, peer-to-peer Wi-Fi and the Internet routes.
pub const CHUNK_BYTES_WIFI: usize = 61_440;
/// Data per CHUNK on Bluetooth.
pub const CHUNK_BYTES_BLUETOOTH: usize = 4_096;
/// Bytes sent but not yet covered by PROGRESS.
pub const SEND_WINDOW_WIFI: u64 = 8 * 1024 * 1024;
pub const SEND_WINDOW_BLUETOOTH: u64 = 256 * 1024;

/// Per direction: send REKEY after this many bytes or this long since that direction's last rekey.
pub const REKEY_AFTER_BYTES: u64 = 1 << 30;
pub const REKEY_AFTER_SECONDS: u64 = 900;
/// A session older than this is closed and redialed for a fresh Diffie-Hellman.
pub const SESSION_MAX_AGE_SECONDS: u64 = 86_400;
/// A handshake not live this long after it started closes.
pub const HANDSHAKE_TIMEOUT_SECONDS: u64 = 10;
/// While a transfer runs (ADR 0018 § 7): PING after this long without sending anything, so the peer always hears us.
pub const KEEPALIVE_MILLISECONDS: u64 = 1_000;
/// The same once nothing has moved either way for this long and nothing is owed (an offer waiting for its answer, a
/// file sent whole): a peer watches for silence only while something is owed, and then this side pings every second.
pub const KEEPALIVE_IDLE_MILLISECONDS: u64 = 4_000;
/// While a transfer runs: a session that heard nothing this long is closed locally and redialed (Bluetooth: longer).
pub const SILENCE_MILLISECONDS: u64 = 8_000;
pub const SILENCE_BLUETOOTH_MILLISECONDS: u64 = 12_000;
/// The same on a fast session over the LAN or direct Wi-Fi, where both sides PING every second and parts or HAVEs flow
/// all the time: three silent seconds there mean the route is gone (a phone that left the Wi-Fi), and the transfer
/// moves to the next route (ADR 0027 rule 5) instead of waiting eight.
pub const SILENCE_FAST_MILLISECONDS: u64 = 3_000;
/// Every refusal before the responder's first reply closes exactly this long after the deciding bytes arrived.
pub const REFUSAL_DELAY_MILLISECONDS: u64 = 1_500;
/// How long a responder remembers message 1's ephemeral key against replay.
pub const REPLAY_WINDOW_SECONDS: u64 = 600;

/// Fast transfers (ADR 0018 § 2 and 3): block sizes are 2^shift bytes, shift 20 (1 MiB) to 24 (16 MiB).
pub const BLOCK_SHIFT_MIN: u8 = 20;
pub const BLOCK_SHIFT_MAX: u8 = 24;
/// Blocks in one file at most; a file needing more at 16 MiB (over 1 TiB) goes by CHUNK.
pub const BLOCKS_MAX: u32 = 65_536;
/// One leaf hash.
pub const LEAF_BYTES: usize = 32;
/// A HASHES frame's leaves at most (64,000 bytes).
pub const HASHES_PER_FRAME: usize = 2_000;
/// Range pairs `(first u32be, count u32be)` in one Ranges or Durable field at most (64,000 bytes).
pub const RANGES_PER_FIELD: usize = 8_000;
/// Data in one PART at most, and what a compressed part may expand to.
pub const PART_BYTES_MAX: usize = 61_440;
/// Per transfer: blocks wanted, partly received and not complete at once, and their bytes.
pub const BLOCKS_IN_FLIGHT_MAX: usize = 64;
pub const BYTES_IN_FLIGHT_MAX: u64 = 64 << 20;
/// Pieces (WANT and HAVE's Pieces field) are 2^14 = 16 KiB of the file; piece p covers bytes p × 16,384 up to the
/// next multiple or the end of the file.
pub const PIECE_SHIFT: u8 = 14;
/// PART's Codec values (§ 9.4): 1 is zstd.
pub const CODEC_ZSTD: u8 = 1;
/// PART's Codec 2: the LZ4 block format (no frame), Bluetooth lanes only.
pub const CODEC_LZ4: u8 = 2;

/// BOOST's Step values (ADR 0019 § 2), in the order a boost goes through them.
pub mod boost_step {
    /// The side that saw a transfer crawl over Bluetooth asks for a direct link; Abilities says what it can do.
    pub const PROPOSE: u8 = 1;
    /// This side agrees (its person said Go faster, or nothing needed asking); Abilities says what it can do.
    pub const READY: u8 = 2;
    /// The host's link is up: Network, Passphrase, Address and Port for the joining side, inside the session only.
    pub const HOST: u8 = 3;
    /// The boost is over (Reason says why); the host takes its link down and each side rejoins its own Wi-Fi.
    pub const END: u8 = 4;
    /// Not this time (Reason says why); never proposed again for this transfer.
    pub const DECLINE: u8 = 5;
}
/// BOOST's Abilities bits.
pub mod boost_ability {
    /// This device can host a direct Wi-Fi link others join (an Android group owner).
    pub const HOST: u8 = 1 << 0;
    /// This device can join a direct Wi-Fi link by its name and passphrase.
    pub const JOIN: u8 = 1 << 1;
    /// Hosting leaves this device on its own Wi-Fi network (station and group at once).
    pub const HOST_KEEPS_WIFI: u8 = 1 << 2;
    /// Joining leaves this device on its own Wi-Fi network (a Wi-Fi Direct client beside the station).
    pub const JOIN_KEEPS_WIFI: u8 = 1 << 3;
    /// Direct Wi-Fi allowed on this device now, under the owner's rule (ADR 0022): on no Wi-Fi network, or a phone
    /// that stays online over mobile data. A boost goes ahead only when both sides set it; a side that does not (a
    /// Friends protocol 1 helper, ADR 0024, or a device the rule does not allow now) is declined as unsupported.
    pub const DIRECT_WIFI_ALLOWED: u8 = 1 << 4;
}
/// BOOST's Reason values for END and DECLINE (logs, and whether to ask again).
pub mod boost_reason {
    pub const DONE: u8 = 0;
    /// The person said Not now: never again for this transfer.
    pub const NOT_NOW: u8 = 1;
    /// No pairing of roles works between these two devices.
    pub const UNSUPPORTED: u8 = 2;
    /// Hosting or joining failed, or the lane never came up.
    pub const FAILED: u8 = 3;
    /// The direct lane measured no faster than Bluetooth.
    pub const SLOWER: u8 = 4;
    /// The transfer ended (finished, cancelled or failed).
    pub const TRANSFER_ENDED: u8 = 5;
    /// The app is quitting.
    pub const QUITTING: u8 = 6;
}
/// A direct Wi-Fi network's name: 1 to 32 bytes (802.11); a WPA2 passphrase: 8 to 63 characters.
pub const BOOST_NETWORK_MAX: usize = 32;
pub const BOOST_PASSPHRASE_MIN: usize = 8;
pub const BOOST_PASSPHRASE_MAX: usize = 63;

/// Ephemeral direct audio on authenticated sessions.
pub const CAPABILITY_DIRECT_CALLS: u32 = 1 << 15;
/// Accept longer Opus packets on a constrained direct session.
pub const CAPABILITY_ADAPTIVE_AUDIO: u32 = 1 << 18;
/// Direct authenticated conference legs, in addition to CAPABILITY_DIRECT_CALLS.
pub const CAPABILITY_GROUP_CALLS: u32 = 1 << 19;
/// Symmetric conference publishing and direct continuation between accepted participants.
pub const CAPABILITY_GROUP_MEDIA: u32 = 1 << 20;
/// Short-lived forwarding of sealed items over preauthenticated nearby links.
pub const CAPABILITY_RADIO_RELAY: u32 = 1 << 21;
/// Reactions to a message, its edits and taking it back (MESSAGE's CHANGE field). A helper without the bit would show
/// one as a message, so none is ever sent to it.
pub const CAPABILITY_CHANGES: u32 = 1 << 22;
/// The same in groups: the group events "change" and "changes".
pub const CAPABILITY_GROUP_CHANGES: u32 = 1 << 23;
/// Knows CLOSE's Resting: a phone app in the background lets an idle session go, and neither side dials without
/// something to send.
pub const CAPABILITY_RESTS: u32 = 1 << 24;
/// Takes a call's invitation, control and media on an iroh connection, whichever path it runs on, and media in its
/// datagrams. Older peers ignore an invitation there and need a data channel or a LAN link.
pub const CAPABILITY_CALLS_ANYWHERE: u32 = 1 << 25;
/// Gives friends in a group its files, by the ID every member can work out (AGAIN's WANT BLOCKS), and asks them so.
/// A helper without the bit has no such file and would only say so.
pub const CAPABILITY_GROUP_FILES: u32 = 1 << 26;
/// Keeps a running call while there is no way to the other device, and knows RESUME. Older peers end it after 7 s.
pub const CAPABILITY_CALLS_RESUME: u32 = 1 << 27;
/// Online, a direct iroh connection takes the place of a data channel, calls included. An older peer that takes calls
/// keeps the data channel and closes the other, so both have to know.
pub const CAPABILITY_IROH_FIRST: u32 = 1 << 29;
