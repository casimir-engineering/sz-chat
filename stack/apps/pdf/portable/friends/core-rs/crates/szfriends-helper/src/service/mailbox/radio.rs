//! Small, unreliable packet links. A driver receives sealed packets only. The application chooses the paired
//! conversation locally, validates device membership and owns the durable outbox and inbox.
//! See portable/friends/docs/sealed-radio.md. This version accepts text messages only.
use super::{content, crypto, key, keys, roster};
use crate::service::facts::item_row;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::time::{Duration, Instant};

use szfriends_core::store::{
    devices, unix_now, Direction, Item, ItemKind, OutboxEvent, OutboxKind, OutboxState, Store,
};
use szfriends_core::wire::{tag, Frame, FrameType};
use szfriends_identity::Identity;

type Key = [u8; 32];
const VERSION: u8 = 1;
const HEADER: usize = 14; // version, random-looking batch tag (8), total bytes (3), fragment index (2).
const CAP: usize = 128 * 1024;
const MAX_BATCHES: usize = 4;
const LIFETIME: Duration = Duration::from_secs(30 * 60);

/// The only type the Friends service hands to a transmitter. There is no public constructor.
pub struct SealedDatagram<'a>(&'a [u8]);

impl SealedDatagram<'_> {
    pub fn bytes(&self) -> &[u8] {
        self.0
    }
}

impl std::fmt::Debug for SealedDatagram<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedDatagram").field("bytes", &self.0.len()).finish()
    }
}

/// Implement this for a physical link. Queue or write the exact bytes. Never treat link success as a delivery ACK.
pub trait DatagramLink {
    /// Usable bytes per packet after hardware framing. Both ends must agree on a value from 32 to 1024.
    fn mtu(&self) -> usize;
    fn transmit(&mut self, packet: SealedDatagram<'_>) -> io::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Mtu,
    NotPending,
    Unauthorized,
    Malformed,
    Capacity,
    Storage,
    Link(io::ErrorKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intake {
    Partial,
    Stored,
    Duplicate,
}

fn capacity(mtu: usize) -> Result<usize, Error> {
    if !(32..=1024).contains(&mtu) {
        return Err(Error::Mtu);
    }
    Ok(mtu - HEADER)
}

fn own(store: &Store, identity: &Identity) -> Result<(Key, Vec<Key>), Error> {
    let me = identity.public_key();
    if store.recorded_identity().map_err(|_| Error::Storage)? != Some(me)
        || devices::is_revoked_device(store.connection(), &me).map_err(|_| Error::Storage)?
    {
        return Err(Error::Unauthorized);
    }
    let Some(chain) = devices::own_chain(store.connection()).map_err(|_| Error::Storage)? else {
        if devices::root_for_device(store.connection(), &me).map_err(|_| Error::Storage)?.is_some() {
            return Err(Error::Unauthorized);
        }
        return Ok((me, vec![me]));
    };
    if !chain.authorizes(&me) {
        return Err(Error::Unauthorized);
    }
    let mut keys: Vec<_> = chain.authorized_devices().map(|d| d.device_key).collect();
    keys.sort_unstable();
    Ok((*chain.root_key(), keys))
}

// Radio v1 is a lossless wire projection of a one-record SZME v1 envelope. The cleartext device labels are
// redundant: both peers already hold the verified roster. Strip them AND the fixed header before transmission.
// The receiver restores the exact original bytes before verifying every signature and opening the ciphertext.
const SUITE: &[u8; 6] = b"SZME\x01\x01";
const PREFIX: usize = 15;
const WRAPPED: usize = 1120 + 32 + 16;
const RECORD: usize = 65536;

fn compact(id: Key, input: &[u8], ordered: &[(Key, Vec<u8>)]) -> Result<Vec<u8>, Error> {
    if input.get(..6) != Some(SUITE) || input.get(14).copied() != Some(ordered.len() as u8) {
        return Err(Error::Malformed);
    }
    let len = u64::from_be_bytes(input[6..14].try_into().map_err(|_| Error::Malformed)?);
    if !(1..=RECORD as u64).contains(&len) || crypto::sealed_len(ordered.len(), len).ok() != Some(input.len() as u64) {
        return Err(Error::Malformed);
    }
    let mut body = id.to_vec();
    let mut remaining = &input[PREFIX..];
    for (device, _) in ordered {
        let slot = remaining.get(..32 + WRAPPED).ok_or(Error::Malformed)?;
        if &slot[..32] != device {
            return Err(Error::Malformed);
        }
        body.extend_from_slice(&slot[32..]);
        remaining = &remaining[slot.len()..];
    }
    body.extend_from_slice(remaining);
    if body.len() > CAP {
        return Err(Error::Capacity);
    }
    Ok(body)
}

fn restore(body: &[u8], ordered: &[Key]) -> Result<(Key, Vec<u8>), Error> {
    let id = body.get(..32).ok_or(Error::Malformed)?.try_into().map_err(|_| Error::Malformed)?;
    let mut rest = &body[32..];
    let overhead = crypto::sealed_len(ordered.len(), 1).map_err(|_| Error::Malformed)? as usize - 1;
    let full = rest.len() + PREFIX + 32 * ordered.len();
    let len = full.checked_sub(overhead).filter(|n| (1..=RECORD).contains(n)).ok_or(Error::Malformed)?;
    let mut bytes = Vec::with_capacity(full);
    bytes.extend_from_slice(SUITE);
    bytes.extend_from_slice(&(len as u64).to_be_bytes());
    bytes.push(ordered.len() as u8);
    for device in ordered {
        bytes.extend_from_slice(device);
        bytes.extend_from_slice(rest.get(..WRAPPED).ok_or(Error::Malformed)?);
        rest = &rest[WRAPPED..];
    }
    bytes.extend_from_slice(rest);
    Ok((id, bytes))
}

/// Seal an existing outgoing text entry. Certificates are the complete, locally verified recipient device set.
/// No recipient key, message id, name or conversation handle is passed to the driver. The result is a fragment count.
pub fn send_message(
    link: &mut dyn DatagramLink,
    store: &mut Store,
    identity: &Identity,
    entry_id: &str,
    mut certificates: Vec<(Key, Vec<u8>)>,
) -> Result<usize, Error> {
    let payload = capacity(link.mtu())?;
    own(store, identity)?;
    if store.in_batch() {
        return Err(Error::Storage);
    }
    let entry = store.outbox_entry(entry_id).map_err(|_| Error::Storage)?.ok_or(Error::NotPending)?;
    if entry.kind != OutboxKind::Message || matches!(entry.state, OutboxState::Failed | OutboxState::Delivered) {
        return Err(Error::NotPending);
    }
    let conv = &entry.conversation_id;
    let item = item_row(store, conv, entry.item_id.as_deref().ok_or(Error::NotPending)?).ok_or(Error::NotPending)?;
    if item.cancelled || item.kind != ItemKind::Message as i64 || item.direction != Direction::Outgoing as i64 {
        return Err(Error::NotPending);
    }
    let person = store
        .person_with_conversation(conv)
        .map_err(|_| Error::Storage)?
        .filter(|p| p.identity_key.is_some())
        .ok_or(Error::Unauthorized)?;
    let recipient = person.identity_key.ok_or(Error::Unauthorized)?;
    let mut expected = roster(store, &recipient).ok_or(Error::Unauthorized)?;
    if expected.is_empty()
        || expected.len() > crypto::MAX_DEVICES
        || expected.len() != certificates.len()
        || certificates
            .iter()
            .any(|(device, cert)| !expected.remove(device) || !keys::is_theirs(store, &person, device, cert))
    {
        return Err(Error::Unauthorized);
    }
    certificates.sort_unstable_by_key(|(device, _)| *device);
    let mut frame = Frame::new(FrameType::Message)
        .with(tag::ID, hex::decode(item.item_id).map_err(|_| Error::Malformed)?)
        .with(tag::SENT_AT, ((item.sent_at * 1000.0) as u64).to_be_bytes())
        .with(tag::TEXT, item.body.ok_or(Error::Malformed)?.into_bytes());
    if item.via_assistant {
        frame = frame.with(tag::VIA_ASSISTANT, [1]);
    }
    let temp = tempfile::tempdir_in(store.state_dir()).map_err(|_| Error::Storage)?;
    let path = temp.path().join("sealed");
    let frame = keys::sign(identity, &recipient, frame).ok_or(Error::Malformed)?;
    let source = content::Source { frame, file: None };
    let metadata = source.seal(identity, &recipient, certificates.clone(), &path).ok_or(Error::Storage)?;
    let bytes = fs::read(&path).map_err(|_| Error::Storage)?;
    let body = compact(key(&metadata["id"]).ok_or(Error::Malformed)?, &bytes, &certificates)?;
    let tag = packet_tag(&body);
    // Count the attempt before the first write can escape, including interrupted transfers. Never synthesize
    // Acknowledged. Live routes and the mailbox may still deliver the same durable message id.
    store.apply_outbox_event(entry_id, OutboxEvent::Written).map_err(|_| Error::Storage)?;
    for (i, fragment) in body.chunks(payload).enumerate() {
        let mut packet = Vec::with_capacity(HEADER + fragment.len());
        packet.push(VERSION);
        packet.extend_from_slice(&tag);
        packet.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        packet.extend_from_slice(&(i as u16).to_be_bytes());
        packet.extend_from_slice(fragment);
        link.transmit(SealedDatagram(&packet)).map_err(|e| Error::Link(e.kind()))?;
    }
    Ok(body.len().div_ceil(payload))
}

// The short tag is for reassembly, never authentication. A forgery still has to pass Content::open.
fn packet_tag(body: &[u8]) -> [u8; 8] {
    szfriends_crypto::blake2b(None, &[b"SZFriends radio v1", body])
}

struct Batch {
    start: Instant,
    bytes: Vec<u8>,
    seen: Vec<bool>,
    missing: usize,
}

/// One bounded receiver per paired contact or scheduled receive slot. The local pairing selects the expected sender.
/// No peer-supplied address is used to decide who may send messages.
pub struct Receiver {
    sender: Key,
    payload: usize,
    batches: HashMap<[u8; 8], Batch>,
}

impl std::fmt::Debug for Receiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receiver").field("in_flight", &self.batches.len()).finish()
    }
}

impl Receiver {
    pub fn new(sender_root: Key, mtu: usize) -> Result<Self, Error> {
        Ok(Self { sender: sender_root, payload: capacity(mtu)?, batches: HashMap::new() })
    }

    fn fragment(&mut self, packet: &[u8], now: Instant) -> Result<Option<Vec<u8>>, Error> {
        if packet.len() <= HEADER || packet.len() > HEADER + self.payload || packet[0] != VERSION {
            return Err(Error::Malformed);
        }
        let tag = packet[1..9].try_into().map_err(|_| Error::Malformed)?;
        let total = u32::from_be_bytes([0, packet[9], packet[10], packet[11]]) as usize;
        let index = u16::from_be_bytes([packet[12], packet[13]]) as usize;
        let start = index * self.payload;
        let data = &packet[HEADER..];
        if !(32..=CAP).contains(&total) || start >= total || data.len() != self.payload.min(total - start) {
            return Err(Error::Malformed);
        }
        self.batches.retain(|_, batch| now.saturating_duration_since(batch.start) < LIFETIME);
        if self.batches.len() >= MAX_BATCHES && !self.batches.contains_key(&tag) {
            return Err(Error::Capacity);
        }
        let batch = self.batches.entry(tag).or_insert_with(|| Batch {
            start: now,
            bytes: vec![0; total],
            seen: vec![false; total.div_ceil(self.payload)],
            missing: total,
        });
        if batch.bytes.len() != total {
            return Err(Error::Malformed);
        }
        let range = &mut batch.bytes[start..start + data.len()];
        if batch.seen[index] {
            if range != data {
                return Err(Error::Malformed);
            }
            return Ok(None);
        }
        batch.seen[index] = true;
        range.copy_from_slice(data);
        batch.missing -= data.len();
        if batch.missing > 0 {
            return Ok(None);
        }
        let body = self.batches.remove(&tag).ok_or(Error::Malformed)?.bytes;
        if packet_tag(&body) != tag {
            return Err(Error::Malformed);
        }
        Ok(Some(body))
    }

    /// Process an untrusted packet. Only authenticated, durably committed text returns Stored or Duplicate.
    pub fn ingest(&mut self, store: &mut Store, identity: &Identity, packet: &[u8]) -> Result<Intake, Error> {
        let Some(body) = self.fragment(packet, Instant::now())? else { return Ok(Intake::Partial) };
        if store.in_batch() {
            return Err(Error::Storage);
        }
        let (root, ordered) = own(store, identity)?;
        let devices = roster(store, &self.sender).ok_or(Error::Unauthorized)?;
        if devices.is_empty() || devices.len() > crypto::MAX_DEVICES {
            return Err(Error::Unauthorized);
        }
        let person =
            store.person_with_identity_key(&self.sender).map_err(|_| Error::Storage)?.ok_or(Error::Unauthorized)?;
        let (id, envelope) = restore(&body, &ordered)?;
        let dir = store.state_dir();
        let mut file = tempfile::tempfile_in(dir).map_err(|_| Error::Storage)?;
        file.write_all(&envelope).map_err(|_| Error::Storage)?;
        // Try only the locally authorized signing devices of the expected friend. No transmitted identity hint.
        let (device, mut content) = devices
            .iter()
            .find_map(|device| {
                file.rewind().ok()?;
                let input = File::try_clone(&file).ok()?;
                content::Content::open(identity, &root, device, &id, input, dir).map(|content| (*device, content))
            })
            .ok_or(Error::Unauthorized)?;
        if content.frame.frame_type != FrameType::Message || content.frame.get(tag::GROUP).is_some() || !content.eof() {
            return Err(Error::Malformed);
        }
        if !matches!(
            keys::sender(store, &person, &device, &root, &content.raw, &mut content.frame),
            keys::Sender::Known
        ) {
            return Err(Error::Unauthorized);
        }
        let frame = content.frame;
        let item = Item {
            item_id: hex::encode(frame.get(tag::ID).ok_or(Error::Malformed)?),
            conversation_id: person.conversation_id,
            kind: ItemKind::Message,
            direction: Direction::Incoming,
            text: Some(frame.text(tag::TEXT).ok_or(Error::Malformed)?.to_owned()),
            transfer_id: None,
            sent_at: frame.integer(tag::SENT_AT).ok_or(Error::Malformed)? as f64 / 1000.0,
            received_at: unix_now(),
            via_assistant: frame.integer(tag::VIA_ASSISTANT) == Some(1),
        };
        let new = store.insert_item(&item).map_err(|_| Error::Storage)?;
        Ok(if new { Intake::Stored } else { Intake::Duplicate })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use szfriends_core::store::{new_identifier, OutboxEntry, Person, Relation};
    use szfriends_identity::chain::{device_consent, DeviceChain};

    const TEXT: &str = "Confidential text, no identity labels on the radio. 深圳";

    #[derive(Default)]
    struct Link(Vec<Vec<u8>>);
    impl DatagramLink for Link {
        fn mtu(&self) -> usize {
            32
        }
        fn transmit(&mut self, frame: SealedDatagram<'_>) -> io::Result<()> {
            assert!(frame.bytes().len() <= self.mtu());
            self.0.push(frame.bytes().to_vec());
            Ok(())
        }
    }

    fn setup(home: &std::path::Path, me: &Identity, friend: &Identity) -> (Store, Person) {
        let mut store = Store::open(home).unwrap();
        store.record_identity(&me.public_key()).unwrap();
        let mut person = Person::new(Relation::Friend);
        person.identity_key = Some(friend.public_key());
        person.static_key = Some(friend.static_public_key());
        person.name = Some("Secret friend display name".to_owned());
        store.save_person(&person).unwrap();
        (store, person)
    }

    fn queue(store: &mut Store, friend: &Person) -> OutboxEntry {
        let now = unix_now();
        let msg = Item {
            item_id: new_identifier(),
            conversation_id: friend.conversation_id.clone(),
            kind: ItemKind::Message,
            direction: Direction::Outgoing,
            text: Some(TEXT.to_owned()),
            transfer_id: None,
            sent_at: now,
            received_at: now,
            via_assistant: false,
        };
        let entry = OutboxEntry {
            entry_id: new_identifier(),
            conversation_id: friend.conversation_id.clone(),
            kind: OutboxKind::Message,
            state: OutboxState::Queued,
            created_at: now,
            queued_at: now,
            attempts: 0,
            item_id: Some(msg.item_id.clone()),
            client_token: None,
            failure_reason: None,
            payload: None,
        };
        store.enqueue(&entry, Some(&msg)).unwrap()
    }

    fn cert(device: &Identity) -> (Key, Vec<u8>) {
        (device.public_key(), crypto::certificate(device))
    }

    fn pair(root: &Identity, phone: &Identity) -> DeviceChain {
        DeviceChain::genesis(root, "First", "Test", 1.0)
            .unwrap()
            .adding(
                &phone.public_key(),
                &phone.static_public_key(),
                &device_consent(phone, &root.public_key()),
                "Second",
                "Test",
                root,
                2.0,
            )
            .unwrap()
    }

    fn deliver(link: &Link, sender: &Identity, store: &mut Store, me: &Identity) -> Result<Intake, Error> {
        let mut rx = Receiver::new(sender.public_key(), link.mtu())?;
        let mut last = Intake::Partial;
        for packet in link.0.iter().rev() {
            last = rx.ingest(store, me, packet)?;
            if last == Intake::Partial {
                assert_eq!(rx.ingest(store, me, packet)?, Intake::Partial);
            }
        }
        Ok(last)
    }

    #[test]
    fn sealed_text_survives_reordering_and_duplicates_and_replay_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let a = Identity::generate();
        let b = Identity::generate();
        let (mut src, friend) = setup(&dir.path().join("a"), &a, &b);
        let (mut dst, author) = setup(&dir.path().join("b"), &b, &a);
        let entry = queue(&mut src, &friend);
        let mut link = Link::default();
        let n = send_message(&mut link, &mut src, &a, &entry.entry_id, vec![cert(&b)]).unwrap();
        assert_eq!(n, link.0.len());
        assert!(n > 10);
        assert_eq!(src.outbox_entry(&entry.entry_id).unwrap().unwrap().state, OutboxState::Sending);
        let id = entry.item_id.as_deref().unwrap();
        let body: Vec<u8> = link.0.iter().flat_map(|p| p[HEADER..].iter().copied()).collect();
        for secret in [
            TEXT.as_bytes(),
            a.public_key().as_slice(),
            b.public_key().as_slice(),
            friend.name.as_deref().unwrap().as_bytes(),
            id.as_bytes(),
            &hex::decode(id).unwrap(),
        ] {
            assert!(!body.windows(secret.len()).any(|w| w == secret));
        }
        assert_eq!(deliver(&link, &a, &mut dst, &b), Ok(Intake::Stored));
        let item = item_row(&dst, &author.conversation_id, id).unwrap();
        assert_eq!(item.body.as_deref(), Some(TEXT));
        drop(dst);
        let mut reopened = Store::open(dir.path().join("b")).unwrap();
        assert_eq!(deliver(&link, &a, &mut reopened, &b), Ok(Intake::Duplicate));
        // An attacker can recompute the public transport tag. The end-to-end signature still fails.
        *link.0.last_mut().unwrap().last_mut().unwrap() ^= 1;
        let altered: Vec<_> = link.0.iter().flat_map(|p| p[HEADER..].iter().copied()).collect();
        let tag = packet_tag(&altered);
        for p in &mut link.0 {
            p[1..9].copy_from_slice(&tag);
        }
        assert_eq!(deliver(&link, &a, &mut reopened, &b), Err(Error::Unauthorized));
    }

    #[test]
    fn multiple_devices_require_exact_certificates_and_reject_a_revoked_sender() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c, d) = (Identity::generate(), Identity::generate(), Identity::generate(), Identity::generate());
        let (mut src, friend) = setup(&dir.path().join("a"), &c, &b);
        let (mut dst, _) = setup(&dir.path().join("b"), &b, &a);
        let (mut sibling, _) = setup(&dir.path().join("d"), &d, &a);
        let from = pair(&a, &c);
        let to = pair(&b, &d);
        devices::adopt_own_chain(src.connection(), &from, &c.public_key()).unwrap();
        devices::merge_friend_chain(src.connection(), to.encoded(), &b.public_key()).unwrap();
        for (s, id) in [(&dst, &b), (&sibling, &d)] {
            devices::adopt_own_chain(s.connection(), &to, &id.public_key()).unwrap();
            devices::merge_friend_chain(s.connection(), from.encoded(), &a.public_key()).unwrap();
        }
        let entry = queue(&mut src, &friend);
        let mut link = Link::default();
        for bad in [
            vec![cert(&b)],
            vec![cert(&b), cert(&b)],
            vec![cert(&b), cert(&a)],
            vec![cert(&b), (d.public_key(), crypto::certificate(&a))],
        ] {
            assert_eq!(send_message(&mut link, &mut src, &c, &entry.entry_id, bad), Err(Error::Unauthorized));
            assert!(link.0.is_empty());
        }
        send_message(&mut link, &mut src, &c, &entry.entry_id, vec![cert(&d), cert(&b)]).unwrap();
        assert_eq!(deliver(&link, &a, &mut dst, &b), Ok(Intake::Stored));
        assert_eq!(deliver(&link, &a, &mut sibling, &d), Ok(Intake::Stored));
        let revoked = from.revoking(&c.public_key(), &a, 3.0).unwrap();
        devices::merge_friend_chain(dst.connection(), revoked.encoded(), &a.public_key()).unwrap();
        assert_eq!(deliver(&link, &a, &mut dst, &b), Err(Error::Unauthorized));
    }

    #[test]
    fn malformed_conflicting_oversized_and_flooded_fragments_have_bounded_cost() {
        for mtu in [0, HEADER, 31, 1025, usize::MAX] {
            assert!(Receiver::new([1; 32], mtu).is_err());
        }
        let mut rx = Receiver::new([1; 32], 32).unwrap();
        let now = Instant::now();
        for n in 0..=HEADER {
            assert_eq!(rx.fragment(&vec![1; n], now), Err(Error::Malformed));
        }
        let mut data = vec![0; 32];
        data[0] = VERSION;
        data[9] = 255;
        assert_eq!(rx.fragment(&data, now), Err(Error::Malformed));
        data[9] = 1;
        data[12] = 255;
        assert_eq!(rx.fragment(&data, now), Err(Error::Malformed));
        data[12] = 0;
        assert!(rx.batches.is_empty());
        for i in 0..MAX_BATCHES {
            data[1] = i as u8;
            assert_eq!(rx.fragment(&data, now), Ok(None));
        }
        data[15] ^= 1;
        assert_eq!(rx.fragment(&data, now), Err(Error::Malformed));
        data[1] = 254;
        assert_eq!(rx.fragment(&data, now), Err(Error::Capacity));
        assert_eq!(rx.batches.len(), MAX_BATCHES);
        assert_eq!(rx.fragment(&data, now + LIFETIME), Ok(None));
        assert_eq!(rx.batches.len(), 1);
    }
}
