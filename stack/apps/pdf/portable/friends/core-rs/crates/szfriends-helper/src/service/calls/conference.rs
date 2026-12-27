//! Foreground group calls. The creator is the mixing endpoint. Guests need
//! neither one another's address nor matching transports. No server or outbox.
pub(super) mod continuity;
pub(super) mod stage;
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::{BTreeMap, HashSet, VecDeque};

pub(super) const INVITE_GROUP: u8 = 12;
pub(super) const COUNT: u8 = 13;
pub(super) struct Guest {
    pub group: String,
    pub title: String,
    pub count: u32,
    pub local: [u8; 16],
    permit: continuity::Permit,
    backup: continuity::Backup,
}

pub(super) struct Room {
    pub owner: u64,
    pub waiting: HashSet<String>,
    group: String,
    title: String,
    id: [u8; 16],
    started: Instant,
    seen: Instant,
    checked: Option<Instant>,
    count: usize,
    connected: bool,
    last_request: Option<Instant>,
    stage: stage::Stage,
    plan: continuity::Plan,
    continuing: bool,
    group_media: bool,
    legs: BTreeMap<u64, Leg>,
}
struct Leg {
    call: Call,
    buffered: VecDeque<Vec<i16>>,
}
pub(super) fn rank(route: RouteMethod) -> u8 {
    match route {
        RouteMethod::Lan => 0,
        RouteMethod::PeerToPeerWifi => 1,
        RouteMethod::Internet => 2,
        RouteMethod::Bluetooth => 3,
        _ => 4,
    }
}
impl State {
    fn room_client(&self, owner: u64) -> bool {
        self.clients.get(&owner).is_some_and(|c| {
            ["groups", "calls.direct", "calls.group"].iter().all(|s| c.audience.capabilities.contains(*s))
        })
    }
    pub(super) fn room_peer(&self, c: &Call, gid: &str, host: bool) -> bool {
        if let Some(permit) = &c.permit {
            return permit.group == gid && self.trusted_leg(c);
        }
        self.sessions
            .map
            .get(&c.link)
            .filter(|s| s.channel.group_calls())
            .and_then(|s| s.channel.remote_identity())
            .is_some_and(|key| self.store.conference_peer(gid, &c.conversation, key, host).unwrap_or(false))
    }
    pub(super) fn guest_invite(&self, c: &Call, data: &[u8]) -> Option<Guest> {
        if data.len() != 32 || !self.room_client(c.owner) {
            return None;
        }
        let gid = std::str::from_utf8(data).ok()?;
        if !self.room_peer(c, gid, false) {
            return None;
        }
        let view = self.store.group_view(gid, 0).ok()?;
        if view["state"] != "active" || view["is_creator"] != false {
            return None;
        }
        let permit = continuity::Permit {
            group: gid.into(),
            creator: c.conversation.clone(),
            key: *self.sessions.map.get(&c.link)?.channel.remote_identity()?,
        };
        Some(Guest {
            group: gid.into(),
            title: view["title"].as_str()?.into(),
            count: 1,
            local: c.id,
            permit,
            backup: Default::default(),
        })
    }
    pub(super) fn close_room(&mut self) {
        if let Some(room) = self.calls.room.take() {
            for leg in room.legs.into_values() {
                let c = leg.call;
                if self.direct_peer(c.link) == Some((c.peer, c.route)) {
                    self.call_send(c.link, &control(c.id, END));
                }
            }
        }
    }
    pub(super) fn room_frame(&mut self, link: u64, id: [u8; 16], step: u8, data: &[u8]) {
        if step == INVITE || step == INVITE_GROUP {
            if self.direct_peer(link).is_some() {
                self.call_send(link, &control(id, END));
            }
            return;
        }
        let room = self.calls.room.as_mut().unwrap();
        let Some(leg) = room.legs.remove(&link) else { return };
        // The same state machine checks IDs, binds the session, authenticates the
        // UDP path and processes loss reports for both individual and room calls.
        self.calls.current = Some(leg.call);
        self.leg_frame(link, id, step, data);
        if let Some(mut call) = self.calls.current.take() {
            if step == ACCEPT && call.phase == Phase::Active && call.id == id {
                // Force a count refresh even if another member left in this poll.
                let room = self.calls.room.as_mut().unwrap();
                room.count = 0;
                if call.group_media {
                    call.video.hub(|| room.stage.guest());
                }
            }
            self.calls.room.as_mut().unwrap().legs.insert(link, Leg { call, buffered: leg.buffered });
        }
    }
    pub(super) fn room_tick(&mut self) {
        let mut room = self.calls.room.take().unwrap();
        if room.seen.elapsed() > Duration::from_secs(3) || self.removed_computer() {
            self.calls.room = Some(room);
            self.close_room();
            return;
        }
        room.prune(self);
        for (link, mut leg) in std::mem::take(&mut room.legs) {
            self.calls.current = Some(leg.call);
            self.leg_tick();
            if let Some(call) = self.calls.current.take() {
                leg.call = call;
                room.legs.insert(link, leg);
            }
        }
        if room.started.elapsed() > Duration::from_secs(12) {
            room.waiting.clear();
        }
        if !room.legs.is_empty() || !room.waiting.is_empty() {
            self.calls.room = Some(room);
        }
    }
    pub(super) fn room_command(&mut self, client: u64, kind: &str, v: &Value) -> Answer {
        if !self.room_client(client) || self.calls.current.is_some() || self.calls.dial.is_some() {
            return if kind == "call_poll" { idle() } else { Err(denied()) };
        }
        if kind == "call_start" && self.calls.room.is_none() {
            let gid = v["group_id"].as_str().filter(|s| s.len() == 32).ok_or_else(denied)?;
            let view = self.store.group_view(gid, 0).map_err(|_| denied())?;
            if view["is_creator"] != true || view["state"] != "active" || v.get("conversation_id").is_some() {
                return Err(denied());
            }
            let waiting = self.store.conference_members(gid).map_err(|_| denied())?.into_iter().collect::<HashSet<_>>();
            if waiting.is_empty() {
                return Err(denied());
            }
            let mut id = [0; 16];
            szfriends_crypto::random_bytes(&mut id);
            self.calls.room = Some(Room {
                owner: client,
                group: gid.into(),
                title: view["title"].as_str().ok_or_else(denied)?.into(),
                id,
                waiting,
                started: Instant::now(),
                seen: Instant::now(),
                checked: None,
                count: 1,
                connected: false,
                last_request: None,
                continuing: false,
                plan: Default::default(),
                stage: Default::default(),
                group_media: self.clients[&client].audience.capabilities.contains("calls.group.media"),
                legs: Default::default(),
            });
            self.refresh_call_routes();
            self.reach_online();
        } else {
            let Some(room) = self.calls.room.as_ref() else { return idle() };
            if room.owner != client {
                return if kind == "call_poll" { idle() } else { Err(denied()) };
            }
            let id = v["call_id"].as_str();
            if id.is_some_and(|s| s != hex(&room.id)) {
                return idle();
            }
            if kind == "call_end" && id.is_some() {
                self.close_room();
                return idle();
            }
            if kind != "call_poll" {
                return Err(denied());
            }
        }
        let mut room = self.calls.room.take().unwrap();
        room.seen = Instant::now();
        room.prune(self);
        room.invite(self);
        room.configure(self);
        if room.legs.is_empty() && room.waiting.is_empty() {
            return idle();
        }
        let count = 1 + room.legs.values().filter(|l| l.call.phase == Phase::Active).count();
        if count != room.count {
            room.count = count;
            for leg in room.legs.values().filter(|l| l.call.phase == Phase::Active) {
                self.call_send(
                    leg.call.link,
                    &control(leg.call.id, COUNT).with(tag::DATA, (count as u32).to_be_bytes()),
                );
            }
        }
        // Stay in one active session while other invitations are outstanding.
        // Losing a guest must never reopen the microphone or reset mute.
        room.connected |= count > 1;
        let mut out = json!({"state":if room.connected{"active"}else{"outgoing"},"conference":true,"conference_media":room.group_media,"host":!room.continuing,
            "continuing":room.continuing,"continuity_ready":count>=3 && room.plan.ready.len()+2>=count,
            "call_id":hex(&room.id),"name":room.title,"host_name":"You","group_id":room.group,"conversation_id":room.group,
            "participants":count,"transport":"mixed","route":"mixed","connecting":!room.connected && room.legs.is_empty()});
        if kind == "call_poll" && v["call_id"].is_string() {
            room.poll(self, v, &mut out);
        }
        self.calls.room = Some(room);
        Ok(out)
    }
}
impl Guest {
    pub(super) fn runs_on(&self, link: u64) -> bool {
        self.backup.runs_on(link)
    }
}
impl Room {
    pub(super) fn has_leg(&self, link: u64) -> bool {
        self.legs.contains_key(&link)
    }

    // Check the actual carrier and roster before accepting, counting or
    // delivering audio. A revoked guest must never activate a microphone.
    fn prune(&mut self, state: &mut State) {
        self.legs.retain(|_, leg| {
            let c = &leg.call;
            if state.direct_peer(c.link) != Some((c.peer, c.route)) {
                return false;
            }
            if !state.room_peer(c, &self.group, true) {
                state.call_send(c.link, &control(c.id, END));
                return false;
            }
            true
        });
    }
    fn invite(&mut self, state: &mut State) {
        if self.waiting.is_empty() || self.checked.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            return;
        }
        self.checked = Some(Instant::now());
        if self.started.elapsed() > Duration::from_secs(12) {
            self.waiting.clear();
            return;
        }
        // Iterate connected sessions, not the whole group or only its first page.
        let mut candidates: Vec<_> = state
            .sessions
            .map
            .iter()
            .filter_map(|(&link, s)| {
                let name = state.carrier_conversation(link)?;
                (self.waiting.contains(name) && s.channel.group_calls()
                    && !state.defer_call_link(link, name, self.started.elapsed()))
                    .then(|| (state.line_rank(s), link))
            })
            .collect();
        candidates.sort_unstable();
        for (_, link) in candidates {
            let mut id = [0; 16];
            szfriends_crypto::random_bytes(&mut id);
            let Some(mut call) = state.new_call(link, id, self.owner, Phase::Outgoing) else { continue };
            if !self.waiting.contains(&call.conversation) || !state.room_peer(&call, &self.group, true) {
                continue;
            }
            call.conference = true;
            call.line = gap::Line::new(false);
            call.group_media = self.group_media && state.media_capable(self.owner, link);
            if state.call_send(link, &control(id, INVITE_GROUP).with(tag::DATA, self.group.as_bytes())) {
                self.waiting.remove(&call.conversation);
                self.legs.insert(link, Leg { call, buffered: VecDeque::new() });
            }
        }
    }
}

const N: usize = 960;
fn samples(encoded: &str) -> Option<Vec<i16>> {
    if encoded.len() != N * 2 * 4 / 3 {
        return None;
    }
    let raw = STANDARD.decode(encoded).ok()?;
    (raw.len() == N * 2).then(|| raw.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect())
}
// One accumulation per sample, then subtract the recipient before limiting.
// Do not duck a lone speaker because other microphones happen to be unmuted.
fn mix(sum: &[i64; N], exclude: Option<&[i16]>, mic: Option<&[i16]>) -> String {
    let mut data = [0u8; 2 * N];
    for (i, v) in sum.iter().enumerate() {
        let s = v - exclude.map_or(0, |p| p[i] as i64) + mic.map_or(0, |p| p[i] as i64);
        let value = s.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        data[i * 2..i * 2 + 2].copy_from_slice(&value.to_le_bytes());
    }
    STANDARD.encode(data)
}

impl Room {
    fn poll(&mut self, state: &mut State, v: &Value, out: &mut Value) {
        let mut sum = [0i64; N];
        let mut speaking = 0;

        let mic = v["audio"].as_str().and_then(samples);
        for leg in self.legs.values_mut() {
            let c = &mut leg.call;
            c.polled = Instant::now();
            let Some(media) = c.media.as_mut() else {
                continue;
            };
            if let Some(p) = &mut c.udp {
                p.pump(media, &mut c.video);
            }
            media.link_feedback(state.audio_backlog(c.link));
            leg.buffered.extend(media.drain().iter().filter_map(|s| samples(s)));
            while leg.buffered.len() > 6 {
                leg.buffered.pop_front();
            }
            if let Some(p) = leg.buffered.front() {
                speaking += 1;
                for (a, b) in sum.iter_mut().zip(p) {
                    *a += *b as i64;
                }
            }
        }
        out["audio"] = if speaking > 0 { json!([mix(&sum, None, None)]) } else { json!([]) };
        let mut rates = Vec::new();
        for (link, mut leg) in std::mem::take(&mut self.legs) {
            let c = &mut leg.call;
            if let Some(media) = c.media.as_mut() {
                let own = leg.buffered.pop_front();
                // Even a muted host continues mixing remote speakers.
                if mic.is_some() || speaking > usize::from(own.is_some()) {
                    let pcm = mix(&sum, own.as_deref(), mic.as_deref());
                    if let Some(packet) = media.encode(&pcm) {
                        if !c.udp.as_mut().is_some_and(|p| p.audio(&packet)) {
                            if state.call_queued(link) < 4 {
                                if !state.call_send(link, &control(c.id, AUDIO).with(tag::DATA, packet)) {
                                    continue;
                                }
                            } else {
                                media.feedback(18);
                                c.video.audio_pressure(18);
                            }
                        } else if c.udp.as_ref().is_some_and(udp::Path::sound_alone) && state.call_queued(link) >= 4 {
                            c.video.audio_pressure(18);
                        }
                    }
                }
                rates.push(media.bitrate());
            }
            self.legs.insert(link, leg);
        }
        out["bitrate"] = json!(rates.into_iter().max().unwrap_or(0));
        self.poll_stage(state, v, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mix_excludes_self_before_clipping() {
        let sum = [50000; N];
        assert_eq!(samples(&mix(&sum, Some(&[30000; N]), Some(&[-1000; N]))).unwrap(), vec![19000; N]);
        assert_eq!(samples(&mix(&sum, None, None)).unwrap(), vec![32767; N]);
    }
}
