//! Foreground public chat only. Interoperates with BitFoundation BinaryProtocol
//! (Unlicense) and bitchat-android BinaryProtocol (MIT). No SZ identity or routing.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use miniz_oxide::inflate::{
    core::{decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF, DecompressorOxide},
    TINFLStatus,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

type Id = [u8; 8];
type Answer<T> = Result<T, &'static str>;
const BAD: &str = "invalid_packet";
const UNAVAILABLE: &str = "unavailable";
const ANNOUNCE: u8 = 1;
const MESSAGE: u8 = 2;
const FRAGMENT: u8 = 0x20;
const MAX_ANNOUNCE_BODY: usize = 4 * 1024;
const MAX_FRAGMENT_BODY: usize = 512;
const MAX_ASSEMBLED_ANNOUNCE: usize = 1024;
const MAX_ANNOUNCE_CHUNKS: usize = 16;
const MAX_ANNOUNCE_ASSEMBLIES: usize = 16;
const FRAGMENT_LIFETIME: Duration = Duration::from_secs(10);
const BROADCAST: Id = [255; 8];
const MINUTE: u64 = 60_000;

pub(super) struct Line {
    pub id: String,
    pub nickname: String,
    pub text: String,
}

struct Peer {
    key: VerifyingKey,
    nickname: String,
    announced: u64,
    accepted: Instant,
}

struct AnnounceAssembly {
    started: Instant,
    stamp: u64,
    bytes: usize,
    chunks: Vec<Option<Vec<u8>>>,
}

pub(super) struct Wire {
    nickname: String,
    noise_public: [u8; 32],
    key: SigningKey,
    last: u64,
    peers: HashMap<Id, Peer>,
    seen: VecDeque<[u8; 32]>,
    // Unauthenticated and bounded separately from the verified peer table.
    fragments: HashMap<(Id, Id), AnnounceAssembly>,
}

fn now() -> Answer<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| UNAVAILABLE)?
        .as_millis() as u64)
}

fn peer_id(public: &[u8; 32]) -> Id {
    Sha256::digest(public)[..8]
        .try_into()
        .expect("eight-byte prefix")
}

fn valid(s: &str, limit: usize, multiline: bool) -> bool {
    s.len() <= limit
        && !s.trim().is_empty()
        && !s.chars().any(|c| {
            (c.is_control() && !(multiline && c == '\n'))
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                || (!multiline && matches!(c, '\u{2028}' | '\u{2029}'))
        })
}

// Both upstream encoders sign a TTL-zero unsigned frame with legacy block
// selection and one-byte padding. The actual BLE frame need not be padded.
fn preimage(frame: &[u8]) -> Vec<u8> {
    let mut bytes = frame.to_vec();
    bytes[2] = 0;
    bytes[11] &= !2;
    if let Some(size) = [256, 512, 1024, 2048]
        .into_iter()
        .find(|n| *n >= bytes.len() + 16)
    {
        if let Ok(pad) = u8::try_from(size - bytes.len()) {
            bytes.resize(size, pad);
        }
    }
    bytes
}

fn inflate_body(wire: &[u8], limit: usize) -> Answer<Vec<u8>> {
    let [high, low, stream @ ..] = wire else { return Err(BAD) };
    let size = usize::from(u16::from_be_bytes([*high, *low]));
    if stream.is_empty() || !(1..=limit).contains(&size) {
        return Err(BAD);
    }
    let mut body = vec![0; size];
    // Upstream v1 senders use raw DEFLATE. Require one complete stream at its declared size.
    let decoded = decompress(
        &mut DecompressorOxide::new(),
        stream,
        &mut body,
        0,
        TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if decoded != (TINFLStatus::Done, stream.len(), size) {
        return Err(BAD);
    }
    Ok(body)
}

fn announcement(mut data: &[u8], sender: Id, announced: u64) -> Answer<Peer> {
    let (mut nickname, mut noise, mut signing) = (None, None, None);
    while !data.is_empty() {
        let &[tag, len, ..] = data else {
            return Err(BAD);
        };
        let field = data.get(2..2 + len as usize).ok_or(BAD)?;
        data = &data[2 + field.len()..];
        match tag {
            1 if nickname.is_none() => {
                let name = std::str::from_utf8(field).map_err(|_| BAD)?;
                if !valid(name, 255, false) {
                    return Err(BAD);
                }
                nickname = Some(name.to_owned());
            }
            2 if noise.is_none() => noise = Some(peer_id(field.try_into().map_err(|_| BAD)?)),
            3 if signing.is_none() => {
                signing = Some(
                    VerifyingKey::from_bytes(field.try_into().map_err(|_| BAD)?)
                        .map_err(|_| BAD)?,
                )
            }
            1..=3 => return Err(BAD),
            _ => {}
        }
    }
    if noise != Some(sender) {
        return Err(BAD);
    }
    Ok(Peer {
        key: signing.ok_or(BAD)?,
        nickname: nickname.ok_or(BAD)?,
        announced,
        accepted: Instant::now(),
    })
}

impl Wire {
    pub(super) fn new(nickname: &str) -> Answer<Self> {
        if !valid(nickname, 32, false) {
            return Err("invalid_nickname");
        }
        let mut seed = Zeroizing::new([0; 32]);
        getrandom::fill(&mut seed[..]).map_err(|_| UNAVAILABLE)?;
        let key = SigningKey::from_bytes(&seed);
        getrandom::fill(&mut seed[..]).map_err(|_| UNAVAILABLE)?;
        let noise_public = x25519_dalek::x25519(*seed, x25519_dalek::X25519_BASEPOINT_BYTES);
        Ok(Self {
            nickname: nickname.into(),
            noise_public,
            key,
            last: 0,
            peers: HashMap::new(),
            seen: VecDeque::new(),
            fragments: HashMap::new(),
        })
    }

    fn encode(&mut self, kind: u8, body: &[u8]) -> Answer<Vec<u8>> {
        self.last = now()?.max(self.last.saturating_add(1));
        let mut bytes = vec![1, kind, 7];
        bytes.extend(self.last.to_be_bytes());
        bytes.push(if kind == MESSAGE { 3 } else { 2 });
        bytes.extend((body.len() as u16).to_be_bytes());
        bytes.extend(peer_id(&self.noise_public));
        if kind == MESSAGE {
            bytes.extend(BROADCAST)
        }
        bytes.extend_from_slice(body);
        let signature = self.key.sign(&preimage(&bytes));
        bytes.extend(signature.to_bytes());
        Ok(bytes)
    }

    pub(super) fn announce(&mut self) -> Answer<Vec<u8>> {
        let mut body = vec![1, self.nickname.len() as u8];
        body.extend(self.nickname.as_bytes());
        body.extend([2, 32]);
        body.extend(self.noise_public);
        body.extend([3, 32]);
        body.extend(self.key.verifying_key().to_bytes());
        self.encode(ANNOUNCE, &body)
    }

    pub(super) fn send(&mut self, text: &str) -> Answer<(Vec<u8>, Line)> {
        if !valid(text, 96, true) {
            return Err("invalid_text");
        }
        let bytes = self.encode(MESSAGE, text.as_bytes())?;
        let id = hex::encode(Sha256::digest(&bytes[bytes.len() - 64..]));
        Ok((
            bytes,
            Line {
                id,
                nickname: self.nickname.clone(),
                text: text.into(),
            },
        ))
    }

    pub(super) fn receive(&mut self, packet: &[u8]) -> Answer<Option<Line>> {
        if !(22..=512).contains(&packet.len()) {
            return Err(BAD);
        }
        if !self.fragments.is_empty() {
            let arrived = Instant::now();
            self.fragments.retain(|_, assembly| arrived.duration_since(assembly.started) < FRAGMENT_LIFETIME);
        }
        if packet[0] == 1 && packet[1] == FRAGMENT {
            self.receive_announce_fragment(packet)?;
            return Ok(None);
        }
        self.receive_signed(packet)
    }

    fn receive_announce_fragment(&mut self, packet: &[u8]) -> Answer<()> {
        // The upstream public v1 fragment envelopes are unsigned and unpadded.
        let flags = packet[11];
        if !matches!(flags, 0 | 1 | 4 | 5) {
            return Ok(());
        }
        let start = if flags & 1 != 0 {
            if packet.get(22..30).ok_or(BAD)? != BROADCAST.as_slice() {
                return Ok(());
            }
            30
        } else {
            22
        };
        let end = start + usize::from(u16::from_be_bytes([packet[12], packet[13]]));
        if end != packet.len() {
            return Err(BAD);
        }
        let sender: Id = packet[14..22].try_into().map_err(|_| BAD)?;
        let stamp = u64::from_be_bytes(packet[3..11].try_into().map_err(|_| BAD)?);
        let clock = now()?;
        if sender == peer_id(&self.noise_public)
            || clock.saturating_sub(stamp) > 10 * MINUTE
            || stamp.saturating_sub(clock) > 10 * MINUTE
            || self.peers.get(&sender).is_some_and(|peer| stamp <= peer.announced)
        {
            return Ok(());
        }
        let wire = &packet[start..end];
        let expanded;
        let body = if flags & 4 != 0 {
            expanded = inflate_body(wire, MAX_FRAGMENT_BODY)?;
            expanded.as_slice()
        } else {
            wire
        };
        if body.len() <= 13 {
            return Err(BAD);
        }
        if body[12] != ANNOUNCE {
            return Ok(());
        }
        let id: Id = body[..8].try_into().map_err(|_| BAD)?;
        let index = usize::from(u16::from_be_bytes([body[8], body[9]]));
        let total = usize::from(u16::from_be_bytes([body[10], body[11]]));
        if !(2..=MAX_ANNOUNCE_CHUNKS).contains(&total) || index >= total {
            return Err(BAD);
        }
        let key = (sender, id);
        if self.fragments.len() == MAX_ANNOUNCE_ASSEMBLIES && !self.fragments.contains_key(&key) {
            return Ok(());
        }

        let chunk = &body[13..];
        let assembly = self.fragments.entry(key).or_insert_with(|| AnnounceAssembly {
            started: Instant::now(),
            stamp,
            bytes: 0,
            chunks: vec![None; total],
        });
        // Preserve the existing stream and its deadline on conflicting metadata or duplicates.
        if assembly.stamp != stamp || assembly.chunks.len() != total || assembly.chunks[index].is_some() {
            return Ok(());
        }
        if assembly.bytes + chunk.len() > MAX_ASSEMBLED_ANNOUNCE {
            return Ok(());
        }
        assembly.chunks[index] = Some(chunk.to_vec());
        assembly.bytes += chunk.len();
        if assembly.chunks.iter().any(Option::is_none) {
            return Ok(());
        }

        // Release storage before decoding or verifying the completed inner packet.
        let assembly = self.fragments.remove(&key).ok_or(BAD)?;
        let mut inner = Vec::with_capacity(assembly.bytes);
        for part in assembly.chunks {
            inner.extend_from_slice(&part.ok_or(BAD)?);
        }
        if inner.len() < 22 || inner[0] != 1 || inner[1] != ANNOUNCE
            || inner[3..11] != packet[3..11] || inner[14..22] != packet[14..22]
        {
            return Err(BAD);
        }
        self.receive_signed(&inner)?;
        Ok(())
    }

    fn receive_signed(&mut self, packet: &[u8]) -> Answer<Option<Line>> {
        let kind = packet[1];
        if packet[0] != 1 || !matches!(kind, ANNOUNCE | MESSAGE) {
            return Ok(None);
        }
        let flags = packet[11];
        let compressed = match flags {
            2 | 3 => false,
            6 | 7 if kind == ANNOUNCE => true,
            _ => return Ok(None),
        };
        let start = if flags & 1 != 0 {
            if packet.get(22..30).ok_or(BAD)? != BROADCAST.as_slice() {
                return Ok(None);
            }
            30
        } else {
            22
        };
        let end = start + u16::from_be_bytes([packet[12], packet[13]]) as usize;
        let signature =
            Signature::from_slice(packet.get(end..end + 64).ok_or(BAD)?).map_err(|_| BAD)?;
        let padding = &packet[end + 64..];
        if padding.iter().any(|&n| n as usize != padding.len()) {
            return Err(BAD);
        }
        let sender: Id = packet[14..22].try_into().map_err(|_| BAD)?;
        if sender == peer_id(&self.noise_public) {
            return Ok(None);
        }
        let stamp = u64::from_be_bytes(packet[3..11].try_into().map_err(|_| BAD)?);
        let clock = now()?;
        let (past, future) = if kind == ANNOUNCE { (10, 10) } else { (360, 2) };
        if clock.saturating_sub(stamp) > past * MINUTE
            || stamp.saturating_sub(clock) > future * MINUTE
        {
            return Ok(None);
        }
        let body = &packet[start..end];
        if kind == ANNOUNCE {
            let peer = if compressed {
                announcement(&inflate_body(body, MAX_ANNOUNCE_BODY)?, sender, stamp)
            } else {
                announcement(body, sender, stamp)
            }?;
            if let Some(old) = self.peers.get(&sender) {
                if peer.key != old.key || stamp <= old.announced {
                    return Ok(None);
                }
            } else if self.peers.len() >= 128 {
                // Pin identities until Leave. Never evict an existing binding to
                // admit a different sender, even after its freshness lease lapses.
                return Ok(None);
            }
            peer.key
                .verify_strict(&preimage(&packet[..end]), &signature)
                .map_err(|_| BAD)?;
            self.peers.insert(sender, peer);
            self.fragments.retain(|(origin, _), assembly| *origin != sender || assembly.stamp > stamp);
            return Ok(None);
        }
        let Some(peer) = self.peers.get(&sender) else {
            return Ok(None);
        };
        // Require both a recent signed timestamp and recent local receipt.
        // Replay of the same announcement cannot renew this lease.
        if clock.saturating_sub(peer.announced) > 10 * MINUTE
            || peer.accepted.elapsed().as_millis() > u128::from(10 * MINUTE)
        {
            return Ok(None);
        }
        let id: [u8; 32] = Sha256::digest(signature.to_bytes()).into();
        if self.seen.contains(&id) {
            return Ok(None);
        }
        peer.key
            .verify_strict(&preimage(&packet[..end]), &signature)
            .map_err(|_| BAD)?;
        let text = std::str::from_utf8(body).map_err(|_| BAD)?;
        if !valid(text, 426, true) {
            return Err(BAD);
        }
        if self.seen.len() == 512 {
            self.seen.pop_front();
        }
        self.seen.push_back(id);
        Ok(Some(Line {
            id: hex::encode(id),
            nickname: peer.nickname.clone(),
            text: text.into(),
        }))
    }
}
