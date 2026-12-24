//! A message reaches one of the person's devices over a live session. Their others have it by sync, but a phone whose
//! app the system stopped does not sync: the device that received it asks the host to wake those that lack it.
//! The host stores nothing for this. The woken device fetches the message, and what was read, from this one.
use super::*;
use std::time::{Duration, Instant};
use szfriends_core::{store::linked, store::sync_history, sync::vector_covers};

/// Long enough for a connected device to say it has the message, and for the person to have read it here.
const SETTLE: Duration = Duration::from_millis(1500);
/// The host counts these with a connection's few other requests.
const APART: Duration = Duration::from_secs(4);
/// A host out of reach for longer: the message is no news any more.
const KEEP: Duration = Duration::from_secs(60);
const SCAN: i64 = 500;

struct Arrived {
    at: Instant,
    seq: i64,
    conversation: String,
    item: String,
}

#[derive(Default)]
pub(in crate::service) struct Siblings {
    /// The last row of `messages` looked at, and the store's version then.
    seen: Option<(i64, u64)>,
    waiting: VecDeque<Arrived>,
    asked: Option<Instant>,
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
        area.ask(self, &others);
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
            return;
        };
        if scanned == version {
            return;
        }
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
                    let row = Arrived { at: Instant::now(), seq: r.get(0)?, conversation: r.get(1)?, item: r.get(2)? };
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
                state.changed();
            }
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
            let origins =
                sync_history::origins_of_item(state.store.connection(), &arrived.item, &arrived.conversation)
                    .unwrap_or_default();
            asleep.extend(held.iter().filter_map(|(device, vector)| {
                let has = vector.as_ref().is_some_and(|v| origins.iter().any(|(a, seq)| vector_covers(v, a, *seq)));
                (!has).then_some(**device)
            }));
        }
        if asleep.is_empty() {
            return;
        }
        self.asked = Some(Instant::now());
        let devices: Vec<_> = asleep.iter().take(64).map(hex::encode).collect();
        let request = json!({"type":"mailbox_wake_own","devices":devices});
        online.online.links(move |_, host| host.send_wake(generation, request));
    }
}

/// The person read it on this device, has its chat in front of them, or muted it.
fn read_here(state: &State, arrived: &Arrived) -> bool {
    let conn = state.store.connection();
    if let Some(settled) = crate::service::plugins::chats::is_settled(state, arrived.seq) {
        return settled;
    }
    let unread = conn
        .query_row("SELECT unread_count FROM friends WHERE conversation_id=?1", [&arrived.conversation], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0);
    unread == 0 || state.notify_focused(&arrived.conversation)
}
