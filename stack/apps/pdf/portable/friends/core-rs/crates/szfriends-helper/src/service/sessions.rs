//! Sessions and delivery (`SZFriendsNearbyService+Sessions.m`, `+Delivery.m`): each secure channel on its link, the
//! outbox on the one session carrying a conversation (each frame marked Written before it goes, Delivered only on the
//! peer's ACK after their own commit), and what goes back to Queued when a session ends. How sessions start and which
//! one carries a conversation is `nearby/links.rs`; what each frame does is `nearby/inbound.rs` and `transfers.rs`.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use szfriends_core::session::{monotonic_now, transfer_liveness, ChunkReceiver, Event, SecureChannel};
use szfriends_core::store::sync_records::Picture as StoredPicture;
use szfriends_core::store::{
    unix_now, Direction, Item, ItemKind, OutboxEntry, OutboxEvent, OutboxKind, Person, Relation,
};
use szfriends_core::wire::{tag, CloseReason, Frame, FrameType};

use super::link::{Link, LinkEvent};
use super::nearby::LinkMeta;
use super::transfers::Outgoing;
use super::{unhex, Input, State};
use crate::log;

pub struct Session {
    pub channel: SecureChannel,
    pub(super) link: Link,
    pub conversation: Option<String>,
    pub senders: HashMap<String, Outgoing>,
    pub receivers: HashMap<String, ChunkReceiver>,
    /// Fast transfers (ADR 0018, `blocks.rs`): our files this session sends by blocks, and theirs it receives so.
    pub block_senders: HashMap<String, super::blocks::BlockSend>,
    pub block_receivers: HashSet<String>,
    pub flush_due: Option<Instant>,
    /// Wire id (hex) → what its ACK confirms: an outbox entry, `owner:<entry>` for signed groups, or `done:<transfer>`.
    pub expecting: HashMap<String, String>,
    /// Outbox entries written on this session and not yet acknowledged.
    pub in_flight: HashSet<String>,
    pub(super) receipts: HashMap<String, paths::Receipt>,
    /// Offers of files written on it, or on a lane of its, and not confirmed yet.
    pub(super) offered: Vec<paths::Offered>,
    pub profile_sent: bool,
    /// Our previews sent on this session whose ACK has not come (thumbnails.rs): their ACKs share the offer's id.
    pub thumbnails_sent: HashSet<String>,
    /// Files whose offer or preview may still be acknowledged beside the file itself: offered on a session this one
    /// took over from, or taken before the ACK of the offer came.
    /// Whatever sends an offer twice on one session puts its file here as well.
    pub other_acks: HashSet<String>,
    finished: bool,
    /// What waits to be written confirms something.
    pub(super) confirms: bool,
    pub meta: LinkMeta,
}

#[derive(Default)]
pub struct Sessions {
    pub map: HashMap<u64, Session>,
    /// Lanes and their groups (ADR 0018 § 6, `lanes.rs`).
    pub groups: super::lanes::Groups,
    /// A friend's offers, by transfer id: the identity of their device that sent each (ADR 0016), this run only.
    pub offer_devices: HashMap<String, [u8; 32]>,
    /// When small files that wait were last looked for (small_files.rs).
    #[cfg(feature = "online")]
    pub small_files_looked: Option<std::time::Instant>,
    #[cfg(feature = "online")]
    pub(super) small_files_after: Option<super::small_files::WaitCursor>,
    /// When messages that no session is about to bring were last looked for ([`State::left_behind`]).
    #[cfg(feature = "online")]
    pub(super) behind_looked: Option<Instant>,
    /// Conversations whose device leaves something unanswered for [`paths::UNHEARD`]: not shown as reachable.
    pub(super) unheard: HashSet<String>,
    /// What the receivers of our files on their way have safely stored (`blocks.rs`).
    pub(super) stored_there: HashMap<String, super::blocks::StoredThere>,
    /// Friends' files whose preview is acknowledged after the file (`thumbnails.rs`).
    pub(super) preview_acks: HashSet<String>,
    /// The same for an offer that came again while its file was coming (`transfers.rs`).
    pub(super) offer_acks: HashSet<String>,
    /// Files a device asked for in vain, and when its session was closed for it (`blocks.rs`, `asked_in_vain`).
    pub(super) in_vain: HashMap<([u8; 32], String), Instant>,
    /// Sessions with writes that wait for the open store batch to commit (`flush_writes`).
    flush_later: HashSet<u64>,
    /// While the store refuses what friends bring: how often in a row, and when their sessions are heard again.
    refused: u32,
    refused_until: Option<Instant>,
    next: u64,
}

impl Sessions {
    /// The session carrying a conversation's traffic: live, adopted, not superseded.
    /// What a new link `id` for `conversation` meets: nothing (adopt it), a live link with another device of the same
    /// person (both stay, neither supersedes the other: ADR 0016), or one with the same device (settle the race).
    pub fn rival(&self, conversation: &str, id: u64) -> Rival {
        let remote = |id: u64| self.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
        // The same device first, whether its session carries the conversation or stands by beside another of the
        // person's: a second session with a phone that stands by was compared with the Mac's, so both stayed, the
        // phone's lanes found neither and a dead one went on receiving (2026-12-05).
        if let Some(device) = remote(id) {
            let same = self.open_for(conversation).into_iter().filter(|o| *o != id && remote(*o) == Some(device));
            if let Some(same) = same.min_by_key(|o| !self.map[o].meta.adopted) {
                return Rival::Same(same);
            }
        }
        let Some(current) = self.live_for(conversation).filter(|c| *c != id) else { return Rival::None };
        match (remote(id), remote(current)) {
            (Some(new), Some(old)) if new != old => Rival::OtherDevice,
            _ => Rival::Same(current),
        }
    }

    pub fn live_for(&self, conversation_id: &str) -> Option<u64> {
        self.map
            .iter()
            .find(|(_, s)| {
                s.conversation.as_deref() == Some(conversation_id)
                    && s.meta.adopted
                    && !s.meta.superseded
                    && s.channel.is_established()
                    && !s.channel.is_closed()
            })
            .map(|(id, _)| *id)
    }

    /// The session with the device a friend's offer came from (ADR 0016): its answer goes there and its file comes from
    /// there. The one carrying the conversation when that device is not known; none while that device has no session.
    pub fn for_transfer(&self, conversation_id: &str, transfer_id: &str) -> Option<u64> {
        let Some(device) = self.offer_devices.get(transfer_id) else { return self.live_for(conversation_id) };
        let with_device = self
            .open_for(conversation_id)
            .into_iter()
            .filter(|id| self.map[id].channel.remote_identity() == Some(device));
        with_device.min_by_key(|id| !self.map[id].meta.adopted)
    }

    /// Every open session with the person: the one carrying the conversation and those standing by with their other
    /// devices (ADR 0016).
    pub fn open_for(&self, conversation_id: &str) -> Vec<u64> {
        self.map
            .iter()
            .filter(|(_, s)| {
                s.conversation.as_deref() == Some(conversation_id)
                    && !s.meta.superseded
                    && s.channel.is_established()
                    && !s.channel.is_closed()
            })
            .map(|(id, _)| *id)
            .collect()
    }

    pub fn adopted_conversations(&self) -> Vec<String> {
        self.map.values().filter(|s| s.meta.adopted).filter_map(|s| s.conversation.clone()).collect()
    }

    /// Whether any file is moving: a handover waits for it (at most 5 seconds).
    pub fn moving(&self) -> bool {
        self.map.values().any(|s| {
            !s.senders.is_empty()
                || !s.receivers.is_empty()
                || !s.block_senders.is_empty()
                || !s.block_receivers.is_empty()
        })
    }
}

/// Whether an outbox entry may go to this person now (`-entry:isDeliverableTo:`).
pub fn deliverable(entry: &OutboxEntry, person: &Person) -> bool {
    match person.relation {
        Relation::Blocked | Relation::IncomingRequest => false,
        // A new key waits for the person's answer: what they wrote waits too, even with another of the friend's devices
        // still connected.
        Relation::Friend => !person.key_change_pending,
        // An Add by ID request whose holder we do not know yet travels over NN, not a session.
        Relation::OutgoingRequest => entry.kind == OutboxKind::Request && person.identity_key.is_some(),
        // Removing someone tells them nothing: only a decline or a withdrawn request still goes.
        Relation::Removed => is_request_answer(entry),
    }
}

/// accept, decline and the withdrawal of our own request: answers about the friendship itself.
pub fn is_request_answer(entry: &OutboxEntry) -> bool {
    if entry.kind != OutboxKind::Answer {
        return false;
    }
    let payload: serde_json::Value =
        entry.payload.as_deref().and_then(|p| serde_json::from_slice(p).ok()).unwrap_or_default();
    payload.get("transfer_id").is_none() && matches!(payload["frame"].as_str(), Some("accept" | "decline" | "cancel"))
}

/// A quarter of a Bluetooth link's in-flight budget: 16 KiB handed to the link and not yet written, so a message
/// queued now waits behind at most three 4 KiB parts there (`lanes.rs`) and what the link's pace lets the stack hold
/// (`radio_pace.rs`), a fifth of a second or so at 90 KB/s. With 8 KiB (one part) every part waited for the last
/// one's write to come back through the phone's platform call and the service's pass, some 60 ms: the link
/// carried 65–75 KB/s of a radio's 90 (2026-12-04).
const BLUETOOTH_WRITE_SIZE: usize = 4 * 1024;
/// One write on a LAN or direct Wi-Fi link until its rate is measured; four of them are its in-flight budget (256 KiB),
/// which then holds a tenth of a second of the link's writes, 256 KiB to 1 MiB (`write_rate.rs`).
const FAST_WRITE_SIZE: usize = 64 * 1024;

impl State {
    /// A session id handed out before its channel existed (the key policy names its session).
    pub(super) fn reserve_session_id(&mut self) -> u64 {
        let id = self.sessions.next;
        self.sessions.next += 1;
        id
    }

    pub(super) fn adopt_session_id(
        &mut self,
        id: u64,
        channel: SecureChannel,
        stream: crate::nearby::stream::LinkStream,
        meta: LinkMeta,
    ) -> Option<u64> {
        let mut channel = channel;
        let mut capabilities = self.session_capabilities | self.direct_wifi_capability();
        #[cfg(feature="online")]
        if meta.dialed_route == szfriends_core::wire::RouteMethod::Bluetooth && self.chat_radio() {
            capabilities |= szfriends_core::wire::consts::CAPABILITY_RADIO_RELAY;
        }
        use super::calls::early;
        use szfriends_core::wire::consts::{CAPABILITY_ADAPTIVE_AUDIO, CAPABILITY_DIRECT_CALLS, CAPABILITY_GROUP_CALLS};
        // It stays so for as long as the session lasts, which is often there before the app.
        let calls = self.calls_taken();
        if calls < early::DIRECT {
            capabilities &= !CAPABILITY_DIRECT_CALLS;
        } else if capabilities & CAPABILITY_DIRECT_CALLS != 0 {
            capabilities |= CAPABILITY_ADAPTIVE_AUDIO;
            if calls >= early::GROUP {
                capabilities |= CAPABILITY_GROUP_CALLS;
            }
            if calls >= early::GROUP_MEDIA {
                capabilities |= szfriends_core::wire::consts::CAPABILITY_GROUP_MEDIA;
            }
        }
        // Bluetooth keeps 16 KiB in the link's hands, paced to the radio there, so a HAVE or an ask queued now waits
        // behind a fifth of a second of file data, not the seconds an Android phone's stack would hold. A LAN or
        // direct Wi-Fi link keeps a tenth of a second of its measured rate, 256 KiB to 1 MiB (1 MiB is 45 ms at
        // 24 MB/s: a phone's kernel buffer holds only some 10 ms of its Wi-Fi, and with 256 KiB the link went idle
        // whenever the service's thread was late for one pass; at 1 MB/s it kept a message a second behind).
        let preferred_write_size = match meta.dialed_route {
            szfriends_core::wire::RouteMethod::Bluetooth => BLUETOOTH_WRITE_SIZE,
            szfriends_core::wire::RouteMethod::Lan | szfriends_core::wire::RouteMethod::PeerToPeerWifi => {
                FAST_WRITE_SIZE
            }
            _ => szfriends_core::session::ChannelConfig::default().preferred_write_size,
        };
        channel.set_config(szfriends_core::session::ChannelConfig {
            capabilities,
            preferred_write_size,
            bulk_yields: self.calls.using_media()
                && matches!(
                    meta.dialed_route,
                    szfriends_core::wire::RouteMethod::Internet | szfriends_core::wire::RouteMethod::Relay
                ),
            ..Default::default()
        });
        let route = meta.dialed_route;
        let emulated = super::link::Emulated {
            rate: self.route_rates.get(&route).copied(),
            silence: self.route_silence.clone().map(|path| (path, super::route_name(route).to_owned())),
            buffer: self.route_buffers.get(&route).copied(),
            delay: self.route_delays.get(&route).map(|ms| std::time::Duration::from_secs_f64(ms / 1e3)),
        };
        let emulated = (emulated.rate.is_some() || emulated.silence.is_some()).then_some(emulated);
        let mut meta = meta;
        meta.tcp_fd = stream.tcp_fd();
        meta.transport = stream.transport();
        use crate::nearby::stream::{LinkStream, PathWatch};
        #[cfg(feature="online")]
        {
            use crate::nearby::stream::DestinationWatch;
            meta.destinations=match &stream{
                LinkStream::Online(ch)=>Some(DestinationWatch(std::sync::Arc::new(ch.writer.selected_destinations()))),
                #[cfg(feature="quic")]
                LinkStream::Quic(ch)=>Some(DestinationWatch(std::sync::Arc::new(ch.selected_destinations()))),
                _=>None,
            };
        }
        meta.voice_path = match &stream {
            LinkStream::Platform(native) if native.direct_tcp => {
                meta.native_tcp = true;
                let peer = native.peer_addr;
                Some(PathWatch(std::sync::Arc::new(move || peer)))
            }
            LinkStream::Platform(native)
                if route == szfriends_core::wire::RouteMethod::Bluetooth && native.peer_addr.is_none() =>
            {
                // The local radio adapter supplied this stream. No remote field can set this marker.
                meta.transport = Some("L2CAP");
                None
            }
            LinkStream::Tcp(socket) => {
                let peer = socket.peer_addr().ok();
                Some(PathWatch(std::sync::Arc::new(move || peer)))
            }
            #[cfg(feature = "online")]
            LinkStream::Online(s) => Some(PathWatch(std::sync::Arc::new(s.writer.voice_watcher()))),
            // An iroh connection's address changes as it migrates: a call on it uses its datagrams (`calls/links.rs`).
            _ => None,
        };
        meta.iroh_peer = stream.iroh_peer();
        meta.iroh_path = stream.path_watch();
        meta.iroh_paths = stream.paths_watch();
        meta.iroh_quality = stream.quality_watch();
        meta.iroh_rx = stream.rx_watch();
        meta.iroh_close = stream.closer();
        meta.datagrams = stream.datagrams();
        let bluetooth = route == szfriends_core::wire::RouteMethod::Bluetooth;
        let fast =
            matches!(route, szfriends_core::wire::RouteMethod::Lan | szfriends_core::wire::RouteMethod::PeerToPeerWifi);
        let link = match Link::start(id, stream, (self.input.clone(), Input::Link), emulated, (bluetooth, fast), route)
        {
            Ok(link) => link,
            Err(error) => {
                log!("session link: {error}");
                return None;
            }
        };
        let session = Session {
            channel,
            link,
            conversation: None,
            senders: HashMap::new(),
            receivers: HashMap::new(),
            block_senders: HashMap::new(),
            block_receivers: HashSet::new(),
            flush_due: None,
            expecting: HashMap::new(),
            in_flight: HashSet::new(),
            receipts: HashMap::new(),
            offered: Vec::new(),
            profile_sent: false,
            thumbnails_sent: HashSet::new(),
            other_acks: HashSet::new(),
            finished: false,
            confirms: false,
            meta,
        };
        self.sessions.map.insert(id, session);
        let session = self.sessions.map.get_mut(&id).expect("just made");
        session.channel.start(monotonic_now());
        Some(id)
    }

    pub fn link_event(&mut self, event: LinkEvent) {
        let now = monotonic_now();
        match event {
            LinkEvent::Bytes(id, bytes) => {
                if let Some(s) = self.sessions.map.get_mut(&id) {
                    s.channel.receive(&bytes, now);
                }
                self.lane_written(id, true);
            }
            LinkEvent::Eof(id) => {
                if let Some(s) = self.sessions.map.get_mut(&id) {
                    s.channel.link_closed_by_peer();
                }
            }
            LinkEvent::FileWaits(id, waits) => {
                if let Some(s) = self.sessions.map.get_mut(&id) {
                    s.channel.file_waits(waits, now);
                }
            }
            LinkEvent::Written(id) => {
                if let Some(s) = self.sessions.map.get_mut(&id) {
                    if let Some(size) = s.link.write_size() {
                        s.channel.set_preferred_write_size(size);
                    }
                    s.channel.write_completed(now);
                }
                self.lane_written(id, false);
            }
        }
    }

    /// Timers, then writes and events of every session until each has nothing more to say.
    pub fn service_sessions(&mut self) {
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for id in ids {
            self.service(id);
        }
        self.after_policy();
        self.sessions.map.retain(|_, s| !s.finished);
        if self.pulls.current.is_some() {
            self.reconsider_pulls();
        }
        self.own_lanes_pass();
        self.routes_pass();
    }

    /// While a session watches for silence: when something else of its peer last delivered, so that the silence
    /// limit never ends it while anything of theirs still does (owner's design, 2026-12-07): another path of its iroh
    /// connection (the datagrams it received moved), or another live session or lane of the same peer.
    fn delivered_elsewhere(&mut self, id: u64, now: std::time::Duration) -> Option<std::time::Duration> {
        let s = self.sessions.map.get_mut(&id)?;
        s.channel.silent_for(now)?;
        let mut at = None;
        if let Some(rx) = s.meta.iroh_rx.as_ref() {
            let received = (rx.0)();
            if s.meta.iroh_rx_seen.is_some_and(|seen| received > seen) {
                at = Some(now);
            }
            s.meta.iroh_rx_seen = Some(received);
        }
        let peer = s.channel.remote_identity().copied()?;
        for (other, o) in &self.sessions.map {
            if *other != id && o.channel.is_established() && o.channel.remote_identity() == Some(&peer) {
                at = at.max(Some(o.channel.last_heard()));
            }
        }
        at
    }

    pub(super) fn service(&mut self, id: u64) {
        let now = monotonic_now();
        // What a friend's session brings now is handled in one store batch (ADR 0018 § 9.3: offers, answers, files),
        // committed before that session sends. Joining, our own devices' sync and strangers' sessions keep one
        // transaction per write.
        let friend = self.batches_files(id);
        let waits = friend && self.store_refuses();
        let mut batched = friend && !waits && self.store.begin_batch().is_ok();
        if let Some(s) = self.sessions.map.get_mut(&id) {
            let (keepalive, watch) = transfer_liveness(s.senders.values().map(|o| &o.sender), s.receivers.values());
            let (blocks, owed) = self.block_liveness(id);
            let pulled = self.pull_awaits(id);
            let s = self.sessions.map.get_mut(&id).expect("looked up");
            s.channel.set_liveness(keepalive || blocks, watch || owed || pulled, now);
            if let Some(at) = self.delivered_elsewhere(id, now) {
                let s = self.sessions.map.get_mut(&id).expect("looked up");
                s.channel.heard_elsewhere(at);
            }
            let s = self.sessions.map.get_mut(&id).expect("looked up");
            s.channel.handle_timeout(now);
        }
        while self.sessions.map.contains_key(&id) {
            if !batched {
                self.tell_first();
                self.confirm_told(id);
            }
            let Some(s) = self.sessions.map.get_mut(&id) else { break };
            while let Some(write) = (!batched).then(|| s.channel.poll_write()).flatten() {
                s.link.write(write);
            }
            // What a call says needs no store.
            let event = if waits { s.channel.poll_urgent() } else { s.channel.poll_event() };
            let Some(event) = event else {
                if waits {
                    return;
                }
                break;
            };
            if let Event::Frame(frame) = &event {
                super::meter::count(&self.meter, frame, s.meta.race_route(&s.channel), id, false);
                // The pieces a HAVE names crossed this session's link: a Bluetooth link paces itself by them.
                s.link.acknowledged(super::radio_pace::have_bytes(frame));
            }
            match event {
                Event::Established => self.went_live(id),
                // Never redirect call control or media to a different carrier.
                #[cfg(feature="online")]
                Event::Frame(frame) if frame.frame_type == FrameType::RadioRelay => self.radio_packet(id, &frame),
                Event::Frame(frame) if frame.frame_type == FrameType::Call => {
                    self.call_frame(id, &frame);
                    self.call_history();
                }
                // A lane's frames are its group's first session's (lanes.rs); a PART's HAVE goes back on its lane.
                Event::Frame(frame) if frame.frame_type == szfriends_core::wire::FrameType::Part => {
                    let head = self.head_of(id);
                    self.part_on(head, id, &frame);
                }
                Event::Frame(frame) => {
                    // On a lane, a copy's frames (asked, answered or served there) are the lane's (own_lanes.rs).
                    let head = self.head_of(id);
                    if head != id && frame.frame_type == szfriends_core::wire::FrameType::Profile {
                        self.member_profile(head, id); // the peer adopted this member (lanes.rs)
                    }
                    if head == id || !self.copy_lane_frame(head, id, &frame) {
                        self.frame(head, id, frame);
                    }
                }
                Event::Code(result) => self.code_finished(id, result),
                Event::Closed(error) => {
                    // What it committed and queued (its CLOSE among them) leaves before the session is let go.
                    if batched {
                        if !self.end_store_batch() {
                            self.not_kept(id);
                        }
                        self.flush_writes(id);
                    }
                    self.closed(id, error);
                    batched = false;
                }
            }
        }
        self.flush_if_due(id);
        self.flush_blocks_if_due();
        self.pump(id);
        self.pump_blocks(id);
        self.pump_again(id);
        if batched && !self.end_store_batch() {
            self.not_kept(id);
            return self.service(id);
        }
        if !self.confirm_told(id) {
            return self.service(id);
        }
        self.trace_transfers(id);
        let Some(s) = self.sessions.map.get_mut(&id) else { return };
        while let Some(write) = s.channel.poll_write() {
            s.link.write(write);
        }
        if s.channel.is_closed() && !s.finished {
            s.finished = true;
            s.link.finish();
        }
    }

    /// A friend's IK session, not one with our own devices: what may carry many files at once.
    fn batches_files(&self, id: u64) -> bool {
        let Some(s) = self.sessions.map.get(&id) else { return false };
        s.channel.is_established()
            && s.channel.pattern() == szfriends_core::wire::Pattern::IK
            && s.conversation.is_some()
            && !self.devices.exchanges.contains_key(&id)
    }

    /// Ends the store batch; each file it published is acknowledged now, to the device that offered it. False when
    /// what was written in it is not kept.
    pub(super) fn end_store_batch(&mut self) -> bool {
        let wrote = self.store.batch_wrote();
        let published = match self.store.end_batch() {
            Ok(published) => published,
            Err(error) => {
                log!("a store batch did not commit: {error}");
                let wait = Duration::from_secs(1 << self.sessions.refused.min(5));
                self.sessions.refused += 1;
                self.sessions.refused_until = Some(Instant::now() + wait);
                self.sessions.flush_later.clear();
                self.changed();
                return false;
            }
        };
        if wrote {
            (self.sessions.refused, self.sessions.refused_until) = (0, None);
        }
        if !self.store.in_batch() {
            self.tell_first();
            for id in std::mem::take(&mut self.sessions.flush_later) {
                self.flush_writes(id);
            }
        }
        for file in published {
            match file.result {
                Ok(_) => {
                    let (Some(id), Some(wire)) = (
                        self.sessions.for_transfer(&file.conversation_id, &file.transfer_id),
                        unhex(&file.transfer_id),
                    ) else {
                        continue;
                    };
                    self.send_file_ack(id, &wire);
                    self.flush_writes(id);
                }
                Err(error) => log!("a received file could not be saved: {error}"),
            }
            self.changed();
        }
        true
    }

    /// What this session brought was not kept, but some of what it would say already takes it as here: a receipt, an
    /// answer, what to send next. None of that goes. Every line with that device ends, as if it broke, so that they
    /// send it all again.
    fn not_kept(&mut self, id: u64) {
        let device = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
        for (other, s) in &mut self.sessions.map {
            if *other == id || device.is_some() && s.channel.remote_identity() == device.as_ref() {
                s.channel.drop_unsent();
            }
        }
    }

    /// Before a session writes: a confirmation leaves only once the person was told. False when its lines ended instead.
    fn confirm_told(&mut self, id: u64) -> bool {
        let confirms = self.sessions.map.get_mut(&id).is_some_and(|s| std::mem::take(&mut s.confirms));
        let told = !confirms || self.told();
        if !told {
            self.not_kept(id);
        }
        told
    }

    /// While the store refuses what friends bring, their sessions wait, unread, longer each time.
    fn store_refuses(&self) -> bool {
        self.sessions.refused_until.is_some_and(|until| Instant::now() < until)
    }

    /// Hands a session's queued writes to its link now (parts a group's first session queued on a lane); in a store
    /// batch once that committed.
    pub(crate) fn flush_writes(&mut self, id: u64) {
        if self.store.in_batch() {
            self.sessions.flush_later.insert(id);
            return;
        }
        self.confirm_told(id);
        let Some(s) = self.sessions.map.get_mut(&id) else { return };
        while let Some(write) = s.channel.poll_write() {
            s.link.write(write);
        }
    }

    pub fn close(&mut self, id: u64, reason: CloseReason) {
        if let Some(s) = self.sessions.map.get_mut(&id) {
            s.meta.our_close.get_or_insert(reason as u8);
            s.channel.close_with_reason(reason, monotonic_now());
        }
    }

    pub fn close_all_sessions(&mut self) {
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for id in ids {
            self.close(id, CloseReason::ShuttingDown);
            self.service(id);
        }
    }

    pub fn send_on(&mut self, id: u64, frame: &Frame) -> bool {
        self.sessions.map.get_mut(&id).is_some_and(|s| {
            s.confirms |= frame.frame_type == FrameType::Ack;
            s.channel.send_frame(frame, monotonic_now())
        })
    }

    /// Only the group head owns the conversation. Group frames and calls
    /// must be authenticated by the actual carrier that brought them.
    pub(crate) fn carrier_conversation(&self, link: u64) -> Option<&str> {
        let head = self.head_of(link);
        let session = self.sessions.map.get(&head)?;
        if head != link {
            let lane = self.sessions.map.get(&link)?;
            let members = &self.sessions.groups.by_head.get(&head)?.lanes;
            if !members.live().any(|(id, _, _)| id == link)
                || lane.channel.remote_identity() != session.channel.remote_identity()
                || lane.channel.remote_static() != session.channel.remote_static()
            {
                return None;
            }
        }
        (!session.meta.superseded).then_some(session.conversation.as_deref()).flatten()
    }

    pub fn conversation_of(&self, id: u64) -> Option<String> {
        self.sessions.map.get(&id).and_then(|s| s.conversation.clone())
    }

    /// The name and Friends ID friends see, as PROFILE fields (also what a public entry serves).
    pub fn profile_fields(&mut self) -> szfriends_core::wire::Fields {
        let profile = self.profile_facts();
        let mut frame = Frame::new(FrameType::Profile);
        if let Some(name) = profile.name.filter(|n| !n.is_empty() && n.len() <= 1024) {
            frame = frame.with(tag::NAME, name.into_bytes());
        }
        if !profile.friends_id.is_empty() && profile.friends_id.len() <= 64 {
            frame = frame.with(tag::FRIENDS_ID, profile.friends_id.into_bytes());
        }
        // The picture: an animal by set and index, or our own photo, which the pipeline made small enough for one
        // frame when it was chosen; anything larger on disk is not ours to send (`profileFields`).
        let picture = self.own_picture();
        let animal = |v: i64| u16::try_from(v).ok().map(u16::to_be_bytes);
        match picture.kind {
            StoredPicture::ANIMAL => {
                if let (Some(set), Some(index)) = (animal(picture.set), animal(picture.index)) {
                    frame = frame.with(tag::PICTURE_SET, set).with(tag::PICTURE_INDEX, index);
                }
            }
            StoredPicture::IMAGE => {
                let jpeg = picture.path.as_deref().and_then(|p| std::fs::read(p).ok());
                if let Some(jpeg) =
                    jpeg.filter(|j| !j.is_empty() && j.len() <= szfriends_core::wire::consts::FRAME_PICTURE_MAX)
                {
                    frame = frame.with(tag::DATA, jpeg);
                }
            }
            _ => {}
        }
        frame.fields
    }

    /// Our name or picture changed: every live session with a friend or a request hears it again (`profileChanged`).
    pub fn profile_changed(&mut self) {
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for id in ids {
            if let Some(session) = self.sessions.map.get_mut(&id) {
                session.profile_sent = false;
            }
            self.send_profile(id);
        }
        self.changed();
    }

    /// Our name to friends and requests in either direction, once per session; removed and blocked people never.
    pub fn send_profile(&mut self, id: u64) {
        let Some(session) = self.sessions.map.get(&id) else { return };
        if session.profile_sent || !session.meta.live || session.meta.superseded {
            return;
        }
        let Some(conversation) = session.conversation.clone() else { return };
        let person = self.store.person_with_conversation(&conversation).ok().flatten();
        if !person.is_some_and(|p| {
            matches!(p.relation, Relation::Friend | Relation::OutgoingRequest | Relation::IncomingRequest)
        }) {
            return;
        }
        let mut frame = Frame::new(FrameType::Profile);
        frame.fields = self.profile_fields();
        #[cfg(feature = "online")]
        frame.fields.insert(tag::MAILBOX_KEY, self.own_mailbox_key().to_vec());
        if self.send_on(id, &frame) {
            if let Some(s) = self.sessions.map.get_mut(&id) {
                s.profile_sent = true;
            }
        }
    }
}

/// An answer entry's frame name ("accept", "decline", "cancel", "offer_reply").
/// The transfer an answer is about (OFFER_REPLY or a transfer's CANCEL); none for answers about the friendship.
pub fn answer_transfer(entry: &OutboxEntry) -> Option<String> {
    if entry.kind != OutboxKind::Answer {
        return None;
    }
    let payload: serde_json::Value = serde_json::from_slice(entry.payload.as_deref()?).ok()?;
    payload["transfer_id"].as_str().map(str::to_owned)
}

pub fn answer_kind(entry: &OutboxEntry) -> String {
    let payload: serde_json::Value =
        entry.payload.as_deref().and_then(|p| serde_json::from_slice(p).ok()).unwrap_or_default();
    payload["frame"].as_str().unwrap_or_default().to_owned()
}

/// See [`Sessions::rival`].
pub enum Rival {
    None,
    OtherDevice,
    Same(u64),
}

#[path = "message_paths.rs"]
mod paths;
#[path = "sessions_outbox.rs"]
mod outbox;
