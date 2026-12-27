# Direct camera and screen video

Video is optional within an accepted Friends call. Each conference leg has its own direct connection and congestion feedback. The same foreground client owns both the call and its media. The helper only accepts an authenticated call session. Between two devices that both declare `CAPABILITY_CALLS_ANYWHERE` that is any connection, iroh’s relay included (ADR 0028, Calls), and the relay sees only encrypted packets; with an older device it is a direct one, and a lost direct path closes that peer’s link. Neither stream video nor UDP video enters a mailbox, ordinary message, history, notification, log or group history. The helper has no capture API. The client controls camera and screen permissions, begins capture only after an explicit user action, and releases capture resources when stopped or disconnected.

## Poll contract

For a direct call, an incoming invitation stays answerable for up to 30 seconds while the client wakes or requests permission. Cancellation, client disconnection, loss of trust or a broken route still end it. An answer always requires the matching call ID. Each peer has eight seconds from local media initialization to open its audio devices. After that, a gap over three seconds between local polls ends the call. Peer heartbeat checks continue throughout.

Use the existing `calls.direct` client capability and `call_poll` intent with the active `call_id`. A poll may contain audio, video, both, or neither. Continue polling about every 20 ms while active, including when muted. The media transport sends voice before video. The local JSON framing limit is 8 MiB.

| Field | Request | Response |
| --- | --- | --- |
| `video_ready` | Send true on active polls with supported codecs. Explicit false withdraws support. | True when at least one direction is compatible and the peer reported within three seconds. From library 97 on a call between two people keeps it through up to 35 seconds without a word. |
| `video_refused` | Read only | True only when the peer said that it takes no pictures, or none of its decoders fits our encoders. False or absent means not known, or fine, and it is false while the line is gone. A group's host sees true only when at least one guest is there and every active one said so. End a camera only after ten seconds of true; without a codec otherwise, pause and go on with a key frame when it is back. |
| `video_max_bytes` | The largest frame this app takes, 524288. Absent means 131072. | The largest frame that may be sent now: 44800 on a stream, 131072 on UDP, 524288 on UDP when both apps take it. It changes during a call. Absent for a group's host. |
| `video_encoders`, `video_decoders` | Arrays of working codecs (`av1`, `hevc`, `avc`). An empty array disables that direction. | Request only |
| `video_send_codec`, `video_receive_codec` | Read only | Selected local encoder and decoder. Each is empty until that direction is available. |
| `video` | Optional, one compressed access unit in standard padded base64 | One reassembled access unit if available, otherwise absent |
| `video_codec` | Required with video from upgraded clients, must match `video_send_codec` | Codec of this frame |
| `video_width`, `video_height` | Required integer dimensions in pixels before display rotation, excluding encoder padding | Dimensions of this frame |
| `video_key` | Required boolean for a self-contained key frame | True for a self-contained key frame |
| `video_kind` | `camera` or `screen` with each frame. Send `off` once without video to stop. Omit between frames | The remote source, `camera`, `screen` or `off` |
| `video_rotation` | Optional clockwise display degrees 0, 90, 180 or 270. Defaults to 0 | Rotation of the remote picture |
| `video_kbps` | Read only | Local encoder target in decimal kilobits/s, including during a pause |
| `video_paused` | Read only | Stop sending video until this clears. Keep polling, sending audio and advertising codecs. |
| `video_probing` | Read only | Send low-rate video starting with a fresh key frame. False during a pause. |
| `audio_frame_ms` | Read only | Outgoing Opus packet duration of 20, 40 or 60 ms on a direct leg. PCM remains 20 ms. |
| `video_request_idr` | Set true on remote decoder loss to request a new keyframe | When true, force the next local access unit to be a key frame if already capturing |

Advertise only codecs that work on this device. Prefer hardware codecs. Android can use bounded software H.264 when it has no suitable hardware codec in that direction. The helper chooses the first common codec in the order AV1, H.265/HEVC, H.264/AVC for each sender’s encoder set and the other side’s decoder set. An Android phone can send AV1 to a phone that sends HEVC back. Sending controls require a nonempty `video_send_codec`. A key frame request never implies consent to start capture. Audio is independent of codec selection.

If an encoder or decoder fails, remove it from the corresponding array and keep polling with the reduced set. Stop submitting output from the old encoder. A change of codec clears pending pictures in that direction and requires a new key frame. Discard stale callbacks from old decoder instances. A poll without either array from a legacy client implies only AVC. Once an upgraded client advertises its capabilities, a sparse poll leaves them unchanged until an explicit update or withdrawal.

### Compressed pictures

Each frame must have a width and height of at least two pixels, a long edge up to 1,920 and a short edge up to 1,080. Metadata must agree with the sequence header after cropping. Use a single low-delay 8-bit layer. Scale frame rate and resolution with the target bitrate, up to 30 frames per second on a healthy UDP link. Keep key frames below 40 KiB on the fallback stream, which drops frames over 44,800 bytes. The overall ceiling is 131,072 bytes per frame before base64 encoding, or what `video_max_bytes` says. Follow the returned bitrate and reduce resolution when needed.

* AVC uses baseline H.264 Annex B with three- or four-byte start codes. Each IDR includes SPS and PPS in order before the slices.
* HEVC uses Main profile Annex B. Each IDR includes VPS, SPS and PPS before type 19 or 20 slices.
* AV1 uses Main profile low-overhead OBUs with explicit lengths. Include the sequence header in each key frame before the frame OBU, or before a frame header followed by tile groups. Use visible pictures without `show_existing_frame` or reduced still-picture headers.

The core checks framing, codec, dimensions and the key flag before forwarding a picture. Dependent frames require a prior accepted key and matching dimensions. The platform decoder still validates the compressed bitstream. A malformed video submission never interrupts Opus.

Render only when the response includes an active source. If the field `video` is absent, the last displayed picture can remain until `video_kind` becomes `off`. Hide it immediately on stop, call termination, loss of call visibility or disconnection. A remote source times out after 4.2 seconds without a complete picture to accommodate a short pause. Recheck the source and the viewing policy after timeout or a source change. A static screen share should send periodic refresh frames while the person is still sharing.

## Transport and limits

The Noise IK call control stream runs on the call’s connection. On an iroh connection the packets described below as UDP go in its datagrams. All capability fields, feedback, frame headers and media bytes are encrypted. The helper receives capability reports only on this authenticated, ordered stream. It sends no pictures without a recent report.

* STEP 10 carries five bytes for version 2. The first byte is 2, followed by percentage loss from 0 to 100 or 255 for no sample, a key frame request of 0 or 1, an encoder mask and a decoder mask. Mask bits 0, 1 and 2 indicate AVC, HEVC and AV1 respectively. All other bits are reserved and must be zero. A capability change prompts an immediate report.
* STEP 8 retains version 1 reports with three bytes for version 1, loss and key frame request. A single zero byte withdraws video. Upgraded peers start with STEP 10 and only use the legacy format once a valid STEP 8 version 1 report arrives. Older voice-only peers ignore unknown steps. A missing report does not imply AVC support.
* STEP 9 carries an eight-byte big-endian sequence barrier when a source stops or changes. Delayed UDP packets through that sequence cannot restore a stopped source.
* STEP 11 carries version 2 fragments over the direct stream. STEP 7 carries version 1 fragments.
* STEP 31 with payload byte 1 advertises short version 2 fragments on a Bluetooth stream. After receiving this capability the sender can use 224-byte payloads through 48 kbps, setting the high bit of the fragment index. The other 15 bits carry the index. All fragments of one picture use the same stride. UDP, legacy streams and receivers without this negotiation reject the marker.

The authenticated UDP fast path uses the same per-call directional ChaCha20-Poly1305 keys, shared packet counter and replay window as audio. The peer address comes from the selected direct connection. Encrypted UDP packet types 5 and 4 carry version 2 and version 1 video respectively. A fresh authenticated round trip is required before sending on UDP. Direct stream fallback remains available without UDP. The receiver never combines fragments from different paths, codecs, dimensions or versions.

The common 16-byte fragment header carries picture sequence (u64), total bytes (u32), zero-based index (u16), source (u8, 1 camera or 2 screen) and display rotation in quarter turns (u8). Version 2 adds five bytes before the picture data. The first holds exactly one codec bit in its low seven bits and the key flag in bit 7. Width and height are each u16. All multibyte numbers are big-endian. Full fragments carry 1,100 bytes on UDP or 560 on a stream unless short fragments are used. A version 2 authenticated datagram is at most 1,146 bytes. Bursts are bounded at 12 UDP datagrams per poll below 1,600 kbps, 16 at higher rates and eight fragments on the direct stream. A recovery probe sends at most two UDP datagrams or four stream fragments per poll. A queued stream control frame interrupts further video sending.

The sender can retain four successors totaling at most 128 KiB behind one in-progress picture. This allows a large key frame to span several polls. The receiver keeps one partial picture and a bounded queue of completed pictures. Fragments may arrive out of order within a picture. A newer picture replaces an incomplete one. Conflicts, loss, backlog, dependency gaps and expiry at 300 ms trigger a request for a fresh key frame. For assembly only, small IP pictures of up to 3,300 bytes have 600 ms and Bluetooth pictures have 1,200 ms. Completed pictures still expire after 300 ms. There is no retransmission queue.

### Between two devices from library 97 on

In a call between two people, not over Bluetooth, both sides exchange UDP packet type 7 about every 40 ms: the highest packet counter seen, how many packets and bytes came, the queue on the line in milliseconds, the last picture sent in full, whether a key frame is needed, whether the app takes 512 KiB, and up to 90 missing fragments. Older versions ignore it, and pictures go to them as described above. Once it is answered, pictures go as packet type 8: the send time (u32, ms) and the picture's age (u16, ms) before the common fragment header.

The sender keeps the pictures of the last 1.5 seconds, 3 MiB at most, and sends missing fragments again within its pace. The receiver assembles up to 48 pictures at once and hands them on in order. It gives a picture up after 400 ms and two round trips, 1.2 seconds at most, and only then asks for a key frame. It holds pictures by up to 120 ms so that they come evenly.

The target starts at 2,400 kbps on a home network and 800 elsewhere, and goes up to 8,000. It doubles within a second while nothing waits in the line, until the line was full once, and then rises slowly. No picture goes out while more than 16 KiB wait in QUIC's own buffer, so sound never waits behind them. A queue over 60 ms in two reports cuts it to 85% of what arrives; loss counts only above 10%. At 48 kbps with a full line pictures rest for 2 to 8 seconds, for the sound. While a call runs, a near path's QUIC congestion window stays at 64 KiB or more, because CUBIC would take the packets Wi-Fi loses for a full line.

From library 99 on the sender also measures the line: packet type 9 is filler sent in a short burst, and type 10 its answer, eight bytes after the type: number, bytes, milliseconds and how many fillers came. Older versions skip both.

## Congestion and recovery

The video ladder in decimal kbps is 32, 48, 96, 160, 256, 360, 480, 720, 1,000, 1,600, 2,400 and 3,200. Direct IP publishers start at 96, with a 480 ceiling on stream fallback. The conference mixer starts at 480 for its combined gallery budget and retains that initial budget on a codec reset. The sender paces individual IP fragments through the 160 kbps tier. Switching from UDP to a stream preserves a voice pause and caps the initial stream budget at the smaller of the measured rate and 96 kbps. At 32 and 48 kbps, IP pictures fit two or three datagrams (2,200 or 3,300 bytes). The encoder targets 24 or 36 kbps and the sender spaces the fragments. Bluetooth starts at 12 kbps and can rise through 24, 48, 96, 160 and 256 kbps. The corresponding `video_frame_bytes` caps are 2,240, 3,360, 5,040, 7,840, 11,200 and 15,680 bytes. Bluetooth camera senders aim for a 240-pixel short edge starting at 24 kbps when codec and link budgets permit. The 24 kbps camera tier targets 16 kbps of coded media at two frames per second. Voice takes priority over every video tier.

The receiver reports video independently of audio every 800 ms, or up to every 250 ms during recovery. Three clean delivery reports separated by at least 550 ms increase the target by one step. Bluetooth requires eight clean reports for upgrades from 48 kbps and above. With both cameras active, each direction stays at or below 48 kbps and moving up from 24 kbps also requires eight reports. A slow fragment write can cap the target at 12 or 24 kbps for six seconds. Loss of 3% costs one step and 15% costs two. On IP, delivery pressure holds upgrades above the reduced target for four seconds. Repeated failed probes extend the wait to seven, nine or eleven seconds. A local encoder overshoot alone does not extend this wait. A no-sample report cannot increase the target. Sent video without a delivery sample for 1.8 seconds counts as severe congestion even if the connection still carries heartbeats.

Sustained loss at the floor or voice pressure on a constrained stream pauses outbound video. Continue polling with audio and codec arrays. Retain only the existing user-authorized source and send `video_kind=off` immediately on explicit stop. The first IP pause schedules a probe after 1.6 seconds. Failed probes double this delay up to 12.8 seconds. Two clean voice reports 550 to 1,800 ms apart may shorten the wait. Bluetooth uses delays of 650, 900, 1,250 and 1,800 ms. A fresh peer report and relief from voice congestion allow a probe with a new key frame at 12 kbps over Bluetooth or 32 kbps over IP. Limit each probe access unit to the corresponding transport cap, 2,240 bytes on Bluetooth or 2,200 bytes on IP. Two clean windows finish the probe before normal growth resumes. A stop, disconnection or revoked permission cancels recovery. The sender also enforces pauses for older clients that ignore these fields.

## Direct audio and Bluetooth

On mutually authenticated direct call sessions, handshake bit 18 enables adaptive audio. The existing AUDIO step carries a big-endian 32-bit sequence number, a big-endian 32-bit relative monotonic send time in milliseconds and one Opus packet. The receiver uses changes in transit delay to detect growing platform queues. The relative time is only a congestion signal. Legacy peers retain their 64-bit sequence and fixed 20 ms Opus packet format. Bit 19 separately indicates direct conference support when both clients advertise `calls.direct` and `calls.group`.

The application always submits 960 signed little-endian PCM16 samples per tick at 48 kHz mono. A receive poll can return up to three such ticks. Adaptive IP audio tolerates up to 40 ms of reordering. Android keeps up to four recent capture blocks, discards stale blocks and briefly polls faster to catch up. Android requests 40 ms of initial playback buffering, increasing to at most 100 ms after underruns and decreasing again on stable links. It discards stale speech when local queue age plus already buffered playback exceeds 160 ms. While a low-rate IP picture recovers, an audio stream already running below its normal quality can upgrade up to 10 kbps at the 32 and 48 kbps video tiers, or up to 20 kbps at 96. Healthy speech retains its current rate. At 6 or 8 kbps the sender groups three ticks per packet, at 10 kbps two, and at 12, 20, 32 or 56 kbps one. Bluetooth starts at 6 kbps with 60 ms packets. The low tier uses 45 bytes of Opus per packet. A 12-second encrypted stream test measured 15,126 bits/s per direction including Friends framing, Noise, heartbeat and the fastest video status reports. This excludes setup, unrelated transfers, radio or IP headers and any additional video payload.

The `bluetooth` route and transport require an L2CAP platform stream from the local Bluetooth adapter, a matching authenticated session route and a trusted contact. No UDP path is offered on Bluetooth. Android requires Android 10 or later for LE L2CAP. Actual throughput depends on platform permissions, radio hardware and link conditions. The test transport provides no evidence about physical Bluetooth range or performance.

## Group calls

Clients advertise `groups`, `calls.direct` and `calls.group`. The creator starts with `call_start` and `group_id` for an active group. A dedicated host call ID and independent random per-guest call IDs bind every control message. The roster comes from joined members across all pages. Invitations expire after 30 seconds. The host looks for direct connections for up to 12 seconds. Offline invitations never enter the mailbox.

STEP 12 contains the 32-byte lowercase hexadecimal group ID. A guest must have joined locally, verify the creator against the authenticated identity and explicitly accept the group call. Both sides require handshake bit 19. STEP 13 carries an unsigned four-byte big-endian active participant count including the host. The response contains `conference`, `host`, `host_name`, `participants` and the group ID in both `group_id` and `conversation_id`. The host reports `mixed` for route and transport. Guests report their own connection. Each voice link has its own control, validation and codec state.

The host sums 20 ms PCM blocks, subtracts each recipient’s contribution before clipping, adds the host microphone when unmuted and encodes one Opus stream per recipient. No guest needs a direct route to another guest. The host can hear everyone and is responsible for the mix. Guests leave independently. Legacy legs end on host departure. Compatible participants can continue on a new set of direct links.

### Conference video

Clients also advertise `calls.group.media` for simultaneous publication. Both ends of a direct leg must negotiate handshake bit 20. On legacy legs only the host publishes. On upgraded legs each participant may share a camera or screen independently and receive a primary feed plus up to three additional feeds when the mixer supports gallery mode. Each participant must choose to publish. A visible, answered call displays a sole shared screen by default. This does not grant access to cameras or subscribe to gallery tiles. The host receives and validates complete compressed pictures, then repacketizes and encrypts them separately for each selected viewer. The host can access the media. A viewer sees compatible streams only. Each link has separate pacing, feedback and pause state. A single encoding per publisher means slower viewers can lose video and continue on audio.

During `call_poll`, `video_sources` lists compatible remote sources with `id`, `name` and `kind`. Send `video_focus` with an opaque source ID to select one, or an empty string to keep the current source automatically while available. The response identifies the current feed in `video_source` and `video_source_name`. Discard decoded images and decoder state on any change of source, label or kind. Single-feed consent ends on these changes. Group viewing consent covers new sources in the same call and ends on hide, loss of all publishers or handoff. Request a key frame after accepting the new feed. A source ID is a room-specific token. A label is self-reported and grants no permissions.

The following controls travel on the authenticated call stream only. Integer fields are big endian.

| Step | Direction | Payload |
| --- | --- | --- |
| 14 | Host to viewer | u32 revision, u16 zero-based page index, u16 page count, then up to 45 entries with a 12-byte token and a one-byte kind. A complete revision replaces the previous list. |
| 15 | Viewer to host | One 12-byte source token, or all zeros for automatic selection. |
| 16 | Host to viewer | u32 generation, 12-byte token and one-byte kind. Thirteen zero bytes after the generation end the feed. |
| 17 | Guest to host | Optional local public profile name of at most 40 UTF-8 bytes. |
| 18 | Host to viewer | A 12-byte token followed by the sanitized name, before the catalog first lists this source. |

The host assigns each publisher a room-specific token and appends a participant number to its displayed name. Unnamed sources use “Participant N”. The helper never uses private address book labels. A new selection resets queued pictures, requests a key frame and advances the high 32 bits of the picture sequence. Fragments from an older generation cannot be displayed under a new source or restore a stopped stream.


### Gallery and presenter selection

In a poll response, `video_gallery: true` indicates support. A guest only sees this flag after the mixer replies to a subscription. Legacy mixers retain single-feed selection. In a poll request, `video_gallery: true` requires explicit group viewing consent. New pictures arrive in `video_tiles` using the primary picture fields plus the publisher ID and public name. Each extra stream needs a separate decoder and a validated catalog entry. Absent pictures do not remove a source. Expire old frames and cancel pending decoder callbacks on removal, hiding and reconnection.

Clients without an explicit gallery subscription can show one presentation while the call is visible. Check the selected source kind before displaying a frame. Leave cameras closed when sharing ends. Respect Hide for this call until the viewer chooses to watch again. Never start local capture in response to a remote source.

An explicit `video_focus` ID wins over automatic selection. Otherwise Automatic selects a single shared screen if exactly one is available. With zero or multiple screens the viewer gets a grid. An empty focus with `video_grid: true` forces the grid regardless of screen count. Selecting one presenter stops the viewer’s additional subscriptions. The mixer recalculates the requested publisher bitrate from viewer demand and available capacity. A publisher encodes once, so a viewer with a weak connection may lose individual pictures. The helper drops extra streams first under voice pressure. Actual resolution and bitrate depend on network feedback and codec support.

| Step | Direction | Payload |
| --- | --- | --- |
| 19 | Mixer to viewer | u32 subscription serial, 12-byte publisher ID and v2 picture fragment. Sent on the authenticated stream or as encrypted UDP type 6. |
| 28 | Viewer to mixer | Mode byte (0 off, 1 automatic, 2 grid, high three bits for tile key requests), u32 subscription serial, u32 primary generation, then up to three 12-byte IDs with one-byte kinds. |
| 29 | Mixer to participant | u16 publisher budget in kbit/s. Zero removes the additional limit. This also acknowledges gallery support. |

Steps 28 and 29 use the authenticated control stream. A layout change advances the subscription serial. The receiver validates the serial, primary generation, source identity, kind and codec before assembling an extra picture. Each sender and receiver maintains separate, bounded per-source state. Extra pictures are subject to the same direct-only transport restrictions as primary pictures.

### Continuing a group call

When bit 20 is negotiated, the current mixer introduces a backup mixer to the other accepted participants. It prefers a listening LAN peer while there are no established pairs. This requires one standby connection per other guest. These links carry control traffic while the old mixer is active. The mixer is a trusted participant who can access the media. The group creator and text distribution rules are unchanged.

An existing authenticated Friends connection can carry the standby link, including a direct Bluetooth session between friends. For other group members on the same LAN, an ephemeral Friends identity and a call-only Noise IK connection can be used. The receiving participant checks the address against the current LAN peer’s private IPv4 /24 or IPv6 /64. The mixer supplies the observed LAN address. A guest supplies only its listening port. These sockets do not accept contact requests, messages, new calls or file transfers. Direct connectivity can still fail, for example on isolated Wi-Fi networks.

| Step | Purpose | Payload |
| --- | --- | --- |
| 20 | Register on an accepted leg | 32-byte ephemeral identity public key, 32-byte static public key for this session, 16-byte group-specific contact tag, u16 port or zero |
| 21 | Introduce each end to its peer | Random 16-byte pair ID, one-byte local mixer flag, remote registration, 16-byte observed IP address (IPv4 mapped) or zero |
| 22 | Withdraw introduction | Pair ID |
| 23 | Confirm standby path | Empty, pair ID in the call ID field |
| 24 | Confirm old mixer lost | Empty, pair ID in the call ID field |
| 25 | Report readiness to the current mixer | Pair ID |
| 26 | Leave a standby pair | Empty, pair ID in the call ID field |
| 27 | Withdraw readiness | Pair ID |

Both sides must confirm the standby connection and separately detect loss of the old mixer before sending media on the new leg. A takeover can wait up to four seconds after loss detection. The new mixer can proceed with a reachable subset. Controls accompanying takeover are buffered separately from media. Each participant keeps the local call ID and mute choice. The helper creates fresh per-leg audio, video and UDP state, and clients clear remote viewing consent. The new mixer prepares another standby plan if enough participants remain.

The client reports `reconnecting` during recovery. A promoted mixer uses `continuing` with the mixed transport, while `host` still identifies the original role. The current mixer gets `continuity_ready` to warn when connections are missing. Two people must remain connected. A partition, an unprepared backup or an older client can end the call for some or all participants.

## Verification

From `apps/pdf/portable/friends/core-rs`, the first two tests use isolated homes, generated audio and generated H.264, HEVC and AV1 key frames. The online test also needs the local Node host dependencies and coturn installed. It checks a direct path and refusal of a relay-only call.

```sh
cargo test --locked -p szfriends-helper --lib service::calls
cargo test --locked -p szfriends-helper --test calls --test call_bluetooth --test conference --test conference_media --test conference_continuity -- --nocapture
cargo test --locked -p szfriends-core --test session_calls -- --nocapture
SZFRIENDS_HOST_SERVER_DIR="$(cd ../../server/friends && pwd)" FRIENDS_TEST_COTURN="$(command -v turnserver)" cargo test --locked -p szfriends-helper --test online two_helpers_reach_each_other_online_directly_and_through_the_relay -- --nocapture
```

The tests verify asymmetric selections, decoder failure and fallback, older AVC clients, transport, byte-for-byte reassembly, stale metadata rejection, adaptation, loss recovery, rotation and teardown. Camera permission dialogs, platform codec compatibility and actual mobile networks require device validation.
