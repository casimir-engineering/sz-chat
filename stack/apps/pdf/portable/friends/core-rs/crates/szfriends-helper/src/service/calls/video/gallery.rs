//! A conference viewer can explicitly subscribe to three additional sources.
//! Each has its own validated prediction chain. The subscription number fences
//! delayed datagrams across layout changes, including hide and show of a grid.
use super::*;
use focus::Source;
pub(in crate::service::calls) const TILE: u8 = 19;
pub(super) const SUBSCRIBE: u8 = 28;
const BUDGET: u8 = 29;
const REFRESH: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Gallery {
    pub(super) mode: u8,
    serial: u32,
    generation: u32,
    sources: Vec<Source>,
    rx: Vec<Rx>,
    tx: Vec<Tx>,
    sent: Option<Instant>,
    key: Option<Instant>,
    budget: Option<u16>,
}

impl Video {
    pub(in crate::service::calls) fn gallery_mode(v: &Value) -> u8 {
        if v["video_gallery"] != true || v["video_ready"] == false {
            0
        } else if v["video_grid"] == true {
            2
        } else {
            1
        }
    }

    pub(super) fn gallery_receive(&mut self, step: u8, data: &[u8], udp: bool) {
        let ep = &self.endpoint;
        let g = &mut self.gallery;
        match step {
            SUBSCRIBE if ep.host && !udp && (9..=48).contains(&data.len()) && (data.len() - 9) % 13 == 0 => {
                let mode = data[0] & 0x1f;
                let serial = u32::from_be_bytes(data[1..5].try_into().unwrap());
                let generation = u32::from_be_bytes(data[5..9].try_into().unwrap());
                if mode > 2 || serial == 0 || serial < g.serial {
                    return;
                }
                let Some(sources) = data[9..].chunks_exact(13).map(Source::parse).collect::<Option<Vec<_>>>() else {
                    return;
                };
                if serial > g.serial {
                    g.serial = serial;
                    g.generation = generation;
                    g.mode = mode;
                    g.tx.clear();
                    g.sources = sources;
                    g.sent = None;
                }
                for (i, tx) in g.tx.iter_mut().enumerate() {
                    tx.need |= data[0] & (32 << i) != 0;
                }
            }
            BUDGET if ep.guest && !udp && data.len() == 2 => {
                let limit = u16::from_be_bytes(data.try_into().unwrap());
                if limit == 0 || (12..=3200).contains(&limit) {
                    g.budget = Some(limit);
                }
            }
            TILE if ep.guest && data.len() >= 16 + HEADER + 5 && self.tx.ready() && self.tx.wire_v2 => {
                if data[..4] != g.serial.to_be_bytes() || g.generation != ep.generation {
                    return;
                }
                let Some(i) = g.sources.iter().position(|s| s.id == data[4..16]) else {
                    return;
                };
                let s = g.sources[i];
                if !ep.sources.contains(&s) || data[16 + 14] != s.kind || ep.current().is_none_or(|c| c.id == s.id) {
                    return;
                }
                let flags = data[16 + HEADER] & 127;
                let Some(codec) = self.local.and_then(|c| match flags & c.dec {
                    1 if flags == 1 => Some(Codec::Avc),
                    2 if flags == 2 => Some(Codec::Hevc),
                    4 if flags == 4 => Some(Codec::Av1),
                    _ => None,
                }) else {
                    return;
                };
                let rx = &mut g.rx[i];
                if rx.expected != Some(codec) {
                    *rx = Rx { expected: Some(codec), floor: rx.floor, need: true, ..Default::default() };
                }
                rx.receive(&data[16..], udp);
            }
            _ => {}
        }
    }

    pub(super) fn gallery_poll(&mut self, v: &Value, out: &mut Value) -> Option<Vec<u8>> {
        let ep = &self.endpoint;
        let g = &mut self.gallery;
        let mode = Self::gallery_mode(v);
        let sources = focus::extras(&ep.sources, ep.current(), ep.focus, mode);
        let changed = mode != g.mode || g.sources != sources || ep.generation != g.generation || g.serial == 0;
        if changed {
            g.serial = g.serial.checked_add(1)?;
            g.mode = mode;
            g.sources = sources;
            g.generation = ep.generation;
            g.rx = g.sources.iter().map(|_| Rx { need: true, ..Default::default() }).collect();
            g.key = None;
        }
        out["video_gallery"] = json!(g.budget.is_some());
        if let Some(limit) = g.budget.filter(|&n| n != 0) {
            if let Some(current) = out["video_kbps"].as_u64() {
                out["video_kbps"] = json!(current.min(limit as u64));
            }
        }
        let mut frames = Vec::new();
        let mut need = 0;
        for (i, (&source, rx)) in g.sources.iter().zip(g.rx.iter_mut()).enumerate() {
            let mut picture = json!({});
            rx.drain(v, &mut picture);
            if rx.need {
                need |= 32 << i;
            }
            if picture["video"].is_string() {
                picture["video_source"] = json!(source.key());
                picture["video_source_name"] = json!(source.name(&ep.aliases));
                frames.push(picture);
            }
        }
        out["video_tiles"] = Value::Array(frames);
        let key = need != 0 && g.key.is_none_or(|t| t.elapsed() >= Duration::from_millis(800));
        if !changed && !key && g.sent.is_some_and(|t| t.elapsed() < REFRESH) {
            return None;
        }
        let mut request = vec![g.mode | if key { need } else { 0 }];
        request.extend(g.serial.to_be_bytes());
        request.extend(g.generation.to_be_bytes());
        for s in &g.sources {
            s.write(&mut request);
        }
        g.sent = Some(Instant::now());
        if key {
            g.key = g.sent;
        }
        Some(request)
    }

    pub(in crate::service::calls) fn tiles(&self) -> Vec<Source> {
        let ep = &self.endpoint;
        let g = &self.gallery;
        if !ep.host || g.generation != ep.generation || g.sources.is_empty() {
            return vec![];
        }
        let sources = focus::extras(&ep.sources, ep.current(), ep.focus, g.mode);
        if sources == g.sources {
            sources
        } else {
            vec![]
        }
    }

    pub(in crate::service::calls) fn gallery_budget(&mut self, kbps: u32) -> Option<(u8, Vec<u8>)> {
        let g = &mut self.gallery;
        if g.serial == 0 {
            return None;
        }
        let limit = if (12..=3200).contains(&kbps) { kbps as u16 } else { 0 };
        if g.budget == Some(limit) && g.sent.is_some_and(|t| t.elapsed() < REFRESH) {
            return None;
        }
        g.budget = Some(limit);
        g.sent = Some(Instant::now());
        Some((BUDGET, limit.to_be_bytes().to_vec()))
    }

    // A healthy Bluetooth session reaches 256 kbps, enough for two
    // 128 kbps pictures. Drop lower-priority tiles as headroom shrinks.
    pub(in crate::service::calls) fn tile_rate(&self, udp: bool, extras: &mut Vec<Source>) -> u32 {
        let kbps = self.tx.kbps(udp);
        if self.constrained
            || self.tx.rate.probing()
            || self.tx.rate.paused()
            || !self.tx.ready()
            || !self.tx.wire_v2
            || kbps < 256
        {
            extras.clear();
        } else {
            extras.truncate((kbps as usize / 96).saturating_sub(1));
        }
        (kbps / (extras.len() as u32 + 1)).clamp(if self.radio { 12 } else { 96 }, 480)
    }

    pub(in crate::service::calls) fn queue_tile(
        &mut self,
        i: usize,
        picture: &Value,
        codec: u8,
        udp: bool,
        kbps: u32,
    ) -> bool {
        let g = &mut self.gallery;
        g.tx.resize_with(g.sources.len(), Tx::default);
        let Some(tx) = g.tx.get_mut(i) else {
            return false;
        };
        let codec = match codec {
            1 => Codec::Avc,
            2 => Codec::Hevc,
            4 => Codec::Av1,
            _ => return false,
        };
        if !tx.wire_v2 || tx.selected != Some(codec) {
            tx.reset();
            tx.format = None;
            tx.need = true;
            tx.selected = Some(codec);
            tx.wire_v2 = true;
            tx.local_v2 = true;
        }
        tx.peer = self.tx.peer;
        tx.rate.tile_budget(kbps);
        tx.input(picture, udp);
        // A constrained tile must not induce a key-frame storm for the
        // same publisher's full-rate viewers. Preserve natural GOPs.
        tx.need && tx.burst.is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
    }
}

impl State {
    pub(in crate::service::calls) fn flush_tiles(&mut self, call: &mut Call, count: usize) {
        let mut gallery = std::mem::take(&mut call.video.gallery);
        // Keep sequence numbers across congestion pauses. A reset to zero
        // here would strand the receiver above the new sender's sequence.
        for tx in gallery.tx.iter_mut().skip(count) {
            tx.reset();
            tx.need = true;
        }
        if count != 0 {
            for (s, tx) in gallery.sources.iter().zip(gallery.tx.iter_mut()).take(count) {
                let limit = if call.udp.as_ref().is_some_and(udp::Path::pictures) { 15 / count } else { 7 / count };
                tx.pump_bounded(limit, |direct, bytes| {
                    let mut data = gallery.serial.to_be_bytes().to_vec();
                    data.extend(s.id);
                    data.extend(bytes);
                    if direct {
                        call.udp.as_mut().is_some_and(|p| p.tile(&data))
                    } else {
                        self.video_control(call, TILE, data)
                    }
                });
            }
        }
        call.video.gallery = gallery;
    }
}
