//! One foreground owner. Every peer has its own authenticated direct session.
//! No outbox, notifications, persistence, shared views or retry on a different route.
mod conference;
mod connect;
pub(super) mod early;
mod gap;
pub(super) mod history;
mod links;
mod media;
mod playout;
mod udp;
mod video;
use super::{hex, intents::Answer, State};
use media::Media;
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use szfriends_core::{
    intents::IntentError,
    store::Relation,
    wire::{tag, Frame, FrameType, RouteMethod},
};

const INVITE: u8 = 1;
const ACCEPT: u8 = 2;
const END: u8 = 3;
/// With an END to a device that still rings (tag REASON, which older apps skip): another of the person's devices took the
/// call, or declined it.
const TAKEN: u8 = 1;
const REFUSED: u8 = 2;
/// With the END of a device that stops ringing by itself: nobody declined it.
const UNANSWERED: u8 = 3;
const AUDIO: u8 = 4;
const PULSE: u8 = 5;
const PATH: u8 = 6;

/// An app starts its sound and its part in pictures within this time of the answer.
const NO_MEDIA: Duration = Duration::from_secs(4);

/// As long as a caller looks for this person's devices.
const DECLINED: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Calls {
    listener: Option<u64>,
    /// The listener waits for `call_changed` instead of asking again and again, and whether it knows of a call.
    events: bool,
    told: bool,
    current: Option<Call>,
    room: Option<conference::Room>,
    pipes: std::collections::BTreeMap<u64, conference::continuity::Pipe>,
    dial: Option<connect::Dial>,
    running: Option<history::Running>,
    /// The last call that ended because the other side's app is from before (`connect.rs`).
    outdated: Option<String>,
    /// The last call that rang here until another of the person's devices answered or declined it.
    elsewhere: Option<([u8; 16], &'static str)>,
    /// A call that came before the app did.
    early: Option<early::Early>,
    /// When a call was answered here.
    answered: Option<Instant>,
    /// Why the last running call ended, where its app has something to say about it (`gap.rs`).
    over: Option<([u8; 16], &'static str)>,
    /// The last call declined here, or left unanswered (`true`): a late invitation to it doesn't ring.
    declined: Option<([u8; 16], Instant, bool)>,
    /// The devices the online driver was told we are calling.
    #[cfg(feature = "online")]
    called: Vec<[u8; 32]>,
}
impl Calls {
    /// One runs, rings or is being dialed.
    pub(super) fn busy(&self) -> bool {
        self.current.is_some() || self.room.is_some() || self.dial.is_some()
    }
}
#[derive(PartialEq)]
enum Phase {
    Incoming,
    Outgoing,
    Active,
}
struct Call {
    owner: u64,
    link: u64,
    id: [u8; 16],
    peer: Option<SocketAddr>,
    device: [u8; 32],
    /// The other side takes it on any connection (`links.rs`).
    anywhere: bool,
    datagrams: Option<crate::nearby::stream::Datagrams>,
    phase: Phase,
    name: String,
    conversation: String,
    route: &'static str,
    started: Instant,
    polled: Instant,
    heard: Instant,
    pulse: Instant,
    /// When it last went over to another connection.
    moved: Instant,
    /// How often it did, and the highest such number of theirs (`gap::RESUME`).
    moves: u32,
    /// How often lately it had to go to a slower route (`links::steady`).
    falls: u8,
    their_moves: Option<u32>,
    line: gap::Line,
    /// Answered here, and nothing came yet that only a caller who knows of it sends: it is said again until then.
    unconfirmed: bool,
    /// When it was answered, and whether the other side's app, and the one here, gave it sound or took part in pictures.
    answered: Option<Instant>,
    theirs: bool,
    ours: bool,
    guest: Option<conference::Guest>,
    permit: Option<conference::continuity::Permit>,
    adaptive: bool,
    group_media: bool,
    conference: bool,
    allow_udp: bool,
    udp: Option<udp::Path>,
    media: Option<Media>,
    video: video::Video,
}
fn control(id: [u8; 16], kind: u8) -> Frame {
    Frame::new(FrameType::Call).with(tag::ID, id).with(tag::STEP, [kind])
}
/// What only a side sends for which the call runs.
fn connected(step: u8) -> bool {
    matches!(step, PATH | AUDIO | video::REPORT | video::REPORT2 | video::FRAME | video::FRAME2)
}
fn denied() -> IntentError {
    IntentError::new("not_allowed")
}
fn idle() -> Answer {
    Ok(json!({"state":"idle"}))
}
impl Calls {
    /// Whether it rang here until another of the person's devices took or declined it.
    pub(super) fn over_elsewhere(&self, call: &str) -> bool {
        self.elsewhere.is_some_and(|(id, _)| hex(&id) == call)
    }
    /// Whether a call runs or rings on session `link`; one that is still looking for its person has none yet.
    pub(super) fn runs_on(&self, link: u64) -> bool {
        self.current.as_ref().is_some_and(|c| c.link == link) || self.room.as_ref().is_some_and(|r| r.has_leg(link))
    }
    pub(super) fn using_media(&self) -> bool {
        self.current.is_some() || self.room.is_some() || self.dial.is_some()
    }
}
impl Call {
    fn missed_poll(&self) -> bool {
        // An incoming call captures no media. Keep it until the ordinary
        // ringing deadline even if the application is waking or waiting
        // for a system permission sheet. Cancellation, owner disconnect,
        // peer silence and route / trust checks still apply throughout.
        self.phase != Phase::Incoming
            && self.polled.elapsed() > Duration::from_secs(3)
            && !self.media.as_ref().is_some_and(Media::starting)
    }
    fn local_id(&self) -> [u8; 16] {
        self.guest.as_ref().map_or(self.id, |g| g.local)
    }
    fn activate(&mut self) -> Result<(), IntentError> {
        let mut media = Media::new().map_err(|_| IntentError::new("unavailable"))?;
        media.set_link(self.adaptive, self.route == "bluetooth");
        self.media = Some(media);
        if self.group_media && self.guest.is_some() {
            self.video.begin_guest();
        }
        self.open_path();
        self.phase = Phase::Active;
        self.heard = Instant::now();
        self.line.alive(self.heard);
        self.answered = Some(self.heard);
        Ok(())
    }
    /// It runs, but one of the two apps gives it nothing and takes nothing: no sound will come, however long one waits.
    fn no_media(&self) -> bool {
        self.guest.is_none()
            && !(self.theirs && self.ours)
            && !self.line.gone()
            && self.answered.is_some_and(|at| at.elapsed() > NO_MEDIA)
    }
    /// What is said once and lost when its connection gives way: the answer, then the offer for media beside the stream.
    fn to_say_again(&self) -> Vec<Frame> {
        if self.phase != Phase::Active || self.guest.is_some() {
            return Vec::new();
        }
        let answer = self.unconfirmed.then(|| control(self.id, ACCEPT));
        let unanswered = self.udp.as_ref().is_some_and(udp::Path::unanswered);
        answer.into_iter().chain(self.offer().filter(|_| unanswered)).collect()
    }
    fn open_path(&mut self) {
        self.udp = match (self.peer, self.datagrams.clone()) {
            _ if !self.allow_udp => None,
            (Some(peer), _) => udp::Path::bind(peer, self.id),
            (None, Some(datagrams)) => Some(udp::Path::iroh(datagrams, self.id)),
            _ => None,
        };
    }
    fn offer(&self) -> Option<Frame> {
        Some(control(self.id, PATH).with(tag::DATA, self.udp.as_ref()?.offer()?))
    }
}
impl State {
    fn media_capable(&self, owner: u64, link: u64) -> bool {
        self.clients.get(&owner).is_some_and(|c| c.audience.capabilities.contains("calls.group.media"))
            && self.sessions.map.get(&link).is_some_and(|s| s.channel.group_media())
    }
    fn call_send(&mut self, link: u64, frame: &Frame) -> bool {
        if let Some(pipe) = self.calls.pipes.get_mut(&link) {
            return pipe.send(frame);
        }
        self.send_on(link, frame)
    }
    fn call_queued(&self, link: u64) -> usize {
        if let Some(pipe) = self.calls.pipes.get(&link) {
            return pipe.channel.queued_frames().0;
        }
        self.sessions.map.get(&link).map_or(usize::MAX, |s| s.channel.queued_frames().0)
    }
    fn trusted_leg(&self, c: &Call) -> bool {
        if let Some(a) = &c.permit {
            return a.valid(self) && (self.calls.pipes.contains_key(&c.link) || self.trusted_caller(c.link).is_some());
        }
        self.trusted_caller(c.link).is_some() && c.guest.as_ref().is_none_or(|g| self.room_peer(c, &g.group, false))
    }
    fn video_control(&mut self, c: &mut Call, step: u8, bytes: Vec<u8>) -> bool {
        if matches!(step, video::FRAME | video::FRAME2 | video::TILE) && self.call_queued(c.link) != 0 {
            return false;
        }
        self.call_send(c.link, &control(c.id, step).with(tag::DATA, bytes))
    }
    fn trusted_caller(&self, link: u64) -> Option<(String, String)> {
        let conversation = self.carrier_conversation(link)?.to_owned();
        let remote = self.sessions.map.get(&link)?.channel.remote_identity()?;
        self.trusted_device(conversation, remote)
    }
    /// The device of a friend, by what is stored now: for a call whose session is gone too.
    fn trusted_device(&self, conversation: String, remote: &[u8; 32]) -> Option<(String, String)> {
        let p = self.store.person_with_conversation(&conversation).ok()??;
        if p.relation != Relation::Friend
            || p.key_change_pending
            || p.left_list_at.is_some()
            || p.identity_key.is_none()
            || (p.identity_key.as_ref() != Some(remote)
                && !self.friend_other_devices(&p).iter().any(|d| &d.device_key == remote))
        {
            return None;
        }
        Some((conversation, p.name.or(p.friends_id).unwrap_or_else(|| "Friend".into())))
    }
    fn new_call(&self, link: u64, id: [u8; 16], owner: u64, phase: Phase) -> Option<Call> {
        let (conversation, name) = self.trusted_caller(link)?;
        let (peer, route) = self.direct_peer(link)?;
        let session = self.sessions.map.get(&link)?;
        let anywhere = session.channel.calls_anywhere();
        let now = Instant::now();
        Some(Call {
            owner,
            link,
            id,
            peer,
            device: *session.channel.remote_identity()?,
            anywhere,
            datagrams: session.meta.datagrams.clone().filter(|_| anywhere),
            phase,
            name,
            conversation,
            route,
            started: now,
            polled: now,
            heard: now,
            pulse: now,
            moved: now,
            moves: 0,
            falls: 0,
            their_moves: None,
            line: gap::Line::new(session.channel.calls_resume()),
            unconfirmed: false,
            answered: None,
            theirs: false,
            ours: false,
            guest: None,
            permit: None,
            conference: false,
            group_media: false,
            adaptive: self.sessions.map.get(&link)?.channel.adaptive_audio(),
            allow_udp: !(self.notify.test_home && std::env::var_os("SZFRIENDS_TEST_BLOCK_AUDIO_UDP").is_some()),
            udp: None,
            media: None,
            video: video::Video::default(),
        })
    }
    /// An END counts as an answer only from a device that was heard, and the first PULSE comes later than a quick hand.
    fn decline_on(&mut self, link: u64, id: [u8; 16], unanswered: bool) {
        self.call_send(link, &control(id, PULSE));
        let end = control(id, END);
        self.call_send(link, &if unanswered { end.with(tag::REASON, [UNANSWERED]) } else { end });
    }
    fn end_call(&mut self) {
        if let Some(c) = self.calls.current.take() {
            if let Some(g) = &c.guest {
                g.withdraw(self);
            }
            if self.direct_peer(c.link) == Some((c.peer, c.route)) {
                self.call_send(c.link, &control(c.id, END));
            }
        }
    }
    pub(super) fn calls_disconnected(&mut self, client: u64) {
        self.expire_dial(Some(client));
        if self.calls.room.as_ref().is_some_and(|r| r.owner == client) {
            self.close_room();
        }
        if self.calls.listener == Some(client) {
            self.calls.listener = None;
            self.calls.events = false;
        }
        if self.calls.current.as_ref().is_some_and(|c| c.owner == client) {
            self.end_call();
        }
        self.trim_pipes();
    }
    /// Tells a listener that waits when a call appears. It polls from then on, until a poll says there is none.
    pub(super) fn call_news(&mut self) {
        let ringing = self.calls.current.is_some() || self.calls.room.is_some();
        if ringing == self.calls.told {
            return;
        }
        self.calls.told = ringing;
        self.routes.call_changed();
        let listener = self.calls.listener.filter(|_| ringing && self.calls.events);
        if let Some(client) = listener.and_then(|id| self.clients.get(&id)) {
            client.connection.send(&json!({"type":"call_changed"}));
        }
    }
    /// Files give way to a call, whomever they are for, on a connection's first moment too.
    pub(super) fn files_give_way(&mut self) {
        let call = self.calls.using_media();
        if call {
            self.bitchat.stop();
        }
        #[cfg(feature = "quic")]
        szfriends_iroh::set_beside_call(call);
        for session in self.sessions.map.values_mut() {
            session.channel.set_bulk_yields(call && session.link.far());
        }
    }
    pub(super) fn calls_tick(&mut self) {
        self.files_give_way();
        self.pump_pipes();
        self.trim_pipes();
        self.dial_tick();
        #[cfg(feature = "online")]
        self.tell_called();
        if self.calls.room.is_some() {
            self.room_tick();
            return;
        }
        if let Some(c) = self.calls.current.as_ref() {
            if !c.missed_poll()
                && !self.removed_computer()
                && (self.is_reconnecting() || (self.old_leg_dead(c) && self.lose_mixer()))
            {
                return;
            }
        }
        self.leg_tick();
        self.seek_line();
    }
    fn leg_tick(&mut self) {
        self.follow_call();
        let Some(c) = self.calls.current.as_ref() else { return };
        let waits = c.waits();
        let gone = !waits && (c.heard.elapsed() > Duration::from_secs(7) || !self.on_its_link(c));
        if self.removed_computer()
            || !(self.trusted_leg(c) || waits && self.trusted_device(c.conversation.clone(), &c.device).is_some())
            || c.missed_poll()
            || (c.phase != Phase::Active && c.started.elapsed() > Duration::from_secs(30))
            || gone
        {
            self.give_up();
            return;
        }
        if c.pulse.elapsed() >= Duration::from_millis(800) {
            let c = self.calls.current.as_mut().unwrap();
            c.pulse = Instant::now();
            let mut packet = control(c.id, PULSE);
            if let Some(loss) = c.media.as_mut().and_then(Media::report) {
                packet = packet.with(tag::DATA, [loss]);
            }
            packet = c.line.pulse(packet);
            let link = c.link;
            let again = c.to_say_again();
            if !self.call_send(link, &packet) && !waits && !self.lose_mixer() {
                self.calls.current = None;
            } else {
                for frame in again {
                    self.call_send(link, &frame);
                }
            }
        }
    }
    pub(super) fn call_frame(&mut self, link: u64, f: &Frame) {
        let Some(id) = f.get(tag::ID).and_then(|b| <[u8; 16]>::try_from(b).ok()) else { return };
        let Some(&[step]) = f.get(tag::STEP) else { return };
        let data = f.get(tag::DATA).unwrap_or_default();
        if step == END && self.calls.early.as_ref().is_some_and(|e| e.id == id && e.link == link) {
            self.calls.early = None;
        }
        if self.early_control(link, id, step, f) {
            return;
        }
        if step == gap::RESUME {
            self.resume_frame(link, id, data);
            return;
        }
        if (20..=27).contains(&step) {
            self.handoff_frame(link, id, step, data);
            return;
        }
        if self.calls.room.is_some() {
            self.room_frame(link, id, step, data);
            return;
        }
        if (step == INVITE && data.is_empty()) || step == conference::INVITE_GROUP {
            // A wake or permission sheet can delay the listener's first poll.
            // A disconnected client is removed by calls_disconnected.
            let Some(owner) = self.calls.listener.or_else(|| {
                let mut clients = self.clients.iter()
                    .filter(|(_, c)| c.audience.capabilities.contains("calls.direct"));
                let first = *clients.next()?.0;
                clients.next().is_none().then_some(first)
            }) else {
                self.call_before_app(link, id, f);
                return;
            };
            if self.removed_computer() {
                return;
            }
            let Some(mut c) = self.new_call(link, id, owner, Phase::Incoming) else { return };
            if step == conference::INVITE_GROUP {
                let Some(guest) = self.guest_invite(&c, data) else {
                    self.call_send(link, &control(id, END));
                    return;
                };
                c.conference = true;
                c.line = gap::Line::new(false);
                c.group_media = self.media_capable(owner, link);
                c.guest = Some(guest);
            }
            let declined = self.calls.declined.filter(|(last, at, _)| *last == id && at.elapsed() < DECLINED);
            if let Some((.., unanswered)) = declined.filter(|_| step == INVITE) {
                self.decline_on(link, id, unanswered);
                return;
            }
            if step == INVITE {
                self.calls_anew(id, &c.device);
            }
            if self.calls.dial.is_some() {
                // Both called each other. The same rule on both sides keeps one of the two calls: the lower device's.
                let crossed = step == INVITE && self.calls.dialing_person(&c.conversation);
                let remote = self.sessions.map.get(&link).and_then(|s| s.channel.remote_identity().copied());
                if !crossed {
                    self.call_send(link, &control(id, END));
                    return;
                }
                if remote.is_none_or(|remote| self.identity.public_key() < remote) {
                    return;
                }
                self.cancel_dial(None);
            }
            if let Some(active) = &self.calls.current {
                if active.id == id && active.link == link {
                    return;
                }
                // The caller heard nothing on the first link (this phone slept) and rings again on a live one.
                let moved = step == INVITE
                    && active.id == id
                    && active.phase == Phase::Incoming
                    && active.guest.is_none()
                    && active.conversation == c.conversation;
                if !moved {
                    // The invitation to this very call, late on another connection: an END would end what was answered.
                    let same = step == INVITE && active.id == id && active.device == c.device && active.guest.is_none();
                    if !same || active.phase != Phase::Active {
                        self.call_send(link, &control(id, END));
                    }
                    return;
                }
                c.owner = active.owner;
            }
            self.calls.current = Some(c);
            return;
        }
        if self.calls.dial.is_some() {
            self.dial_frame(link, id, step, data, f.get(tag::REASON) == Some(&[UNANSWERED]));
            return;
        }
        if self.calls.current.as_ref().is_some_and(|c| c.link == link && c.id == id) {
            if self.is_reconnecting() {
                return;
            }
            if step == END && data.is_empty() && self.lose_mixer() {
                return;
            }
        }
        let rings = |c: &Call| c.id == id && c.phase == Phase::Incoming && c.guest.is_none();
        let rang = step == END && self.calls.current.as_ref().is_some_and(rings);
        let ran = step == END && self.calls.current.as_ref().is_some_and(|c| c.id == id && c.phase == Phase::Active);
        self.leg_frame(link, id, step, data);
        if step == PULSE {
            self.pulse_said(link, id, f);
        }
        if ran && self.calls.current.is_none() && f.get(tag::REASON) == Some(&[gap::NO_SOUND]) {
            self.calls.over = Some((id, "no_sound"));
        }
        if rang && self.calls.current.is_none() {
            self.calls.elsewhere = match f.get(tag::REASON) {
                Some(&[TAKEN]) => Some((id, "answered_elsewhere")),
                Some(&[REFUSED]) => Some((id, "declined_elsewhere")),
                _ => None,
            };
        }
    }
    fn leg_frame(&mut self, link: u64, id: [u8; 16], step: u8, data: &[u8]) {
        if matches!(step, ACCEPT | END | PULSE | PATH | gap::RESUME) && self.calls.current.as_ref().is_some_and(|c| c.id == id) {
            let mut c = self.calls.current.take().unwrap();
            self.follow_peer(&mut c, link, step);
            self.calls.current = Some(c);
        }
        let Some(c) = self.calls.current.as_ref() else { return };
        if c.link != link || c.id != id {
            return;
        }
        if self.direct_peer(link) != Some((c.peer, c.route)) {
            // One that waits finds its way again at the next look (`links.rs`).
            if !c.waits() && !self.lose_mixer() {
                self.calls.current = None;
            }
            return;
        }
        let c = self.calls.current.as_mut().unwrap();
        c.line.alive(Instant::now());
        if connected(step) {
            c.unconfirmed = false;
            c.theirs |= step != PATH;
        }
        match step {
            conference::COUNT if data.len() == 4 && c.phase == Phase::Active => {
                if let Some(guest) = c.guest.as_mut() {
                    guest.count = u32::from_be_bytes(data.try_into().unwrap()).max(2);
                }
            }
            END if data.is_empty() => self.calls.current = None,
            ACCEPT if data.is_empty() && c.phase == Phase::Outgoing => {
                if c.activate().is_err() {
                    self.end_call();
                    return;
                }
                if let Some(offer) = c.offer() {
                    self.call_send(link, &offer);
                }
            }
            PATH if c.phase == Phase::Active => {
                if let Some(p) = &mut c.udp {
                    p.connect(c.peer, data);
                }
            }
            PULSE if data.len() <= 1 => {
                c.heard = Instant::now();
                if let (Some(m), [loss]) = (&mut c.media, data) {
                    m.feedback(*loss);
                    let alone = c.udp.as_ref().is_some_and(udp::Path::sound_alone);
                    let switched = c.udp.as_mut().is_some_and(|path| path.degraded(*loss));
                    if alone {
                        // The pictures' own line, the stream, repairs what it loses.
                        c.video.audio_pressure(0);
                    } else if switched {
                        c.video.switch_to_stream();
                    } else {
                        c.video.audio_pressure(*loss);
                    }
                }
            }
            video::RADIO_CAP if c.route == "bluetooth" && c.phase == Phase::Active => {
                c.video.receive(step, data, false);
            }
            video::HOLD if !c.conference && c.phase == Phase::Active => c.video.receive(step, data, false),
            video::FRAME | video::REPORT | video::FRAME2 | video::REPORT2 | video::OFF if c.phase == Phase::Active => {
                c.video.receive(step, data, false);
                let loss = match (step, data) {
                    (video::REPORT, [1, loss, 0..=1]) | (video::REPORT2, [2, loss, 0..=1, 0..=7, 0..=7]) => *loss,
                    _ => 0,
                };
                if c.udp.as_mut().is_some_and(|path| path.degraded(loss)) {
                    c.video.switch_to_stream();
                }
            }
            video::TILE | 28 | 29 if c.group_media && c.phase == Phase::Active => c.video.receive(step, data, false),
            14..=18 if c.group_media && c.phase == Phase::Active => c.video.stage_frame(step, data),
            AUDIO if c.phase == Phase::Active => {
                if let Some(m) = &mut c.media {
                    m.receive(data);
                }
            }
            _ => {}
        }
    }
    pub(super) fn call_command(&mut self, client: u64, kind: &str, v: &Value) -> Answer {
        self.pump_pipes();
        let mut result = self.do_call_command(client, kind, v);
        self.call_history();
        self.trim_pipes();
        if let Some((_, reason)) = self.calls.over.filter(|(id, _)| kind == "call_poll" && v["call_id"] == hex(id)) {
            if let Some(answer) = result.as_mut().ok().filter(|a| a["state"] == "idle") {
                answer["reason"] = json!(reason);
            }
        }
        // Asked about a call that rang here: why it is over, where the caller's app says it.
        if let Some((_, reason)) = self.calls.elsewhere.filter(|(id, _)| kind == "call_poll" && v["call_id"] == hex(id)) {
            if let Some(answer) = result.as_mut().ok().filter(|a| a["state"] == "idle") {
                answer["reason"] = json!(reason);
            }
        }
        if kind == "call_poll" && self.calls.listener == Some(client) {
            // Said on every idle answer: an app may stop asking only where a library tells it of the next call.
            self.calls.events = v["events"] == true;
            if let Some(answer) = result.as_mut().ok().filter(|a| self.calls.events && a["state"] == "idle") {
                answer["events"] = json!(true);
                self.calls.told = self.calls.current.is_some() || self.calls.room.is_some();
            }
        }
        result
    }
    fn reconnecting_response(&mut self) -> Answer {
        let c = self.calls.current.as_mut().unwrap();
        c.polled = Instant::now();
        let g = c.guest.as_ref().unwrap();
        Ok(json!({"state":"active","call_id":hex(&g.local),"name":g.title,"group_id":g.group,
                    "conversation_id":g.group,"host":false,"host_name":c.name,"conference":true,"conference_media":true,
                    "participants":g.count,"reconnecting":true,"continuing":true,"video_paused":true,
                    "video_kind":"off","video_sources":[],"transport":"mixed","route":"mixed"}))
    }
    fn do_call_command(&mut self, client: u64, kind: &str, v: &Value) -> Answer {
        if kind == "call_poll"
            && self
                .calls
                .current
                .as_ref()
                .is_some_and(|c| c.owner == client && v["call_id"].as_str() == Some(hex(&c.local_id()).as_str()))
        {
            self.backup_poll();
        }
        if self.calls.room.is_some() || (kind == "call_start" && v.get("group_id").is_some()) {
            return self.room_command(client, kind, v);
        }
        if let Some(answer) = self.dial_command(client, kind, v) {
            return answer;
        }
        self.follow_call();
        let supplied = v["call_id"].as_str();
        if let Some(c) = self.calls.current.as_ref() {
            if c.owner != client {
                return if kind == "call_poll" { idle() } else { Err(denied()) };
            }
            if supplied.is_some_and(|id| id != hex(&c.local_id())) {
                return idle();
            }
            if self.is_reconnecting() {
                if kind == "call_end" && supplied.is_some() {
                    self.end_call();
                    return idle();
                }
                if kind != "call_poll" {
                    return Err(denied());
                }
                return self.reconnecting_response();
            }
            if !c.waits() && (!self.on_its_link(c) || !self.trusted_leg(c)) {
                let id = c.id;
                self.give_up();
                return match self.calls.over.filter(|over| over.0 == id) {
                    Some((_, reason)) => Ok(json!({"state":"idle","reason":reason})),
                    None => idle(),
                };
            }
        }
        match kind {
            "call_poll" => {
                self.calls.listener = Some(client);
                self.early_call();
                if self.calls.current.is_none() {
                    return idle();
                }
            }
            "call_accept" if supplied.is_some() => {
                let c = self.calls.current.as_mut().ok_or_else(denied)?;
                if c.phase != Phase::Incoming {
                    return Err(denied());
                }
                c.activate()?;
                self.calls.answered = Some(Instant::now());
                c.unconfirmed = c.guest.is_none();
                if let Some(guest) = &mut c.guest {
                    guest.count = 2;
                }
                let (link, id, offer) = (c.link, c.id, c.offer());
                let waits = c.waits();
                if !self.call_send(link, &control(id, ACCEPT)) && !waits {
                    self.calls.current = None;
                    return Err(denied());
                }
                if let Some(f) = offer {
                    self.call_send(link, &f);
                }
            }
            "call_end" if supplied.is_some() => {
                // The app gave up, or the system silenced it: the person declined nothing, so they missed it.
                let unanswered = v["unanswered"] == true;
                if !unanswered {
                    self.call_declined();
                }
                let rings = |c: &&Call| c.phase == Phase::Incoming && c.guest.is_none();
                if let Some((link, id)) = self.calls.current.as_ref().filter(rings).map(|c| (c.link, c.id)) {
                    self.calls.declined = Some((id, Instant::now(), unanswered));
                    self.decline_on(link, id, unanswered);
                    self.calls.current = None;
                    return idle();
                }
                if v["reason"] == "no_sound" {
                    self.end_without_sound();
                }
                self.end_call();
                return idle();
            }
            _ => return Err(denied()),
        }
        let current = self.calls.current.as_ref().ok_or_else(denied)?;
        let route = self.call_display_route(current);
        let backlog = self.audio_backlog(current.link);
        let queued = self.call_queued(current.link);
        let c = self.calls.current.as_mut().ok_or_else(denied)?;
        c.polled = Instant::now();
        c.ours |= c.phase == Phase::Active && (v["audio"].is_string() || v["video_ready"] == true);
        let mut response = json!({"state":match c.phase{Phase::Incoming=>"incoming",Phase::Outgoing=>"outgoing",Phase::Active=>"active"},
            "conversation_id":c.conversation,"name":c.name,"call_id":hex(&c.local_id()),"route":route});
        if let Some(g) = &c.guest {
            response["conference"] = json!(true);
            response["conference_media"] = json!(c.group_media);
            response["host"] = json!(false);
            response["continuing"] = json!(c.permit.is_some());
            response["participants"] = json!(g.count);
            response["name"] = json!(g.title);
            response["host_name"] = json!(c.name);
            response["group_id"] = json!(g.group);
            response["conversation_id"] = json!(g.group);
        }
        if c.no_media() {
            response["no_media"] = json!(true);
        }
        let link = c.link;
        let mut stream = None;
        if let Some(media) = &mut c.media {
            if let Some(p) = &mut c.udp {
                if p.pump(media, &mut c.video) {
                    (c.unconfirmed, c.theirs) = (false, true);
                }
                // Without a session no END can come, so nothing else holds the call either.
                if let Some(at) = p.alive.filter(|_| self.sessions.map.contains_key(&link)) {
                    c.line.alive(at);
                }
            }
            let gone = c.line.gone();
            media.link_feedback(backlog);
            if c.line.interrupted() {
                response["interrupted"] = json!(true);
            }
            response["audio_frame_ms"] = json!(media.frame_ms());
            response["transport"] = json!(if c.route == "bluetooth" {
                "bluetooth"
            } else if c.udp.as_ref().is_some_and(udp::Path::pictures) {
                "udp"
            } else if self.calls.pipes.contains_key(&link)
                || self.sessions.map.get(&link).is_some_and(|s| s.meta.native_tcp || s.meta.transport == Some("TCP"))
            {
                "tcp"
            } else {
                "ice"
            });
            response["bitrate"] = json!(media.bitrate());
            if kind == "call_poll" && supplied.is_some() {
                if let Some(packet) = v["audio"].as_str().and_then(|p| media.encode(p)) {
                    if !c.udp.as_mut().is_some_and(|p| p.audio(&packet)) {
                        // A line that is gone would keep it, and bring it all before the first word afterwards.
                        if queued < 4 && !gone {
                            stream = Some(control(c.id, AUDIO).with(tag::DATA, packet));
                        } else if !gone {
                            media.feedback(18);
                            c.video.audio_pressure(18);
                        }
                    } else if queued >= 4 && !gone && c.udp.as_ref().is_some_and(udp::Path::sound_alone) {
                        // Pictures wait in the stream, where sound would have waited with them.
                        c.video.audio_pressure(18);
                    }
                }
                response["audio"] = json!(media.drain());
            }
        }
        if let Some(f) = stream {
            if !self.call_send(link, &f) && !self.calls.current.as_ref().is_some_and(Call::waits) {
                if self.lose_mixer() {
                    return self.reconnecting_response();
                }
                self.calls.current = None;
                return idle();
            }
        }
        if kind == "call_poll" && supplied.is_some() {
            self.video_poll(v, &mut response);
        }
        Ok(response)
    }
}
