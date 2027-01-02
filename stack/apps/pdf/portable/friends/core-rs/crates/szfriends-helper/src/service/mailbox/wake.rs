//! Wake hints share the authenticated mailbox connection. They cannot create a
//! conversation, accept a call, acknowledge an item or carry media.
use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use crate::server::{Connection, Reply};
use szfriends_core::store::changes;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(in crate::service) struct Wakes {
    pub(super) registration: Option<(u64, Instant, Value, Reply)>,
    refresh: Option<Refresh>,
    /// Who a call wake named: reached at once, so their call finds a route however long they had given up on us.
    caller: Option<(Key, Instant)>,
    pub(super) siblings: siblings::Siblings,
    /// Since when another of the person's devices is linked with this one.
    beside: Option<Instant>,
    /// When the app last said that it stops running until a push (`push_rest`).
    slept: Option<f64>,
    /// Who waits for the host to know the muted chats (`push_mutes`).
    mutes: Vec<(u64, Instant, Reply)>,
}

struct Refresh {
    /// A scheduled check has no incoming push whose contents might still be on the way.
    poll: bool,
    client: u64,
    start: Instant,
    /// The history when the wake came, as last looked at, and since when it is that.
    before: (i64, i64, i64),
    now: (i64, i64, i64),
    since: Instant,
    /// Since when nothing is left to fetch.
    checked: Option<Instant>,
    reply: Reply,
}

/// The app may stop again as soon as it is told. What came needs this long to be announced, and what was read on
/// another device often follows it.
const SETTLED: Duration = Duration::from_millis(1500);
/// None of the person's other devices answered in this time: they are off or away.
const ALONE: Duration = Duration::from_secs(6);

/// Nothing was left to fetch for this long: the phone may sleep again. Somebody's request, which the host held for this
/// phone, arrives within it.
const EMPTY: Duration = Duration::from_secs(3);

/// The app is told by then, whatever is still on its way: its system gives it little more.
const LATEST: Duration = Duration::from_secs(13);

/// How long the host remembers whom this person asked, and wakes them for the answer.
const ASKED: f64 = 7.0 * 86_400.0;

const CALLER_WAIT: Duration = Duration::from_secs(30);

/// Android freezes an app this soon after its work ended. The host connection from before is not worth asking.
const FROZEN: f64 = 8.0;
/// What waits for somebody who can't be reached keeps the app running this long.
const WAITS: f64 = 86_400.0;
/// A linked app's capability greeting gets its normal delivery window before it can wait for the next route.
const GREETING_GRACE: f64 = 300.0;
/// An iPhone gives an app that was closed about half a minute.
const MUTES_WAIT: Duration = Duration::from_secs(20);
/// A device of the person's own that was just added gets the history from the others.
const NEW_DEVICE: f64 = 1800.0;

fn uuid(s: &Value) -> bool {
    s.as_str().is_some_and(|s| {
        s.len() == 36
            && s.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
                }
            })
    })
}

fn registration(frame: &Value) -> Option<Value> {
    if !uuid(&frame["target"]) {
        return None;
    }
    if frame["type"] == "push_unregister" {
        return Some(json!({"type":"mailbox_wake_unregister","target":frame["target"]}));
    }
    let key = frame["wake_key"].as_str()?;
    if frame["type"] != "push_register"
        || key.len() != 44
        || STANDARD.decode(key).ok()?.len() != 32
        || !matches!(frame["environment"].as_str(), Some("development" | "production" | "webpush"))
    {
        return None;
    }
    let web = frame["environment"] == "webpush";
    let mut request = json!({"type":"mailbox_wake_register","target":frame["target"],
        "wake_key":key,"environment":frame["environment"]});
    if frame["alert"] == 1 && !web {
        request["alert"] = 1.into();
        request["sound"] = i32::from(frame["sound"] != 0).into();
    }
    if frame["mail"] == 1 && request["alert"] == 1 {
        request["mail"] = 1.into();
    }
    if web {
        for (field, size) in [("p256dh", 65), ("auth", 16)] {
            let value = frame[field].as_str()?;
            if URL_SAFE_NO_PAD.decode(value).ok()?.len() != size {
                return None;
            }
            request[field] = value.into();
        }
    }
    let mut any = false;
    for kind in ["message_token", "voip_token"] {
        if let Some(value) = frame.get(kind) {
            let t = value.as_str()?;
            let complete = if web {
                (32..=1024).contains(&t.len())
                    && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
            } else {
                (32..=512).contains(&t.len())
                    && t.len() % 2 == 0
                    && t.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            };
            if !complete {
                return None;
            }
            request[kind] = value.clone();
            any = true;
        }
    }
    any.then_some(request)
}

impl State {
    pub(in crate::service) fn push_intent(&mut self, connection: &Connection, frame: &Value, reply: Reply) {
        let client = connection.id();
        // This is not a general IPC token registration API. Only the in-process mobile builds accept it, and a
        // throwaway test home, which has an identity of its own.
        if !(cfg!(any(target_os = "ios", target_os = "android")) || self.notify.test_home)
            || self.removed_computer()
            || self.online.is_none()
            || !connection.client().is_some_and(|c| {
                matches!(c.toolkit.as_str(), "ios" | "android") && c.app_id == "app.shenzhen.messenger" && c.capabilities.contains("push.wake.v1")
            })
        {
            return reply.error("not_allowed", None, json!({}));
        }
        if frame["type"] == "push_key" {
            return reply.ok(json!({"key":self.mailbox.wake_key}));
        }
        if frame["type"] == "push_rest" {
            return self.push_rest(frame, reply);
        }
        if frame["type"] == "push_reader" {
            return match self.reader() {
                Some(reader) => reply.ok(reader),
                None => reply.error("not_ready", None, json!({})),
            };
        }
        if frame["type"] == "push_mutes" {
            // The person muted or unmuted a chat and may close the app: it keeps running until this is answered.
            self.wakes.mutes.push((client, Instant::now(), reply));
            return self.answer_mutes();
        }
        if frame["type"] == "push_refresh" && uuid(&frame["event"]) {
            self.woke_from_rest();
            let from = key(&frame["from"]);
            self.expect_call(from);
            // Whoever wrote may be on this very network: their known addresses, without the LAN's discovery, which only a
            // call starts (ADR 0032).
            // A scheduled check with a working host has no unknown sender to find. Keep the
            // usual local search when the host is unavailable or a real push wakes the app.
            let poll = frame["poll"] == true && self.tries_online();
            self.last_known_wake(from.is_some() || poll);
            if let Some(refresh) = self.wakes.refresh.as_mut() {
                // If a real push arrives during a poll, keep the full wait for the original caller.
                refresh.poll = false;
                return reply.error("busy", None, json!({}));
            }
            let (start, cursor) = (Instant::now(), self.wake_cursor());
            self.wakes.refresh = Some(Refresh { poll: poll && from.is_none(), client, start, before: cursor, now: cursor, since: start, checked: None, reply });
            self.mailbox.prompt(0.0);
            self.reach_siblings();
            self.reach_online();
            self.channels_woken();
            self.mailbox_step(None);
        } else if let Some(request) = registration(frame) {
            if self.wakes.registration.is_some() || self.mailbox.wake_pending {
                return reply.error("busy", None, json!({}));
            }
            self.wakes.registration = Some((client, Instant::now(), request, reply));
            self.wake_tick();
        } else {
            reply.error("invalid_field", None, json!({}))
        }
    }

    /// The app asks whether it may stop running until a push starts it again. `rest`: if so, connections go now, so that
    /// whoever writes next uses the mailbox at once. `ends`: iOS stops the app in a moment, whatever is still on its way:
    /// a connection that stays would only look alive. `ask`: the host sends this device a push, to see that one arrives.
    fn push_rest(&mut self, frame: &Value, reply: Reply) {
        let moving = self.rest_moves();
        // The Android settlement loop only needs a decision. During an active task or
        // transfer it cannot rest anyway. Older clients still receive the waiting flag.
        let skip = frame["only_rest"] == true && (frame["rest"] != true || moving);
        let defer_greeting = cfg!(target_os = "android")
            && frame["only_rest"] == true
            && frame["rest"] == true
            && frame["ask"] != true
            && frame["ends"] != true
            && !moving
            && self.phone_in_background()
            && self.wakes.refresh.is_none()
            && !self.wakes.caller.is_some_and(|(_, since)| since.elapsed() < CALLER_WAIT);
        let waiting = !skip && self.rest_leaves_waiting(defer_greeting);
        let mut asked = false;
        if frame["ask"] == true && self.mailbox.wake_own && !self.mobile_data_off() {
            if let (Some(generation), Some(online)) = (self.mailbox.generation, self.online.as_ref()) {
                let request = json!({"type":"mailbox_wake_own","devices":[hex::encode(self.devices.engine.device_key())]});
                online.online.links(move |_, host| host.send_wake(generation, request));
                asked = true;
            }
        }
        let rests = frame["rest"] == true && (frame["ends"] == true || !moving && !waiting) && self.phone_in_background();
        if rests {
            self.wakes.slept = Some(unix_now());
            self.rest_now();
        }
        let mut answer = json!({"moving":moving,"asked":asked,"rests":rests});
        if !skip {
            answer["waiting"] = json!(waiting);
        }
        reply.ok(answer);
    }

    fn answer_mutes(&mut self) {
        let told = self.mailbox.knows_mutes();
        for (client, since, reply) in std::mem::take(&mut self.wakes.mutes) {
            if told || since.elapsed() >= MUTES_WAIT || !self.clients.contains_key(&client) {
                reply.ok(json!({"told":told}));
            } else {
                self.wakes.mutes.push((client, since, reply));
            }
        }
    }

    /// The host connection died while the app stood still, and nothing says so: a new one at once, instead of finding
    /// that out first.
    fn woke_from_rest(&mut self) {
        let Some(slept) = self.wakes.slept.take() else { return };
        if (unix_now() - slept).abs() >= FROZEN {
            if let Some(online) = &self.online {
                online.online.links(|_, host| host.woke());
            }
        }
    }

    /// Something is on its way that ends if the app stops: a file, a call, a copy to or from another device of theirs.
    fn rest_moves(&self) -> bool {
        #[cfg(feature = "translate")]
        if self.translate_moves() {
            return true;
        }
        self.sessions.moving()
            || self.pulls.current.is_some()
            || self.boost.active()
            || self.calls.using_media()
            || self.mailbox.upload_keeps_awake()
            || self.mailbox.preparing.is_some()
            || self.mailbox.incoming.is_some()
            || self.mailbox.telling_mutes()
            || self.channels_fetching()
            || self.notify_holds()
            || self.devices.links.keys().any(|d| self.device_sends_more(d) || self.device_lacks_more(d))
            || self.has_new_device()
    }

    fn has_new_device(&self) -> bool {
        let Some(root) = self.devices.engine.root_key(&self.store) else { return false };
        let devices = devices::devices_of_root(self.store.connection(), &root).unwrap_or_default();
        devices.len() > 1 && devices.iter().any(|d| d.revoked_at.is_none() && (unix_now() - d.added_at).abs() < NEW_DEVICE)
    }

    /// Something of today is neither delivered nor with the host: only this app running can still bring it over.
    fn rest_leaves_waiting(&self, defer_greeting: bool) -> bool {
        let now = unix_now();
        // Recent queued work is usually sparse. Reuse the waiting index so that
        // only conversations with candidates need the delivery and trust checks.
        const SPARSE_ROWS: usize = 16;
        let recent = (|| -> rusqlite::Result<Vec<String>> {
            let mut sql = self.store.connection().prepare_cached(
                "SELECT conversation_id FROM outbox INDEXED BY outbox_waiting_since
                 WHERE state IN (0,1,2) AND created_at >= ?1 LIMIT ?2"
            )?;
            let rows = sql.query_map(rusqlite::params![now - WAITS, (SPARSE_ROWS + 1) as i64], |row| row.get(0))?;
            rows.collect()
        })();
        let mut unrouted = None;
        let mut waits = |person: &Person| {
            let conversation = &person.conversation_id;
            let Ok(pending) = self.store.pending_outbox(conversation) else { return false };
            let mut pending = pending.iter().filter(|e| now - e.created_at < WAITS).peekable();
            if pending.peek().is_none() {
                return false;
            }
            let mail = for_mailbox(self.store.connection(), conversation, now).unwrap_or_default();
            pending.any(|e| match e.kind {
                OutboxKind::Answer => true,
                // A change their apps don't take stays here, however long this one runs.
                OutboxKind::Change if !person.identity_key.is_some_and(|root| super::send::change_goes(&self.store, e, &root)) => false,
                _ => mail.contains(&e.entry_id)
                    && !self.mailbox.rechecks.contains_key(&e.entry_id)
                    && !(defer_greeting
                        && self.stale_linked_greeting(e, now)
                        && *unrouted.get_or_insert_with(|| self.greeting_unrouted())),
            })
        };
        if let Ok(mut conversations) = recent {
            if conversations.len() <= SPARSE_ROWS {
                conversations.sort_unstable();
                conversations.dedup();
                let people: Option<Vec<_>> = conversations.iter()
                    .map(|id| self.store.person_with_conversation(id).ok().flatten())
                    .collect();
                if let Some(people) = people {
                    return people.iter().filter(|person| trusted(person)).any(waits);
                }
            }
        }
        // Large outboxes and stores still building the optional index use the regular scan.
        self.store.people_by_latest_interaction().unwrap_or_default().iter().filter(|p| trusted(p)).any(waits)
    }

    fn greeting_unrouted(&self) -> bool {
        self.mailbox.generation.is_none()
            && self.online.as_ref().is_some_and(|online| !online.is_available())
            && !self.routes.trying_online()
            && self.sessions.map.values().all(|session| session.channel.is_closed())
            && self.nearby.dials.is_empty()
            && self.nearby.dialing.is_empty()
            && self.nearby.staged.is_empty()
            && !self.known_dial_running()
    }

    /// Background settlement may leave an old capability greeting in the outbox until a route is available.
    fn stale_linked_greeting(&self, entry: &OutboxEntry, now: f64) -> bool {
        if entry.kind != OutboxKind::Message
            || !now.is_finite()
            || !entry.created_at.is_finite()
            || !entry.queued_at.is_finite()
            || now - entry.created_at.max(entry.queued_at) < GREETING_GRACE
        {
            return false;
        }
        let Some(token) = entry.client_token.as_deref().and_then(|token| token.strip_prefix("szp2.hello.")) else {
            return false;
        };
        let lower_hex = |key: &str, len: usize| {
            key.len() == len && key.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        };
        if !lower_hex(token, 32) {
            return false;
        }
        let Some(item) = entry.item_id.as_deref() else { return false };
        let conn = self.store.connection();
        let body: rusqlite::Result<String> = conn.query_row(
            "SELECT body FROM messages WHERE conversation_id=?1 AND item_id=?2 AND kind=0 AND direction=1 AND cancelled=0",
            [entry.conversation_id.as_str(), item],
            |row| row.get(0),
        );
        let Ok(body) = body else { return false };
        let Some(carrier) = body.strip_prefix("Hello\nSZP2 ") else { return false };
        let Ok(Value::Object(meta)) = serde_json::from_str(carrier) else { return false };
        let Some(source) = meta.get("source").and_then(Value::as_str).filter(|source| !source.is_empty()) else {
            return false;
        };
        if !meta.get("kind").is_some_and(|kind| kind == "hello")
            || !meta.get("can").and_then(Value::as_array).is_some_and(|can| {
                can.is_empty() || matches!(can.as_slice(), [expires, read] if expires == "expires" && read == "read")
            })
            || !meta.get("devices").and_then(Value::as_object).is_some_and(|devices| {
                devices.iter().all(|(key, can)| lower_hex(key, 64) && can.as_array().is_some_and(|can| {
                    matches!(can.as_slice(), [first] if first == "expires" || first == "ai")
                        || matches!(can.as_slice(), [expires, ai] if expires == "expires" && ai == "ai")
                }))
            })
            || !matches!(meta.get("level").and_then(Value::as_i64), Some(2 | 3))
            || !meta.get("timestamp_ms").and_then(Value::as_u64).is_some_and(|at| at > 0)
            || !meta.get("waits_for").is_none_or(|names| names.as_array().is_some_and(|names| {
                !names.is_empty() && names.iter().all(Value::is_string)
            }))
            || !meta.get("ai").is_none_or(|ai| ai == &Value::Bool(false))
            || !meta.keys().all(|key| matches!(key.as_str(),
                "kind" | "source" | "can" | "devices" | "level" | "timestamp_ms" | "waits_for" | "ai"))
        {
            return false;
        }
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM szp_apps WHERE peer=?1 AND source=?2 AND linked=1)",
            [entry.conversation_id.as_str(), source],
            |row| row.get::<_, bool>(0),
        ).unwrap_or(false)
    }

    pub(in crate::service) fn expected_caller(&self) -> Option<Key> {
        self.wakes.caller.filter(|(_, at)| at.elapsed() < CALLER_WAIT).map(|(key, _)| key)
    }

    pub(in crate::service) fn expects_caller(&self, person: &Person) -> bool {
        self.expected_caller().is_some_and(|key| Some(key) == person.identity_key)
    }

    // The phone may have slept through its host connection dying and every wait counted since. Check that connection,
    // and connect to the caller from here: they may have stopped trying to reach us long ago.
    fn expect_call(&mut self, from: Option<Key>) {
        let Some(root) = from else { return };
        let Ok(Some(person)) = self.store.person_with_identity_key(&root) else { return };
        if !trusted(&person) || self.mobile_data_off() {
            return;
        }
        self.wakes.caller = Some((root, Instant::now()));
        self.find_caller_on_network();
        if self.sessions.live_for(&person.conversation_id).is_none() {
            if let Some(online) = &self.online {
                online.network_changed();
            }
            self.reach_caller(&person);
        } else {
            for device in person.identity_key.into_iter().chain(self.friend_other_devices(&person).iter().map(|d| d.device_key)) {
                self.data_channel_for_call(&device);
            }
        }
    }

    /// What this device was woken for may be on another one of the person's (siblings.rs).
    pub(super) fn reach_siblings(&self) {
        let Some(online) = self.online.as_ref().filter(|_| !self.mobile_data_off()) else { return };
        let others = self.devices.engine.other_device_keys(&self.store);
        let missing: Vec<_> = others.into_iter().filter(|d| !self.devices.links.contains_key(d)).collect();
        if missing.is_empty() {
            return;
        }
        // The waits and the host connection from before this device slept say nothing now.
        online.network_changed();
        for device in missing {
            online.online.reach_now(device);
        }
    }

    /// Every device of theirs, now: a call on either side must not wait out what earlier tries left.
    pub(in crate::service) fn reach_caller(&self, person: &Person) {
        let Some(online) = self.online.as_ref().filter(|o| o.is_available()) else { return };
        for device in person.identity_key.into_iter().chain(self.friend_other_devices(person).iter().map(|d| d.device_key)) {
            online.online.reach_now(device);
        }
    }

    pub(in crate::service) fn wake_cursor(&self) -> (i64, i64, i64) {
        let conn = self.store.connection();
        // Each alone: a table this profile has not needed yet counts as nothing and never hides the others.
        let newest = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        (
            newest("SELECT coalesce(max(seq),0) FROM messages"),
            newest("SELECT coalesce(max(seq),0) FROM group_history") + changes::cursor(conn) + self.channels_told(),
            newest("SELECT coalesce(CAST(max(request_at) AS INTEGER),0) FROM friends WHERE relation=0"),
        )
    }

    /// The wake may be for something the mailbox knows nothing of and that takes longer to arrive: a call, or the answer
    /// of somebody this person asked, who first has to connect.
    fn wake_expects_more(&self) -> bool {
        let asked = "SELECT EXISTS(SELECT 1 FROM friends WHERE relation=?1 AND coalesce(request_at,0)>?2)";
        self.wakes.caller.is_some_and(|(_, at)| at.elapsed() < CALLER_WAIT)
            || self
                .store
                .connection()
                .query_row(asked, rusqlite::params![szfriends_core::store::Relation::OutgoingRequest as i64, unix_now() - ASKED], |r| r.get(0))
                .unwrap_or(true)
    }

    pub(in crate::service) fn wake_tick(&mut self) {
        self.siblings_tick();
        self.answer_mutes();
        let others = self.devices.engine.other_device_keys(&self.store);
        let linked = others.iter().any(|d| self.devices.links.contains_key(d));
        self.wakes.beside = self.wakes.beside.filter(|_| linked).or(linked.then(Instant::now));
        if let Some(mut refresh) = self.wakes.refresh.take() {
            let cursor = self.wake_cursor();
            if cursor != refresh.now {
                (refresh.now, refresh.since) = (cursor, Instant::now());
            }
            let changed = cursor != refresh.before;
            // Nothing is left for this device: not at the host, and not on the person's other devices that are here.
            let synced = match self.wakes.beside {
                Some(at) => at.elapsed() >= SETTLED,
                None => others.is_empty() || refresh.start.elapsed() >= ALONE,
            };
            let fetching = self.channels_fetching();
            let checked = self.mailbox.read_to_end(refresh.start) && synced && !fetching && refresh.since.elapsed() >= SETTLED;
            if !checked {
                self.mailbox.list_again();
            }
            refresh.checked = refresh.checked.filter(|_| checked).or(checked.then(Instant::now));
            // The phone may sleep after the answer, and takes it that what came is announced: nothing is held back then.
            let late = refresh.start.elapsed() >= LATEST;
            // The mailbox, channels and sibling check have all settled. Only a scheduled
            // check with no news can avoid the extra grace period for an incoming push.
            let empty = refresh.checked.is_some_and(|at| (refresh.poll && !changed) || at.elapsed() >= EMPTY)
                && !self.wake_expects_more();
            if !self.clients.contains_key(&refresh.client) || self.removed_computer() {
                refresh.reply.error("not_allowed", None, json!({}));
            } else if !self.notify_holds() && (changed && !fetching && refresh.since.elapsed() >= SETTLED || empty)
                || late
            {
                if late {
                    self.notify_now();
                }
                refresh.reply.ok(json!({"changed":changed,"checked":checked}));
            } else {
                self.wakes.refresh = Some(refresh);
            }
        }
        if let Some((client, start, request, reply)) = self.wakes.registration.take() {
            if !self.clients.contains_key(&client)
                || self.removed_computer()
                || start.elapsed() > Duration::from_secs(7)
            {
                reply.error("unavailable", None, json!({}));
                return;
            }
            // Do not queue a registration behind a file transfer. Once sent,
            // hold its slot through the reply, even if the UI stops waiting.
            if self.mailbox.wake
                && !self.mailbox.wake_pending
                && self.mailbox.window.pending.is_empty()
                && !self.mobile_data_off()
                && self.mailbox.window.allowance() > 0
            {
                if let Some(generation) = self.mailbox.generation {
                    let mut mail = std::mem::take(&mut self.mailbox);
                    mail.wake_pending = true;
                    mail.since = unix_now();
                    let mut request = request.clone();
                    // Known only now, with the host connected. An older one would refuse the whole registration.
                    if !mail.wake_mail {
                        request.as_object_mut().map(|r| r.remove("mail"));
                    }
                    mail.window.dispatch(self, generation, request);
                    self.mailbox = mail;
                }
            }
            self.wakes.registration = Some((client, start, request, reply));
        }
    }

    // Called only for a locally initiated, direct, private call. Use a service
    // deadline, never an outbox entry that could ring after a disconnect.
    pub(in crate::service) fn wake_call(&mut self, root: Key, id: [u8; 16], waiting: &[Key]) -> bool {
        if !self.mailbox.wake || self.mobile_data_off() || waiting.is_empty() {
            return false;
        }
        let (Some(generation), Some(o)) = (self.mailbox.generation, self.online.as_ref()) else { return false };
        let devices: Vec<_> = waiting.iter().take(64).map(hex::encode).collect();
        let request = json!({"type":"mailbox_wake_call","call":hex::encode(id),"recipient":hex::encode(root),
            "devices":devices});
        let now = Instant::now();
        o.online.links(move |_, host| {
            if now.elapsed() < Duration::from_secs(2) {
                host.send_wake(generation, request);
            }
        });
        true
    }
}

#[cfg(not(feature = "feedback"))]
impl State {
    fn channels_woken(&mut self) {}
    fn channels_fetching(&self) -> bool {
        false
    }
    fn channels_told(&self) -> i64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn register_only_expected_fields_and_complete_tokens() {
        let mut r = json!({"type":"push_register","target":"f5784432-c8f8-42ce-bfef-ed9b72e729e4",
            "environment":"development","wake_key":STANDARD.encode([19;32]),"id":"2","text":"excluded"});
        assert!(registration(&r).is_none());
        r["voip_token"] = "11".repeat(32).into();
        let valid = registration(&r).unwrap();
        assert!(valid.get("text").is_none() && valid.get("id").is_none());
        assert_eq!(valid["type"], "mailbox_wake_register");
        for k in ["target", "message_token", "environment", "wake_key", "voip_token"] {
            let mut broken = r.clone();
            broken[k] = "bad".into();
            assert!(registration(&broken).is_none(), "{k}");
        }
        r["type"] = "push_unregister".into();
        assert_eq!(registration(&r).unwrap().as_object().unwrap().len(), 2);
    }
}
