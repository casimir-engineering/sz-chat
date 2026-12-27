//! What a channel learned and agreed: its role and pattern, the peer's identity, certificate, attestation and token,
//! the handshake hash, and the capabilities both sides have (channel.rs).

use super::*;

impl SecureChannel {
    pub fn is_initiator(&self) -> bool {
        matches!(self.role, Role::Initiator { .. })
    }

    pub fn pattern(&self) -> Pattern {
        self.pattern
    }

    pub fn is_established(&self) -> bool {
        self.state == State::Established
    }

    pub fn is_closed(&self) -> bool {
        self.state == State::Closed
    }

    /// The route the initiator declared (the session race and the chunk sizes use it).
    pub fn initiator_route(&self) -> RouteMethod {
        self.initiator_route
    }

    /// An online session whose connection moved between the relay and a direct Internet path (iroh moves it by
    /// itself, on both sides): its route follows, so the race and the planner weigh where its data goes now. Other
    /// routes never change here. Whether it changed.
    pub fn follow_online_path(&mut self, direct: bool) -> bool {
        let to = if direct { RouteMethod::Internet } else { RouteMethod::Relay };
        let online = matches!(self.initiator_route, RouteMethod::Internet | RouteMethod::Relay);
        let moved = online && self.initiator_route != to;
        if moved {
            self.initiator_route = to;
        }
        moved
    }

    /// A session dialed over the LAN whose connection runs on a path off the LAN (an iroh dial reaches the peer's
    /// public address when a VPN takes the LAN into its tunnel): it is an Internet session from then on, and
    /// [`Self::follow_online_path`] moves it with its path after that. Nothing moves a session onto the LAN: the LAN
    /// is a route a dial takes. Whether it changed.
    pub fn leave_lan_for_internet(&mut self) -> bool {
        let moved = self.initiator_route == RouteMethod::Lan;
        if moved {
            self.initiator_route = RouteMethod::Internet;
        }
        moved
    }

    /// Ed25519 identity key from the peer's certificate; `None` for NN.
    pub fn remote_identity(&self) -> Option<&[u8; 32]> {
        self.remote_identity.as_ref()
    }

    /// The verified 96-byte certificate the peer presented; `None` for NN.
    pub fn remote_certificate(&self) -> Option<&[u8]> {
        self.remote_certificate.as_deref()
    }

    /// The peer's attestation, unverified.
    pub fn remote_attestation(&self) -> Option<&[u8]> {
        self.remote_attestation.as_deref()
    }

    pub fn remote_static(&self) -> Option<&[u8; 32]> {
        self.remote_static.as_ref()
    }

    /// Responder: the token an IK callback presented.
    pub fn presented_token(&self) -> Option<&[u8]> {
        self.presented_token.as_deref()
    }

    /// Responder: the lane token IK message 1 presented (ADR 0018 § 6). The driver admits the lane into the group it
    /// names once the session is live, or closes it with CLOSE `LaneRefused`; a lane never enters the session race.
    pub fn presented_lane(&self) -> Option<&[u8; 16]> {
        self.presented_lane.as_ref()
    }

    pub fn handshake_hash(&self) -> Option<&[u8; 64]> {
        self.handshake_hash.as_ref()
    }

    pub fn negotiated_minor(&self) -> u16 {
        self.negotiated_minor
    }

    /// The capability bits the peer's handshake set.
    pub fn remote_capabilities(&self) -> u32 {
        self.remote_capabilities
    }

    /// The session's Noise cipher: AES-256-GCM only on an AES lane (ADR 0018 § 9.2).
    pub fn cipher(&self) -> NoiseCipher {
        self.cipher
    }

    /// A fast session where both sides also set `bit`.
    pub(super) fn fast_with(&self, bit: u32) -> bool {
        self.fast_transfers() && self.config.capabilities & bit != 0 && self.remote_capabilities & bit != 0
    }

    /// ADR 0018 § 9.2: this group's lanes run AES-256-GCM (both sides have hardware AES and set bit 1).
    pub fn aes_lanes(&self) -> bool {
        self.fast_with(szfriends_wire::consts::CAPABILITY_AES_LANES)
    }

    /// ADR 0018 § 9.2 (c): this session's transport runs AES-256-GCM from its second message in each direction (both
    /// sides have hardware AES and set bit 7 on a fast session; a session that is AES-GCM from its handshake, a lane,
    /// has nothing to switch).
    pub fn aes_session(&self) -> bool {
        // FRIENDS-PROTOCOL-1: remove after 2027-06-30. A Friends protocol 1 peer never sets bit 7: ChaChaPoly
        // throughout (a protocol 2 device without hardware AES keeps this case).
        self.cipher == NoiseCipher::ChaChaPoly && self.fast_with(szfriends_wire::consts::CAPABILITY_AES_SESSION)
    }

    /// ADR 0018 § 9.4: the codec this session's compressed PARTs use, zstd when both sides read it (bit 2), else LZ4
    /// (bit 4). Only Bluetooth and relay lanes send them compressed.
    pub fn part_codec(&self) -> Option<u8> {
        // A new peer gets one LZ4 pass over the frame, never two codecs.
        if self.content_lz4() {
            return None;
        }
        if !self.fast_transfers() {
            return None;
        }
        crate::transfer::compress::codec_for(self.config.capabilities & self.remote_capabilities)
    }

    /// Whether a PART compressed with `codec` may arrive on this session: both sides set its bit.
    pub fn reads_codec(&self, codec: u8) -> bool {
        let bit = crate::transfer::compress::codec_bit(codec);
        bit != 0 && self.fast_with(bit)
    }

    /// ADR 0018 § 1: this session runs fast transfers when its negotiated minor is 4 or more and both sides set bit 0.
    /// Otherwise nothing of them is sent, and nothing of them is accepted.
    pub fn fast_transfers(&self) -> bool {
        let bit = szfriends_wire::consts::CAPABILITY_FAST_TRANSFERS;
        self.negotiated_minor >= szfriends_wire::consts::FAST_TRANSFERS_MINOR
            && self.config.capabilities & bit != 0
            && self.remote_capabilities & bit != 0
    }

    /// ADR 0018 § 3: Pieces in WANT and HAVE go to this peer (both set capability bit 3 on a fast session).
    pub fn pieces(&self) -> bool {
        let bit = szfriends_wire::consts::CAPABILITY_PIECES;
        self.fast_transfers() && self.config.capabilities & bit != 0 && self.remote_capabilities & bit != 0
    }

    /// ADR 0018 § 9.6: a pull may ask this holder for pieces of a copy (both set capability bit 9 on a fast session).
    pub fn piece_asks(&self) -> bool {
        self.fast_with(szfriends_wire::consts::CAPABILITY_PIECE_ASKS)
    }

    /// Every route at once (capability bit 11 on both sides of a fast session): a second session with the same device
    /// joins the first's group as a member instead of racing it.
    pub fn all_routes(&self) -> bool {
        self.fast_with(szfriends_wire::consts::CAPABILITY_ALL_ROUTES)
    }

    /// Both peers support group events in encrypted MESSAGE frames.
    pub fn groups(&self) -> bool {
        let bit = szfriends_wire::consts::CAPABILITY_GROUPS;
        self.pattern == Pattern::IK && self.config.capabilities & self.remote_capabilities & bit != 0
    }

    /// A v1 group ACK cannot stand for validation of a signed, creator-distributed post.
    pub fn owner_groups(&self) -> bool {
        self.groups() && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_OWNER_GROUPS != 0
    }

    /// A MESSAGE that changes an earlier one may go to this peer.
    pub fn changes(&self) -> bool {
        self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_CHANGES != 0
    }

    /// The same in groups.
    pub fn group_changes(&self) -> bool {
        self.groups()
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_GROUP_CHANGES != 0
    }

    /// Both know what a session closed for a rest means.
    pub fn rests(&self) -> bool {
        self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_RESTS != 0
    }

    /// ADR 0029: SHARE may go to this peer and come from it (both set capability bit 12 on a fast session).
    pub fn shared_folders(&self) -> bool {
        self.fast_with(szfriends_wire::consts::CAPABILITY_SHARED_FOLDERS)
    }

    /// Only preauthenticated peers can negotiate ephemeral calls.
    pub fn direct_calls(&self) -> bool {
        self.pattern == Pattern::IK && self.negotiated_minor() >= 4
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_DIRECT_CALLS != 0
    }

    /// Both take calls on an iroh connection. Said whether an app that takes calls runs yet or not (which decides
    /// `direct_calls`): the session may be older than the app's start.
    pub fn calls_anywhere(&self) -> bool {
        self.pattern == Pattern::IK
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_CALLS_ANYWHERE != 0
    }

    /// Both keep a running call through a short loss of network.
    pub fn calls_resume(&self) -> bool {
        self.calls_anywhere()
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_CALLS_RESUME != 0
    }

    /// Both let a direct iroh connection take the place of a data channel, also under a call.
    pub fn iroh_first(&self) -> bool {
        self.calls_resume()
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_IROH_FIRST != 0
    }

    /// Files of groups both are in may be asked of this friend and given to them.
    pub fn group_files(&self) -> bool {
        self.pattern == Pattern::IK && self.fast_with(szfriends_wire::consts::CAPABILITY_GROUP_FILES)
    }

    /// Forwarding is never available on anonymous or introductory links.
    pub fn radio_relay(&self) -> bool {
        self.pattern == Pattern::IK && self.negotiated_minor() >= 4
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_RADIO_RELAY != 0
    }

    pub fn adaptive_audio(&self) -> bool {
        self.calls_anywhere() || self.direct_calls()
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_ADAPTIVE_AUDIO != 0
    }

    pub fn group_calls(&self) -> bool {
        self.direct_calls()
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_GROUP_CALLS != 0
    }

    pub fn group_media(&self) -> bool {
        self.group_calls()
            && self.config.capabilities & self.remote_capabilities & szfriends_wire::consts::CAPABILITY_GROUP_MEDIA != 0
    }

    /// Bytes handed to the writer plus a bounded prefix of waiting control frames.
    pub fn control_backlog(&self) -> usize {
        self.in_flight + self.control_queue.iter().take(8).map(Vec::len).sum::<usize>()
    }

    /// ADR 0019: BOOST may go to this peer and come from it (both set capability bit 5 on a fast session).
    pub fn direct_wifi_boost(&self) -> bool {
        self.fast_with(szfriends_wire::consts::CAPABILITY_DIRECT_WIFI_BOOST)
    }

    /// The owner's rule (ADR 0022): both handshakes said direct Wi-Fi is allowed on their device (capability bit 6),
    /// so this session or lane may run on the peer-to-peer Wi-Fi route. Any minor: it is about the route, not frames.
    pub fn direct_wifi_allowed(&self) -> bool {
        // FRIENDS-PROTOCOL-1: remove after 2027-06-30. A Friends protocol 1 peer never sets bit 6, so it never gets
        // direct Wi-Fi.
        let bit = szfriends_wire::consts::CAPABILITY_DIRECT_WIFI_ALLOWED;
        self.config.capabilities & bit != 0 && self.remote_capabilities & bit != 0
    }

    pub fn rekeys(&self) -> (u64, u64) {
        (self.rekeys_sent, self.rekeys_received)
    }
}
