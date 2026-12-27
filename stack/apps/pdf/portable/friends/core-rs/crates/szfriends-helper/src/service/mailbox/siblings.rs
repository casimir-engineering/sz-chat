//! A message reaches one of the person's devices over a live session. Their others have it by sync, but a phone whose
//! app the system stopped does not sync: the device that received it asks the host to wake those that lack it.
//! The host stores nothing for this. The woken device fetches the message, and what was read, from this one.
use super::*;
use std::time::{Duration, Instant};
use szfriends_core::{store::{apart, linked, sync_history}, sync::vector_covers};

/// Long enough for a connected device to say it has the message, and for the person to have read it here.
const SETTLE: Duration = Duration::from_millis(1500);
/// The host counts these with a connection's few other requests.
const APART: Duration = Duration::from_secs(4);
/// Still unread here by then: the person is not at this device, and one whose app was closed for good says so visibly.
const UNREAD: Duration = Duration::from_secs(20);
/// A host out of reach for longer: the message is no news any more.
const KEEP: Duration = Duration::from_secs(60);
const SCAN: i64 = 500;
const GROUP: &str = "group:";

fn newest_group_post(conn: &rusqlite::Connection) -> i64 {
    conn.query_row("SELECT coalesce(max(seq),0) FROM group_history", [], |r| r.get(0)).unwrap_or(0)
}

struct Arrived {
    at: Instant,
    seq: i64,
    conversation: String,
    /// Empty for somebody's request to become friends.
    item: String,
    /// The devices that were linked with this one since, and so have a request.
    reached: HashSet<Key>,
}

#[derive(Default)]
pub(in crate::service) struct Siblings {
    /// The last row of `messages` looked at, and the store's version then.
    seen: Option<(i64, u64)>,
    /// The last row of `group_history` looked at.
    group: i64,
    waiting: VecDeque<Arrived>,
    asked: Option<Instant>,
    /// Asked for once, silently.
    ringing: VecDeque<Arrived>,
    /// The newest friend request looked at.
    requests: Option<f64>,
}

impl State {
    /// Whether this device can ask for its siblings to be woken, and has any.
    pub(super) fn siblings_tick(&mut self) {
        let others = self.devices.engine.other_device_keys(&self.store);
        if others.is_empty() || self.removed_computer() {
            self.wakes.siblings = Siblings::default();
            return;
        }
        let mut area = std::mem::take(&mut self.wakes.siblings);
        area.scan(self);
        area.waiting.retain(|a| a.at.elapsed() < KEEP);
        area.ringing.retain(|a| a.at.elapsed() < KEEP);
        for arrived in area.ringing.iter_mut().filter(|a| a.item.is_empty()) {
            arrived.reached.extend(others.iter().filter(|d| self.devices.links.contains_key(*d)));
        }
        area.ask(self, &others);
        area.ring(self, &others);
        self.wakes.siblings = area;
    }
}

impl Siblings {
    /// Friends' messages and files that came here over a live session. The host already woke everybody for those it
    /// stored, and those that came by sync are the receiving device's to announce.
    fn scan(&mut self, state: &mut State) {
        let conn = state.store.connection();
        let version = state.store.version();
        let Some((last, scanned)) = self.seen else {
            let last = conn.query_row("SELECT coalesce(max(seq),0) FROM messages", [], |r| r.get(0)).unwrap_or(0);
            self.seen = Some((last, version));
            self.group = newest_group_post(conn);
            return;
        };
        if scanned == version {
            return;
        }
        self.scan_requests(conn);
        self.scan_groups(state);
        let me = state.devices.engine.device_key().to_vec();
        let found = conn
            .prepare(
                "SELECT m.seq,m.conversation_id,m.item_id,m.body,m.direction=0 AND m.kind IN (0,1)
                   AND f.relation=2 AND f.key_change_pending=0
                   AND NOT EXISTS(SELECT 1 FROM sync_origins o WHERE o.conversation_id=m.conversation_id
                     AND o.item_id=m.item_id AND o.author<>?2)
                   AND NOT EXISTS(SELECT 1 FROM delivery_summary d WHERE d.thread=m.conversation_id
                     AND d.item=m.item_id AND d.route='mailbox')
                 FROM messages m JOIN friends f USING(conversation_id) WHERE m.seq>?1 ORDER BY m.seq LIMIT ?3",
            )
            .and_then(|mut q| {
                q.query_map(rusqlite::params![last, me, SCAN], |r| {
                    let body: Option<String> = r.get(3)?;
                    let news = r.get::<_, bool>(4)? && body.as_deref().is_none_or(linked::is_news);
                    let row = Arrived { at: Instant::now(), seq: r.get(0)?, conversation: r.get(1)?, item: r.get(2)?, reached: HashSet::new() };
                    Ok((news, row))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            });
        let Ok(found) = found else { return };
        // A full page: the next tick goes on from there.
        let version = if found.len() as i64 == SCAN { version.wrapping_sub(1) } else { version };
        self.seen = Some((found.last().map_or(last, |(_, a)| a.seq), version));
        self.waiting.extend(found.into_iter().filter_map(|(news, arrived)| news.then_some(arrived)));
        // What arrives in the chat in front of the person is read: the other devices need not announce it later.
        let mut fronts: Vec<_> = self.waiting.iter().map(|a| &a.conversation).collect();
        fronts.dedup();
        for chat in fronts.into_iter().filter(|c| state.notify_focused(c)).cloned().collect::<Vec<_>>() {
            let read = "UPDATE friends SET unread_count=0 WHERE conversation_id=?1 AND unread_count>0";
            if state.store.connection().execute(read, [&chat]).is_ok_and(|n| n > 0) {
                state.shown_in_front(&chat);
                state.changed();
            }
        }
    }

    /// The same for groups' messages.
    fn scan_groups(&mut self, state: &State) {
        let conn = state.store.connection();
        let last = std::mem::replace(&mut self.group, newest_group_post(conn));
        if last == self.group {
            return;
        }
        let me = state.devices.engine.device_key();
        let live = "SELECT seq,gid FROM group_history h WHERE seq>?1 AND NOT EXISTS(SELECT 1 FROM delivery_summary d
            WHERE d.thread='g:'||h.gid AND d.item='h'||h.seq AND d.route='mailbox') ORDER BY seq LIMIT ?2";
        let live = conn.prepare(live).and_then(|mut q| {
            q.query_map([last, SCAN], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(i64, String)>>>()
        });
        for (seq, gid) in live.unwrap_or_default() {
            let Some((item, false)) = state.store.group_post_event(seq, &me) else { continue };
            if state.store.group_post_waits(seq) {
                let conversation = format!("{GROUP}{gid}");
                self.waiting.push_back(Arrived { at: Instant::now(), seq, conversation, item, reached: HashSet::new() });
            }
        }
    }

    /// The host woke the person's phones for a request itself, silently.
    fn scan_requests(&mut self, conn: &rusqlite::Connection) {
        let since = *self.requests.get_or_insert_with(unix_now);
        let found = conn
            .prepare("SELECT conversation_id,request_at FROM friends WHERE relation=0 AND request_at>?1 LIMIT 20")
            .and_then(|mut q| {
                q.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, f64)>>>()
            });
        for (conversation, at) in found.unwrap_or_default() {
            self.requests = Some(at.max(self.requests.unwrap_or(at)));
            let (item, reached) = (String::new(), HashSet::new());
            self.ringing.push_back(Arrived { at: Instant::now(), seq: 0, conversation, item, reached });
        }
    }

    fn ask(&mut self, state: &mut State, others: &[Key]) {
        if !self.waiting.front().is_some_and(|a| a.at.elapsed() >= SETTLE)
            || self.asked.is_some_and(|at| at.elapsed() < APART)
            || !state.mailbox.wake_own
            || state.mobile_data_off()
        {
            return;
        }
        let (Some(generation), Some(online)) = (state.mailbox.generation, state.online.as_ref()) else { return };
        let held: Vec<_> = others.iter().map(|d| (d, state.devices.engine.vector_held_by(&state.store, d))).collect();
        let mut asleep: HashSet<Key> = HashSet::new();
        let _ = crate::service::plugins::sync(state.store.connection());
        while self.waiting.front().is_some_and(|a| a.at.elapsed() >= SETTLE) {
            let Some(arrived) = self.waiting.pop_front() else { break };
            if read_here(state, &arrived) {
                continue;
            }
            let lacking = lacking(state, &arrived, &held);
            if !lacking.is_empty() && state.mailbox.wake_alert {
                self.ringing.push_back(arrived);
            }
            asleep.extend(lacking);
        }
        if asleep.is_empty() {
            return;
        }
        self.asked = Some(Instant::now());
        let devices: Vec<_> = asleep.iter().take(64).map(hex::encode).collect();
        let request = json!({"type":"mailbox_wake_own","devices":devices});
        online.online.links(move |_, host| host.send_wake(generation, request));
    }

    /// The silent wake brought nothing and nobody read it here: the host shows its "New message" on those devices.
    fn ring(&mut self, state: &State, others: &[Key]) {
        let due = |a: &Arrived| a.at.elapsed() >= UNREAD;
        if !self.ringing.iter().any(due) || self.asked.is_some_and(|at| at.elapsed() < APART) || state.mobile_data_off()
        {
            return;
        }
        let (Some(generation), Some(online), true) =
            (state.mailbox.generation, state.online.as_ref(), state.mailbox.wake_alert)
        else {
            return;
        };
        let held: Vec<_> = others.iter().map(|d| (d, state.devices.engine.vector_held_by(&state.store, d))).collect();
        let mut asleep: HashSet<Key> = HashSet::new();
        let (now, later) = std::mem::take(&mut self.ringing).into_iter().partition(due);
        self.ringing = later;
        let now: VecDeque<Arrived> = now;
        for arrived in now {
            if arrived.item.is_empty() {
                let person = state.store.person_with_conversation(&arrived.conversation).ok().flatten();
                if person.is_some_and(|p| p.relation == Relation::IncomingRequest) {
                    asleep.extend(others.iter().filter(|d| !arrived.reached.contains(*d)));
                }
            } else if !read_here(state, &arrived) {
                asleep.extend(lacking(state, &arrived, &held));
            }
        }
        if asleep.is_empty() {
            return;
        }
        self.asked = Some(Instant::now());
        let devices: Vec<_> = asleep.iter().take(64).map(hex::encode).collect();
        let request = json!({"type":"mailbox_wake_own","devices":devices,"alert":1});
        online.online.links(move |_, host| host.send_wake(generation, request));
    }
}

/// The devices that did not say they hold the message.
fn lacking(state: &State, arrived: &Arrived, held: &[(&Key, Option<szfriends_core::store::sync_log::Vector>)]) -> Vec<Key> {
    let origins = if arrived.conversation.starts_with(GROUP) {
        state.store.group_post_origins(&arrived.item)
    } else {
        sync_history::origins_of_item(state.store.connection(), &arrived.item, &arrived.conversation).unwrap_or_default()
    };
    // One that may not have it would find nothing.
    let rule = match arrived.conversation.starts_with(GROUP) {
        true => apart::Rule::default(),
        false => apart::of_item(state.store.connection(), &arrived.conversation, &arrived.item),
    };
    held.iter()
        .filter(|(device, _)| !rule.any() || apart::may(state.store.connection(), rule, device))
        .filter(|(_, v)| !v.as_ref().is_some_and(|v| origins.iter().any(|(a, seq)| vector_covers(v, a, *seq))))
        .map(|(device, _)| **device)
        .collect()
}

/// The person read it on this device, has its chat in front of them, or muted it.
fn read_here(state: &State, arrived: &Arrived) -> bool {
    let conn = state.store.connection();
    if let Some(gid) = arrived.conversation.strip_prefix(GROUP) {
        let quiet = state.notify_focused(&arrived.conversation) || state.group_muted(gid);
        return quiet || !state.store.group_post_waits(arrived.seq);
    }
    if let Some(settled) = crate::service::plugins::chats::is_settled(state, arrived.seq) {
        return settled;
    }
    let person = state.store.person_with_conversation(&arrived.conversation).ok().flatten();
    if person.is_some_and(|p| crate::service::plugins::chats::person_muted(state, &p)) {
        return true;
    }
    let unread = conn
        .query_row("SELECT unread_count FROM friends WHERE conversation_id=?1", [&arrived.conversation], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0);
    unread == 0 || state.notify_focused(&arrived.conversation)
}
