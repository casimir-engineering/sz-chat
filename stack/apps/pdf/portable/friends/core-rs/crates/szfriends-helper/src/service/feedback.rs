//! SZ Chat's feedback channel (sz-messenger/feedback/PROTOCOL.md): what people write from inside the app goes to one
//! channel kept encrypted on the relay ([`send`]), and those who hold a channel's reader key read it here
//! ([`reader`]) and write in it ([`post`]). Compiled in with the `feedback` feature only, which SZ Chat's builds turn on, and answered to SZ Chat
//! alone. Nothing here is logged but the outcome of a call, and no other part of the service reads these tables: what
//! strangers wrote never reaches the Assistant, agents, search or notifications.
mod carry;
mod change;
mod channel;
mod chat;
mod done;
mod news;
mod post;
mod reader;
mod reaction;
pub(super) mod seal;
mod send;

use super::picture_facts as picture;
use super::{hex, intents::Answer, Input, State};
use crate::server::{Connection, Reply};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use szfriends_core::intents::IntentError;
use szfriends_core::store::{unix_now, Store};
use szfriends_online::b64;
use szfriends_online::host::https::{Answer as Http11, Cancel, Http, Origin, Roots};

pub(super) const CAPABILITY: &str = "feedback.v1";
pub(super) use chat::{channel_of, CHATS};
/// Test homes only: the relay (`http://127.0.0.1:<port>` too) and the channel's public key. A test home without them
/// has no channel, so a test never writes to the real one.
const ENV_TEST_HOST: &str = "SZFRIENDS_TEST_FEEDBACK_HOST";
const ENV_TEST_KEY: &str = "SZFRIENDS_TEST_FEEDBACK_KEY";

type Result<T> = std::result::Result<T, IntentError>;

fn error(code: &'static str) -> IntentError {
    IntentError::new(code)
}
fn field(name: &'static str) -> IntentError {
    IntentError::field("invalid_field", name)
}
fn internal<T>(_: T) -> IntentError {
    error("internal")
}
fn now_ms() -> i64 {
    (unix_now() * 1000.) as i64
}

/// Text without control characters and without those that reorder what is around them.
fn clean(text: &str, lines: bool) -> String {
    let kept = |c: &char| {
        (!c.is_control() || (lines && matches!(c, '\n' | '\t')))
            && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    text.chars().filter(kept).collect()
}

fn short(value: &Value) -> String {
    clean(value.as_str().unwrap_or_default().trim(), false).chars().take(100).collect()
}

/// The channel this app writes to.
struct Config {
    host: String,
    key: [u8; 32],
    /// `http://` to this computer is allowed (tests).
    loopback: bool,
}

impl Config {
    fn load() -> Option<Self> {
        let test_home = std::env::var_os(crate::state::ENV_STATE_DIR).is_some();
        let (host, key, loopback) = if test_home {
            (std::env::var(ENV_TEST_HOST).ok()?, std::env::var(ENV_TEST_KEY).ok()?, true)
        } else {
            let built = option_env!("SZCHAT_FEEDBACK_HOST");
            let key = option_env!("SZCHAT_FEEDBACK_KEY").unwrap_or(channel::KEY);
            (built.unwrap_or(channel::HOST).to_owned(), key.to_owned(), built.is_some())
        };
        Origin::parse(&host, loopback)?;
        let key = b64::decode_url(&key, 32)?.try_into().ok()?;
        Some(Self { host, key, loopback })
    }
}

fn client(host: &str) -> Option<(Http, Cancel)> {
    let cancel = Cancel::default();
    // Whether plain http was allowed is decided where the host was taken in.
    Some((Http::new(Origin::parse(host, true)?, Roots::System, cancel.clone()), cancel))
}

/// A call under way on a thread of its own, ended if it takes longer than any should.
struct Running {
    serial: u64,
    cancel: Cancel,
    until: Instant,
}

impl Running {
    fn new(serial: u64, cancel: Cancel, limit: u64) -> Self {
        Self { serial, cancel, until: Instant::now() + Duration::from_secs(limit) }
    }
    /// It ended by itself: its connection stays for the next call.
    fn finish(mut self) {
        self.cancel = Cancel::default();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// How long to wait after `fails` failures in a row.
fn pause(fails: u32) -> Duration {
    Duration::from_secs([5, 10, 20, 40, 60][(fails.max(1) as usize - 1).min(4)])
}

/// The longest wait that a relay's answer brings about: what a person wrote does not lie here for hours.
const TOLD_MAX: u64 = 900;
/// How soon after an answer that asked to wait the app's opening or a new network tries again.
const ASKED_AGAIN: Duration = Duration::from_secs(60);

/// How long the relay's answer asks to wait: what it said, or the longest for one that does not know these calls (404).
fn told_to_wait(status: u16, retry_after: Option<u64>) -> Option<Duration> {
    let seconds = retry_after.map(|s| s.min(TOLD_MAX)).or((status == 404).then_some(TOLD_MAX))?;
    Some(Duration::from_secs(seconds))
}

/// How long until the next try after `fails` failures in a row, the last with an answer that asked to wait `told`.
/// While a phone app rests, a try wakes a phone that is otherwise silent.
fn until_next(fails: u32, told: Option<Duration>, rests: bool) -> Duration {
    let least = match (rests, told) {
        (false, _) => pause(fails),
        (true, Some(_)) => Duration::from_secs(600),
        (true, None) => Duration::from_secs([600, 1200, 2400][(fails.max(1) as usize - 1).min(2)]),
    };
    told.unwrap_or_default().max(least)
}

/// How long the relay may take to answer once `size` bytes were handed to the network, which on a slow line are still
/// on their way.
fn answer_wait(size: usize) -> Duration {
    Duration::from_secs(20 + size as u64 / 32_768)
}

/// When what waits for the relay is tried again, and which of it.
#[derive(Default)]
struct Pace {
    fails: u32,
    at: Option<Instant>,
    /// The relay asked to wait until `at`.
    held: bool,
    failed: Option<Instant>,
    /// There was a reason to try again while a try was under way.
    again: bool,
    /// Per-item retry weight. Each full tier lets newer reports go first.
    lost: HashMap<String, u32>,
}

/// What became of a try: the answer's status (0 for none), how long it asks to wait, whether the relay was reached.
type Tried = (u16, Option<u64>, bool);

fn tried(http: &Http, answer: std::io::Result<Http11>) -> Tried {
    answer.map_or((0, None, http.met()), |a| (a.status, a.retry_after, true))
}

impl Pace {
    fn is_due(&self) -> bool {
        self.at.is_none_or(|at| at <= Instant::now())
    }
    /// The app came to the front, or there is a network again.
    fn hurry(&mut self, under_way: bool) {
        self.again = under_way;
        if self.held {
            let soon = self.failed.map(|at| at + ASKED_AGAIN);
            self.at = self.at.map(|at| soon.map_or(at, |soon| soon.min(at)));
        } else {
            (self.fails, self.at) = (0, None);
        }
    }
    fn failed(&mut self, id: &str, (status, wait, reached): Tried, rests: bool) {
        self.fails += 1;
        if reached && (status == 0 || status >= 500) {
            *self.lost.entry(id.to_owned()).or_default() += 1;
        }
        let told = told_to_wait(status, wait);
        self.held = told.is_some();
        self.failed = Some(Instant::now());
        self.at = Some(Instant::now() + until_next(self.fails, told, rests));
        if std::mem::take(&mut self.again) {
            self.hurry(false);
        }
    }
    fn upload_failed(&mut self, id: &str, tried: Tried, rests: bool, unreadable: bool) {
        if unreadable {
            // A local read failure belongs to this item. Yield one tier on
            // the next scheduled attempt even though no relay was reached.
            let weight = self.lost.entry(id.to_owned()).or_default();
            *weight = weight.saturating_add(3);
            self.failed(id, (0, None, false), rests);
        } else {
            self.failed(id, tried, rests);
        }
    }
    fn went(&mut self, id: &str) {
        self.lost.remove(id);
        *self = Self { lost: std::mem::take(&mut self.lost), ..Self::default() };
    }
    /// Oldest within a tier. Three relay failures or one unreadable file yield a tier.
    fn next(&self, oldest_first: Vec<String>) -> Option<String> {
        oldest_first.into_iter().min_by_key(|id| self.lost.get(id).map_or(0, |lost| lost / 3))
    }
}

#[derive(Default)]
pub(crate) struct Feedback {
    config: Option<Config>,
    serial: u64,
    /// Rises with every change to what these calls answer, over restarts too.
    revision: i64,
    /// Something changed that the app hears about at the next tick.
    stale: bool,
    queue: send::Queue,
    channels: Vec<reader::Channel>,
    /// The connections whose app is in front.
    watching: HashSet<u64>,
    grant: Option<Running>,
    grant_at: Option<Instant>,
    /// A push woke this phone: it looks, and sleeps again once it did.
    woken: Option<Instant>,
    /// How often a channel had news to tell since the start, and when last.
    told: (i64, Option<Instant>),
    /// The person's app shows channels as chats.
    opens: bool,
    /// The store as `carry.rs` last read it.
    carried: Option<u64>,
    /// What was taken back or edited goes from the relay, one at a time.
    drops: Option<Running>,
    drops_at: Option<Instant>,
    drops_fails: u32,
    /// The relay answered, so `drops_at` stands.
    drops_held: bool,
    /// What was sent from chats lately, by the app's token for it.
    pressed: std::collections::VecDeque<(String, Value)>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS feedback_meta(key TEXT PRIMARY KEY,value INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS feedback_out(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS feedback_channels(id TEXT PRIMARY KEY,name TEXT NOT NULL,host TEXT NOT NULL,
 key BLOB NOT NULL,added INTEGER NOT NULL,after INTEGER NOT NULL DEFAULT 0,seen INTEGER NOT NULL DEFAULT 0,
 floor INTEGER);
CREATE TABLE IF NOT EXISTS feedback_items(channel TEXT NOT NULL REFERENCES feedback_channels(id) ON DELETE CASCADE,
 id TEXT NOT NULL,n INTEGER NOT NULL,received INTEGER NOT NULL,state INTEGER NOT NULL DEFAULT 0,
 text TEXT NOT NULL DEFAULT '',info TEXT NOT NULL DEFAULT '',image TEXT,PRIMARY KEY(channel,id));
CREATE INDEX IF NOT EXISTS feedback_order ON feedback_items(channel,n);
CREATE TABLE IF NOT EXISTS feedback_posts(channel TEXT NOT NULL REFERENCES feedback_channels(id) ON DELETE CASCADE,
 id TEXT NOT NULL,made INTEGER NOT NULL,state INTEGER NOT NULL DEFAULT 0,sent INTEGER NOT NULL DEFAULT 0,
 tried INTEGER NOT NULL DEFAULT 0,text TEXT NOT NULL,info TEXT NOT NULL,image TEXT,PRIMARY KEY(channel,id));";

/// Who wrote an item came later than the table. What an app from before may have kept of a post without knowing it for
/// one is read again: feedback always says where it was written.
fn migrate(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    let sql = "SELECT count(*) FROM pragma_table_info('feedback_items') WHERE name='writer'";
    if db.query_row(sql, [], |r| r.get::<_, i64>(0))? == 0 {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(
            "ALTER TABLE feedback_items ADD COLUMN writer BLOB;
            UPDATE feedback_items SET state=0 WHERE state=1 AND info LIKE '%\"system\":\"\"%'
            AND info LIKE '%\"device\":\"\"%' AND info LIKE '%\"screen\":\"\"%';",
        )?;
        tx.commit()?;
    }
    // Marks came later too (`done.rs`); one that an app from before keeps as a post is read again.
    let sql = "SELECT count(*) FROM pragma_table_info('feedback_items') WHERE name='done'";
    if db.query_row(sql, [], |r| r.get::<_, i64>(0))? == 0 {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(
            "ALTER TABLE feedback_items ADD COLUMN done INTEGER; ALTER TABLE feedback_items ADD COLUMN about TEXT;
            ALTER TABLE feedback_posts ADD COLUMN done INTEGER; ALTER TABLE feedback_posts ADD COLUMN about TEXT;",
        )?;
        let sql = "UPDATE feedback_items SET state=0 WHERE state=1 AND writer IS NOT NULL AND image IS NULL
            AND (text=?1 OR text LIKE ?1||' %' OR text=?2)";
        tx.execute(sql, [done::SIGN, done::OPEN_AGAIN])?;
        tx.commit()?;
    }
    // Then taking back and editing (`change.rs`): what an app from before could not read may have told of one.
    let sql = "SELECT count(*) FROM pragma_table_info('feedback_items') WHERE name='place'";
    if db.query_row(sql, [], |r| r.get::<_, i64>(0))? == 0 {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(
            "ALTER TABLE feedback_items ADD COLUMN place INTEGER; ALTER TABLE feedback_items ADD COLUMN root TEXT;
            ALTER TABLE feedback_items ADD COLUMN since INTEGER; ALTER TABLE feedback_posts ADD COLUMN place INTEGER;
            ALTER TABLE feedback_posts ADD COLUMN root TEXT; ALTER TABLE feedback_posts ADD COLUMN since INTEGER;
            ALTER TABLE feedback_posts ADD COLUMN signed INTEGER NOT NULL DEFAULT 1;
            UPDATE feedback_items SET state=0 WHERE state=2;",
        )?;
        tx.commit()?;
    }
    // Earlier versions kept empty signed reaction events as unreadable. Revisit those once.
    let tx = db.unchecked_transaction()?;
    if tx.execute("INSERT OR IGNORE INTO feedback_meta(key,value) VALUES('reactions',1)", [])? > 0 {
        tx.execute_batch("UPDATE feedback_items SET state=0 WHERE state=2 AND info='';
            CREATE INDEX IF NOT EXISTS feedback_reacts ON feedback_items(channel,n) WHERE about='react';")?;
    }
    tx.commit()?;
    db.execute_batch(change::SCHEMA)
}

fn folder(store: &Store) -> PathBuf {
    store.state_dir().join("feedback")
}

fn meta(store: &Store, key: &str) -> Option<i64> {
    let read = store.connection().query_row("SELECT value FROM feedback_meta WHERE key=?1", [key], |r| r.get(0));
    read.optional().ok().flatten()
}
fn set_meta(store: &Store, key: &str, value: i64) -> Result<()> {
    let sql = "INSERT OR REPLACE INTO feedback_meta(key,value) VALUES(?1,?2)";
    store.connection().execute(sql, params![key, value]).map_err(internal)?;
    Ok(())
}

impl Feedback {
    /// Off without a channel, or where its tables or folder cannot be made.
    pub(super) fn load(store: &Store) -> Self {
        let Some(config) = Config::load() else { return Self::default() };
        let loaded = || -> Option<Self> {
            store.connection().execute_batch(SCHEMA).ok()?;
            migrate(store.connection()).ok()?;
            std::fs::create_dir_all(folder(store).join("out")).ok()?;
            std::fs::create_dir_all(folder(store).join("posts")).ok()?;
            post::tidy(store);
            Some(Self {
                revision: now_ms(),
                queue: send::Queue::load(store)?,
                channels: reader::load(store)?,
                opens: meta(store, "opens") == Some(1),
                ..Self::default()
            })
        };
        match loaded() {
            Some(loaded) => Self { config: Some(config), ..loaded },
            None => {
                crate::log!("feedback: off, its tables or folder could not be made");
                Self::default()
            }
        }
    }
    pub(super) fn is_on(&self) -> bool {
        self.config.is_some()
    }
    pub(super) fn revision(&self) -> i64 {
        self.revision
    }
    fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
}

impl State {
    fn feedback_changed(&mut self) {
        self.feedback.stale = false;
        self.feedback.revision += 1;
        self.changed();
    }

    /// `None` when `kind` is not one of these calls.
    pub(super) fn feedback_intent(
        &mut self,
        connection: &Connection,
        kind: &str,
        req: &Value,
        reply: Reply,
    ) -> Option<Reply> {
        let reply = self.channel_call(connection, kind, req, reply)?;
        if !matches!(
            kind,
            "feedback_send"
                | "feedback_state"
                | "channel_add"
                | "channel_remove"
                | "channels"
                | "channels_watch"
                | "channel_items"
                | "channel_read"
                | "channel_delete"
                | "channel_post"
                | "channel_done"
                | "channel_retry"
                | "channel_discard"
        ) {
            return Some(reply);
        }
        // The hello must name the capability too, which only the app's own window does, never a tool beside it.
        let app = connection
            .client()
            .is_some_and(|c| super::mesh::chat_app(&c.app_id) && c.capabilities.contains(CAPABILITY));
        if !app || self.removed_computer() {
            reply.error("not_allowed", None, json!({}));
            return None;
        }
        if !self.feedback.is_on() {
            reply.error("unavailable", None, json!({}));
            return None;
        }
        let answer = match kind {
            "feedback_send" => {
                let version = connection.client().map(|c| c.app_version).unwrap_or_default();
                self.feedback_send(req, &version, reply);
                return None;
            }
            "channel_post" => {
                let version = connection.client().map(|c| c.app_version).unwrap_or_default();
                self.channel_post(req, &version, reply);
                return None;
            }
            "channel_done" => {
                let version = connection.client().map(|c| c.app_version).unwrap_or_default();
                self.channel_done(req, &version, reply);
                return None;
            }
            "channel_delete" => {
                self.channel_delete(req, reply);
                return None;
            }
            "feedback_state" => {
                Ok(json!({"waiting":self.feedback_waiting(),"last_sent_ms":meta(&self.store, "last_sent")}))
            }
            "channels_watch" => self.channels_watch(connection.id(), req),
            "channel_add" => self.channel_add(req),
            "channel_remove" => self.channel_remove(req),
            "channels" => self.channels(),
            "channel_items" => self.channel_items(req),
            "channel_retry" => self.channel_retry(req),
            "channel_discard" => self.channel_discard(req),
            _ => self.channel_read(req),
        };
        match answer {
            Ok(data) => reply.ok(data),
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
        None
    }

    pub(super) fn feedback_tick(&mut self) {
        if !self.feedback.is_on() {
            return;
        }
        let now = Instant::now();
        let late = |run: &Option<Running>| run.as_ref().is_some_and(|r| r.until <= now);
        for run in [&self.feedback.queue.run, &self.feedback.grant, &self.feedback.drops] {
            if late(run) {
                run.as_ref().expect("late").cancel.cancel();
            }
        }
        for channel in &self.feedback.channels {
            channel.end_if_late(now);
        }
        self.feedback_pump();
        self.posts_pump();
        self.channels_pump();
        self.drops_pump();
        self.channels_shown();
        if self.feedback.stale {
            self.feedback_changed();
        }
    }

    /// What waits to go out tries now; after an answer that asked to wait, at most once a minute.
    pub(super) fn feedback_hurry(&mut self) {
        if !self.feedback.is_on() {
            return;
        }
        let queue = &mut self.feedback.queue;
        queue.pace.hurry(queue.run.is_some());
        for channel in &mut self.feedback.channels {
            let posts = &mut channel.posts;
            posts.pace.hurry(posts.run.is_some());
        }
        self.feedback_pump();
        self.posts_pump();
        self.drops_hurry();
    }

    /// The network changed, the computer woke, or a push woke the phone: what waited for a connection tries now.
    pub(super) fn feedback_woke(&mut self) {
        if self.feedback.is_on() {
            self.feedback_hurry();
            self.channels_woke();
            self.channels_pump();
        }
    }
}

// A temporary metadata error must not discard an accepted report on restart
// or turn a retryable upload into a terminal failure.
fn missing_payload(path: &Path) -> bool {
    match path.metadata() {
        Ok(info) => !info.is_file(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Removes a file of ours; one that is gone already is fine.
fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}
