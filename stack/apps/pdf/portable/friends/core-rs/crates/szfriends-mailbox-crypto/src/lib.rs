//! Authenticated multi-device envelopes for offline Friends delivery. See README.md for wire format and trust model.
//! Validate devices against the local Friends chain before calling. Never accept the relay as an identity authority.

use std::collections::HashSet;
use std::io::{self, Read, Write};

use chacha20poly1305::{aead::AeadInOut, ChaCha20Poly1305, KeyInit, Nonce};
use hpke::{
    aead::ChaCha20Poly1305 as Wrap, kdf::HkdfSha256, kem::XWingRejectNonContrib as Hybrid, Deserializable, Kem,
    OpModeR, OpModeS, Serializable,
};
use sha2::{Digest, Sha256};
use szfriends_identity::{
    identity::{verify, MAILBOX_CERTIFICATE_DOMAIN, MAILBOX_HEADER_DOMAIN, MAILBOX_RECORD_DOMAIN},
    Identity,
};
use zeroize::Zeroizing;

pub const MAX_DEVICES: usize = 64;
pub const CERTIFICATE_LEN: usize = 6 + 1216 + 64;
const CERTIFICATE: &[u8; 6] = b"SZMC\x01\x01";
const ENVELOPE: &[u8; 6] = b"SZME\x01\x01";
const WRAP_INFO: &[u8] = b"SZFriends mailbox content key v1";
const PREFIX_LEN: usize = 6 + 8 + 1;
const SLOT_LEN: usize = 32 + 1120 + 32 + 16;
const CHUNK: u64 = 64 * 1024;
const SIGNATURE: usize = 64;
const TAG: usize = 16;

type Public = <Hybrid as Kem>::PublicKey;
type Private = <Hybrid as Kem>::PrivateKey;
type Enc = <Hybrid as Kem>::EncappedKey;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Invalid,
    Randomness,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Invalid => f.write_str("Invalid mailbox envelope or device certificate"),
            Self::Randomness => f.write_str("Mailbox random key unavailable"),
        }
    }
}

impl std::error::Error for Error {}

/// What opens the items sealed for this device, and nothing else: it cannot sign, seal in this person's name or give the
/// identity back. For a process beside the app that must not have the identity ([`open_first`]).
pub fn reading_key(identity: &Identity) -> Zeroizing<[u8; 32]> {
    // Use the complete canonical SZFI-v1 secret (including the Ed25519 seed), never public material or the
    // X25519 scalar alone. This keeps the mailbox key stable across restarts without a second key store.
    let mut seed = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(None, &identity.secret_item())
        .expand(b"SZFriends mailbox X-Wing v1", seed.as_mut())
        .expect("one HKDF block");
    seed
}

fn keypair(identity: &Identity) -> (Private, Public) {
    Hybrid::derive_keypair(reading_key(identity).as_ref())
}

/// Stable public certificate. Distribute this byte string alongside the device's existing Friends identity.
pub fn certificate(identity: &Identity) -> Vec<u8> {
    let mut cert = Vec::with_capacity(CERTIFICATE_LEN);
    cert.extend_from_slice(CERTIFICATE);
    cert.extend_from_slice(&keypair(identity).1.to_bytes());
    cert.extend_from_slice(&identity.sign(&cert, MAILBOX_CERTIFICATE_DOMAIN));
    cert
}

fn certified_key(device: &[u8; 32], cert: &[u8]) -> Result<Public, Error> {
    if cert.len() != CERTIFICATE_LEN || !cert.starts_with(CERTIFICATE) {
        return Err(Error::Invalid);
    }
    let (msg, sig) = cert.split_at(CERTIFICATE_LEN - SIGNATURE);
    if !verify(sig, msg, MAILBOX_CERTIFICATE_DOMAIN, device) {
        return Err(Error::Invalid);
    }
    Public::from_bytes(&msg[CERTIFICATE.len()..]).map_err(|_| Error::Invalid)
}

/// What a certificate's mailbox key is compared by. It does not say who signed the certificate.
pub fn key_hash(cert: &[u8]) -> Option<[u8; 32]> {
    if cert.len() != CERTIFICATE_LEN || !cert.starts_with(CERTIFICATE) {
        return None;
    }
    Some(Sha256::digest(&cert[CERTIFICATE.len()..CERTIFICATE_LEN - SIGNATURE]).into())
}

/// [`key_hash`] of this device's own mailbox key.
pub fn own_key_hash(identity: &Identity) -> [u8; 32] {
    Sha256::digest(keypair(identity).1.to_bytes()).into()
}

pub fn verify_certificate(device: &[u8; 32], cert: &[u8]) -> bool {
    certified_key(device, cert).is_ok()
}

/// Exact ciphertext size including the header, device slots, record tags and signatures.
pub fn sealed_len(devices: usize, len: u64) -> Result<u64, Error> {
    if !(1..=MAX_DEVICES).contains(&devices) || len > CHUNK * u64::from(u32::MAX) {
        return Err(Error::Invalid);
    }
    let header = PREFIX_LEN + devices * SLOT_LEN + SIGNATURE;
    Ok(header as u64 + len + len.div_ceil(CHUNK) * (TAG + SIGNATURE) as u64)
}

fn context(sender: &[u8; 32], recipient: &[u8; 32], id: &[u8; 32], prefix: &[u8]) -> Vec<u8> {
    [sender.as_slice(), recipient, id, prefix].concat()
}

fn record_digest(header: &[u8], nonce: &Nonce, ciphertext: &[u8]) -> [u8; 32] {
    Sha256::new().chain_update(header).chain_update(nonce).chain_update(ciphertext).finalize().into()
}

fn records(len: u64) -> impl Iterator<Item = (Nonce, usize)> {
    (0..len.div_ceil(CHUNK)).map(move |i| {
        let mut nonce = Nonce::default();
        nonce[4..].copy_from_slice(&i.to_be_bytes());
        (nonce, (len - i * CHUNK).min(CHUNK) as usize)
    })
}

fn require_end(reader: impl Read) -> Result<(), Error> {
    match reader.take(1).read(&mut [0])? {
        0 => Ok(()),
        _ => Err(Error::Invalid),
    }
}

/// Encrypt exactly `len` bytes with a new random content key. Discard partial output on any error.
/// `recipient` is the recipient account public key. `devices` must be the full, trusted active device snapshot.
/// Generate a fresh random 32-byte `id` for each new item. Retries should reuse the staged ciphertext.
pub fn seal_reader(
    sender: &Identity,
    recipient: &[u8; 32],
    id: &[u8; 32],
    devices: &[([u8; 32], Vec<u8>)],
    len: u64,
    mut reader: impl Read,
    mut writer: impl Write,
) -> Result<(), Error> {
    sealed_len(devices.len(), len)?;
    let mut content_key = Zeroizing::new([0u8; 32]);
    getrandom::fill(content_key.as_mut()).map_err(|_| Error::Randomness)?;
    let mut prefix = ENVELOPE.to_vec();
    prefix.extend_from_slice(&len.to_be_bytes());
    prefix.push(devices.len() as u8);
    let mut header = context(&sender.public_key(), recipient, id, &prefix);
    let mut slots = Vec::with_capacity(devices.len() * SLOT_LEN);
    let mut seen = HashSet::new();
    for (device, cert) in devices {
        if !seen.insert(device) {
            return Err(Error::Invalid);
        }
        let pk = certified_key(device, cert)?;
        let aad = [header.as_slice(), device].concat();
        let (enc, wrap) = hpke::single_shot_seal::<Wrap, HkdfSha256, Hybrid>(
            &OpModeS::Base,
            &pk,
            WRAP_INFO,
            content_key.as_ref(),
            &aad,
        )
        .map_err(|_| Error::Invalid)?;
        slots.extend_from_slice(device);
        slots.extend_from_slice(&enc.to_bytes());
        slots.extend_from_slice(&wrap);
    }
    header.extend_from_slice(&slots);
    writer.write_all(&prefix)?;
    writer.write_all(&slots)?;
    writer.write_all(&sender.sign(&header, MAILBOX_HEADER_DOMAIN))?;

    let digest = Sha256::digest(&header);
    let cipher = ChaCha20Poly1305::new((&*content_key).into());
    let mut buf = Zeroizing::new(Vec::with_capacity(CHUNK as usize + TAG));
    for (nonce, n) in records(len) {
        buf.resize(n, 0);
        reader.read_exact(&mut buf)?;
        cipher.encrypt_in_place(&nonce, &digest, &mut *buf).map_err(|_| Error::Invalid)?;
        // Sibling recipients also know the content key. Require the original sender on every record.
        let sig = sender.sign(&record_digest(&digest, &nonce, &buf), MAILBOX_RECORD_DOMAIN);
        writer.write_all(&buf)?;
        writer.write_all(&sig)?;
    }
    require_end(reader)?;
    writer.flush()?;
    Ok(())
}

/// An item's checked header: what every record is sealed with.
struct Opened {
    len: u64,
    digest: [u8; 32],
    cipher: ChaCha20Poly1305,
}

impl Opened {
    fn read(
        key: &Private,
        device: &[u8; 32],
        sender_device: &[u8; 32],
        recipient: &[u8; 32],
        id: &[u8; 32],
        reader: &mut impl Read,
    ) -> Result<Self, Error> {
        let mut prefix = [0; PREFIX_LEN];
        reader.read_exact(&mut prefix)?;
        if !prefix.starts_with(ENVELOPE) {
            return Err(Error::Invalid);
        }
        let len = u64::from_be_bytes(prefix[6..14].try_into().expect("8 bytes"));
        let count = usize::from(prefix[14]);
        sealed_len(count, len)?;
        let mut header = context(sender_device, recipient, id, &prefix);
        let offset = header.len();
        header.resize(offset + count * SLOT_LEN, 0);
        reader.read_exact(&mut header[offset..])?;
        let mut sig = [0; SIGNATURE];
        reader.read_exact(&mut sig)?;
        if !verify(&sig, &header, MAILBOX_HEADER_DOMAIN, sender_device) {
            return Err(Error::Invalid);
        }

        let mut seen = HashSet::new();
        let mut mine = None;
        for slot in header[offset..].chunks_exact(SLOT_LEN) {
            if !seen.insert(&slot[..32]) {
                return Err(Error::Invalid);
            }
            if slot[..32] == *device {
                mine = Some(&slot[32..]);
            }
        }
        let (enc, wrap) = mine.ok_or(Error::Invalid)?.split_at(1120);
        let enc = Enc::from_bytes(enc).map_err(|_| Error::Invalid)?;
        let aad = [&header[..offset], device].concat();
        let content_key = Zeroizing::new(
            hpke::single_shot_open::<Wrap, HkdfSha256, Hybrid>(&OpModeR::Base, key, &enc, WRAP_INFO, wrap, &aad)
                .map_err(|_| Error::Invalid)?,
        );
        let cipher = ChaCha20Poly1305::new_from_slice(&content_key).map_err(|_| Error::Invalid)?;
        Ok(Self { len, digest: Sha256::digest(&header).into(), cipher })
    }

    /// The next record's content, in `buf`.
    fn record(
        &self,
        sender_device: &[u8; 32],
        nonce: &Nonce,
        n: usize,
        reader: &mut impl Read,
        buf: &mut Zeroizing<Vec<u8>>,
    ) -> Result<(), Error> {
        let mut sig = [0; SIGNATURE];
        buf.resize(n + TAG, 0);
        reader.read_exact(buf)?;
        reader.read_exact(&mut sig)?;
        if !verify(&sig, &record_digest(&self.digest, nonce, buf), MAILBOX_RECORD_DOMAIN, sender_device) {
            return Err(Error::Invalid);
        }
        self.cipher.decrypt_in_place(nonce, &self.digest, &mut **buf).map_err(|_| Error::Invalid)
    }
}

/// Verify the complete item. Write into a private temporary file and publish it only after success, durable
/// storage and replay checks. A failed read may already have written a verified prefix to the writer.
pub fn open_reader(
    receiver: &Identity,
    sender_device: &[u8; 32],
    recipient: &[u8; 32],
    id: &[u8; 32],
    mut reader: impl Read,
    mut writer: impl Write,
) -> Result<(), Error> {
    let key = keypair(receiver).0;
    let item = Opened::read(&key, &receiver.public_key(), sender_device, recipient, id, &mut reader)?;
    let mut buf = Zeroizing::new(Vec::with_capacity(CHUNK as usize + TAG));
    for (nonce, n) in records(item.len) {
        item.record(sender_device, &nonce, n, &mut reader, &mut buf)?;
        writer.write_all(&buf)?;
    }
    require_end(reader)?;
    writer.flush()?;
    Ok(())
}

/// The first 64 KiB of an item's content, from its header and first record: `start` may end anywhere after them. `key` is
/// the [`reading_key`] of `device`. It says nothing about the rest of the item, so nothing is acknowledged or kept for it.
pub fn open_first(
    key: &[u8; 32],
    device: &[u8; 32],
    sender_device: &[u8; 32],
    recipient: &[u8; 32],
    id: &[u8; 32],
    mut start: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let key = Hybrid::derive_keypair(key).0;
    let item = Opened::read(&key, device, sender_device, recipient, id, &mut start)?;
    let mut buf = Zeroizing::new(vec![]);
    let (nonce, n) = records(item.len).next().ok_or(Error::Invalid)?;
    item.record(sender_device, &nonce, n, &mut start, &mut buf)?;
    Ok(buf)
}

/// Convenience API for a small item in memory. Use [`seal_reader`] for files.
pub fn seal(
    sender: &Identity,
    recipient: &[u8; 32],
    id: &[u8; 32],
    devices: &[([u8; 32], Vec<u8>)],
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let mut out = vec![];
    seal_reader(sender, recipient, id, devices, plaintext.len() as u64, plaintext, &mut out)?;
    Ok(out)
}

/// Convenience API for a small item in memory. Use [`open_reader`] for files.
pub fn open(
    receiver: &Identity,
    sender_device: &[u8; 32],
    recipient: &[u8; 32],
    id: &[u8; 32],
    envelope: &[u8],
) -> Result<Vec<u8>, Error> {
    let mut out = Zeroizing::new(vec![]);
    open_reader(receiver, sender_device, recipient, id, envelope, &mut *out)?;
    Ok(std::mem::take(&mut *out))
}
