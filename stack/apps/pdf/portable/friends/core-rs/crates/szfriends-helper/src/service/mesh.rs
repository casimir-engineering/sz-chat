//! Local relay settings and admission control shared by all radio adapters.
//! A forwarded packet never becomes a local chat, receipt or sender identity.
use super::{State, Store};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};
use szfriends_core::intents::IntentError;

pub(super) fn chat_app(app: &str) -> bool {
    matches!(app, "app.shenzhen.messenger" | "app.shenzhen.szchat" | "app.shenzhen.szchat.local")
}

const CONFIG: &str = "szchat.relay.v1";
const SEEN: usize = 2048;

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub debug: bool,
    pub friends: bool,
    pub bitchat: bool,
    pub hops: u8,
    pub picture_kib: usize,
    pub budget_kib_hour: usize,
}
impl Default for Settings {
    fn default() -> Self {
        Self { debug: false, friends: true, bitchat: true, hops: 4, picture_kib: 64, budget_kib_hour: 1024 }
    }
}
impl Settings {
    pub fn json(self) -> Value {
        json!({"debug":self.debug,"friends":self.friends,"bitchat":self.bitchat,"hops":self.hops,
           "picture_kib":self.picture_kib,"budget_kib_hour":self.budget_kib_hour})
    }
    fn update(mut self, fields: &Value) -> Option<Self> {
        if let Some(v) = fields.get("debug") {
            self.debug = v.as_bool()?;
        }
        if let Some(v) = fields.get("friends") {
            self.friends = v.as_bool()?;
        }
        if let Some(v) = fields.get("bitchat") {
            self.bitchat = v.as_bool()?;
        }
        if let Some(v) = fields.get("hops") {
            self.hops = v.as_u64()?.try_into().ok()?;
        }
        if let Some(v) = fields.get("picture_kib") {
            self.picture_kib = v.as_u64()?.try_into().ok()?;
        }
        if let Some(v) = fields.get("budget_kib_hour") {
            self.budget_kib_hour = v.as_u64()?.try_into().ok()?;
        }
        ((1..=7).contains(&self.hops) && self.picture_kib <= 256 && (16..=16384).contains(&self.budget_kib_hour))
            .then_some(self)
    }
}

pub(super) struct Relay {
    pub settings: Settings,
    seen: HashSet<[u8; 32]>,
    expiry: VecDeque<(Instant, [u8; 32])>,
    usage: VecDeque<(Instant, usize)>,
    used: usize,
}
impl Relay {
    pub fn load(store: &Store) -> Self {
        super::message_info::install(store);
        let settings = match store
            .connection()
            .query_row("SELECT value FROM meta WHERE key=?1", [CONFIG], |r| r.get::<_, String>(0))
        {
            Err(rusqlite::Error::QueryReturnedNoRows) => Settings::default(),
            stored => stored
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| Settings::default().update(&v))
                .unwrap_or(Settings { friends: false, bitchat: false, ..Settings::default() }),
        };
        Self { settings, seen: HashSet::new(), expiry: VecDeque::new(), usage: VecDeque::new(), used: 0 }
    }
    // One aggregate budget across links. Minute buckets avoid a timer per packet.
    pub fn charge(&mut self, now: Instant, bytes: usize) -> bool {
        while self.usage.front().is_some_and(|(t, _)| now.duration_since(*t) >= Duration::from_secs(3660)) {
            self.used -= self.usage.pop_front().unwrap().1;
        }
        if bytes.saturating_add(self.used) > self.settings.budget_kib_hour * 1024 {
            return false;
        }
        if let Some((_, amount)) =
            self.usage.back_mut().filter(|(t, _)| now.duration_since(*t) < Duration::from_secs(60))
        {
            *amount += bytes;
        } else {
            self.usage.push_back((now, bytes));
        }
        self.used += bytes;
        true
    }
    fn bitchat(&mut self, request: &Value, now: Instant, wall_ms: u64) -> Option<Value> {
        if !self.settings.bitchat {
            return None;
        }
        let fanout = request["fanout"].as_u64()?;
        let encoded = request["packet"].as_str()?;
        if !(1..=16).contains(&fanout) || encoded.len() > 5464 {
            return None;
        }
        let mut bytes = STANDARD.decode(encoded).ok()?;
        let tag = bitchat_id(&bytes, wall_ms)?;
        while self.expiry.front().is_some_and(|(until, _)| *until <= now) {
            self.seen.remove(&self.expiry.pop_front()?.1);
        }
        if self.seen.contains(&tag) || !self.charge(now, bytes.len() * fanout as usize) {
            return None;
        }
        if self.seen.len() >= SEEN {
            self.seen.remove(&self.expiry.pop_front()?.1);
        }
        self.seen.insert(tag);
        self.expiry.push_back((now + Duration::from_secs(300), tag));
        bytes[2] = (bytes[2] - 1).min(self.settings.hops.saturating_sub(1));
        let mut jitter = [0u8; 1];
        szfriends_crypto::random_bytes(&mut jitter);
        Some(json!({"packet":STANDARD.encode(&bytes),"delay_ms":10+jitter[0]%61}))
    }
}

// Upstream GroupMessageEnvelope carries its authentication tag inside
// field 4. The outer packet is normally unsigned.
fn group_envelope(mut data: &[u8]) -> bool {
    let mut fields = 0u8;
    while !data.is_empty() {
        if data.len() < 3 {
            return false;
        }
        let kind = data[0];
        let n = u16::from_be_bytes([data[1], data[2]]) as usize;
        let Some(value) = data.get(3..3 + n) else { return false };
        if !matches!((kind, n), (1, 16) | (2, 4) | (3, 12) | (4, 17..)) && !(kind == 5 && value == [1]) {
            return false;
        }
        if fields & (1 << kind) != 0 {
            return false;
        }
        fields |= 1 << kind;
        data = &data[3 + n..];
    }
    fields & 30 == 30
}

// BitChat v1/v2 network byte order. Preserve signed bytes and original padding.
// Public chat, plain file transfers and discovery are never eligible. Relays
// classify opaque packets by type; only the endpoint can authenticate content.
fn bitchat_id(b: &[u8], wall_ms: u64) -> Option<[u8; 32]> {
    if b.len() < 22 || b.len() > 4096 || !(1..=7).contains(&b[2]) {
        return None;
    }
    let (header, len) = match b[0] {
        1 => (14, u16::from_be_bytes(b[12..14].try_into().ok()?) as usize),
        2 => (16, u32::from_be_bytes(b[12..16].try_into().ok()?) as usize),
        _ => return None,
    };
    let flags = b[11];
    if flags & !0x0b != 0 || flags & 8 != 0 && b[0] != 2 || len > 4096 {
        return None;
    }
    let timestamp = u64::from_be_bytes(b[3..11].try_into().ok()?);
    if timestamp.abs_diff(wall_ms) > 300_000 {
        return None;
    }
    let mut start = header + 8 + if flags & 1 != 0 { 8 } else { 0 };
    if flags & 8 != 0 {
        let hops = *b.get(start)? as usize;
        if !(1..=7).contains(&hops) {
            return None;
        }
        start += 1 + hops * 8;
    }
    let end = start + len;
    let payload = b.get(start..end)?;
    let extra = b.get(end + if flags & 2 != 0 { 64 } else { 0 }..)?;
    if !extra.is_empty()
        && (extra.len() > 255 || b.len() % 256 != 0 || !extra.iter().all(|x| *x as usize == extra.len()))
    {
        return None;
    }
    match b[1] {
        0x10 if flags & 1 != 0 && len >= 32 => (),               // Noise handshake
        0x11 if flags & 1 != 0 && len >= 16 => (),               // encrypted Noise data
        0x25 if flags & 1 == 0 && group_envelope(payload) => (), // encrypted group
        0x20 if payload.len() > 13 && matches!(payload[12], 0x10 | 0x11 | 0x25) => {
            let index = u16::from_be_bytes([payload[8], payload[9]]);
            let count = u16::from_be_bytes([payload[10], payload[11]]);
            if index >= count || count > 1024 {
                return None;
            }
        }
        _ => return None,
    }
    let mut hash = Sha256::new();
    hash.update(&b[..2]);
    hash.update(&b[3..11]);
    hash.update(&b[header..header + 8]);
    hash.update(payload);
    Some(hash.finalize().into())
}

impl State {
    pub(super) fn mesh_intent(&mut self, kind: &str, request: &Value) -> super::intents::Answer {
        if self.removed_computer() {
            return Err(IntentError::new("not_allowed"));
        }
        if kind == "message_info" {
            return self.message_info(request);
        }
        if kind == "mark_group_read" {
            return self.mark_group_read(request);
        }
        if kind == "relay_bitchat" {
            if self.calls.using_media() {
                return Ok(json!({}));
            }
            return Ok(self
                .mesh
                .bitchat(request, Instant::now(), (szfriends_core::store::unix_now() * 1000.0) as u64)
                .unwrap_or_else(|| json!({})));
        }
        let next = self.mesh.settings.update(request).ok_or_else(|| IntentError::new("invalid_field"))?;
        let data = next.json();
        let tx = self.store.connection().unchecked_transaction().map_err(|_| IntentError::new("internal"))?;
        if self.mesh.settings.debug && !next.debug {
            tx.execute("DELETE FROM message_nodes", []).map_err(|_| IntentError::new("internal"))?;
            tx.execute("UPDATE message_routes SET nodes=NULL WHERE nodes IS NOT NULL", [])
                .map_err(|_| IntentError::new("internal"))?;
        }
        tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES (?1,?2)", [CONFIG, &data.to_string()])
            .map_err(|_| IntentError::new("internal"))?;
        tx.commit().map_err(|_| IntentError::new("internal"))?;
        #[cfg(feature = "online")]
        if !next.friends || next.hops < self.mesh.settings.hops || next.picture_kib < self.mesh.settings.picture_kib {
            self.radio_mesh = Default::default();
        }
        self.mesh.settings = next;
        self.changed();
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // BitFoundation 7f70a62b, BitchatPacket.toBinaryData(), versions 1 and 2.
    // The group payload is a GroupMessageEnvelope using a test-only ChaChaPoly key.
    const FRAMES:[&str;4]=[
        "AREFAAABmcgswAABADgBAgMEBQYHCAsMDQ4PEBESBAUGBwgJCgsMDQ4P9lVpNvh0+xyes5AL9AleBkrT9JATmUTgE7OaOnhhgJJYeMyMXnvND2D+Zxeqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqg==",
        "ASUFAAABmcgswAAAAFgBAgMEBQYHCAEAEAABAgMEBQYHCAkKCwwNDg8CAAQAAAABAwAMBAUGBwgJCgsMDQ4PBAAs9lVpNvh0+xyes5AL9AleBkrT9JATmUTgE7OaOnhhgJJYeMyMXnvND2D+ZxeSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkg==",
        "AhEFAAABmcgswAABAAAAOAECAwQFBgcICwwNDg8QERIEBQYHCAkKCwwNDg/2VWk2+HT7HJ6zkAv0CV4GStP0kBOZROATs5o6eGGAklh4zIxee80PYP5nF6ioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKioqA==",
        "AiUFAAABmcgswAAAAAAAWAECAwQFBgcIAQAQAAECAwQFBgcICQoLDA0ODwIABAAAAAEDAAwEBQYHCAkKCwwNDg8EACz2VWk2+HT7HJ6zkAv0CV4GStP0kBOZROATs5o6eGGAklh4zIxee80PYP5nF5CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkA==",
    ];
    const TIME: u64 = 1760000000000;
    #[test]
    fn upstream_bitchat_frames_preserve_payload_and_padding() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path()).unwrap();
        let now = Instant::now();
        let mut relay = Relay::load(&store);
        assert!(!relay.settings.debug && relay.settings.bitchat && relay.settings.friends);
        for frame in FRAMES {
            let req = json!({"packet":frame,"fanout":2});
            let mut expected = STANDARD.decode(frame).unwrap();
            expected[2] = 3;
            let out = relay.bitchat(&req, now, TIME).unwrap();
            assert_eq!(out["packet"], STANDARD.encode(&expected));
            assert!(relay.bitchat(&json!({"packet":out["packet"],"fanout":1}), now, TIME).is_none());
            for kind in [1, 2, 3, 0x22, 0xff] {
                expected[1] = kind;
                assert!(bitchat_id(&expected, TIME).is_none());
            }
            let mut data = STANDARD.decode(frame).unwrap();
            assert!(bitchat_id(&data, TIME + 300001).is_none());
            data[2] = 0;
            assert!(bitchat_id(&data, TIME).is_none());
            data[2] = 1;
            data[255] ^= 1;
            assert!(bitchat_id(&data, TIME).is_none());
            for len in 0..data.len() {
                let _ = bitchat_id(&data[..len], TIME);
            }
        }
        assert_eq!(relay.used, 4 * 256 * 2);
        relay.settings.budget_kib_hour = 16;
        assert!(relay.charge(now, 14 * 1024));
        assert!(!relay.charge(now, 1));
        assert!(relay.charge(now + Duration::from_secs(3660), 16 * 1024));
    }
    #[test]
    fn bad_settings_and_invalid_fragments() {
        let settings = Settings::default();
        for update in [
            json!({"hops":0}),
            json!({"hops":8}),
            json!({"picture_kib":257}),
            json!({"debug":1}),
            json!({"budget_kib_hour":0}),
        ] {
            assert!(settings.update(&update).is_none())
        }
        let mut frame = STANDARD.decode(FRAMES[0]).unwrap();
        frame[1] = 0x20;
        frame[38..43].copy_from_slice(&[0, 0, 0, 2, 0x11]);
        assert!(bitchat_id(&frame, TIME).is_some());
        frame[39] = 2;
        assert!(bitchat_id(&frame, TIME).is_none());
        frame[39] = 1;
        frame[42] = 2;
        assert!(bitchat_id(&frame, TIME).is_none());
    }
}
