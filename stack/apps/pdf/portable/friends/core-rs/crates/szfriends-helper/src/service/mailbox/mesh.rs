//! Short-lived reverse paths. Only a signed destination receipt retires work.
//! Transit nodes retain route state and offsets, never message bytes on disk.
//! The link boundary is peers()/send(); link addresses are local session handles.
use super::send::takes_group_event;
use super::*;
use crate::service::message_info::Path as Trace;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use szfriends_core::{
    store::OutboxState,
    wire::{tag, Frame, FrameType, RouteMethod},
};

type Id = [u8; 16];
const PIECE: usize = 4096;
const OVERHEAD: usize = szfriends_core::wire::consts::FRAME_PLAINTEXT_MAX + 4096;
const DOMAIN: &str = "SZChat radio receipt v1\0";

#[derive(Default)]
pub(in crate::service) struct Network {
    paths: HashMap<Id, Route>,
    delivered: HashMap<String, HashSet<Key>>,
    retries: HashMap<Key, (u8, Instant)>,
    cursor: Option<(f64, String)>,
    idle: Option<(u64, Instant)>,
}
struct Route {
    until: Instant,
    upstream: Option<u64>,
    via: Vec<u64>,
    target: Key,
    path: Vec<Key>,
    media: usize,
    kind: Role,
    ready: bool,
    // Three pieces end to end. A transit hop can queue at most that many,
    // independent of the advertised picture length.
    credited: usize,
    pending: VecDeque<(u64, Vec<u8>)>,
    body: Option<Body>,
}
enum Role {
    Source { entry: OutboxEntry, root: Key, device: Key },
    Transit,
    Destination { root: Key, waiting: Option<String> },
}
struct Body {
    seal: Key,
    total: usize,
    offset: usize,
    bytes: Vec<u8>,
}

fn usable(s: &State, id: u64) -> bool {
    s.sessions.map.get(&id).is_some_and(|v| {
        v.meta.live
            && !v.meta.superseded
            && !v.meta.token_admitted
            && v.meta.dialed_route == RouteMethod::Bluetooth
            && v.channel.initiator_route() == RouteMethod::Bluetooth
            && v.channel.is_established()
            && !v.channel.is_closed()
            && v.channel.radio_relay()
            && s.carrier_conversation(id).is_some()
    })
}
fn allowed_peer(s: &State, id: u64) -> Option<()> {
    let conv = s.carrier_conversation(id)?;
    let p = s.store.person_with_conversation(conv).ok()??;
    let device = s.sessions.map.get(&id)?.channel.remote_identity()?;
    roster(&s.store, &p.identity_key?)?.contains(device).then_some(())
}
fn peers(s: &State, except: Option<u64>) -> Vec<u64> {
    let mut links: Vec<_> = s.sessions.map.keys().copied().filter(|&id| Some(id) != except && usable(s, id)).collect();
    if links.len() > 4 {
        let mut seed = [0; 4];
        szfriends_crypto::random_bytes(&mut seed);
        let shift = u32::from_ne_bytes(seed) as usize % links.len();
        links.rotate_left(shift);
        links.truncate(4);
    }
    links
}
fn admit(s: &mut State, link: u64, bytes: &[u8]) -> bool {
    if !usable(s, link)
        || allowed_peer(s, link).is_none()
        || s.sessions.map[&link].channel.queued_bulk_bytes() >= 8 * PIECE
        || !s.mesh.charge(Instant::now(), bytes.len() + 48)
    {
        return false;
    }
    true
}
fn send(s: &mut State, link: u64, id: Id, bytes: &[u8]) -> bool {
    admit(s, link, bytes)
        && s.send_on(link, &Frame::new(FrameType::RadioRelay).with(tag::ID, id).with(tag::DATA, bytes.to_vec()))
}
fn target(id: Id, device: Key) -> Key {
    Sha256::digest([id.as_slice(), &device].concat()).into()
}
fn own(s: &State) -> Option<Key> {
    let me = s.identity.public_key();
    if devices::is_revoked_device(s.store.connection(), &me).ok()? {
        return None;
    }
    Some(devices::root_for_device(s.store.connection(), &me).ok()?.unwrap_or(me))
}
fn picture(b: &[u8]) -> bool {
    b.starts_with(b"\xff\xd8\xff")
        || b.starts_with(b"\x89PNG\r\n\x1a\n")
        || b.starts_with(b"GIF89a")
        || b.starts_with(b"GIF87a")
        || b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP")
        || matches!(b.get(4..12), Some(b"ftypheic" | b"ftypavif" | b"ftypmif1"))
}
fn image_name(f: &Frame) -> bool {
    f.text(tag::NAME).and_then(|n| n.rsplit_once('.')).is_some_and(|(_, ext)| {
        matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "heic" | "heif" | "avif")
    })
}
fn image(s: &State, e: &OutboxEntry) -> Option<(File, u64)> {
    let record = s.store.transfer(e.item_id.as_deref()?).ok()??;
    if !matches!(record.state, TransferState::Queued | TransferState::Offered)
        || record.size > s.mesh.settings.picture_kib as u64 * 1024
        || s.shares.sent_field(&record.transfer_id).is_some()
    {
        return None;
    }
    let mut file = File::open(record.staged_path?).ok()?;
    if file.metadata().ok()?.len() != record.size {
        return None;
    }
    let mut head = [0; 12];
    file.read_exact(&mut head).ok()?;
    file.rewind().ok()?;
    picture(&head).then_some((file, record.size))
}
fn active(s: &State, e: &OutboxEntry, root: Key, device: Key) -> Option<HashSet<Key>> {
    let current = s.store.outbox_entry(&e.entry_id).ok()??;
    if matches!(current.state, OutboxState::Failed | OutboxState::Delivered)
        || current.queued_at != e.queued_at
        || s.store.person_with_conversation(&e.conversation_id).ok()??.identity_key != Some(root)
    {
        return None;
    }
    if current.kind == OutboxKind::Group && !takes_group_event(&s.store, &current, &root) {
        return None;
    }
    if apart::of_entry(s.store.connection(), &current)
        .is_some_and(|rule| !apart::friend_may(s.store.connection(), &e.conversation_id, rule, &device))
    {
        return None;
    }
    let members = roster(&s.store, &root)?;
    members.contains(&device).then_some(members)
}
impl State {
    pub(in crate::service) fn chat_radio(&self) -> bool {
        self.clients
            .values()
            .any(|c| c.connection.client().is_some_and(|info| crate::service::mesh::chat_app(&info.app_id)))
    }
    pub(in crate::service) fn radio_tick(&mut self) {
        if self.radio_mesh.paths.is_empty() && !self.sessions.map.keys().any(|&id| usable(self, id)) {
            return;
        }
        if self.radio_mesh.paths.is_empty()
            && self.radio_mesh.idle.is_some_and(|(v, t)| self.store.version() == v && Instant::now() < t)
        {
            return;
        }
        if !self.mesh.settings.friends || self.calls.using_media() || !self.chat_radio() || self.removed_computer() {
            self.radio_mesh = Network::default();
            return;
        }
        if self.sessions.map.is_empty() && self.radio_mesh.paths.is_empty() {
            return;
        }
        let mut net = std::mem::take(&mut self.radio_mesh);
        net.tick(self);
        self.radio_mesh = net;
    }
    pub(in crate::service) fn radio_packet(&mut self, link: u64, frame: &Frame) {
        if !self.mesh.settings.friends
            || self.calls.using_media()
            || !usable(self, link)
            || !self.chat_radio()
            || self.removed_computer()
            || allowed_peer(self, link).is_none()
        {
            return;
        }
        let mut net = std::mem::take(&mut self.radio_mesh);
        net.packet(self, link, frame);
        self.radio_mesh = net;
    }
}
impl Network {
    fn tick(&mut self, s: &mut State) {
        let now = Instant::now();
        self.paths.retain(|_, r| {
            let live =
                r.upstream.is_none_or(|l| usable(s, l)) && (r.via.is_empty() || r.via.iter().any(|l| usable(s, *l)));
            if live && r.until > now {
                return true;
            }
            if let Role::Source { device, .. } = &r.kind {
                if live && self.retries.len() < 128 {
                    let level = self.retries.get(device).map_or(0, |(n, _)| (*n + 1).min(6));
                    self.retries.insert(*device, (level, now + Duration::from_secs((3u64 << level).min(180))));
                }
            }
            false
        });
        if s.store.in_batch() {
            return;
        }
        for (id, r) in &mut self.paths {
            while let Some((link, b)) = r.pending.front() {
                if !send(s, *link, *id, b) {
                    break;
                }
                if b[0] == 4 {
                    r.until = now;
                }
                r.pending.pop_front();
            }
            if r.until <= now || !r.pending.is_empty() || r.body.is_none() {
                continue;
            }
            match r.kind {
                Role::Source { .. } => {
                    r.pump(s, *id);
                }
                Role::Destination { .. } if r.complete() => {
                    if !matches!(r.commit(s, *id), Some(false)) && r.pending.is_empty() {
                        r.until = now;
                    }
                }
                _ => {}
            }
        }
        if self.paths.len() >= 128
            || self.paths.values().filter(|r| matches!(r.kind, Role::Source { .. })).count() >= 4
            || self.idle.is_some_and(|(v, t)| s.store.version() == v && now < t)
        {
            return;
        }
        let links = peers(s, None);
        if links.is_empty() {
            return;
        }
        if self.start(s, links, now).is_none() {
            self.idle = Some((s.store.version(), now + Duration::from_secs(3)));
        }
    }
    fn start(&mut self, s: &mut State, links: Vec<u64>, now: Instant) -> Option<()> {
        let (stamp, last) = self.cursor.take().unwrap_or_default();
        let candidates = {
            let mut stmt = s
                .store
                .connection()
                .prepare(
                    "SELECT queued_at,entry_id FROM outbox
             WHERE state IN (0,1,2) AND kind IN (1,2,5) AND (queued_at,entry_id)>(?1,?2)
             ORDER BY queued_at,entry_id LIMIT 16",
                )
                .ok()?;
            let rows = stmt
                .query_map(rusqlite::params![stamp, last], |row| Ok((row.get::<_, f64>(0)?, row.get::<_, String>(1)?)))
                .ok()?;
            rows.flatten().collect::<Vec<_>>()
        };
        if candidates.is_empty() && last.is_empty() {
            self.idle = Some((s.store.version(), now + Duration::from_secs(60)));
            return Some(());
        }
        for (index, (stamp, token)) in candidates.into_iter().enumerate() {
            if stamp > unix_now() - 2.0 {
                break;
            }
            if index == 15 {
                self.cursor = Some((stamp, token.clone()))
            }
            let Some(e) = s.store.outbox_entry(&token).ok().flatten() else { continue };
            if s.target_for(&e).is_some() {
                continue;
            }
            let Some(root) = s
                .store
                .person_with_conversation(&e.conversation_id)
                .ok()
                .flatten()
                .filter(trusted)
                .and_then(|p| p.identity_key)
            else {
                continue;
            };
            let Some(devices) = roster(&s.store, &root) else { continue };
            let rule = apart::of_entry(s.store.connection(), &e);
            let Some(device) = devices.into_iter().find(|d| {
                rule.is_none_or(|rule| apart::friend_may(s.store.connection(), &e.conversation_id, rule, d))
                    && !self.retries.get(d).is_some_and(|(_, t)| *t > now)
                    && !self.delivered.get(&token).is_some_and(|set| set.contains(d))
                    && !self
                        .paths
                        .values()
                        .any(|r| matches!(&r.kind,Role::Source{entry,device,..} if entry.entry_id==token && device==d))
            }) else {
                continue;
            };
            let media = if e.kind == OutboxKind::Offer {
                let Some((_, n)) = image(s, &e) else { continue };
                n as usize
            } else {
                0
            };
            let mut id = [0; 16];
            szfriends_crypto::random_bytes(&mut id);
            let me = s.identity.public_key();
            let tag = target(id, device);
            let bytes = [&[1, s.mesh.settings.hops][..], &own(s)?, &tag, &(media as u32).to_be_bytes(), &me].concat();
            let via: Vec<_> = links.into_iter().filter(|l| send(s, *l, id, &bytes)).collect();
            if via.is_empty() {
                return None;
            }
            self.paths.insert(
                id,
                Route {
                    until: now + Duration::from_secs(12),
                    upstream: None,
                    via,
                    target: tag,
                    path: vec![me],
                    media,
                    kind: Role::Source { entry: e, root, device },
                    ready: false,
                    credited: 0,
                    pending: VecDeque::new(),
                    body: None,
                },
            );
            self.cursor = Some((stamp, token));
            return Some(());
        }
        None
    }
    fn packet(&mut self, s: &mut State, link: u64, f: &Frame) -> Option<()> {
        let id: Id = f.get(tag::ID)?.try_into().ok()?;
        let b = f.get(tag::DATA)?;
        let now = Instant::now();
        if b.first() == Some(&1) {
            if self.paths.contains_key(&id)
                || self.paths.len() >= 128
                || b.len() < 102
                || b.len() > 70 + 32 * 7
                || (b.len() - 70) % 32 != 0
                || !(1..=7).contains(&b[1])
            {
                return None;
            }
            let root = b[2..34].try_into().ok()?;
            let tag = b[34..66].try_into().ok()?;
            let media = u32::from_be_bytes(b[66..70].try_into().ok()?) as usize;
            if media > s.mesh.settings.picture_kib * 1024 {
                return None;
            }
            let path: Vec<Key> = b[70..].chunks_exact(32).filter_map(|k| k.try_into().ok()).collect();
            let me = s.identity.public_key();
            if path.contains(&me)
                || path.last() != s.sessions.map.get(&link)?.channel.remote_identity()
                || path.len() + b[1] as usize > 8
                || path.iter().collect::<HashSet<_>>().len() != path.len()
            {
                return None;
            }
            let mut r = Route {
                until: now + Duration::from_secs(120),
                upstream: Some(link),
                via: vec![],
                target: tag,
                path,
                media,
                kind: Role::Transit,
                ready: false,
                credited: 0,
                pending: VecDeque::new(),
                body: None,
            };
            if tag == target(id, me) {
                if self.paths.values().filter(|r| matches!(r.kind, Role::Destination { .. })).count() >= 4
                    || !roster(&s.store, &root)?.contains(&r.path[0])
                {
                    return None;
                }
                own(s)?;
                let cert = crypto::certificate(&s.identity);
                let response = [&[2][..], &me, &cert, &r.path.concat()].concat();
                if !send(s, link, id, &response) {
                    return None;
                }
                r.ready = true;
                r.kind = Role::Destination { root, waiting: None };
            } else {
                if b[1] <= 1 || s.mesh.settings.hops <= 1 {
                    return None;
                }
                let mut ask = b.to_vec();
                ask[1] = ask[1].min(s.mesh.settings.hops) - 1;
                ask.extend_from_slice(&me);
                r.via = peers(s, Some(link)).into_iter().filter(|l| send(s, *l, id, &ask)).collect();
                if r.via.is_empty() {
                    return None;
                }
            }
            self.paths.insert(id, r);
            return Some(());
        }
        let r = self.paths.get_mut(&id)?;
        if r.until <= now {
            return None;
        }
        match b.first()? {
            2 if !r.ready && r.via.contains(&link) => r.accept(s, id, link, b)?,
            3 if r.ready && r.upstream == Some(link) => r.chunk(s, id, b)?,
            5 if b.len() == 5 && r.via.first() == Some(&link) => {
                let offset = u32::from_be_bytes(b[1..].try_into().ok()?) as usize;
                let body = r.body.as_ref()?;
                if offset <= r.credited || offset > body.offset || offset % PIECE != 0 || offset >= body.total {
                    return None;
                }
                if let Some(up) = r.upstream {
                    r.forward(s, id, up, b)?;
                }
                r.credited = offset;
            }
            4 if r.complete() && r.pending.is_empty() && r.via.first() == Some(&link) => {
                r.receipt(s, id, b, &mut self.delivered)?;
                if let Role::Source { device, .. } = &r.kind {
                    self.retries.remove(device);
                }
                if r.pending.is_empty() {
                    self.paths.remove(&id);
                }
            }
            _ => return None,
        }
        Some(())
    }
}
impl Route {
    fn forward(&mut self, s: &mut State, id: Id, link: u64, b: &[u8]) -> Option<()> {
        if self.pending.is_empty() && send(s, link, id, b) {
            return Some(());
        }
        if self.pending.len() >= 6 {
            return None;
        }
        self.pending.push_back((link, b.to_vec()));
        Some(())
    }
    fn complete(&self) -> bool {
        self.body.as_ref().is_some_and(|b| b.total == b.offset)
    }
    fn accept(&mut self, s: &mut State, id: Id, link: u64, b: &[u8]) -> Option<()> {
        let device = b.get(1..33)?.try_into().ok()?;
        if target(id, device) != self.target {
            return None;
        }
        let end = 33 + crypto::CERTIFICATE_LEN;
        let cert = b.get(33..end)?;
        let trace = b.get(end..)?;
        if trace.len() % 32 != 0 || trace.len() > 7 * 32 || !trace.starts_with(&self.path.concat()) {
            return None;
        }
        let path: Vec<Key> = trace.chunks_exact(32).filter_map(|k| k.try_into().ok()).collect();
        let me = s.identity.public_key();
        let index = path.iter().position(|k| *k == me)?;
        if path.contains(&device)
            || path.iter().collect::<HashSet<_>>().len() != path.len()
            || path.get(index + 1).unwrap_or(&device) != s.sessions.map.get(&link)?.channel.remote_identity()?
        {
            return None;
        }
        if let Role::Source { entry, root, device: wanted } = &self.kind {
            if device != *wanted || s.target_for(entry).is_some() {
                return None;
            }
            active(s, entry, *root, device)?;
            let person = s.store.person_with_identity_key(root).ok()??;
            if !keys::is_theirs(&mut s.store, &person, &device, cert) {
                return None;
            }
            let frame = if entry.kind == OutboxKind::Group {
                s.store.group_frame(entry).ok()?
            } else {
                s.frame_for_entry(0, entry, &person)?.1
            };
            let file = if entry.kind == OutboxKind::Offer {
                if !image_name(&frame) {
                    return None;
                }
                Some(image(s, entry)?)
            } else {
                None
            };
            let frame = keys::sign(&s.identity, root, frame)?;
            let (seal, bytes) = content::Source { frame, file }.seal_small(&s.identity, root, device, cert)?;
            if bytes.len() > self.media + OVERHEAD {
                return None;
            }
            self.body = Some(Body { seal, total: bytes.len(), offset: 0, bytes });
        } else {
            if path.get(self.path.len()) != Some(&me) || !send(s, self.upstream?, id, b) {
                return None;
            }
        }
        self.ready = true;
        self.path = path;
        self.via = vec![link];
        self.until = Instant::now() + Duration::from_secs(120);
        Some(())
    }
    fn pump(&mut self, s: &mut State, id: Id) -> Option<()> {
        if self.complete() {
            return None;
        }
        let Role::Source { entry, root, device } = &self.kind else { return None };
        active(s, entry, *root, *device)?;
        if s.target_for(entry).is_some() {
            return None;
        }
        if entry.kind == OutboxKind::Group {
            s.store.group_frame(entry).ok()?;
        }
        if entry.kind == OutboxKind::Offer
            && !matches!(
                s.store.transfer(entry.item_id.as_deref()?).ok()??.state,
                TransferState::Queued | TransferState::Offered
            )
        {
            return None;
        }
        let body = self.body.as_mut()?;
        for _ in 0..3 {
            let end = (body.offset + PIECE).min(body.total);
            let data = [
                &[3][..],
                &body.seal,
                &(body.offset as u32).to_be_bytes(),
                &(body.total as u32).to_be_bytes(),
                &body.bytes[body.offset..end],
            ]
            .concat();
            if end > self.credited + 3 * PIECE || !admit(s, self.via[0], &data) {
                return None;
            }
            if body.offset == 0 || end == body.total {
                s.store.mark_mailbox_write(&entry.entry_id, end == body.total).ok()?;
                s.changed();
            }
            if !s.send_on(self.via[0], &Frame::new(FrameType::RadioRelay).with(tag::ID, id).with(tag::DATA, data)) {
                return None;
            }
            body.offset = end;
            if end == body.total {
                body.bytes = vec![];
                break;
            }
        }
        Some(())
    }
    fn chunk(&mut self, s: &mut State, id: Id, b: &[u8]) -> Option<()> {
        let seal = b.get(1..33)?.try_into().ok()?;
        let offset = u32::from_be_bytes(b.get(33..37)?.try_into().ok()?) as usize;
        let total = u32::from_be_bytes(b.get(37..41)?.try_into().ok()?) as usize;
        let data = b.get(41..)?;
        if offset >= total || total > self.media + OVERHEAD || data.len() != (total - offset).min(PIECE) {
            return None;
        }
        if offset == 0 && self.body.is_none() {
            self.body = Some(Body { seal, total, offset, bytes: vec![] });
        }
        let body = self.body.as_mut()?;
        if body.offset != offset || body.total != total || body.seal != seal {
            return None;
        }
        let next = offset + data.len();
        if next > self.credited + 3 * PIECE {
            return None;
        }
        match self.kind {
            Role::Transit => self.forward(s, id, self.via[0], b)?,
            Role::Destination { .. } => {
                body.bytes.extend_from_slice(data);
                if next < total {
                    let ack = [&[5][..], &(next as u32).to_be_bytes()].concat();
                    self.forward(s, id, self.upstream?, &ack)?;
                    self.credited = next;
                }
            }
            _ => return None,
        }
        self.body.as_mut()?.offset = next;
        Some(())
    }
    fn trace(&self) -> Trace {
        Trace { route: "bluetooth", hops: Some(self.path.len() as i64) }
    }
    fn commit(&mut self, s: &mut State, id: Id) -> Option<bool> {
        let source = self.path[0];
        let trace = self.trace();
        let Role::Destination { root, waiting } = &mut self.kind else { return None };
        if let Some(item) = waiting {
            if s.store.transfer(item).ok()??.state == TransferState::WaitingForYou {
                return Some(false);
            }
        }
        if !roster(&s.store, root)?.contains(&source) {
            return None;
        }
        let person = s.store.person_with_identity_key(root).ok()??;
        let body = self.body.as_ref()?;
        let dir = s.store.state_dir();
        let mut input = tempfile::tempfile_in(dir).ok()?;
        input.write_all(&body.bytes).ok()?;
        input.rewind().ok()?;
        let mut item = content::Content::open(&s.identity, &own(s)?, &source, &body.seal, input, dir)?;
        let me = own(s)?;
        match keys::sender(&mut s.store, &person, &source, &me, &item.raw, &mut item.frame) {
            keys::Sender::Known => {}
            keys::Sender::Changed(key) => {
                if person.identity_key == Some(source) {
                    s.online_key_changed(&source, &key);
                }
                return None;
            }
            // No receipt: it comes again another way.
            keys::Sender::Held { .. } => return None,
        }
        let wire = hex::encode(item.frame.get(tag::ID)?);
        let typ = item.frame.frame_type;
        let saved = match typ {
            FrameType::Message if self.media == 0 && item.eof() => {
                if item.frame.get(tag::GROUP).is_some() {
                    let before = s.history_cursor();
                    let targets =
                        s.store.receive_group_with_targets(&person.conversation_id, &source, &item.frame).ok()?;
                    s.record_group_path(before, Some(trace), &source);
                    s.group_changed(targets.clone());
                    s.withdraw_group_notice(&item.frame);
                    s.group_event_taken(&item.frame, &targets);
                    s.notify_new_group_post(before);
                } else if receive::message(&mut s.store, &person, &item.frame, wire.clone())? {
                    s.record_path(&person.conversation_id, &wire, trace);
                    s.changed();
                }
                true
            }
            FrameType::Offer if receive::deleted(&s.store, &person, &wire) => false,
            FrameType::Offer
                if self.media > 0
                    && item.frame.integer(tag::SIZE)? == self.media as u64
                    && image_name(&item.frame)
                    && picture(&item.prefix()?) =>
            {
                let transfer = receive::offer(s, &person, &item.frame, &wire, &source)?;
                s.record_path(&person.conversation_id, &wire, trace);
                if transfer.state == TransferState::WaitingForYou {
                    *waiting = Some(wire);
                    return Some(false);
                }
                receive::finish(s, &mut item, transfer)?
            }
            _ => return None,
        };
        let mut receipt = [&[4][..], &body.seal, &[saved as u8]].concat();
        let sig = s.identity.sign(&[id.as_slice(), &receipt].concat(), DOMAIN);
        receipt.extend_from_slice(&sig);
        self.forward(s, id, self.upstream?, &receipt)?;
        Some(true)
    }
    fn receipt(&mut self, s: &mut State, id: Id, b: &[u8], seen: &mut HashMap<String, HashSet<Key>>) -> Option<()> {
        if b.len() != 98 || b[1..33] != self.body.as_ref()?.seal || b[33] > 1 {
            return None;
        }
        if let Role::Source { entry, root, device } = &self.kind {
            if !szfriends_identity::identity::verify(&b[34..], &[id.as_slice(), &b[..34]].concat(), DOMAIN, device) {
                return None;
            }
            let expected = active(s, entry, *root, *device)?;
            if b[33] == 0 {
                if entry.kind != OutboxKind::Offer {
                    return None;
                }
                s.store.apply_outbox_event_from(&entry.entry_id, OutboxEvent::Refused, &entry.conversation_id).ok()?;
            } else {
                if seen.len() >= 128 && !seen.contains_key(&entry.entry_id) {
                    seen.clear()
                }
                let done = seen.entry(entry.entry_id.clone()).or_default();
                done.insert(*device);
                if !expected.is_subset(done) {
                    return Some(());
                }
                s.store
                    .apply_outbox_event_from(&entry.entry_id, OutboxEvent::Acknowledged, &entry.conversation_id)
                    .ok()?;
                if entry.kind == OutboxKind::Offer {
                    s.store.peer_verified_transfer(entry.item_id.as_deref()?, &entry.conversation_id).ok()?;
                }
                s.record_sent_path(entry, self.trace());
            }
            seen.remove(&entry.entry_id);
            s.changed()
        } else {
            self.forward(s, id, self.upstream?, b)?;
        }
        Some(())
    }
}
