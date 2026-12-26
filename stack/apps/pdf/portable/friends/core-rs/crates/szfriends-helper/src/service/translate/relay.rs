//! Our own server's translations (sz-translate/PROTOCOL.md § Our server): the texts sealed to the translating process
//! there, which has a model beside it and hands them to nobody. Nothing says who asks, in which chat, or who wrote them.
use super::Piece;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::time::Duration;
use szfriends_crypto::noise::{checked_x25519, x25519_public};
use szfriends_online::b64;
use szfriends_online::host::https::{Call, Cancel, Http, Origin, Roots};
use zeroize::Zeroizing;

type Key = [u8; 32];

const ENV_TEST_HOST: &str = "SZFRIENDS_TEST_TRANSLATE_HOST";
const ENV_TEST_KEY: &str = "SZFRIENDS_TEST_TRANSLATE_KEY";
const ASK: &[u8; 5] = b"SZTR\x01";
const ANSWER: &[u8; 5] = b"SZTA\x01";
const STEPS: [usize; 4] = [1024, 4096, 16_384, 65_536];

/// Where it is, and the public half of the key texts are sealed to. The other half never left that server.
const HOST: &str = "https://friends-iroh.numberslabs.com";
const KEY: &str = "QUfghurvMNusMPKP6BK_VqNJf86q-hcdJcf5pt2P9Ds";

#[derive(Clone)]
pub(super) struct Config {
    origin: Origin,
    key: Key,
}

impl Config {
    pub fn load() -> Option<Self> {
        let test_home = std::env::var_os(crate::state::ENV_STATE_DIR).is_some();
        let (host, key) = match test_home {
            true => (std::env::var(ENV_TEST_HOST).ok()?, std::env::var(ENV_TEST_KEY).ok()?),
            false => (HOST.to_owned(), KEY.to_owned()),
        };
        Some(Self { origin: Origin::parse(&host, test_home)?, key: b64::decode_url(&key, 32)?.try_into().ok()? })
    }

    pub fn client(&self) -> (Http, Cancel) {
        let cancel = Cancel::default();
        (self.client_of(&cancel), cancel)
    }

    pub fn client_of(&self, cancel: &Cancel) -> Http {
        Http::new(self.origin.clone(), Roots::System, cancel.clone())
    }
}

/// What the server takes to translate `text`: 10 for a Chinese character. The same count as there.
pub(super) fn cost(text: &str) -> usize {
    text.chars()
        .map(|c| {
            if c < '\u{250}' {
                3
            } else if c < '\u{2e80}' {
                5
            } else {
                10
            }
        })
        .sum()
}

/// More is not translated: about 600 Chinese characters or 2,000 Latin letters.
pub(super) const LONGEST: usize = 6000;

/// HKDF-SHA256, one block.
fn cipher(shared: &Key, what: &str, ephemeral: &Key, relay: &Key) -> Option<ChaCha20Poly1305> {
    let mac = |key: &[u8], parts: &[&[u8]]| {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).ok()?;
        parts.iter().for_each(|part| mac.update(part));
        Some(Zeroizing::new(<[u8; 32]>::from(mac.finalize().into_bytes())))
    };
    let root = mac(b"SZFriends translate v1", &[shared])?;
    ChaCha20Poly1305::new_from_slice(&mac(&root[..], &[what.as_bytes(), ephemeral, relay, &[1]])?[..]).ok()
}

fn padded(json: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let size = *STEPS.iter().find(|s| **s >= json.len() + 4)?;
    let mut plain = Zeroizing::new(Vec::with_capacity(size));
    plain.extend_from_slice(&(json.len() as u32).to_be_bytes());
    plain.extend_from_slice(json);
    plain.resize(size, 0);
    Some(plain)
}

pub(super) struct Sealed {
    bytes: Vec<u8>,
    answer: ChaCha20Poly1305,
    pub wait: Duration,
}

pub(super) fn seal(config: &Config, pieces: &[Piece]) -> Option<Sealed> {
    let texts: Vec<Value> = pieces.iter().map(|p| json!({"from":p.from,"text":p.words})).collect();
    let json = serde_json::to_vec(
        &json!({"v":1,"to":pieces.first()?.to,"asked":pieces.iter().any(|p| p.asked),"texts":texts}),
    )
    .ok()?;
    let mut private = Zeroizing::new([0u8; 32]);
    szfriends_crypto::random_bytes(&mut private[..]);
    let ephemeral = x25519_public(&private);
    let shared = checked_x25519(&private, &config.key)?;
    let head = [&ASK[..], &ephemeral].concat();
    let plain = padded(&json)?;
    let sealed = cipher(&shared, "request", &ephemeral, &config.key)?
        .encrypt(&[0u8; 12].into(), Payload { msg: &plain, aad: &head })
        .ok()?;
    let answer = cipher(&shared, "answer", &ephemeral, &config.key)?;
    // Until it is our turn there, and then the longest text.
    Some(Sealed { bytes: [head, sealed].concat(), answer, wait: Duration::from_secs(120) })
}

/// Why there is no translation, and how many seconds the relay asks to wait.
pub(super) type Refusal = (&'static str, u64);

/// Blocks: run it off the service's thread.
pub(super) fn ask(http: &mut Http, sealed: &Sealed) -> Result<Vec<String>, Refusal> {
    let call = Call {
        method: "POST",
        path: "/v1/translate",
        authorization: None,
        body: Some(&sealed.bytes),
        wait: sealed.wait,
        max: 256 * 1024,
    };
    let answer = http.call(&call).map_err(|_| ("offline", 15))?;
    if answer.status != 200 {
        let wait = answer.retry_after.unwrap_or(60).clamp(10, 86_400);
        let said: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
        return Err(match said["error"].as_str() {
            Some("day") => ("day", wait),
            Some("long") => ("long", 0),
            Some("invalid") => ("failed", 0),
            _ => ("busy", wait),
        });
    }
    let read = || -> Option<Vec<String>> {
        let plain = sealed.answer.decrypt(&[0u8; 12].into(), Payload { msg: &answer.body, aad: ANSWER }).ok()?;
        let plain = Zeroizing::new(plain);
        let length = u32::from_be_bytes(plain.get(..4)?.try_into().ok()?) as usize;
        let read: Value = serde_json::from_slice(plain.get(4..4usize.checked_add(length)?)?).ok()?;
        read["texts"].as_array()?.iter().map(|t| Some(t.as_str().unwrap_or("").to_owned())).collect()
    };
    read().ok_or(("failed", 0))
}
