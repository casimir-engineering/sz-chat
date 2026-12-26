//! Read, typing and last seen between friends (`store/presence.rs`). Nothing is sent before the person answered the
//! question about it, and each of the three only while both share it.
//!
//! PRESENCE goes on PING, over a connection that is there anyway: it never makes one and wakes nobody. On a direct one
//! it goes when something changes. The relay sees when packets go and how long they are, so there it always has the
//! same length and goes at a fixed pace whatever happened, and never says that somebody writes. How far the person
//! read also goes with their next message, wherever that waits.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use szfriends_core::intents::IntentError;
use szfriends_core::presentation::{PresenceFacts, SnapshotBuilder, PRESENCE, SEEN};
use szfriends_core::session::monotonic_now;
use szfriends_core::store::presence::{self, Told};
use szfriends_core::store::sync_log::{set_state, state};
use szfriends_core::store::{unix_now, Person, Relation};
use szfriends_core::wire::presence::{bit, from_span, span, Presence};
use szfriends_core::wire::{status::shows, tag, Frame, RouteMethod};

use super::intents::Answer;
use super::State;

/// The pace on the relay; on a direct connection what goes on is said again as often.
const PACE: Duration = Duration::from_secs(30);
/// Somebody who writes says so again as often, on a direct connection.
const WRITING_PACE: Duration = Duration::from_secs(5);
/// Changes this close together go as one.
const APART: Duration = Duration::from_millis(250);
/// Without another word from the app, the person stopped writing.
const WRITES: Duration = Duration::from_secs(6);
/// How long what a friend's device said of the moment counts.
const WRITING_COUNTS: Duration = Duration::from_secs(12);
const HERE_COUNTS: Duration = Duration::from_secs(75);
const LOOK_EVERY: Duration = Duration::from_millis(200);
const MINUTE: i64 = 60_000;
/// When the person was last here, on this device.
const LAST_HERE: &str = "presence_last_here";

#[derive(Debug)]
struct Heard {
    conversation: String,
    session: u64,
    bits: u8,
    at: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct PresenceArea {
    /// Chats the person writes (`WRITING`) or records in, and until when that counts.
    writes: HashMap<String, (u8, Instant)>,
    /// Apps that are in front, on a computer.
    in_front: HashMap<u64, bool>,
    /// What each session was told last, and when.
    sent: HashMap<u64, (Presence, Instant)>,
    /// What friends' devices said of the moment.
    heard: HashMap<[u8; 32], Heard>,
    last_here: i64,
    /// How far the person read each chat, worked out again once the store changed.
    read: (u64, HashMap<String, (u64, u64)>),
    due: Option<Instant>,
    looked: Option<Instant>,
}

impl State {
    /// This device's app asks the question and draws the rest.
    pub(super) fn shows_presence(&self) -> bool {
        self.clients.values().any(|c| c.audience.has(PRESENCE))
    }

    /// Before "read" is told: what was read until it was switched on is left out.
    fn notice_sharing(&self) {
        let _ = presence::notice_sharing(self.store.connection(), self.joined_at());
    }

    /// What the person shares; nothing before they answered.
    fn shares(&self) -> u8 {
        presence::shared(self.store.connection()).unwrap_or(0)
    }

    pub(super) fn presence_intent(&mut self, client: u64, kind: &str, req: &Value) -> Answer {
        let answer = json!({});
        match kind {
            "set_privacy" => {
                let conn = self.store.connection();
                let mut said = vec![];
                for (field, choice) in [("read", bit::READ), ("typing", bit::TYPING), ("last_seen", bit::LAST_SEEN)] {
                    match &req[field] {
                        Value::Null => {}
                        Value::Bool(on) => said.push((choice, *on)),
                        _ => return Err(IntentError::field("invalid_field", field)),
                    }
                }
                self.notice_sharing();
                presence::share(conn, &said).map_err(|_| IntentError::new("internal"))?;
                self.notice_sharing();
                self.changed();
            }
            "seen" => {
                let chat = req["conversation_id"].as_str().ok_or_else(|| IntentError::field("invalid_field", "conversation_id"))?;
                let item = req["item_id"].as_str().ok_or_else(|| IntentError::field("invalid_field", "item_id"))?;
                // Groups and linked chats have ways of their own.
                if self.presence_friend(chat) {
                    let news = presence::seen_item(self.store.connection(), chat, item).map_err(|_| IntentError::new("internal"))?;
                    if news.ok_or_else(|| IntentError::field("not_found", "item_id"))? {
                        self.changed();
                    }
                }
            }
            "set_typing" => {
                let what = match req["what"].as_str() {
                    Some("text") => bit::WRITING,
                    Some("voice") => bit::RECORDING,
                    Some("none") => 0,
                    _ => return Err(IntentError::field("invalid_field", "what")),
                };
                let chat = req["conversation_id"].as_str().unwrap_or_default();
                self.writes_in(chat, what);
                #[cfg(feature = "translate")]
                if what == bit::WRITING {
                    self.translate_draft_near(client, chat);
                }
                self.notes_tick();
            }
            _ => {
                let active = req["active"].as_bool().ok_or_else(|| IntentError::field("invalid_field", "active"))?;
                self.presence.in_front.insert(client, active);
            }
        }
        Ok(answer)
    }

    /// Whether `client` said that the person has it in front of them.
    pub(super) fn is_in_front(&self, client: u64) -> bool {
        self.presence.in_front.get(&client) == Some(&true)
    }

    /// The person read a whole chat: they said so, or answered it.
    pub(super) fn read_all(&self, conversation: &str) {
        let _ = presence::seen_all(self.store.connection(), conversation);
    }
    /// `client` opened a chat: read, unless it will say what was on the screen.
    pub(super) fn shown_by(&self, client: u64, conversation: &str) {
        if self.clients.get(&client).is_some_and(|c| !c.audience.has(SEEN)) {
            self.read_all(conversation);
        }
    }
    /// Something arrived in a chat in front of the person: the same.
    pub(super) fn shown_in_front(&self, conversation: &str) {
        if self.notify_in_front_whole(conversation) {
            self.read_all(conversation);
        }
    }

    /// Also when a message went: then the person stopped.
    pub(super) fn writes_in(&mut self, conversation: &str, what: u8) {
        if what == 0 {
            self.presence.writes.remove(conversation);
        } else if self.presence.writes.len() < 64 {
            self.presence.writes.insert(conversation.to_owned(), (what, Instant::now() + WRITES));
        }
    }

    /// The chats of linked apps the person writes in now, and whether they record. Nothing if they don't share that.
    pub(super) fn writes_linked(&self) -> Vec<(String, bool)> {
        if self.shares() & bit::TYPING == 0 {
            return vec![];
        }
        let now = Instant::now();
        let linked = self.presence.writes.iter().filter(|(chat, (_, until))| super::plugins::chats::is_linked(chat) && *until > now);
        linked.map(|(chat, (what, _))| (chat.clone(), *what == bit::RECORDING)).collect()
    }
    pub(super) fn shows_writing(&self) -> bool {
        self.shares() & bit::TYPING != 0
    }

    /// Whether the person is here now: their phone's app is in front, or on a computer an app says so.
    fn here(&self) -> bool {
        match super::routes::phone() {
            true => !self.phone_in_background() && self.shows_presence(),
            false => self.presence.in_front.values().any(|front| *front),
        }
    }

    /// What `conversation` is told, over the relay or not.
    fn presence_for(&mut self, conversation: &str, shares: u8, here: bool, relay: bool) -> Presence {
        let both = shares & presence::told(self.store.connection(), conversation).bits;
        let mut said = Presence { bits: shares, ..Default::default() };
        if both & bit::READ != 0 {
            (said.read_from, said.read_to) = self.read_span(conversation);
        }
        if both & bit::LAST_SEEN != 0 {
            said.bits |= if here { bit::ACTIVE } else { 0 };
            said.last_seen = self.presence.last_here as u64;
        }
        if both & bit::TYPING != 0 && !relay {
            said.bits |= self.presence.writes.get(conversation).map_or(0, |(what, _)| *what);
        }
        said
    }

    fn read_span(&mut self, conversation: &str) -> (u64, u64) {
        let version = self.store.version();
        if self.presence.read.0 != version {
            self.presence.read = (version, HashMap::new());
        }
        if let Some(read) = self.presence.read.1.get(conversation) {
            return *read;
        }
        let (from, to) = presence::read_span(self.store.connection(), conversation);
        let read = (from.max(0) as u64, to.max(0) as u64);
        self.presence.read.1.insert(conversation.to_owned(), read);
        read
    }

    fn presence_friend(&self, conversation: &str) -> bool {
        let person = self.store.person_with_conversation(conversation).ok().flatten();
        person.is_some_and(|p| p.relation == Relation::Friend && !p.key_change_pending)
    }

    /// READ_TO on a message to a friend who shares it too; READ_SPAN, which an older app skips, where some of it was
    /// read before that was shared.
    pub(super) fn with_read(&mut self, conversation: &str, frame: Frame) -> Frame {
        let both = self.shares() & presence::told(self.store.connection(), conversation).bits;
        if both & bit::READ == 0 || !self.presence_friend(conversation) {
            return frame;
        }
        self.notice_sharing();
        match self.read_span(conversation) {
            (0, to) => frame.with(tag::READ_TO, to.to_be_bytes()),
            (from, to) => frame.with(tag::READ_SPAN, span(from, to)),
        }
    }

    /// READ_TO or READ_SPAN of a friend's message.
    pub(super) fn heard_read(&mut self, conversation: &str, frame: &Frame) {
        let read = frame.get(tag::READ_SPAN).and_then(from_span).or_else(|| Some((0, frame.integer(tag::READ_TO)?)));
        let Some((from, to)) = read else { return };
        let millis = |at: u64| i64::try_from(at).unwrap_or(0);
        let conn = self.store.connection();
        let held = presence::told(conn, conversation);
        let news = Told { read_from: millis(from), read_to: millis(to), ..held };
        if self.presence_friend(conversation) && presence::tell_sent(conn, conversation, news).unwrap_or(false) {
            self.changed();
        }
    }

    /// After every input: what friends told, and what is due to them.
    pub(super) fn presence_pass(&mut self) {
        let now = Instant::now();
        // Not with every packet of a file.
        if let Some(next) = self.presence.looked.map(|at| at + LOOK_EVERY).filter(|next| *next > now) {
            return self.presence.due = Some(self.presence.due.map_or(next, |due| due.min(next)));
        }
        self.presence.looked = Some(now);
        self.presence.due = None;
        self.hear_presence(now);
        self.notice_sharing();
        let here = self.here();
        self.note_here(here);
        self.presence.writes.retain(|_, (_, until)| *until > now);
        let shares = presence::shared(self.store.connection());
        let resting = self.phone_in_background();
        let passes = self.presence.heard.values().filter_map(|heard| match heard.bits {
            bits if bits & (bit::WRITING | bit::RECORDING) != 0 => Some(heard.at + WRITING_COUNTS),
            bits if bits & bit::ACTIVE != 0 => Some(heard.at + HERE_COUNTS),
            _ => None,
        });
        let mut due = self.presence.writes.values().map(|(_, until)| *until).chain(passes).min();
        self.presence.sent.retain(|id, _| self.sessions.map.contains_key(id));
        // Not asked yet: nothing at all goes.
        let Some(shares) = shares else { return self.presence.due = due };
        for (head, conversation) in self.presence_sessions() {
            let id = self.message_path(head, false, &[]).unwrap_or(head);
            let Some(session) = self.sessions.map.get(&id) else { continue };
            let relay = session.meta.race_route(&session.channel) == RouteMethod::Relay;
            let said = self.presence_for(&conversation, shares, here, relay);
            let last = self.presence.sent.get(&id).copied();
            let writing = said.bits & (bit::WRITING | bit::RECORDING) != 0;
            let at = match last {
                None => now,
                // A phone app in the background says only what is new, and wakes no radio for it.
                Some((before, _)) if resting && before == said => continue,
                Some((_, at)) if relay => at + PACE,
                Some((before, at)) if before != said => at + APART,
                Some((_, at)) if writing => at + WRITING_PACE,
                Some((_, at)) if here => at + PACE,
                Some(_) => continue,
            };
            if at > now {
                due = Some(due.map_or(at, |due| due.min(at)));
                continue;
            }
            let session = self.sessions.map.get_mut(&id).expect("looked up above");
            if session.channel.send_presence(said.encode(), said.span(), monotonic_now()) {
                self.flush_writes(id);
            }
            self.presence.sent.insert(id, (said, now));
            let next = now + if writing && !relay { WRITING_PACE } else { PACE };
            due = Some(due.map_or(next, |due| due.min(next)));
        }
        self.presence.due = due;
    }

    pub(super) fn presence_wakeup(&self) -> Option<Duration> {
        self.presence.due.map(|due| due.saturating_duration_since(Instant::now()))
    }

    /// Friends' sessions whose app understands it. A phone's app in the background is left alone: nobody looks at it,
    /// and it is told how things are once it comes to the front.
    fn presence_sessions(&self) -> Vec<(u64, String)> {
        let of = |id: u64| {
            (self.routes.shows(id, shows::PRESENCE) && !self.routes.asleep(id)).then_some(())?;
            let session = self.sessions.map.get(&id)?;
            let friend = !self.is_own_device(session.channel.remote_identity()?);
            let conversation = session.conversation.clone().filter(|_| friend)?;
            self.presence_friend(&conversation).then_some((id, conversation))
        };
        self.status_sessions().into_iter().filter_map(of).collect()
    }

    /// The minute the person was last here: kept while they are, so that it is right after a crash too.
    fn note_here(&mut self, here: bool) {
        if self.presence.last_here == 0 {
            let held = state(self.store.connection(), LAST_HERE);
            self.presence.last_here = if let Ok(rusqlite::types::Value::Integer(at)) = held { at } else { 0 };
        }
        let minute = (unix_now() * 1000.0) as i64 / MINUTE * MINUTE;
        if here && minute != self.presence.last_here && self.shares() & bit::LAST_SEEN != 0 {
            self.presence.last_here = minute;
            let _ = set_state(self.store.connection(), LAST_HERE, minute.into());
        }
    }

    fn hear_presence(&mut self, now: Instant) {
        let mut news = false;
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for id in ids {
            let bytes = self.sessions.map.get_mut(&id).and_then(|s| s.channel.take_peer_presence());
            let Some(said) = bytes.as_deref().and_then(Presence::decode) else { continue };
            let Some(conversation) = self.carrier_conversation(id).map(str::to_owned) else { continue };
            let device = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
            let Some(device) = device.filter(|d| !self.is_own_device(d)) else { continue };
            if !self.presence_friend(&conversation) {
                continue;
            }
            let told = Told {
                bits: said.bits,
                read_from: i64::try_from(said.read_from).unwrap_or(0),
                read_to: i64::try_from(said.read_to).unwrap_or(0),
                last_seen: i64::try_from(said.last_seen).unwrap_or(0),
            };
            news |= presence::tell_live(self.store.connection(), &conversation, told, &device).unwrap_or(false);
            let heard = Heard { conversation, session: id, bits: said.bits, at: now };
            let before = self.presence.heard.insert(device, heard);
            news |= before.is_none_or(|b| b.bits != said.bits);
        }
        // Gone, or silent for too long: a moment passes by itself.
        let sessions = &self.sessions.map;
        let live = |id: &u64| sessions.get(id).is_some_and(|s| s.channel.is_established() && !s.channel.is_closed());
        for heard in self.presence.heard.values_mut() {
            let counts = |bits: u8, long: Duration| heard.bits & bits != 0 && now.duration_since(heard.at) >= long;
            let mut over = 0;
            if counts(bit::WRITING | bit::RECORDING, WRITING_COUNTS) {
                over |= bit::WRITING | bit::RECORDING;
            }
            if counts(bit::ACTIVE, HERE_COUNTS) || !live(&heard.session) {
                over |= bit::ACTIVE | bit::WRITING | bit::RECORDING;
            }
            if heard.bits & over != 0 {
                heard.bits &= !over;
                news = true;
            }
        }
        self.presence.heard.retain(|_, heard| live(&heard.session));
        if news {
            self.changed();
        }
    }

    pub(super) fn presence_gone(&mut self, client: u64) {
        self.presence.in_front.remove(&client);
    }

    /// What the views say of a friend.
    pub(super) fn presence_facts(&self, person: &Person) -> Option<PresenceFacts> {
        if person.relation != Relation::Friend || person.key_change_pending {
            return None;
        }
        let told = presence::told(self.store.connection(), &person.conversation_id);
        let both = self.shares() & told.bits;
        let bits = self.presence.heard.values().filter(|h| h.conversation == person.conversation_id);
        let bits = bits.fold(0, |all, heard| all | heard.bits);
        let (typing, seen) = (both & bit::TYPING != 0, both & bit::LAST_SEEN != 0);
        let facts = PresenceFacts {
            writing: typing && bits & bit::WRITING != 0,
            recording: typing && bits & bit::RECORDING != 0,
            here: seen && bits & bit::ACTIVE != 0,
            last_seen: if seen { told.last_seen } else { 0 },
        };
        (facts != PresenceFacts::default()).then_some(facts)
    }

    /// Whether a friend read what the person wrote at `at`, as far as the person shares it too.
    pub(super) fn friend_read(&self, conversation: &str, at: i64) -> bool {
        self.shares() & bit::READ != 0 && presence::friend_read(self.store.connection(), conversation, at)
    }

    pub(super) fn privacy_views(&self, builder: &SnapshotBuilder, view: &mut Value, settings: bool, world: &super::views::World) {
        if !builder.audience().has(PRESENCE) {
            return;
        }
        let shared = presence::shared(self.store.connection());
        if settings {
            view["privacy"] = builder.privacy(shared);
        } else {
            view["privacy_question"] = builder.privacy_question(shared, &world.people);
        }
    }
}
