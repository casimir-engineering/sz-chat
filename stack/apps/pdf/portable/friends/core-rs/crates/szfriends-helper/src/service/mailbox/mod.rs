//! Store and forward over the existing authenticated host connection.
//! The live outbox stays authoritative. Reservation is not delivery.
pub(super) mod address;
mod content;
pub(super) mod keys;
mod quiet;
#[cfg(feature = "feedback")]
mod channels;
pub(super) mod mesh;
pub mod radio;
mod reader;
mod receive;
mod send;
mod siblings;
mod window;
pub(super) mod wake;

use super::State;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use szfriends_core::store::{
    apart,
    devices, unix_now, OutboxEntry, OutboxEvent, OutboxKind, Person, Relation, Store, TransferState,
};
use szfriends_mailbox_crypto as crypto;

type Key = [u8; 32];
const CHUNK: usize = 32768;
pub(super) const MAX_ITEM: u64 = 2_147_483_648;
const POLL: f64 = 8.0;
/// At rest, where the host says when something waits.
const REST_POLL: f64 = 240.0;
/// Anything larger waits behind messages and small files.
const LARGE: u64 = 1 << 20;
/// How long a stored item that nobody fetched yet can wait before the host is asked about it again.
const RECHECK_MAX: f64 = 120.0;
/// A message or small file that did not go: tried again after this, and each time after twice as long.
const AGAIN: f64 = 4.0;
const AGAIN_MAX: f64 = 600.0;
/// How long an answer to a small request may take before a fresh connection is tried, and again after that. On a
/// lossy route one lost answer can hold a connection up for half a minute, longer than a woken phone stays awake.
const PATIENCE: [f64; 3] = [8.0, 16.0, 45.0];

fn key(value: &Value) -> Option<Key> {
    hex::decode(value.as_str()?).ok()?.try_into().ok()
}

/// Part of an upload under way: another one started now would take its place.
fn is_upload(req: &Value) -> bool {
    matches!(req["type"].as_str(), Some("mailbox_keys" | "mailbox_begin" | "mailbox_put"))
}

fn trusted(person: &Person) -> bool {
    person.relation == Relation::Friend && !person.key_change_pending && person.identity_key.is_some()
}

fn roster(store: &Store, root: &Key) -> Option<HashSet<Key>> {
    let friend = store.person_with_identity_key(root).ok()??;
    if !trusted(&friend) || friend.identity_key != Some(*root) {
        return None;
    }
    let devices = devices::devices_of_root(store.connection(), root).ok()?;
    if devices.is_empty() {
        return Some(HashSet::from([*root]));
    }
    let chain = devices::chain_for_root(store.connection(), root).ok()??;
    Some(chain.authorized_devices().map(|d| d.device_key).collect())
}

#[derive(Default)]
pub(super) struct Mailbox {
    generation: Option<u64>,
    registered: bool,
    wake: bool,
    /// The host takes `mailbox_wake_own` (siblings.rs).
    wake_own: bool,
    /// The host sends visible pushes for marked items, and takes the muted chats (quiet.rs).
    wake_alert: bool,
    /// The host names the item in a visible push, for a phone that asks for it (reader.rs).
    wake_mail: bool,
    /// Where a phone reads the start of such an item.
    mail_url: Option<String>,
    /// The host tells a resting device when something waits.
    rest: bool,
    /// How long until the next look when nothing asks for one sooner.
    pace: f64,
    /// The latest time something asked for a look at.
    soon: f64,
    /// The store's version when the muted chats were last looked at.
    quiet_seen: Option<u64>,
    /// The host wakes for what is new in the channels this device reads (channels.rs).
    #[cfg(feature = "feedback")]
    wake_channel: bool,
    /// When the last list was asked for, and when the last one was that named nothing for this device.
    listed: Option<std::time::Instant>,
    empty: Option<std::time::Instant>,
    wake_key: Option<String>,
    wake_pending: bool,
    dir: PathBuf,
    next: f64,
    since: f64,
    window: window::Window,
    queue: VecDeque<Job>,
    grants: HashSet<Key>,
    pub(super) stored: HashSet<String>,
    pub(super) full: HashSet<String>,
    incoming: Option<Value>,
    outgoing: Option<send::Upload>,
    preparing: Option<std::sync::mpsc::Receiver<Option<(Value, tempfile::TempDir)>>>,
    waiting: HashMap<String, String>,
    /// Items this device could not open: when to try again, and how often that failed.
    paused: HashMap<String, (f64, usize)>,
    /// Entries the host already holds: when to ask about each again, and the wait after that.
    rechecks: HashMap<String, (f64, f64)>,
    /// What a connection did not bring: when to give each to the host again, and the wait after that.
    tries: HashMap<String, (f64, f64)>,
    /// How many connections in a row stopped answering.
    stalled: usize,
}

/// What a linked app's source sends that is no news: an import can be tens of thousands of messages. It waits for a
/// live session instead of filling the person's mailbox and waking their phone.
const LIVE_ONLY: [&str; 9] = [
    "\"history\":true",
    "\"from_me\":true",
    "\"update\":true",
    "\"notice\":true",
    "\"kind\":\"thread\"",
    "\"kind\":\"members\"",
    "\"kind\":\"reactions\"",
    "\"kind\":\"app\"",
    "\"kind\":\"media\"",
];

/// How long something waits for a live session before it goes to the host: a file two seconds, since its bytes would
/// go twice, and what is only words a moment. The copy that comes second is dropped where it arrives.
const FILE_WAITS: f64 = 2.0;
const WORDS_WAIT: f64 = 0.6;

/// The entries of a conversation that waited long enough for a live session, newest first.
fn waited(conn: &rusqlite::Connection, conversation: &str, now: f64) -> rusqlite::Result<Vec<String>> {
    let files = for_mailbox(conn, conversation, now - FILE_WAITS)?;
    let mut all = for_mailbox(conn, conversation, now - WORDS_WAIT)?;
    if all.len() > files.len() {
        let offer = "SELECT EXISTS(SELECT 1 FROM outbox WHERE entry_id=?1 AND kind=2)";
        let mut offer = conn.prepare(offer)?;
        let mut young = HashSet::new();
        let older_ids = (files.len() >= 512).then(|| files.iter().collect::<HashSet<&String>>());
        for id in all.iter().filter(|id| {
            older_ids.as_ref().map_or_else(|| !files.contains(id), |older| !older.contains(id))
        }) {
            if offer.query_row([id], |r| r.get(0))? {
                young.insert(id.clone());
            }
        }
        all.retain(|id| !young.contains(id));
    }
    Ok(all)
}

/// The entries of a conversation the host may keep, newest first.
fn for_mailbox(conn: &rusqlite::Connection, conversation: &str, through: f64) -> rusqlite::Result<Vec<String>> {
    // Until they have updated, their app could not read it.
    if szfriends_core::store::releases::all_before(conn, conversation, crate::service::routes::oldest_friend()) {
        return Ok(vec![]);
    }
    let live_only = szfriends_core::store::linked::says_sql(&LIVE_ONLY);
    conn.prepare(&format!(
        "SELECT o.entry_id FROM outbox o LEFT JOIN messages m
           ON o.kind=1 AND m.conversation_id=o.conversation_id AND m.item_id=o.item_id
         WHERE o.conversation_id=?1 AND o.state IN (0,1,2) AND o.kind IN (1,2,5,6) AND o.queued_at<=?2
           AND NOT {live_only} ORDER BY o.created_at DESC,o.entry_id DESC"
    ))?
    .query_map(rusqlite::params![conversation, through], |r| r.get(0))?
    .collect()
}

enum Job {
    Request(Value),
    Receive(Value),
    Check(Key, String),
    Send(Key, OutboxEntry),
}

impl State {
    pub(super) fn mailbox_step(&mut self, reply: Option<Value>) {
        if reply.is_none() && self.mailbox.generation.is_none() {
            return;
        }
        #[cfg(feature = "feedback")]
        let back = reply.as_ref().is_some_and(|r| r["op"] == "ready");
        let mut mail = std::mem::take(&mut self.mailbox);
        mail.step(self, reply);
        self.mailbox = mail;
        // The host answers again: what else waits for it goes too.
        #[cfg(feature = "feedback")]
        if back {
            self.feedback_hurry();
        }
    }
}

impl Mailbox {
    fn route(&self) -> crate::service::message_info::Path {
        crate::service::message_info::Path { route: "mailbox", hops: Some(2) }
    }
    fn step(&mut self, state: &mut State, reply: Option<Value>) {
        let now = unix_now();
        if let Some(r) = reply {
            if r["op"] == "ready" {
                let Some(host) = r["host"].as_str() else {
                    return;
                };
                use sha2::{Digest, Sha256};
                let dir = state.store.state_dir().join("mailbox").join(hex::encode(Sha256::digest(host)));
                if fs::create_dir_all(&dir).is_err() {
                    return;
                }
                *self = Self { generation: r["generation"].as_u64(), wake: r["wake"] == true,
                    wake_own: r["wake"] == true && r["wake_own"] == true,
                    wake_alert: r["wake"] == true && r["wake_alert"] == true,
                    #[cfg(feature = "feedback")]
                    wake_channel: r["wake"] == true && r["wake_channel"] == true,
                    wake_mail: r["wake"] == true && r["wake_alert"] == true && r["wake_mail"] == true,
                    mail_url: r["mail_url"].as_str().map(str::to_owned),
                    rest: r["rest"] == true,
                    window: window::Window::new(r["window"].as_u64()),
                    wake_key: r["wake_key"].as_str().map(str::to_owned), dir,
                    waiting: std::mem::take(&mut self.waiting), paused: std::mem::take(&mut self.paused), soon: self.soon,
                    stalled: self.stalled, ..Self::default() };
            } else if r["op"] == "look" {
                self.prompt(0.0);
            } else if r["op"] == "new" {
                state.rest_interrupted();
                self.prompt(0.0);
                if r["own"] == true {
                    // The host identified another device of ours, not an unknown friend.
                    state.last_known_wake(true);
                    state.reach_siblings();
                    state.reach_online();
                }
            } else {
                let Some(req) = self.window.pending.front() else {
                    return;
                };
                if r["op"] != req["type"] || r["req"] != req["req"] {
                    return;
                }
                let req = self.window.answered().expect("checked");
                self.stalled = 0;
                if r["ok"] != true {
                    self.window.clear();
                }
                self.response(state, req, r);
            }
        }
        let Some(generation) = self.generation else {
            return;
        };
        if !self.window.pending.is_empty() {
            self.top_up(state, generation, now);
            let bulk = |r: &Value| matches!(r["type"].as_str(), Some("mailbox_get" | "mailbox_put"));
            let patience = if self.window.pending.iter().any(bulk) {
                PATIENCE[2]
            } else {
                PATIENCE[self.stalled.min(2)]
            };
            if now - self.since > patience {
                if let Some(o) = &state.online {
                    o.online.links(move |_, h| h.retry_mailbox(generation));
                }
                *self = Self {
                    waiting: std::mem::take(&mut self.waiting),
                    paused: std::mem::take(&mut self.paused), soon: self.soon,
                    stalled: self.stalled + 1,
                    ..Self::default()
                };
            }
            return;
        }
        if state.mobile_data_off() || state.store.in_batch() {
            return;
        }
        if let Some(task) = self.preparing.take() {
            let sealed = match task.try_recv() {
                Ok(done) => done,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.preparing = Some(task);
                    None
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            };
            if let Some((begin, temp)) = sealed {
                if let Some(up) = self.outgoing.as_mut() {
                    if up.active(state).is_some()
                        && fs::rename(temp.path().join("sealed"), &up.path).is_ok()
                        && up.save(&begin).is_some()
                        && up.active(state).is_some()
                    {
                        self.front(begin);
                    } else {
                        up.clear();
                    }
                }
            }
        }
        if self.queue.is_empty() {
            if self.next > now {
                return;
            }
            self.pace = self.pace(state, now);
            self.next = self.next_poll(now);
            if !self.registered {
                self.front(json!({"type":"mailbox_key","key":STANDARD.encode(crypto::certificate(&state.identity))}));
            } else {
                self.refresh(state, now);
            }
        } else if self.registered && self.next <= now {
            // Uploads, permissions and a large download can take minutes. New mail does not wait for them: a download
            // keeps what it has on disk and comes back with the list.
            self.next = self.next_poll(now);
            self.incoming = None;
            self.queue.retain(|job| !matches!(job, Job::Request(r) if r["type"] == "mailbox_get" || r["type"] == "mailbox_list"));
            self.queue.push_front(Job::Request(json!({"type":"mailbox_list"})));
        }
        // A group can reach many friends. Page through offline work without
        // collecting everyone's pending payloads, yielding to calls and UI intents.
        let started = std::time::Instant::now();
        for _ in 0..32 {
            if started.elapsed() >= std::time::Duration::from_millis(3) {
                break;
            }
            // One upload is being encrypted. Only the mail coming in goes on meanwhile.
            if self.preparing.is_some()
                && !self.queue.front().is_some_and(|job| match job {
                    Job::Receive(_) => true,
                    Job::Request(r) => matches!(
                        r["type"].as_str(),
                        Some(
                            "mailbox_list"
                                | "mailbox_get"
                                | "mailbox_ack"
                                | "mailbox_decline"
                                | "mailbox_grant"
                                | "mailbox_wake_quiet"
                                | "mailbox_wake_channel"
                        )
                    ),
                    _ => false,
                })
            {
                return;
            }
            let Some(job) = self.queue.pop_front() else { return };
            let req = match job {
                Job::Request(req) => Some(req),
                Job::Receive(item) => self.download(state, item),
                Job::Check(root, conv) => {
                    // Also beside a live session: its device may be one that cannot have it (`store/apart.rs`).
                    let live = state.sessions.live_for(&conv).is_some();
                    if !live || apart::gives_to(state.store.connection(), &conv) {
                        for id in waited(state.store.connection(), &conv, now).unwrap_or_default() {
                            if self.rechecks.get(&id).is_none_or(|(at, _)| *at <= now) {
                                if let Some(entry) = state.store.outbox_entry(&id).ok().flatten().filter(|e| !live || state.target_for(e).is_none()) {
                                    self.queue.push_front(Job::Send(root, entry));
                                }
                            }
                        }
                    }
                    None
                }
                Job::Send(root, entry) => self.start_upload(state, root, entry),
            };
            let Some(req) = req else {
                continue;
            };
            if req["type"] == "mailbox_list" && req["after"].is_null() {
                self.listed = Some(std::time::Instant::now());
            }
            self.dispatch(state, generation, req);
            return;
        }
        if !self.queue.is_empty() {
            let _ = state.input.send(super::Input::Deferred(Box::new(|s| s.mailbox_step(None))));
        }
    }
    fn front(&mut self, req: Value) {
        if self
            .window
            .pending
            .front()
            .is_some_and(|n| n["type"] == req["type"] && n["offset"] == req["offset"] && n["id"] == req["id"])
        {
            return;
        }
        self.queue.push_front(Job::Request(req));
    }
    /// Every item for this device was fetched, as the host said when asked after `since`.
    fn read_to_end(&self, since: std::time::Instant) -> bool {
        self.empty.is_some_and(|at| at >= since)
    }
    /// Asks for the list once more when nothing else is going on.
    fn list_again(&mut self) {
        let idle = self.queue.is_empty() && self.window.pending.is_empty();
        if idle && self.listed.is_none_or(|at| at.elapsed().as_secs() >= 1) {
            self.prompt(0.0);
        }
    }
    pub(super) fn takes_mail(&self) -> bool {
        self.generation.is_some() && self.registered
    }
    /// What was written to `conversation`, `age` seconds ago or before, and nobody has: oldest first, and no files.
    /// Nothing when none of it is from the last hour.
    pub(super) fn recent(&self, store: &Store, conversation: &str, age: f64) -> Vec<OutboxEntry> {
        let now = unix_now();
        let sql = "SELECT EXISTS(SELECT 1 FROM outbox WHERE conversation_id=?1 AND state IN (0,1,2) AND kind IN (1,5,6)
                   AND queued_at BETWEEN ?2 AND ?3)";
        let any = store.connection().query_row(sql, rusqlite::params![conversation, now - 3600.0, now - age], |r| r.get(0));
        if !any.unwrap_or(false) {
            return Vec::new();
        }
        let waiting = for_mailbox(store.connection(), conversation, now - age).unwrap_or_default();
        let new = waiting.into_iter().rev().filter(|id| !self.rechecks.contains_key(id) && !self.tried(id));
        new.filter_map(|id| store.outbox_entry(&id).ok().flatten()).filter(|e| e.kind != OutboxKind::Offer).take(16).collect()
    }
    /// A message that a live session does not confirm.
    pub(super) fn also_send(&mut self, state: &State, person: &Person, entry: OutboxEntry) {
        let Some(root) = person.identity_key.filter(|_| trusted(person)) else { return };
        if self.rechecks.contains_key(&entry.entry_id) || self.tried(&entry.entry_id) {
            return;
        }
        self.try_later(&entry.entry_id);
        let may = for_mailbox(state.store.connection(), &entry.conversation_id, unix_now()).unwrap_or_default();
        if may.contains(&entry.entry_id) {
            // Before the files that wait.
            let file = |job: &Job| matches!(job, Job::Send(_, e) if e.kind == OutboxKind::Offer);
            let at = self.queue.iter().position(file).unwrap_or(self.queue.len());
            self.queue.insert(at, Job::Send(root, entry));
        }
    }
    /// A small file that no connection brought in time (small_files.rs), behind every message that waits. Each time
    /// after longer: a host that has no room, or no permission for them, is not asked without end.
    pub(super) fn also_send_file(&mut self, person: &Person, entry: OutboxEntry) {
        let Some(root) = person.identity_key.filter(|_| trusted(person)) else { return };
        let id = &entry.entry_id;
        if self.rechecks.get(id).is_some_and(|(at, _)| *at > unix_now()) || self.tried(id) {
            return;
        }
        self.try_later(id);
        self.queue.push_back(Job::Send(root, entry));
    }
    /// Whether this entry is on its way to the host, or was given to it a moment ago.
    fn tried(&self, id: &str) -> bool {
        self.tries.get(id).is_some_and(|(at, _)| *at > unix_now())
            || self.uploading(id)
            || self.queue.iter().any(|job| matches!(job, Job::Send(_, e) if e.entry_id == *id))
    }
    fn try_later(&mut self, id: &str) {
        let wait = self.tries.get(id).map_or(AGAIN, |(_, wait)| (wait * 2.0).min(AGAIN_MAX));
        self.tries.insert(id.to_owned(), (unix_now() + wait, wait));
    }
    /// Whether the upload under way is this entry's.
    fn uploading(&self, id: &str) -> bool {
        self.outgoing.as_ref().is_some_and(|up| up.entry.entry_id == id)
            && (self.preparing.is_some() || self.window.pending.iter().chain(self.requests()).any(is_upload))
    }
    /// What still needs the app awake on the upload side. An idle upload record keeps its receipt or retry, not a wake.
    fn upload_keeps_awake(&self) -> bool {
        self.outgoing.as_ref().is_some_and(|upload| self.uploading(&upload.entry.entry_id))
            || self.window.pending.iter().chain(self.requests()).any(|request| request["type"] == "mailbox_cancel")
    }

    /// A message waits for the host while a file goes up: it goes first. The file goes on where it was.
    fn message_waits(&self) -> bool {
        self.outgoing.as_ref().is_some_and(|up| up.entry.kind == OutboxKind::Offer)
            && self.queue.iter().any(|job| matches!(job, Job::Send(_, e) if e.kind != OutboxKind::Offer))
    }
    fn requests(&self) -> impl Iterator<Item = &Value> {
        self.queue.iter().filter_map(|job| match job {
            Job::Request(r) => Some(r),
            _ => None,
        })
    }
    /// Something was written: a look once words have waited long enough, and one for a file.
    pub(super) fn written(&mut self) {
        self.prompt(WORDS_WAIT + 0.05);
        self.prompt(FILE_WAITS + 0.05);
    }
    /// When the look that something asked for is due: the loop's own second is too long for a message. Not one that
    /// stays past due (mobile data is off, an answer is outstanding).
    pub(super) fn due(&self) -> Option<f64> {
        let asked = self.next <= self.soon && self.next + 0.5 > unix_now();
        (asked && self.takes_mail() && self.window.pending.is_empty()).then_some(self.next)
    }
    pub(super) fn prompt(&mut self, delay: f64) {
        let at = unix_now() + delay;
        self.next = self.next.min(at);
        self.soon = self.soon.max(at);
    }
    /// A look that comes before something just written is old enough to send does not put that off by a whole round.
    fn next_poll(&self, now: f64) -> f64 {
        let next = now + self.pace.max(POLL);
        if self.soon > now { self.soon.min(next) } else { next }
    }
    /// How soon to look again. At rest the host says when something came, so only what this device still has to send
    /// brings it back, less and less often.
    fn pace(&self, state: &State, now: f64) -> f64 {
        if !self.rest || !state.at_rest() {
            return POLL;
        }
        let mut next = self.paused.values().map(|(until, _)| until - now).fold(REST_POLL, f64::min);
        for person in state.store.people_by_latest_interaction().unwrap_or_default().iter().filter(|p| trusted(p)) {
            let unsent = for_mailbox(state.store.connection(), &person.conversation_id, now).unwrap_or_default();
            // The newest first: the others are older, and wait longer.
            let newest = unsent.iter().find(|id| !self.rechecks.contains_key(*id));
            if let Some(entry) = newest.and_then(|id| state.store.outbox_entry(id).ok().flatten()) {
                next = next.min((now - entry.queued_at) / 4.0);
            }
        }
        next.clamp(POLL, REST_POLL)
    }
    fn refresh(&mut self, state: &mut State, now: f64) {
        self.tell_quiet(state);
        #[cfg(feature = "feedback")]
        self.tell_channels(state);
        let Ok(people) = state.store.people_by_latest_interaction() else {
            return;
        };
        let wanted: HashSet<_> = people.iter().filter(|p| trusted(p)).filter_map(|p| p.identity_key).collect();
        // What waits for this person first: a woken phone has seconds, and one permission per friend can take them all.
        self.queue.push_back(Job::Request(json!({"type":"mailbox_list"})));
        let path = self.dir.join("grants.json");
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(old) = serde_json::from_slice::<HashSet<Key>>(&bytes) {
                self.grants.extend(old.difference(&wanted));
            }
        }
        for root in self.grants.symmetric_difference(&wanted) {
            self.queue.push_back(Job::Request(
                json!({"type":"mailbox_grant","sender":hex::encode(root),"allow":wanted.contains(root)}),
            ));
        }
        for p in people.into_iter().filter(trusted) {
            let Some(root) = p.identity_key else {
                continue;
            };
            self.queue.push_back(Job::Check(root, p.conversation_id));
        }
    }

    fn response(&mut self, state: &mut State, req: Value, r: Value) {
        let op = r["op"].as_str().unwrap_or_default();
        if matches!(op, "mailbox_wake_register" | "mailbox_wake_unregister") {
            self.wake_pending=false;
            if op == "mailbox_wake_register" {
                self.forget_quiet();
                #[cfg(feature = "feedback")]
                self.forget_channels();
            }
            if let Some((_,_,_,reply))=state.wakes.registration.take() {
                if r["ok"]==true {reply.ok(json!({}));}
                else {reply.error("unavailable",None,json!({}));}
            }
            return;
        }
        if r["ok"] != true {
            if matches!(op, "mailbox_begin" | "mailbox_put") {
                let error: String = r["error"].as_str().unwrap_or("no reason").chars().take(40).collect();
                crate::log!("mailbox: the host refused {op}: {error:?}");
                self.failed_upload(state, r["error"].as_str().unwrap_or_default());
            } else if op == "mailbox_get" {
                // A fresh list can retry the download from the chunks already on disk.
                self.incoming = None;
            } else if op == "mailbox_wake_quiet" {
                self.quiet_failed();
            }
            return;
        }
        match op {
            "mailbox_key" => {
                self.registered = true;
                self.next = 0.0;
            }
            "mailbox_grant" => {
                if let Some(k) = key(&req["sender"]) {
                    if req["allow"] == true {
                        self.grants.insert(k);
                    } else {
                        self.grants.remove(&k);
                    }
                    if let Ok(bytes) = serde_json::to_vec(&self.grants) {
                        let _ = fs::write(self.dir.join("grants.json"), bytes);
                    }
                }
            }
            "mailbox_wake_quiet" => self.quiet_told(&req),
            #[cfg(feature = "feedback")]
            "mailbox_wake_channel" => {
                self.channels_told(&req);
                // Changed again meanwhile.
                self.tell_channels(state);
            }
            "mailbox_list" => {
                if req["after"].is_null() && r["next"].is_null() && r["items"].as_array().is_some_and(Vec::is_empty) {
                    self.empty = self.listed;
                }
                if let Some(next) = r["next"].as_u64().filter(|n| *n > req["after"].as_u64().unwrap_or(0)) {
                    self.front(json!({"type":"mailbox_list","after":next}));
                }
                if let Some(items) = r["items"].as_array() {
                    let large = |item: &Value| item["size"].as_u64().is_none_or(|size| size > LARGE);
                    for item in items.iter().take(32) {
                        // Listed again while it waited its turn.
                        self.queue.retain(|job| !matches!(job, Job::Receive(old) if old["id"] == item["id"] && old["sender"] == item["sender"]));
                        if large(item) {
                            self.queue.push_back(Job::Receive(item.clone()));
                        }
                    }
                    for item in items.iter().take(32).filter(|item| !large(item)).rev() {
                        self.queue.push_front(Job::Receive(item.clone()));
                    }
                }
            }
            "mailbox_keys" => {
                self.prepare(state, &r);
            }
            "mailbox_begin" | "mailbox_put" => {
                self.progress(state, &r);
            }
            "mailbox_get" => {
                self.chunk(state, &r, &req);
            }
            _ => {}
        }
    }
}
