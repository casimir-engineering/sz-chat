//! The feedback channel's bytes (sz-messenger/feedback/PROTOCOL.md § Exact bytes, vectors in feedback/vectors.json).
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use sha2::{Digest, Sha256, Sha512};
use szfriends_crypto::noise::{checked_x25519, x25519_public};
use szfriends_identity::identity::{verify, Identity};
use szfriends_online::b64;
use szfriends_online::host::https::Origin;
use zeroize::Zeroizing;

type Key = [u8; 32];
type Secret = Zeroizing<Key>;

const HEAD: usize = 37;
/// The longest plain content, and a whole item.
pub const PLAIN_MAX: usize = 1_966_080;
pub const ITEM_MAX: usize = PLAIN_MAX + HEAD + 16;

/// The purpose of a sealed text: its magic and its key's domain.
type Kind = (&'static [u8; 4], &'static [u8]);
const ITEM: Kind = (b"SZFB", b"SZFriends feedback item v1");
const GRANT: Kind = (b"SZFG", b"SZFriends feedback grant seal v1");

fn head(kind: Kind, ephemeral: &Key) -> [u8; HEAD] {
    let mut head = [1u8; HEAD];
    head[..4].copy_from_slice(kind.0);
    head[5..].copy_from_slice(ephemeral);
    head
}

fn cipher(kind: Kind, private: &Key, public: &Key, ephemeral: &Key, bound: &Key) -> Option<ChaCha20Poly1305> {
    let shared = checked_x25519(private, public)?;
    let key = Zeroizing::new(szfriends_crypto::blake2b::<32>(Some(&shared[..]), &[kind.1, ephemeral, bound]));
    ChaCha20Poly1305::new_from_slice(&key[..]).ok()
}

fn open(kind: Kind, private: &Key, bound: &Key, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let (start, sealed) = sealed.split_at_checked(HEAD)?;
    let ephemeral: Key = start[5..].try_into().ok()?;
    if start != head(kind, &ephemeral) {
        return None;
    }
    let cipher = cipher(kind, private, &ephemeral, &ephemeral, bound)?;
    cipher.decrypt(&[0u8; 12].into(), Payload { msg: sealed, aad: start }).ok().map(Zeroizing::new)
}

fn step(length: usize) -> Option<usize> {
    match length {
        0..=4096 => Some(4096),
        4097..=16384 => Some(16384),
        16385..=65536 => Some(65536),
        _ => Some(length.next_multiple_of(131_072)).filter(|n| *n <= PLAIN_MAX),
    }
}

/// `None` when it is too large.
pub fn seal_item(channel: &Key, json: &[u8], picture: &[u8]) -> Option<Vec<u8>> {
    let mut private = Secret::new([0; 32]);
    szfriends_crypto::random_bytes(&mut private[..]);
    seal_item_with(&private, channel, json, picture)
}

pub(super) fn seal_item_with(private: &Key, channel: &Key, json: &[u8], picture: &[u8]) -> Option<Vec<u8>> {
    let size = step(8 + json.len() + picture.len())?;
    let mut plain = Zeroizing::new(Vec::with_capacity(size));
    for part in [json, picture] {
        plain.extend_from_slice(&(part.len() as u32).to_be_bytes());
        plain.extend_from_slice(part);
    }
    plain.resize(size, 0);
    let ephemeral = x25519_public(private);
    let head = head(ITEM, &ephemeral);
    let cipher = cipher(ITEM, private, channel, &ephemeral, channel)?;
    let sealed = cipher.encrypt(&[0u8; 12].into(), Payload { msg: &plain, aad: &head }).ok()?;
    Some([&head[..], &sealed].concat())
}

/// What a sealed item holds, its JSON also as it was written.
pub struct Opened {
    pub json: Vec<u8>,
    pub content: serde_json::Value,
    pub picture: Vec<u8>,
}

pub fn open_item(private: &Key, item: &[u8]) -> Option<Opened> {
    let plain = open(ITEM, private, &x25519_public(private), item)?;
    if step(plain.len()) != Some(plain.len()) {
        return None;
    }
    let part = |at: usize| {
        let length = u32::from_be_bytes(plain.get(at..at + 4)?.try_into().ok()?) as usize;
        let end = (at + 4).checked_add(length)?;
        Some((plain.get(at + 4..end)?, end))
    };
    let (json, at) = part(0)?;
    let (picture, at) = part(at)?;
    let content: serde_json::Value = serde_json::from_slice(json).ok()?;
    let known = content["v"] == 1 && content["image"].is_object() != picture.is_empty();
    (known && plain[at..].iter().all(|b| *b == 0)).then(|| Opened {
        json: json.to_vec(),
        content,
        picture: picture.to_vec(),
    })
}

/// The id the relay gives these bytes.
pub fn item_id(item: &[u8]) -> String {
    super::hex(&Sha256::digest(item)[..16])
}

/// A channel's private key, and what it proves to the relay.
#[derive(Clone)]
pub struct Reader {
    pub key: Secret,
    proof: std::sync::Arc<Identity>,
}

impl Reader {
    pub fn new(key: Secret) -> Self {
        let seed = Zeroizing::new(szfriends_crypto::blake2b::<32>(Some(&key[..]), &[b"SZFriends feedback reader v1"]));
        // Only its signing half is used.
        let proof = std::sync::Arc::new(Identity::from_secrets(&seed, &seed));
        Self { key, proof }
    }
    pub fn channel(&self) -> Key {
        x25519_public(&self.key)
    }
    /// Proves to the host that `device` reads the channel.
    pub fn wake_proof(&self, device: &[u8; 32]) -> String {
        b64::encode_url(&self.proof.sign(hex::encode(device).as_bytes(), "SZFriends feedback wake v1\n"))
    }
    pub fn authorization(&self, method: &str, path: &str, ms: i64) -> String {
        let signature = self.proof.sign(format!("{method}\n{path}\n{ms}").as_bytes(), "SZFriends feedback call v1\n");
        format!("SZFeedback {ms}.{}", b64::encode_url(&signature))
    }
}

const POST_DOMAIN: &str = "SZFriends feedback post v1\n";
/// How a post's JSON ends, around the channel's and the device's signature.
const PROOF: [&str; 3] = [",\"proof\":{\"channel\":\"", "\",\"device\":\"", "\"}}"];
const SIGNATURE_TEXT: usize = 86;

fn post_message(channel: &Key, ephemeral: &[u8], json: &[u8], picture: &[u8]) -> Vec<u8> {
    [&channel[..], ephemeral, &Sha256::digest(json)[..], &Sha256::digest(picture)[..]].concat()
}

/// A post: `json` (an object) signed as one who holds the channel's key and as `device`. `None` when it is too large.
pub fn seal_post(reader: &Reader, device: &Identity, json: &[u8], picture: &[u8]) -> Option<Vec<u8>> {
    let mut private = Secret::new([0; 32]);
    szfriends_crypto::random_bytes(&mut private[..]);
    let channel = reader.channel();
    let message = post_message(&channel, &x25519_public(&private), json, picture);
    let [start, middle, end] = PROOF;
    let by = |identity: &Identity| b64::encode_url(&identity.sign(&message, POST_DOMAIN));
    let proof = [start, &by(&reader.proof), middle, &by(device), end].concat();
    let signed = [json.strip_suffix(b"}")?, proof.as_bytes()].concat();
    seal_item_with(&private, &channel, &signed, picture)
}

/// Whether someone who holds the channel's key wrote `opened` (from `item`) with the device `key`.
pub fn is_post(reader: &Reader, item: &[u8], opened: &Opened, key: &Key) -> bool {
    let signatures = || {
        let [start, middle, end] = PROOF.map(str::as_bytes);
        let at = opened.json.len().checked_sub(start.len() + middle.len() + end.len() + 2 * SIGNATURE_TEXT)?;
        let (json, proof) = opened.json.split_at(at);
        let (channel, proof) = proof.strip_prefix(start)?.split_at(SIGNATURE_TEXT);
        let (device, proof) = proof.strip_prefix(middle)?.split_at(SIGNATURE_TEXT);
        let read = |text: &[u8]| b64::decode_url(std::str::from_utf8(text).ok()?, 64);
        (proof == end).then_some(())?;
        Some(([json, b"}"].concat(), read(channel)?, read(device)?))
    };
    let (Some((json, channel, device)), Some(ephemeral)) = (signatures(), item.get(5..HEAD)) else { return false };
    let message = post_message(&reader.channel(), ephemeral, &json, &opened.picture);
    verify(&channel, &message, POST_DOMAIN, &reader.proof.public_key()) && verify(&device, &message, POST_DOMAIN, key)
}

pub const GRANT_PATH: &str = "/v1/feedback/grant";

pub fn grant_authorization(identity: &Identity, ms: i64) -> String {
    let signature = identity.sign(format!("GET\n{GRANT_PATH}\n{ms}").as_bytes(), "SZFriends feedback grant v1\n");
    format!("SZFeedbackGrant {}.{ms}.{}", b64::encode_url(&identity.public_key()), b64::encode_url(&signature))
}

/// The reader link in a grant sealed to this identity.
pub fn open_grant(identity: &Identity, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    // The signing seed's place in the key-store item (`Identity::secret_item`).
    let item = identity.secret_item();
    let hash = Zeroizing::new(<[u8; 64]>::from(Sha512::digest(item.get(5..37)?)));
    let private = Secret::new(hash[..32].try_into().ok()?);
    open(GRANT, &private, &identity.public_key(), sealed)
}

pub struct Link {
    pub host: String,
    pub name: String,
    pub key: Secret,
}

/// One spelling of each byte: what must be encoded is, in either case of hex.
fn decoded(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => {
                let digit = |b: Option<u8>| (b? as char).to_digit(16);
                out.push((digit(bytes.next())? * 16 + digit(bytes.next())?) as u8);
            }
            b if b.is_ascii_alphanumeric() || b"-._~:/".contains(&b) => out.push(b),
            _ => return None,
        }
    }
    String::from_utf8(out).ok()
}

pub fn parse_link(link: &str, loopback: bool) -> Option<Link> {
    if link.len() > 2048 {
        return None;
    }
    let (mut version, mut host, mut name, mut key) = (None, None, None, None);
    for field in link.strip_prefix("szchat://channel?")?.split('&') {
        let (field, value) = field.split_once('=')?;
        let slot = match field {
            "v" => &mut version,
            "host" => &mut host,
            "name" => &mut name,
            "key" => &mut key,
            _ => return None,
        };
        if slot.replace(Zeroizing::new(decoded(value)?)).is_some() {
            return None;
        }
    }
    let (host, name) = (host?, name?);
    let named = (1..=64).contains(&name.chars().count()) && name.trim() == name.as_str() && super::clean(&name, false) == *name;
    if version?.as_str() != "1" || Origin::parse(&host, loopback).is_none() || !named {
        return None;
    }
    let bytes = Zeroizing::new(b64::decode_url(&key?, 32)?);
    Some(Link { host: host.to_string(), name: name.to_string(), key: Secret::new(bytes[..].try_into().ok()?) })
}
