//! Whether a sealed item comes from the friend we know (ADR 0001, Where a peer's key arrives). The envelope is signed by
//! the sending device's identity key alone. What it carries is signed by the connection key too, the one the person
//! compared, and names the device's own mailbox key, so the host cannot hand out another one unnoticed.
use super::*;
use szfriends_core::store::mailbox_keys::MailboxKey;
use szfriends_core::wire::{fields, tag, Frame};
use szfriends_identity::identity::{identity_key_from_certificate, verify_static, MAILBOX_SENDER_DOMAIN};
use szfriends_identity::Identity;

/// How far two clocks may differ before an unsigned message counts as written after the device began to sign.
const CLOCKS: f64 = 600.0;

/// The frame of a sealed item for the mailbox `to`, signed by our connection key.
pub(super) fn sign(identity: &Identity, to: &Key, frame: Frame) -> Option<Frame> {
    let frame = frame.with(tag::MAILBOX_KEY, crypto::own_key_hash(identity));
    let covered = [to.as_slice(), &frame.encode().ok()?].concat();
    let signature = identity.sign_static(&covered, MAILBOX_SENDER_DOMAIN);
    Some(frame.with(
        tag::SENDER_KEY,
        [&identity.static_public_key()[..], &identity.static_certificate(), &signature].concat(),
    ))
}

/// Which connection key signed the frame, when that device's identity certified the key.
fn signer(raw: &[u8], frame: &Frame, device: &Key, to: &Key) -> Option<Key> {
    let field = frame.get(tag::SENDER_KEY)?;
    let static_key: Key = field[..32].try_into().ok()?;
    let covered = [to.as_slice(), &fields::without(raw, tag::SENDER_KEY)?].concat();
    (identity_key_from_certificate(&field[32..128], &static_key) == Some(*device)
        && verify_static(&field[128..], &covered, MAILBOX_SENDER_DOMAIN, &static_key))
    .then_some(static_key)
}

pub(super) enum Sender {
    /// The connection key we know signed it, or a version that signs nothing yet sent it.
    Known,
    /// The device signed it with another connection key.
    Changed(Key),
    /// Not shown. A device that signs its items did not sign this one; `warn`: it was written after the device began to.
    /// Or an earlier key of the device signed it: it waited while the friend went on to the one we know now.
    Held { warn: bool },
}

/// The connection key we know a friend's device by.
fn known(store: &Store, person: &Person, device: &Key) -> Option<Key> {
    if person.identity_key.as_ref() == Some(device) {
        return person.static_key;
    }
    devices::static_key_for_device(store.connection(), device, &person.identity_key?).ok()?
}

/// Reads who sent `frame`, whose bytes are `raw`, and takes these fields off it: the rest is as on a live session.
pub(super) fn sender(
    store: &mut Store,
    person: &Person,
    device: &Key,
    to: &Key,
    raw: &[u8],
    frame: &mut Frame,
) -> Sender {
    let signer = signer(raw, frame, device, to);
    let present = frame.fields.remove(&tag::SENDER_KEY).is_some();
    let mailbox: Option<Key> = frame.fields.remove(&tag::MAILBOX_KEY).and_then(|k| k.try_into().ok());
    let known = known(store, person, device);
    let sent = frame.integer(tag::SENT_AT).map(|ms| ms as f64 / 1000.0);
    if let Some(key) = signer {
        // Kept for the other key as well: it counts from the moment the person accepts it.
        announced(store, device, &key, mailbox, true);
        let earlier = is_earlier(store, person, device, &key, known, sent);
        if let Some(sent) = sent {
            let _ = store.key_used(device, &key, sent);
        }
        return match known {
            Some(known) if known != key && earlier => Sender::Held { warn: false },
            Some(known) if known != key => Sender::Changed(key),
            _ => Sender::Known,
        };
    }
    let since = known.and_then(|key| store.mailbox_key(device, &key).ok()).and_then(|k| k.signs_since);
    match since {
        None if !present => Sender::Known,
        since => Sender::Held { warn: sent.zip(since).is_some_and(|(sent, since)| sent > since + CLOCKS) },
    }
}

/// Whether the friend's device had `key` before the one we know, or before the one that waits for the person's answer:
/// that one was in use after this item was written. Without the item's date, after `key` was last.
fn is_earlier(store: &Store, person: &Person, device: &Key, key: &Key, known: Option<Key>, sent: Option<f64>) -> bool {
    let first = person.identity_key.as_ref() == Some(device);
    let waiting = first.then(|| store.pending_static_key(&person.conversation_id).ok().flatten()).flatten();
    let used = |key: &Key| store.key_used_at(device, key).ok().flatten();
    let Some(current) = waiting.or(known).filter(|current| current != key) else { return false };
    used(&current).zip(sent.or_else(|| used(key))).is_some_and(|(current, then)| then < current)
}

/// The device with the connection key `static_key` proved it, and said what its mailbox key is and whether it signs.
fn announced(store: &mut Store, device: &Key, static_key: &Key, mailbox: Option<Key>, signs: bool) {
    let Ok(was) = store.mailbox_key(device, static_key) else { return };
    let signs_since = signs.then(|| was.signs_since.unwrap_or_else(unix_now));
    let now = MailboxKey { mailbox: mailbox.or(was.mailbox), signs_since };
    let _ = store.set_mailbox_key(device, static_key, now);
}

/// Whether to seal for a device with the certificate that was handed out for it: the first one, or the one its own
/// connection key named since.
pub(super) fn is_theirs(store: &mut Store, person: &Person, device: &Key, cert: &[u8]) -> bool {
    let Some(hash) = crypto::key_hash(cert).filter(|_| crypto::verify_certificate(device, cert)) else {
        return false;
    };
    let Some(static_key) = known(store, person, device) else { return true };
    let Ok(was) = store.mailbox_key(device, &static_key) else { return false };
    if was.mailbox.is_some_and(|mailbox| mailbox != hash) {
        crate::log!("mailbox: another mailbox key was handed out for a friend's device: nothing sealed for it");
        return false;
    }
    let _ = store.set_mailbox_key(device, &static_key, MailboxKey { mailbox: Some(hash), ..was });
    true
}

impl State {
    /// Our own mailbox key, for a live session's PROFILE.
    pub(in crate::service) fn own_mailbox_key(&self) -> Key {
        crypto::own_key_hash(&self.identity)
    }

    /// A live session's PROFILE came, with the mailbox key its device names, or none from a version that signs nothing.
    pub(in crate::service) fn mailbox_key_announced(&mut self, session: u64, mailbox: Option<&[u8]>) {
        let Some(channel) = self.sessions.map.get(&session).map(|s| &s.channel) else { return };
        let (Some(device), Some(static_key)) = (channel.remote_identity().copied(), channel.remote_static().copied())
        else {
            return;
        };
        let mailbox = mailbox.and_then(|k| k.try_into().ok());
        announced(&mut self.store, &device, &static_key, mailbox, mailbox.is_some());
        let _ = self.store.key_used(&device, &static_key, unix_now());
        if self.store.key_proved(&device, &static_key).unwrap_or(false) {
            self.changed();
        }
    }

    /// The person continues without another key to compare: what this friend's first device sends unsigned is taken
    /// again, as from an older version. Until that device proves its key on a live session there is no code to compare
    /// (`store/let_in.rs`). False when it is here now: then nothing unsigned is needed from it, and none is taken.
    pub(in crate::service) fn take_unsigned(&mut self, person: &Person) -> bool {
        let (Some(device), Some(static_key)) = (person.identity_key, person.static_key) else { return true };
        let here = self.sessions.live_for(&person.conversation_id).and_then(|id| self.sessions.map.get(&id));
        let here = here.is_some_and(|s| {
            s.channel.remote_identity() == Some(&device) && s.channel.remote_static() == Some(&static_key)
        });
        let was = self.store.mailbox_key(&device, &static_key).unwrap_or_default();
        let signs_since = (here && was.signs_since.is_some()).then(unix_now);
        let _ = self.store.set_mailbox_key(&device, &static_key, MailboxKey { signs_since, ..was });
        !here
    }
}

impl Mailbox {
    /// What waited for the person's answer is opened at the next look.
    pub(in crate::service) fn look_again(&mut self) {
        self.paused.clear();
        self.prompt(0.0);
    }
}
