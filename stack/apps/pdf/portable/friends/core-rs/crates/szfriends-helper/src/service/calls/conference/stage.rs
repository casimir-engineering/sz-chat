//! Each leg brings at most one authenticated stream. Forward only fully
//! validated access units, repacketized with each viewer's own call keys.
//! Catalog entries are pseudonyms local to one room, never contact labels.
use super::*;
use video::focus::{self, Id, Source, AUTO};

const CODECS: [(u8, &str); 3] = [(4, "av1"), (2, "hevc"), (1, "avc")];

fn names(mask: u8) -> Vec<&'static str> {
    CODECS.iter().filter(|(bit, _)| mask & bit != 0).map(|(_, name)| *name).collect()
}
fn preferred(mask: u8) -> u8 {
    CODECS.iter().find(|(bit, _)| mask & bit != 0).map_or(0, |(bit, _)| *bit)
}
fn name(mask: u8) -> &'static str {
    CODECS.iter().find(|(bit, _)| *bit == mask).map_or("", |(_, name)| *name)
}
fn video_fields(raw: &Value, to: &mut Value) {
    for field in ["video", "video_codec", "video_width", "video_height", "video_key", "video_rotation", "video_kind"] {
        if let Some(value) = raw.get(field) {
            to[field] = value.clone();
        }
    }
}

pub(super) struct Stage {
    nonce: [u8; 8],
    next: u32,
    sending: Option<(Source, Instant)>,
    local_name: Option<String>,
    waiting_key: bool,
    focus: Id,
    watching: Option<Source>,
    tiles: Vec<Source>,
    enc: u8,
    dec: u8,
}
impl Default for Stage {
    fn default() -> Self {
        let mut nonce = [0; 8];
        szfriends_crypto::random_bytes(&mut nonce);
        Self {
            nonce,
            next: 2,
            sending: None,
            local_name: None,
            waiting_key: false,
            focus: AUTO,
            watching: None,
            tiles: Vec::new(),
            enc: 0,
            dec: 0,
        }
    }
}

struct Feed {
    source: Source,
    codec: u8,
    link: Option<u64>,
    picture: Value,
}

impl Stage {
    fn id(&self, number: u32) -> Id {
        let mut token = [0; 12];
        token[..8].copy_from_slice(&self.nonce);
        token[8..].copy_from_slice(&number.to_be_bytes());
        token
    }
    pub(super) fn guest(&mut self) -> Id {
        let token = self.id(self.next);
        self.next = self.next.saturating_add(1);
        token
    }

    fn local(&mut self, v: &Value, codec: u8) -> Option<Feed> {
        let kind = match v["video_kind"].as_str() {
            Some("off") => {
                self.sending = None;
                0
            }
            Some("camera") => 1,
            Some("screen") => 2,
            _ => 0,
        };
        let mut picture = json!({});
        if kind != 0 && v["video"].is_string() && (v["video_codec"].is_null() || v["video_codec"] == name(codec)) {
            self.sending = Some((Source { id: self.id(1), kind }, Instant::now()));
            video_fields(v, &mut picture);
        }
        let (source, last) = self.sending?;
        if codec == 0 || last.elapsed() > Duration::from_millis(4200) {
            self.sending = None;
            return None;
        }
        Some(Feed { source, codec, link: None, picture })
    }
}

impl Room {
    pub(super) fn poll_stage(&mut self, state: &mut State, v: &Value, out: &mut Value) {
        let stage = &mut self.stage;
        if let Some(ready) = v["video_ready"].as_bool() {
            if !ready {
                (stage.enc, stage.dec) = (0, 0);
                stage.sending = None;
            } else if v.get("video_encoders").is_some()
                || v.get("video_decoders").is_some()
                || stage.enc | stage.dec == 0
            {
                (stage.enc, stage.dec) = video::Video::local_masks(v);
            }
        }
        let mut labels = focus::Aliases::new();
        let mut viewers = Vec::new();
        if self.group_media {
            if stage.local_name.is_none() {
                stage.local_name = Some(focus::clean(&state.profile_facts().name.unwrap_or_default()));
            }
            if let Some(name) = stage.local_name.as_ref().filter(|s| !s.is_empty()) {
                labels.insert(stage.id(1), name.clone());
            }
        }
        let mut common = 7;
        let mut union = 0;
        let mut guests = Vec::new();
        // No guest can show pictures, and each of them said so.
        let (mut refused, mut legs) = (Some(true), 0);
        for (link, leg) in &mut self.legs {
            let call = &mut leg.call;
            if call.phase != Phase::Active {
                continue;
            }
            refused = refused.and_then(|all| Some(all && call.video.refused(stage.enc)?));
            legs += 1;
            if let Some(mask) = call.video.conference_decoders() {
                common &= mask;
                union |= mask;
                if call.group_media {
                    viewers.push((*link, mask));
                }
            }
            if call.group_media {
                let id = call.video.hub(|| stage.guest());
                if let Some((kind, codec, picture)) = call.video.conference_input() {
                    if let Some(alias) = call.video.publisher_alias() {
                        labels.insert(id, alias.to_owned());
                    }
                    guests.push(Feed { source: Source { id, kind }, codec, link: Some(*link), picture });
                }
            }
        }
        let encoder = preferred(stage.enc & if stage.enc & common != 0 { common & union } else { union });
        let mut feeds = Vec::new();
        if let Some(feed) = stage.local(v, encoder) {
            feeds.push(feed);
        }
        feeds.extend(guests);

        // Negotiate each guest's publication independently of their downlink.
        // When there is no universal codec, restrict the catalog to compatible
        // feeds on each viewer. No remote hardware capability is assumed.
        // One hardware encode per publisher. A focused viewer takes priority
        // over thumbnail viewers. Each publisher still obeys its own link cap.
        let mut budgets = std::collections::HashMap::<Id, u32>::new();
        let mut watch = |source: Source, limit: u32| {
            let entry = budgets.entry(source.id).or_default();
            *entry = (*entry).max(limit);
        };
        let mut need_key = HashSet::new();
        let mut host_rate = 0;
        let mut radio_limit = None;
        let mut host_need = false;
        let mut host_viewers = 0;
        let mut probing = true;
        let mut receiving = 0;
        if self.group_media {
            let eligible: Vec<_> = feeds
                .iter()
                .filter(|feed| feed.link.is_some() && feed.codec & stage.dec != 0)
                .map(|feed| feed.source)
                .collect();
            stage.focus = focus::requested(v, &eligible, stage.focus);
            let mode = video::Video::gallery_mode(v);
            let current = focus::choose(&eligible, stage.focus, stage.watching, mode == 2);
            let extras = focus::extras(&eligible, current, stage.focus, mode);
            let mut tiles = Vec::new();
            let share = if extras.is_empty() { u32::MAX } else { 480 / (extras.len() as u32 + 1) };
            if let Some(s) = current {
                watch(s, share);
            }
            stage.tiles.retain(|s| extras.contains(s));
            for &source in &extras {
                watch(source, share);
                let feed = feeds.iter().find(|f| f.source == source).unwrap();
                if v["video_request_idr"] == true {
                    stage.tiles.retain(|s| *s != source);
                }
                if !stage.tiles.contains(&source) {
                    if feed.picture["video_key"] == true {
                        stage.tiles.push(source);
                    } else {
                        need_key.insert(feed.link.unwrap());
                        continue;
                    }
                }
                if feed.picture["video"].is_string() {
                    let mut tile = json!({"video_source":source.key(),"video_source_name":source.name(&labels)});
                    video_fields(&feed.picture, &mut tile);
                    tiles.push(tile);
                }
            }
            out["video_tiles"] = Value::Array(tiles);
            out["video_gallery"] = json!(true);
            focus::publish(out, &eligible, current, &labels);
            if let Some(feed) = feeds.iter().find(|f| Some(f.source) == current) {
                receiving = feed.codec;
                stage.waiting_key |= stage.watching != current || v["video_request_idr"] == true;
                if feed.picture["video_key"] == true {
                    stage.waiting_key = false;
                }
                if stage.waiting_key {
                    need_key.insert(feed.link.unwrap());
                }
                out["video_kind"] = json!(if feed.source.kind == 1 { "camera" } else { "screen" });
                if !stage.waiting_key {
                    video_fields(&feed.picture, out);
                }
            }
            stage.watching = current;
        }
        for (link, leg) in &mut self.legs {
            let call = &mut leg.call;
            if call.phase != Phase::Active {
                continue;
            }
            let mask = call.video.conference_decoders().unwrap_or(0);
            let selected = if call.group_media {
                let visible = feeds
                    .iter()
                    .filter(|feed| feed.link != Some(*link) && feed.codec & mask != 0)
                    .map(|feed| feed.source)
                    .collect();
                let (selection, controls) = call.video.route(visible, &labels);
                for (step, data) in controls {
                    state.video_control(call, step, data);
                }
                selection
            } else {
                feeds.iter().find(|f| f.link.is_none()).map(|f| f.source)
            };
            let feed = feeds.iter().find(|f| Some(f.source) == selected);
            let outgoing = feed.map_or(encoder, |f| f.codec);
            let decoders = if call.group_media {
                let mut common = if stage.dec == 0 { 7 } else { stage.dec };
                let mut any = stage.dec;
                for &(viewer, mask) in &viewers {
                    if viewer != *link {
                        common &= mask;
                        any |= mask;
                    }
                }
                if common & any & call.video.conference_encoders() != 0 {
                    common
                } else {
                    any
                }
            } else {
                0
            };
            let mut input =
                json!({"video_ready":true,"video_encoders":names(outgoing),"video_decoders":names(decoders)});
            if let Some(feed) = feed {
                video_fields(&feed.picture, &mut input);
            } else if !call.group_media {
                input["video_kind"] = json!("off");
            }
            let mut result = json!({});
            state.leg_video(call, &input, &mut result);
            let mut extras = call.video.tiles();
            let udp = call.udp.as_ref().is_some_and(udp::Path::pictures);
            let rate = call.video.tile_rate(udp, &mut extras);
            if let Some(s) = selected {
                watch(s, if extras.is_empty() { u32::MAX } else { rate });
            }
            for (i, source) in extras.iter().enumerate() {
                let Some(tile) = feeds.iter().find(|f| f.source == *source) else {
                    continue;
                };
                watch(*source, rate);
                if call.video.queue_tile(i, &tile.picture, tile.codec, udp, rate) {
                    if let Some(id) = tile.link {
                        need_key.insert(id);
                    } else {
                        host_need = true;
                    }
                }
            }
            state.flush_tiles(call, extras.len());
            if let Some(upstream) = feed.and_then(|f| f.link) {
                if result["video_request_idr"] == true {
                    need_key.insert(upstream);
                }
            } else if result["video_send_codec"] == name(encoder) && encoder != 0 {
                host_viewers += 1;
                if result["video_paused"] != true {
                    if let Some(bytes) = result["video_frame_bytes"].as_u64() {
                        radio_limit = Some(radio_limit.map_or(bytes, |cap: u64| cap.min(bytes)));
                    }
                    host_rate = host_rate.max(result["video_kbps"].as_u64().unwrap_or(96));
                    host_need |= result["video_request_idr"] == true;
                    probing &= result["video_probing"] == true;
                }
            }
        }
        for leg in self.legs.values_mut() {
            let call = &mut leg.call;
            if !call.group_media || call.phase != Phase::Active {
                continue;
            }
            let id = call.video.hub(|| stage.guest());
            if let Some((step, data)) = call.video.gallery_budget(budgets.get(&id).copied().unwrap_or_default()) {
                state.video_control(call, step, data);
            }
        }
        if !need_key.is_empty() && self.last_request.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
            self.last_request = Some(Instant::now());
            for link in need_key {
                if let Some(leg) = self.legs.get_mut(&link) {
                    leg.call.video.key_for_viewer();
                }
            }
        }
        out["video_ready"] = json!(encoder != 0 || receiving != 0);
        out["video_refused"] = json!(legs > 0 && stage.enc != 0 && refused == Some(true));
        out["video_send_codec"] = json!(name(encoder));
        out["video_receive_codec"] = json!(name(receiving));
        if receiving == 0 {
            out["video_kind"] = json!("off");
        }
        let requested = budgets.get(&stage.id(1)).copied().unwrap_or(u32::MAX);
        let available = if host_viewers == 0 { 480 } else { host_rate.max(12) };
        if let Some(bytes) = radio_limit {
            out["video_frame_bytes"] = json!(bytes);
        }
        out["video_kbps"] = json!(available.min(u64::from(requested)));
        out["video_paused"] = json!(host_viewers > 0 && host_rate == 0);
        out["video_probing"] = json!(host_rate > 0 && probing);
        out["video_request_idr"] = json!(host_need);
    }
}
