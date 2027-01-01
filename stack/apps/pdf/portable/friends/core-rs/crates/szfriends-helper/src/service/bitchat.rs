//! Local IPC for the public nearby tab. This area owns no adapter or SZ identity.

use std::collections::HashMap;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use szfriends_contract::handshake::ClientInfo;

use super::bitchat_wire::{Line, Wire};

pub(super) const CAPABILITY: &str = "bitchat.public.v1";
pub(super) const INTENTS: [&str; 5] = [
    "bitchat_foreground", "bitchat_join", "bitchat_receive", "bitchat_send", "bitchat_leave",
];
const WINDOWS_HOST: bool = cfg!(all(target_os = "windows", feature = "bitchat-windows-host"));
pub(super) const SUPPORTED: bool =
    cfg!(any(target_os = "android", target_os = "ios")) || WINDOWS_HOST;

const MAX_PACKET: usize = 512;
const MAX_BASE64: usize = MAX_PACKET.div_ceil(3) * 4;

pub(super) fn allows(client: &ClientInfo) -> bool {
    let native = (cfg!(target_os = "android") && client.toolkit == "android")
        || (cfg!(target_os = "ios") && client.toolkit == "ios");
    let windows = WINDOWS_HOST
        && client.toolkit == "qt6"
        && client.app_id == "app.shenzhen.szchat";
    ((native && super::mesh::chat_app(&client.app_id)) || windows)
        && client.capabilities.contains(CAPABILITY)
}

type Result<T> = std::result::Result<T, &'static str>;

struct Joined {
    owner: u64,
    nickname: String,
    wire: Wire,
}

#[derive(Default)]
struct Foreground {
    generation: u64,
    visible: bool,
    app_background: bool,
}

#[derive(Default)]
pub(super) struct Session {
    joined: Option<Joined>,
    foregrounds: HashMap<u64, Foreground>,
}

impl Session {
    fn release(&mut self, owner: u64) {
        if self.joined.as_ref().is_some_and(|session| session.owner == owner) {
            self.joined = None;
        }
    }

    pub(super) fn disconnected(&mut self, owner: u64) {
        self.release(owner);
        self.foregrounds.remove(&owner);
    }

    /// Observe the host app's existing desktop lifecycle signal without publishing presence.
    pub(super) fn app_activity(&mut self, owner: u64, active: bool) {
        let foreground = self.foregrounds.entry(owner).or_default();
        foreground.app_background = !active;
        if !active {
            foreground.visible = false;
            self.release(owner);
        }
    }

    pub(super) fn stop(&mut self) {
        self.joined = None;
        for foreground in self.foregrounds.values_mut() {
            foreground.visible = false;
        }
    }

    pub(super) fn invalidate(&mut self, owner: u64, frame: &Value) {
        if let Some(generation) = frame["generation"].as_str().and_then(|value| generation(value).ok()) {
            let _ = self.foreground(owner, generation, false);
        }
    }

    pub(super) fn handle(&mut self, owner: u64, kind: &str, frame: &Value) -> Result<Value> {
        let generation = generation(frame["generation"].as_str().ok_or("invalid_generation")?)?;
        if kind == "bitchat_foreground" {
            let active = frame["active"].as_bool().ok_or("invalid_field")?;
            return self.foreground(owner, generation, active);
        }
        let foreground = self.foregrounds.get_mut(&owner)
            .filter(|foreground| foreground.generation == generation).ok_or("not_active")?;
        if kind == "bitchat_leave" {
            foreground.visible = false;
            self.release(owner);
            return Ok(json!({"packets": []}));
        }
        if !foreground.visible || foreground.app_background {
            return Err("not_active");
        }
        if self.joined.as_ref().is_some_and(|session| session.owner != owner) {
            return Err("busy");
        }
        match kind {
            "bitchat_join" => self.join(owner, frame["nickname"].as_str().ok_or("invalid_nickname")?),
            "bitchat_send" => {
                let session = self.joined.as_mut().ok_or("not_joined")?;
                let text = frame["text"].as_str().ok_or("invalid_text")?;
                let (packet, line) = session.wire.send(text)?;
                Ok(json!({"packets": [encode(&packet)?], "line": line_value(line, true)}))
            }
            "bitchat_receive" => {
                let session = self.joined.as_mut().ok_or("not_joined")?;
                let packet = decode(frame["packet"].as_str().ok_or("invalid_packet")?)?;
                let line = session.wire.receive(&packet)?;
                Ok(match line {
                    Some(line) => json!({"packets": [], "line": line_value(line, false)}),
                    None => json!({"packets": []}),
                })
            }
            _ => Err("unknown_intent"),
        }
    }

    fn foreground(&mut self, owner: u64, generation: u64, active: bool) -> Result<Value> {
        let foreground = self.foregrounds.entry(owner).or_default();
        // A close erects a watermark even if it beat the corresponding open to IPC.
        if generation < foreground.generation || (active && generation == foreground.generation && !foreground.visible) {
            return Err("not_active");
        }
        if active && foreground.app_background {
            foreground.generation = generation;
            foreground.visible = false;
            return Err("not_active");
        }
        let release = !active || generation != foreground.generation;
        foreground.generation = generation;
        foreground.visible = active;
        if release {
            self.release(owner);
        }
        Ok(json!({"packets": []}))
    }

    fn join(&mut self, owner: u64, nickname: &str) -> Result<Value> {
        if let Some(session) = &mut self.joined {
            return if nickname == session.nickname {
                Ok(json!({"packets": [encode(&session.wire.announce()?)?]}))
            } else {
                Err("busy")
            };
        }
        let mut wire = Wire::new(nickname)?;
        let announce = encode(&wire.announce()?)?;
        self.joined = Some(Joined { owner, nickname: nickname.to_owned(), wire });
        Ok(json!({"packets": [announce]}))
    }
}

fn generation(encoded: &str) -> Result<u64> {
    if encoded.is_empty() || encoded.len() > 20 || encoded.starts_with('0')
        || !encoded.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("invalid_generation");
    }
    encoded.parse().map_err(|_| "invalid_generation")
}

fn encode(packet: &[u8]) -> Result<String> {
    if packet.is_empty() || packet.len() > MAX_PACKET {
        return Err("unavailable");
    }
    Ok(STANDARD.encode(packet))
}

fn decode(encoded: &str) -> Result<Vec<u8>> {
    if encoded.is_empty() || encoded.len() > MAX_BASE64 {
        return Err("invalid_packet");
    }
    let packet = STANDARD.decode(encoded).map_err(|_| "invalid_packet")?;
    if packet.is_empty() || packet.len() > MAX_PACKET {
        return Err("invalid_packet");
    }
    Ok(packet)
}

fn line_value(line: Line, mine: bool) -> Value {
    json!({"id": line.id, "nickname": line.nickname, "text": line.text, "mine": mine})
}
