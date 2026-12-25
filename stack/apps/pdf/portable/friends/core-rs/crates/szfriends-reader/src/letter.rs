//! One sealed item: opened, and whether the friend we know sent it.
use crate::{Key, Note, Person, Reader};
use szfriends_identity::identity::{identity_key_from_certificate, verify_static, MAILBOX_SENDER_DOMAIN};
use szfriends_mailbox_crypto as crypto;
use szfriends_wire::{consts::FRAME_PLAINTEXT_MAX, fields, tag, Frame};

const VERSION: &[u8; 5] = b"SZMB\x01";

#[derive(Debug)]
pub struct Letter {
    /// As on a live session: without the two fields that say who sealed it.
    pub frame: Frame,
    signer: Option<Key>,
    signed: bool,
}

/// Which connection key signed the frame `raw` for the mailbox `to`, when that device's identity certified the key.
pub fn signer(raw: &[u8], frame: &Frame, device: &Key, to: &Key) -> Option<Key> {
    let field = frame.get(tag::SENDER_KEY)?;
    let static_key: Key = field.get(..32)?.try_into().ok()?;
    let covered = [to.as_slice(), &fields::without(raw, tag::SENDER_KEY)?].concat();
    (identity_key_from_certificate(field.get(32..128)?, &static_key) == Some(*device)
        && verify_static(field.get(128..)?, &covered, MAILBOX_SENDER_DOMAIN, &static_key))
    .then_some(static_key)
}

/// The first block of the content: the frame. What follows it is a file's.
fn frame_bytes(content: &[u8]) -> Option<Vec<u8>> {
    let rest = content.strip_prefix(VERSION)?;
    let word = |at: usize| Some(u32::from_be_bytes(rest.get(at..at + 4)?.try_into().ok()?) as usize);
    let (size, stored) = (word(0)?, word(4)?);
    if stored == 0 || stored > size || size > FRAME_PLAINTEXT_MAX {
        return None;
    }
    let block = rest.get(8..8 + stored)?;
    if stored == size {
        return Some(block.to_vec());
    }
    let mut plain = vec![0; size];
    (lz4_flex::block::decompress_into(block, &mut plain).ok()? == size).then_some(plain)
}

impl Letter {
    /// `item`: at least the item's header and first record.
    pub(crate) fn open(reader: &Reader, note: &Note, item: &[u8]) -> Option<Self> {
        let content =
            crypto::open_first(&reader.key, &reader.device, &note.device, &reader.root, &note.id, item).ok()?;
        let raw = frame_bytes(&content)?;
        let mut frame = Frame::decode(&raw).ok()?;
        let signer = signer(&raw, &frame, &note.device, &reader.root);
        let signed = frame.fields.remove(&tag::SENDER_KEY).is_some();
        frame.fields.remove(&tag::MAILBOX_KEY);
        Some(Self { frame, signer, signed })
    }

    /// The rules of the app (`mailbox/keys.rs`), without its exceptions: what those are for waits until the app runs.
    pub(crate) fn is_from(&self, person: &Person, device: &Key) -> bool {
        let Some(device) = person.devices.iter().find(|d| d.device == *device) else { return false };
        match (self.signer, device.key) {
            (Some(signer), Some(known)) => signer == known,
            (Some(_), None) => true,
            (None, _) => !self.signed && !device.signs,
        }
    }
}
