//! Optional camera or screen video for a single already accepted direct call.
//! Platform code owns permission, capture, hardware encoding and decoding. This layer
//! has no capture API. It paces authenticated fragments and keeps no history.
mod codec;
mod gallery;
pub(super) mod probe;
pub(super) use gallery::TILE;
pub(super) mod focus;
mod rate;
mod repair;
mod stops;
mod tx;
use super::{udp, Call, Phase, State};
use base64::{engine::general_purpose::STANDARD, Engine};
use codec::{Caps, Codec, Format};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tx::Tx;

// Optional per-call capability. Older helpers ignore unknown steps and
// continue receiving the original 560-byte stream fragments.
pub(super) const RADIO_CAP: u8 = 31;
const RADIO_SHORT: usize = 224;
const SHORT_INDEX: u16 = 0x8000;
pub(super) const HOLD: u8 = 30;
pub(super) const FRAME: u8 = 7;
pub(super) const REPORT: u8 = 8;
pub(super) const OFF: u8 = 9;
pub(super) const REPORT2: u8 = 10;
pub(super) const FRAME2: u8 = 11;
/// Version 2 with the time it left, in datagrams only (`repair.rs`).
pub(super) const FRAME3: u8 = 33;
/// Filler that shows what the line carries (`video/probe.rs`).
pub(super) const FILLER: u8 = 34;
const MAX: usize = 128 * 1024;
/// Between two devices whose apps both take it (`video_max_bytes`, from library 97 on): a key picture at 8 Mbit/s.
const BIG: usize = 512 * 1024;
const HEADER: usize = 16;
const DATAGRAM: usize = 1100; // 1100 + 16 header + 25 authenticated path overhead < 1200
const STREAM: usize = 560; // also fits the original 600-byte CALL field
const DEADLINE: Duration = Duration::from_millis(300);
const NARROW_IP_DEADLINE: Duration = Duration::from_millis(600);
const NARROW_IP_MAX: usize = 3 * DATAGRAM;
// One 2,240-byte radio key can take four paced writes. Only assembly
// gets this grace. Completed pictures still expire after 300 ms in the UI queue.
const RADIO_DEADLINE: Duration = Duration::from_millis(1200);
/// A picture inside the stream over the Internet: every part of it comes, one that was lost on the way a round trip or
/// two later. Given up sooner, it was asked for again in full, and passed for heavy loss.
const STREAM_DEADLINE: Duration = Duration::from_millis(1200);
const IDLE: Duration = Duration::from_millis(4200);
const MAX_STREAM: usize = 8 * STREAM * 10;

/// So many pictures wait at most to be shown when they came inside the stream: after a hiccup of the line it brings all
/// that was under way at once, and the app takes one at every poll.
const IN_A_ROW: usize = 8;

fn assembly_deadline(radio: bool, bytes: usize) -> Duration {
    if radio {
        RADIO_DEADLINE
    } else if bytes <= NARROW_IP_MAX {
        // A paced compact key can take about 270 ms before writer contention
        // or network jitter. Preserve it while bounding repair latency.
        NARROW_IP_DEADLINE
    } else {
        DEADLINE
    }
}

fn kind(type_id: u8) -> &'static str {
    match type_id {
        1 => "camera",
        2 => "screen",
        _ => "off",
    }
}
fn size(udp: bool) -> usize {
    if udp {
        DATAGRAM
    } else {
        STREAM
    }
}

struct Picture {
    meta: Option<Format>,
    seq: u64,
    kind: u8,
    rotation: u8,
    at: Instant,
    bytes: Vec<u8>,
    /// When it was taken, by the sender's clock (ms).
    taken: Option<i64>,
}
impl Picture {
    #[cfg(test)]
    fn fragment(&self, index: usize, udp: bool) -> Vec<u8> {
        self.fragment_at(index, size(udp))
    }
    fn fragment_at(&self, index: usize, stride: usize) -> Vec<u8> {
        let start = index * stride;
        let end = (start + stride).min(self.bytes.len());
        let mut data = Vec::with_capacity(HEADER + end - start);
        data.extend_from_slice(&self.seq.to_be_bytes());
        data.extend_from_slice(&(self.bytes.len() as u32).to_be_bytes());
        let marker = if stride == RADIO_SHORT { SHORT_INDEX } else { 0 };
        data.extend_from_slice(&((index as u16) | marker).to_be_bytes());
        data.push(self.kind);
        data.push(self.rotation);
        if let Some(meta) = self.meta {
            meta.write(&mut data);
        }
        data.extend_from_slice(&self.bytes[start..end]);
        data
    }
}
struct Batch {
    stride: usize,
    image: Picture,
    udp: bool,
    have: Vec<bool>,
    left: usize,
}
impl Batch {
    /// How long its parts may take.
    fn deadline(&self, radio: bool) -> Duration {
        if radio || self.udp {
            assembly_deadline(radio, self.image.bytes.len())
        } else {
            STREAM_DEADLINE
        }
    }
}
#[derive(Default)]
struct Rx {
    radio: bool,
    short_ok: bool,
    expected: Option<Codec>,
    format: Option<Format>,
    floor: u64,
    batch: Option<Batch>,
    // A render poll consumes one frame. Preserve the next two references
    // across coalesced reads without accumulating an unbounded playout delay.
    ready: VecDeque<(Picture, Format)>,
    last: Option<Instant>,
    source: u8,
    rotation: u8,
    need: bool,
    good: u32,
    lost: u32,
    reported: Option<Instant>,
    lane: Option<repair::Lane>,
    /// The app here takes pictures up to [`BIG`].
    big: bool,
}
impl Rx {
    fn loss(&mut self, n: u32) {
        self.lost = self.lost.saturating_add(n).min(10000);
        self.need = true;
    }
    fn discard(&mut self) {
        if let Some(b) = self.batch.take() {
            self.floor = self.floor.max(b.image.seq);
            self.loss(1);
        }
    }
    fn off(&mut self, through: u64) {
        // A delayed UDP packet must not restore a stopped camera. A late barrier for an old
        // camera must not clear a newer screen share which arrived faster over UDP.
        if through < self.floor {
            return;
        }
        if self.batch.as_ref().is_some_and(|b| b.image.seq <= through) {
            self.batch = None;
        }
        self.floor = through;
        self.ready.clear();
        self.source = 0;
        self.format = None;
        self.last = None;
        self.need = false;
    }
    fn hold(&mut self, data: &[u8]) {
        // Only the currently offered source can be kept alive. Never
        // reopen a closed viewer or accept a delayed hold after OFF.
        if data.len() != 9 || self.source == 0 || data[0] != self.source {
            return;
        }
        let through = u64::from_be_bytes(data[1..].try_into().unwrap());
        if through < self.floor || self.batch.as_ref().is_some_and(|b| b.image.seq > through) {
            return;
        }
        self.last = Some(Instant::now());
        self.need = true;
        self.ready.clear();
    }
    fn expire(&mut self) {
        self.expire_lane();
        if self.batch.as_ref().is_some_and(|b| b.image.at.elapsed() >= b.deadline(self.radio)) {
            self.discard();
        }
        if self.ready.front().is_some_and(|(image, _)| image.at.elapsed() >= DEADLINE) {
            self.ready.clear();
            self.need = true;
        }
        if self.last.is_some_and(|t| t.elapsed() > IDLE) {
            self.source = 0;
            self.last = None;
            self.loss(1);
        }
    }
    fn receive(&mut self, data: &[u8], udp: bool) {
        let header = HEADER + if self.expected.is_some() { 5 } else { 0 };
        if !(header + 1..=header + size(udp)).contains(&data.len()) {
            return;
        }
        let meta = match self.expected {
            None => None,
            Some(codec) => {
                let Some(m) = Format::read(&data[HEADER..header], codec) else { return };
                Some(m)
            }
        };
        let seq = u64::from_be_bytes(data[..8].try_into().unwrap());
        let total = u32::from_be_bytes(data[8..12].try_into().unwrap()) as usize;
        let raw_index = u16::from_be_bytes(data[12..14].try_into().unwrap());
        let stride = if raw_index & SHORT_INDEX != 0 {
            if udp || !self.radio || !self.short_ok || self.expected.is_none() {
                return;
            }
            RADIO_SHORT
        } else {
            size(udp)
        };
        let index = usize::from(raw_index & !SHORT_INDEX);
        let (kind, rotation) = (data[14], data[15]);
        let start = index * stride;
        let most = if udp && self.big && self.lane.is_some() { BIG } else { MAX };
        if !(1..=most).contains(&total)
            || (!udp && total > MAX_STREAM)
            || !(1..=2).contains(&kind)
            || rotation > 3
            || start >= total
            || data.len() - header != (total - start).min(stride)
            || seq >= u64::MAX - 1
        {
            return;
        }
        if udp && meta.is_some() && self.lane.is_some() {
            let image = Picture { meta, seq, kind, rotation, at: Instant::now(), bytes: Vec::new(), taken: None };
            self.place((seq, index, stride, total), image, data);
            return;
        }
        self.expire();
        if seq <= self.floor || self.batch.as_ref().is_some_and(|b| b.image.seq > seq) {
            return;
        }
        if self.batch.as_ref().is_some_and(|b| b.image.seq < seq) {
            self.discard();
        }
        if self.batch.is_none() {
            if seq > self.floor + 1 {
                self.loss((seq - self.floor - 1).min(64) as u32);
            }
            let n = total.div_ceil(stride);
            let image = Picture { meta, seq, kind, rotation, at: Instant::now(), bytes: vec![0; total], taken: None };
            self.batch = Some(Batch { stride, image, udp, have: vec![false; n], left: n });
        }
        let b = self.batch.as_mut().unwrap();
        if b.stride != stride
            || b.udp != udp
            || b.image.meta != meta
            || b.image.kind != kind
            || b.image.rotation != rotation
            || total != b.image.bytes.len()
        {
            self.discard();
            return;
        }
        let target = &mut b.image.bytes[start..start + data.len() - header];
        if b.have[index] {
            if target != &data[header..] {
                self.discard();
            }
            return;
        }
        target.copy_from_slice(&data[header..]);
        b.have[index] = true;
        b.left -= 1;
        if b.left != 0 {
            return;
        }
        let whole = self.batch.take().unwrap();
        let slow = whole.deadline(self.radio) != DEADLINE;
        let mut image = whole.image;
        if slow {
            image.at = Instant::now();
        }
        self.floor = seq;
        self.deliver(image, if udp || self.radio { 3 } else { IN_A_ROW });
        // The next ones may have come beside the stream already.
        self.advance();
    }
    /// A whole picture, in its turn; at most `row` wait to be shown.
    fn deliver(&mut self, image: Picture, row: usize) {
        let kind = image.kind;
        let Some(format) = Format::validate(self.expected.unwrap_or(Codec::Avc), &image.bytes, self.format)
            .filter(|f| image.meta.is_none_or(|m| m == *f))
        else {
            self.loss(1);
            return;
        };
        // A complete, validated picture crossed the link. Decoder dependency
        // repair is separate from packet loss: one missing frame must not
        // turn every subsequent delta into another congestion signal.
        self.good = self.good.saturating_add(1).min(10000);
        if format.key {
            // A new random-access frame supersedes the whole pending chain.
            self.ready.clear();
        } else if self.need || kind != self.source || self.ready.len() >= row {
            self.need = true;
            return;
        }
        self.need = false;
        self.format = Some(format);
        self.source = kind;
        self.rotation = image.rotation;
        self.last = Some(Instant::now());
        self.ready.push_back((image, format));
    }
    fn drain(&mut self, v: &Value, out: &mut Value) {
        self.expire();
        if v["video_request_idr"] == true && !self.ready.front().is_some_and(|(_, f)| f.key) {
            self.need = true;
            self.ready.clear();
        }
        out["video_kind"] = json!(kind(self.source));
        out["video_rotation"] = json!(u16::from(self.rotation) * 90);
        let next = if self.due() { self.ready.pop_front() } else { None };
        if let Some((image, format)) = next {
            out["video_rotation"] = json!(u16::from(image.rotation) * 90);
            out["video_codec"] = json!(format.codec.name());
            out["video_key"] = json!(format.key);
            out["video_width"] = json!(format.width);
            out["video_height"] = json!(format.height);
            out["video"] = json!(STANDARD.encode(image.bytes));
        }
    }
    fn report(&mut self) -> Option<[u8; 3]> {
        let delay = Duration::from_millis(if self.need { 250 } else { 800 });
        if self.reported.is_some_and(|t| t.elapsed() < delay) {
            return None;
        }
        self.reported = Some(Instant::now());
        let total = self.good + self.lost;
        let loss = (100 * self.lost).checked_div(total).unwrap_or(255) as u8;
        // A picture its sender gave up is not one the line lost.
        let loss = match self.packets_lost() {
            Some(lost) if self.good > 0 => lost,
            Some(_) if self.lost > 0 => 255,
            _ => loss,
        };
        self.good = 0;
        self.lost = 0;
        // A local backlog or an explicit refresh request must neither reduce
        // bandwidth nor count towards a rate increase before recovery.
        Some([1, if self.need && loss == 0 { 255 } else { loss }, u8::from(self.need)])
    }
}

#[derive(Default)]
pub(super) struct Video {
    local: Option<Caps>,
    remote: Option<Caps>,
    tx: Tx,
    rx: Rx,
    receive_codec: Option<Codec>,
    barrier: Option<u64>,
    radio: bool,
    constrained: bool,
    held: Option<Instant>,
    endpoint: focus::Endpoint,
    gallery: gallery::Gallery,
    /// A call between two people that stays through a break.
    keeps: bool,
    said: Option<Instant>,
    born: Born,
    /// Their app said that it takes no pictures.
    refuses: bool,
    seen: stops::Flow,
    given: stops::Flow,
}
struct Born(Instant);
impl Default for Born {
    fn default() -> Self {
        Self(Instant::now())
    }
}
impl std::ops::Deref for Born {
    type Target = Instant;
    fn deref(&self) -> &Instant {
        &self.0
    }
}
impl Video {
    /// Whether either side shows a picture now.
    pub(super) fn seen(&self) -> bool {
        self.tx.source != 0 || self.rx.source != 0
    }
    // Selection and label frames can arrive before the first video poll.
    pub(super) fn begin_guest(&mut self) {
        self.endpoint.guest = true;
    }

    pub(super) fn hold_notice(&mut self) -> Option<Vec<u8>> {
        if self.tx.source == 0 || !self.tx.rate.paused() {
            self.held = None;
            return None;
        }
        if self.held.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return None;
        }
        self.held = Some(Instant::now());
        let mut data = vec![self.tx.source];
        data.extend_from_slice(&self.tx.seq.to_be_bytes());
        Some(data)
    }

    pub(super) fn switch_to_stream(&mut self) {
        self.tx.fallback_to_stream();
    }

    pub(super) fn audio_pressure(&mut self, loss: u8) {
        if self.tx.source != 0 {
            self.tx.rate.voice(Instant::now(), loss);
        }
    }
    fn select(&mut self) {
        let pair = self.local.zip(self.remote).filter(|_| self.tx.known());
        let send = pair.and_then(|(me, them)| me.select(them));
        let recv = pair.and_then(|(me, them)| them.select(me));
        let v2 = pair.is_some_and(|(me, them)| me.v2 && them.v2);
        if self.tx.selected != send || self.tx.wire_v2 != v2 {
            if self.tx.source != 0 {
                self.barrier = Some(self.tx.seq);
            }
            self.tx.source = 0;
            self.tx.reset();
            self.tx.format = None;
            self.tx.need = send.is_some();
            self.tx.selected = send;
        }
        if self.receive_codec != recv || self.tx.wire_v2 != v2 {
            self.rx.discard();
            self.rx.off(self.rx.floor);
            self.rx.expected = recv.filter(|_| v2);
            self.rx.reported = None;
            self.receive_codec = recv;
        }
        self.tx.wire_v2 = v2;
        self.tx.local_v2 = self.local.is_some_and(|c| c.v2);
    }
    pub fn receive(&mut self, step: u8, data: &[u8], udp: bool) {
        match step {
            RADIO_CAP if !udp && data == [1] => self.tx.short_ok = true,
            TILE | 28 | 29 => self.gallery_receive(step, data, udp),
            FRAME | FRAME2
                if self.receive_codec.is_some() && self.tx.known() && (step == FRAME2) == self.tx.wire_v2 =>
            {
                if self.endpoint.allow(data) {
                    self.rx.receive(data, udp)
                }
            }
            FRAME3 if udp && self.keeps && self.receive_codec.is_some() && self.tx.known() && self.tx.wire_v2 => {
                self.rx.stamped(data)
            }
            REPORT | REPORT2 if !udp => {
                let (caps, feedback) = match (step, data) {
                    (REPORT, [0]) => (None, [0, 0, 0]),
                    (REPORT, [1, loss, need]) => (Some(Caps::LEGACY), [1, *loss, *need]),
                    (REPORT2, [2, loss, need, enc, dec]) if *enc <= 7 && *dec <= 7 => {
                        (Some(Caps { enc: *enc, dec: *dec, v2: true }), [1, *loss, *need])
                    }
                    _ => return,
                };
                if (feedback[1] > 100 && feedback[1] != 255) || feedback[2] > 1 {
                    return;
                }
                if self.remote != caps {
                    self.tx.peer = None;
                    self.rx.reported = None;
                }
                self.remote = caps;
                self.refuses = caps.is_none();
                if caps.is_some() {
                    self.tx.feedback(&feedback);
                } else {
                    self.tx.feedback(&[0]);
                }
                self.select();
            }
            HOLD if !udp => self.rx.hold(data),
            OFF if !udp && data.len() == 8 => self.rx.off(u64::from_be_bytes(data.try_into().unwrap())),
            _ => {}
        }
    }
    fn poll(&mut self, v: &Value, out: &mut Value, udp: bool, mut send: impl FnMut(bool, u8, Vec<u8>) -> bool) {
        if v["video_max_bytes"].is_u64() || v["video_encoders"].is_array() {
            self.rx.big = v["video_max_bytes"].as_u64().is_some_and(|n| n >= BIG as u64);
        }
        if let Some(enabled) = v["video_ready"].as_bool() {
            // A covered client may keep polling while a permission dialog is visible.
            // Sparse polls never downgrade an already advertised capability set.
            let local = enabled.then(|| {
                let caps = Caps::local(v);
                if caps.v2 {
                    caps
                } else {
                    self.local.unwrap_or(caps)
                }
            });
            if self.local != local {
                self.rx.reported = None;
                if local.is_none() {
                    send(false, REPORT, vec![0]);
                }
                self.local = local;
            }
        }
        self.tx.keeps = self.keeps;
        self.tx.rate.follow(udp && self.keeps && self.tx.wire_v2);
        self.rx.repair(self.keeps);
        self.select();
        let refused = self.local.and_then(|me| self.refused(me.enc)).unwrap_or(false);
        let Self { rx, tx, .. } = self;
        rx.radio = self.radio;
        if let Some(seq) = self.barrier.take() {
            send(false, OFF, seq.to_be_bytes().to_vec());
        }
        out["video_ready"] = json!(tx.selected.is_some() || self.receive_codec.is_some());
        out["video_refused"] = json!(refused);
        out["video_max_bytes"] = json!(tx.most(udp));
        out["video_send_codec"] = json!(tx.selected.map_or("", Codec::name));
        out["video_receive_codec"] = json!(self.receive_codec.map_or("", Codec::name));
        out["video_kbps"] = json!(if self.radio { tx.kbps(false).min(256) } else { tx.kbps(udp) });
        let Some(local) = self.local else {
            out["video_paused"] = json!(false);
            out["video_probing"] = json!(false);
            out["video_kind"] = json!("off");
            return;
        };
        if !self.endpoint.host {
            rx.drain(v, out);
        }
        if !udp {
            let active = tx.source != 0 || matches!(v["video_kind"].as_str(), Some("camera" | "screen"));
            tx.rate.stream(self.radio, self.constrained, active);
            tx.rate.share_radio(self.radio && rx.source != 0);
        }
        if let Some(through) = tx.input(v, udp) {
            send(false, OFF, through.to_be_bytes().to_vec());
        }
        if let Some([_, loss, key]) = rx.report() {
            // A v2 endpoint sends only v2 until an actual v1 report arrives.
            if local.v2 && self.remote != Some(Caps::LEGACY) {
                send(false, REPORT2, vec![2, loss, key, local.enc, local.dec]);
            } else if local.dec & 1 != 0 {
                send(false, REPORT, vec![1, loss, key]);
            } else {
                send(false, REPORT, vec![0]);
            }
        }
        let step = if tx.wire_v2 { FRAME2 } else { FRAME };
        if tx.rate.follows() {
            tx.pump_line(|step, bytes| send(true, step, bytes));
        } else {
            tx.pump(|direct, bytes| send(direct, step, bytes));
        }
        if let Some(bytes) = tx.rate.radio_limit() {
            out["video_frame_bytes"] = json!(bytes);
        }
        out["video_paused"] = json!(tx.rate.paused());
        out["video_probing"] = json!(tx.rate.probing());
        out["video_request_idr"] = json!(tx.need && tx.selected.is_some() && !tx.rate.paused());
        out["video_kbps"] = json!(if self.radio { tx.kbps(false).min(256) } else { tx.kbps(udp) });
    }
}
impl State {
    // Called after the audio packet, only for the active owner's poll with the matching call id.
    pub(super) fn video_poll(&mut self, v: &Value, out: &mut Value) {
        let Some(mut call) = self.calls.current.take() else { return };
        if call.phase == Phase::Active {
            if call.guest.is_some() && !call.group_media {
                let mut legacy = v.clone();
                legacy["video_encoders"] = json!([]);
                legacy["video_kind"] = json!("off");
                self.leg_video(&mut call, &legacy, out);
            } else {
                if call.guest.is_some() {
                    let ep = &mut call.video.endpoint;
                    if !ep.guest {
                        *ep = focus::Endpoint::default();
                        ep.guest = true;
                    }
                    if !ep.sent_alias && call.video.tx.ready() {
                        ep.sent_alias = true;
                        let name = focus::clean(&self.profile_facts().name.unwrap_or_default());
                        if !name.is_empty() {
                            self.video_control(&mut call, focus::ALIAS, name.into_bytes());
                        }
                    }
                    if let Some(request) = call.video.endpoint.request(v) {
                        self.video_control(&mut call, focus::focus_step(), request);
                    }
                }
                self.leg_video(&mut call, v, out);
                if call.guest.is_some() {
                    call.video.endpoint.display(out);
                    if let Some(data) = call.video.gallery_poll(v, out) {
                        self.video_control(&mut call, gallery::SUBSCRIBE, data);
                    }
                }
            }
        }
        self.calls.current = Some(call);
    }

    pub(super) fn leg_video(&mut self, call: &mut Call, v: &Value, out: &mut Value) {
        let udp = call.udp.as_ref().is_some_and(udp::Path::pictures);
        let mut video = std::mem::take(&mut call.video);
        video.radio = call.route == "bluetooth";
        if video.radio && !video.rx.short_ok && v["video_ready"] == true {
            video.rx.short_ok = self.video_control(call, RADIO_CAP, vec![1]);
        }
        // What sound loses beside the stream says nothing about pictures inside it.
        let alone = call.udp.as_ref().is_some_and(udp::Path::sound_alone);
        video.constrained = call.media.as_ref().is_some_and(|m| if alone { m.stream_waits() } else { m.constrained() });
        let video_radio = video.radio;
        video.keeps = call.keeps() && !video_radio;
        if video.keeps {
            video.tx.rate.line.start(matches!(self.call_display_route(call), "lan" | "p2p_wifi"));
            if call.line.gone() && video.rx.last.is_some() {
                // The last picture stays while there is no way to them.
                video.rx.last = Some(Instant::now());
            }
        }
        let writer_busy = video_radio && self.audio_backlog(call.link) >= 192;
        video.tx.sample_writer(writer_busy);
        if let Some(path) = call.udp.as_ref().filter(|_| video.tx.source != 0) {
            video.tx.rate.line(Instant::now(), path.crowded());
        }
        video.tx.waits = call.udp.as_ref().is_some_and(udp::Path::waits);
        let small = video.tx.kbps(udp) <= 480;
        video.poll(v, out, udp, |direct, step, bytes| {
            if direct {
                call.udp.as_mut().is_some_and(|path| path.video(&bytes, step, small))
            } else if video_radio && matches!(step, FRAME | FRAME2) && self.audio_backlog(call.link) >= 192 {
                false
            } else {
                self.video_control(call, step, bytes)
            }
        });
        video.watch_stops(call, self.call_display_route(call), v, out);
        if call.line.gone() {
            out["video_refused"] = json!(false);
        }
        if let Some(m) = &mut call.media {
            let budget = (video.tx.source != 0).then(|| video.tx.kbps(udp));
            m.set_video_budget(budget, video.rx.source != 0);
        }
        if !call.conference {
            if let Some(data) = video.hold_notice() {
                self.video_control(call, HOLD, data);
            }
        }
        call.video = video;
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod negotiation;

impl Video {
    pub(super) fn local_masks(v: &Value) -> (u8, u8) {
        let caps = Caps::local(v);
        (caps.enc, caps.dec)
    }

    pub(super) fn conference_input(&mut self) -> Option<(u8, u8, Value)> {
        self.rx.expire();
        let codec = self.receive_codec.filter(|_| self.tx.ready() && self.rx.source != 0)?;
        let mut frame = json!({});
        self.rx.drain(&Value::Null, &mut frame);
        Some((self.rx.source, codec as u8, frame))
    }
    pub(super) fn key_for_viewer(&mut self) {
        self.rx.need = true;
    }

    /// Whether they can't show what `encoders` make; none while they have not said. A group's host that names no codec
    /// has nobody there to show it to at the moment, which is no refusal.
    pub(super) fn refused(&self, encoders: u8) -> Option<bool> {
        match self.remote {
            Some(them) if them.dec == 0 && self.endpoint.guest => None,
            Some(them) => Some(encoders & them.dec == 0),
            None => self.refuses.then_some(true),
        }
    }
    pub(super) fn conference_encoders(&self) -> u8 {
        self.remote.filter(|_| self.tx.ready()).map_or(0, |c| c.enc)
    }
    pub(super) fn conference_decoders(&self) -> Option<u8> {
        self.remote.filter(|c| self.tx.ready() && c.dec != 0).map(|c| c.dec)
    }
}
