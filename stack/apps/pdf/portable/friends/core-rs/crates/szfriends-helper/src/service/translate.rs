//! Automatic translation (sz-translate/PROTOCOL.md): what others wrote, in the reader's language. Off until the person
//! turns it on. The library picks what is worth translating among what is on screen, keeps the results and hands out
//! the work one piece at a time; an engine does it: the app with what its system offers (`device`), OpenRouter with the
//! person's own key (`openrouter`, sent by the app), or our own server (`relay`). There is never a silent change from one
//! to another, and what leaves the device does so only for messages, chats or all chats the person chose. Compiled in with the `translate`
//! feature only, which SZ Chat's builds turn on. Nothing of a text or a chat is ever logged.
mod arrive;
mod ask;
mod draft;
mod given;
mod relay;
mod search;
mod text;
pub(super) mod voice;

use super::plugins::chats;
use super::views::ViewKind;
use super::{intents::Answer, Input, State};
use crate::server::{Connection, Reply};
pub(crate) use arrive::{Line, LONGEST as HOLD};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use szfriends_core::intents::IntentError;
use szfriends_core::store::quotes::words_with_file;
use szfriends_core::store::{unix_now, Store};
use szfriends_online::host::https::{Cancel, Http};

pub(super) const CAPABILITY: &str = "translate.v1";
/// Said by an app that translates single messages, and knows a chat's "from the next message on".
pub(super) const SECOND: &str = "translate.v2";
/// Told to apps: there is `translate_draft_near`.
pub(super) const NEAR: &str = "translate.near";
/// Said by an app whose device can translate by itself.
const DEVICE: &str = "translate.device";
/// Said by an app that tells the person what our own server is before the first text goes there.
const OURS: &str = "translate.relay";

/// Longer ones only when the person asks for one.
const LONG: usize = 4000;
const LONGEST: usize = 8000;
/// What one request to a service holds.
const TOGETHER: (usize, usize) = (10, 4000);
const VISIBLE: usize = 40;
const KEPT: i64 = 20_000;
/// How many of the newest messages say whether a chat is in another language, and how much of each.
const GLANCE: (usize, usize) = (20, 200);
/// An app that has not answered by then never will.
const PATIENCE: Duration = Duration::from_secs(150);
/// A request that failed sooner than this never got through: it is made once more, a second later. After a longer wait
/// it may have been answered, and paid for.
const REFUSED: Duration = Duration::from_secs(5);

/// Our server closes a connection that was quiet for 75 seconds, which a phone that slept or changed networks is not
/// told: one that was quiet for this long, in seconds, is not used again.
const QUIET: f64 = 60.0;

/// There was nothing to translate after all: the message is shown as it is.
const NOTHING: &str = "same";
/// An app's own translation follows its message by up to half a minute: one younger than this was not left out yet.
const REST_AFTER: f64 = 45.0;

type Result<T> = std::result::Result<T, IntentError>;
type Source = [u8; 32];
/// A chat and one of its items.
type Key = (String, String);

fn field(name: &'static str) -> IntentError {
    IntentError::field("invalid_field", name)
}
fn internal<T>(_: T) -> IntentError {
    IntentError::new("internal")
}
fn digest(text: &str) -> Source {
    Sha256::digest(text).into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Device,
    OpenRouter,
    Relay,
}

impl Engine {
    fn name(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::OpenRouter => "openrouter",
            Self::Relay => "relay",
        }
    }
    fn named(name: &str) -> Option<Self> {
        [Self::Device, Self::OpenRouter, Self::Relay].into_iter().find(|e| e.name() == name)
    }
}

#[derive(Clone, Debug, Default)]
struct Settings {
    on: bool,
    engine: Option<Engine>,
    to: String,
    never: Vec<String>,
    model: String,
    /// Whether every chat not turned off is translated. `None`: nobody was asked, as before there was this choice; then
    /// the device's own engine does, and one the text leaves for doesn't.
    all: Option<bool>,
    /// The app asks who is to translate where nobody was chosen yet: only then a chat offers it there.
    first: bool,
    /// Only messages with Chinese characters. `None`: no app with that switch was here yet, and all are translated.
    chinese: Option<bool>,
    /// The engine the person agreed to have their own words sent to.
    drafts: Option<Engine>,
}

/// One message to translate.
struct Piece {
    key: Key,
    source: Source,
    /// The message as it stood in the store when the work began: a result for words taken back meanwhile is dropped.
    stored: String,
    group: bool,
    from: String,
    to: String,
    /// Without what no engine may touch, and that.
    words: String,
    parts: Vec<String>,
    /// The person asked for this very message.
    asked: bool,
    /// It has just come, whether or not anybody looks.
    arrived: bool,
}

/// The piece of work an engine has now.
struct Out {
    id: u64,
    pieces: Vec<Piece>,
    began: Instant,
    until: Instant,
    cancel: Option<Cancel>,
    /// It is out for the second time.
    again: bool,
}

impl Drop for Out {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
    }
}

#[derive(Default)]
pub(crate) struct Translate {
    /// `None`: its tables could not be made, and there is no translation.
    settings: Option<Settings>,
    relay: Option<relay::Config>,
    /// The connection to our server, and since when it is quiet.
    http: Option<(Http, Cancel, f64)>,
    /// The next one first.
    queue: VecDeque<Piece>,
    out: Option<Out>,
    serial: u64,
    /// Why there is no translation of a message, and the language it is in.
    failed: HashMap<Key, (Source, &'static str, String)>,
    /// A service asked to wait.
    pause: Option<Instant>,
    /// Languages this device can't translate from yet.
    missing: HashSet<String>,
    arrivals: arrive::Arrivals,
    /// When the next message a chat's app has not translated counts as left out (`translate_rest`).
    rest_at: std::cell::Cell<Option<f64>>,
    /// What the person wrote and wants in another language.
    draft: Option<draft::Draft>,
    /// A connection to our server opened for such a text while they write.
    near: Option<draft::Near>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS translate_meta(key TEXT PRIMARY KEY NOT NULL,value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_chats(chat TEXT NOT NULL,engine TEXT NOT NULL,mode INTEGER NOT NULL,
 PRIMARY KEY(chat,engine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_apps(app TEXT NOT NULL,engine TEXT NOT NULL,PRIMARY KEY(app,engine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_done(n INTEGER PRIMARY KEY AUTOINCREMENT,chat TEXT NOT NULL,item TEXT NOT NULL,
 source BLOB NOT NULL,language TEXT NOT NULL,target TEXT NOT NULL,text TEXT NOT NULL,doubtful INTEGER NOT NULL,
 UNIQUE(item,chat));
CREATE TABLE IF NOT EXISTS translate_since(chat TEXT PRIMARY KEY NOT NULL,at REAL NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_hidden(chat TEXT PRIMARY KEY NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_write(chat TEXT PRIMARY KEY NOT NULL,language TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_asked(chat TEXT NOT NULL,item TEXT NOT NULL,PRIMARY KEY(chat,item)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS translate_forgotten AFTER DELETE ON translate_done
 BEGIN DELETE FROM translate_asked WHERE chat=old.chat AND item=old.item; END;
CREATE TRIGGER IF NOT EXISTS translate_chat_gone AFTER DELETE ON translate_chats
 BEGIN DELETE FROM translate_since WHERE chat=old.chat; DELETE FROM translate_hidden WHERE chat=old.chat; END;
CREATE TRIGGER IF NOT EXISTS translate_friend AFTER DELETE ON friends
 BEGIN DELETE FROM translate_chats WHERE chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS translate_write_friend AFTER DELETE ON friends
 BEGIN DELETE FROM translate_write WHERE chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS translate_removed AFTER UPDATE OF relation ON friends WHEN new.relation>=3
 BEGIN DELETE FROM translate_chats WHERE chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS translate_edited AFTER UPDATE OF body,cancelled ON messages
 WHEN old.body IS NOT new.body OR new.cancelled=1
 BEGIN DELETE FROM translate_done WHERE item=old.item_id; END;
CREATE TRIGGER IF NOT EXISTS translate_deleted AFTER DELETE ON messages
 BEGIN DELETE FROM translate_done WHERE item=old.item_id; END;
CREATE TRIGGER IF NOT EXISTS translate_quote_edited AFTER UPDATE OF body,cancelled ON messages
 WHEN old.body IS NOT new.body OR new.cancelled=1
 BEGIN DELETE FROM translate_done WHERE item='q:'||old.item_id; END;
CREATE TRIGGER IF NOT EXISTS translate_quote_deleted AFTER DELETE ON messages
 BEGIN DELETE FROM translate_done WHERE item='q:'||old.item_id; END;";

/// Tables that come into being later than this one's, and what is forgotten with their rows. A group message's handle
/// is its row's number, which a later message can be given again.
const LATER: [(&str, &str); 12] = [
    (
        "szp_apps",
        "CREATE TRIGGER IF NOT EXISTS translate_app_unlinked AFTER DELETE ON szp_apps
        BEGIN DELETE FROM translate_apps WHERE app=old.app; END;
        CREATE TRIGGER IF NOT EXISTS translate_app_off AFTER UPDATE OF linked ON szp_apps WHEN new.linked=0
        BEGIN DELETE FROM translate_apps WHERE app=old.app; END;",
    ),
    (
        "group_history",
        "CREATE TRIGGER IF NOT EXISTS translate_group_quote_edited AFTER UPDATE OF body ON group_history
        BEGIN DELETE FROM translate_done WHERE item='q:h'||old.seq; END;
        CREATE TRIGGER IF NOT EXISTS translate_group_quote_deleted AFTER DELETE ON group_history
        BEGIN DELETE FROM translate_done WHERE item='q:h'||old.seq; END;",
    ),
    (
        "szp_items",
        "CREATE TRIGGER IF NOT EXISTS translate_linked_quote_edited AFTER UPDATE OF body,extra ON szp_items
        WHEN old.body IS NOT new.body OR instr(new.extra,'\"recalled\":true')>0
        BEGIN DELETE FROM translate_done WHERE item=(SELECT 'q:'||item_id FROM messages WHERE seq=old.seq); END;
        CREATE TRIGGER IF NOT EXISTS translate_linked_quote_deleted AFTER DELETE ON szp_items
        BEGIN DELETE FROM translate_done WHERE item=(SELECT 'q:'||item_id FROM messages WHERE seq=old.seq); END;",
    ),
    (
        "group_history",
        "CREATE TRIGGER IF NOT EXISTS translate_group_edited AFTER UPDATE OF body ON group_history
        BEGIN DELETE FROM translate_done WHERE item='h'||old.seq; END;
        CREATE TRIGGER IF NOT EXISTS translate_group_deleted AFTER DELETE ON group_history
        BEGIN DELETE FROM translate_done WHERE item='h'||old.seq; END;",
    ),
    (
        "group_threads",
        "CREATE TRIGGER IF NOT EXISTS translate_group AFTER DELETE ON group_threads
        BEGIN DELETE FROM translate_chats WHERE chat=old.gid; END;",
    ),
    (
        "szp_items",
        "CREATE TRIGGER IF NOT EXISTS translate_linked_edited AFTER UPDATE OF body,extra ON szp_items
        WHEN old.body IS NOT new.body OR instr(new.extra,'\"recalled\":true')>0
        BEGIN DELETE FROM translate_done WHERE item=(SELECT item_id FROM messages WHERE seq=old.seq); END;
        CREATE TRIGGER IF NOT EXISTS translate_linked_deleted AFTER DELETE ON szp_items
        BEGIN DELETE FROM translate_done WHERE item=(SELECT item_id FROM messages WHERE seq=old.seq); END;",
    ),
    (
        "szp_apps",
        "CREATE TRIGGER IF NOT EXISTS translate_unlinked AFTER DELETE ON szp_apps
        BEGIN DELETE FROM translate_chats WHERE instr(chat,':'||old.app||':')>0; END;",
    ),
    (
        // An edited message keeps its first name, so what is left without its own row goes too.
        "feedback_items",
        "CREATE TRIGGER IF NOT EXISTS translate_channel_edited AFTER UPDATE OF text,state ON feedback_items
        WHEN old.text<>'' AND (old.text IS NOT new.text OR new.state NOT IN(1,3))
        BEGIN DELETE FROM translate_done WHERE chat='channel:'||old.channel AND item NOT IN(SELECT id FROM
        feedback_items WHERE channel=old.channel AND state IN(1,3) AND id<>old.id); END;
        CREATE TRIGGER IF NOT EXISTS translate_channel_deleted AFTER DELETE ON feedback_items WHEN old.text<>''
        BEGIN DELETE FROM translate_done WHERE chat='channel:'||old.channel AND item NOT IN(SELECT id FROM
        feedback_items WHERE channel=old.channel AND state IN(1,3)); END;",
    ),
    (
        "feedback_channels",
        "CREATE TRIGGER IF NOT EXISTS translate_channel AFTER DELETE ON feedback_channels
        BEGIN DELETE FROM translate_chats WHERE chat='channel:'||old.id;
        DELETE FROM translate_done WHERE chat='channel:'||old.id; END;",
    ),
    (
        "group_threads",
        "CREATE TRIGGER IF NOT EXISTS translate_write_group AFTER DELETE ON group_threads
        BEGIN DELETE FROM translate_write WHERE chat=old.gid; END;",
    ),
    (
        "szp_apps",
        "CREATE TRIGGER IF NOT EXISTS translate_write_unlinked AFTER DELETE ON szp_apps
        BEGIN DELETE FROM translate_write WHERE instr(chat,':'||old.app||':')>0; END;",
    ),
    (
        "feedback_channels",
        "CREATE TRIGGER IF NOT EXISTS translate_write_channel AFTER DELETE ON feedback_channels
        BEGIN DELETE FROM translate_write WHERE chat='channel:'||old.id; END;",
    ),
];

fn exists(store: &Store, table: &str) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1";
    store.connection().query_row(sql, [table], |_| Ok(())).optional().ok().flatten().is_some()
}

fn install(store: &Store) -> rusqlite::Result<()> {
    store.connection().execute_batch(SCHEMA)?;
    store.connection().execute_batch(voice::SCHEMA)?;
    for (_, sql) in LATER.iter().filter(|(table, _)| exists(store, table)) {
        store.connection().execute_batch(sql)?;
    }
    lost_signs(store)
}

/// Once: a translation from before that lost signs around hidden words counts as doubtful, as a new one does, so that a
/// line with room for one text says the original.
fn lost_signs(store: &Store) -> rusqlite::Result<()> {
    let c = store.connection();
    if c.query_row("SELECT EXISTS(SELECT 1 FROM translate_meta WHERE key='signs')", [], |r| r.get(0))? {
        return Ok(());
    }
    // From the few texts with signs to their translations, not the other way: a message is not found quickly by its ID alone.
    let places = [
        ("messages", "messages m", "d.item=m.item_id", "m.body"),
        ("szp_items", "szp_items i CROSS JOIN messages m ON m.seq=i.seq", "d.item=m.item_id", "i.body"),
        ("group_history", "group_history h", "d.item='h'||h.seq AND d.chat=h.gid", "h.body"),
        ("feedback_items", "feedback_items f", "d.item=f.id AND d.chat='channel:'||f.channel", "f.text"),
    ];
    for (_, from, same, said) in places.iter().filter(|(table, ..)| exists(store, table)) {
        let signs = |text: &str| format!("length({text})-length(replace({text},'||',''))");
        let sql = format!(
            "UPDATE translate_done SET doubtful=1 WHERE doubtful=0 AND n IN(SELECT d.n FROM {from}
            CROSS JOIN translate_done d ON {same} WHERE instr({said},'||')>0 AND {}>{})",
            signs(said),
            signs("d.text")
        );
        c.execute(&sql, [])?;
    }
    c.execute("INSERT INTO translate_meta(key,value) VALUES('signs','1')", []).map(|_| ())
}

/// Whether a message of `chat` was written or came at `since` or later: an app may hand over older ones any time.
fn is_newer(store: &Store, chat: &str, item: &str, since: f64) -> bool {
    let c = store.connection();
    let (sql, name, item) = if let Some(channel) = chat.strip_prefix("channel:") {
        ("SELECT received>=?3*1000 FROM feedback_items WHERE channel=?1 AND id=?2", channel, item)
    } else if chats::is_linked(chat) {
        // Its messages are the app's; the chat is in its own table.
        let sql = "SELECT i.ts>=?3*1000 FROM friends f JOIN messages m ON m.conversation_id=f.conversation_id
            JOIN szp_items i ON i.seq=m.seq WHERE m.item_id=?2 AND ?1<>''";
        (sql, chat, item)
    } else if let Some(seq) = item.strip_prefix('h').filter(|_| is_group(store, chat)) {
        ("SELECT coalesce(pos,sent)>=?3 FROM group_history WHERE gid=?1 AND seq=CAST(?2 AS INTEGER)", chat, seq)
    } else {
        ("SELECT max(sent_at,received_at)>=?3 FROM messages WHERE conversation_id=?1 AND item_id=?2", chat, item)
    };
    c.query_row(sql, params![name, item, since], |r| r.get(0)).unwrap_or(false)
}

/// The app `app` wants none of this in its chats: what there is goes, as if nobody had ever asked.
pub(super) fn forget_app(c: &rusqlite::Connection, app: &str) -> rusqlite::Result<()> {
    let there = |table: &str| {
        c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)", [table], |r| r.get::<_, bool>(0))
    };
    let chats = format!("app:{app}:");
    for table in ["translate_done", "translate_asked", "translate_write", "voice_text"] {
        if there(table)? {
            c.execute(&format!("DELETE FROM {table} WHERE substr(chat,1,length(?1))=?1"), [&chats])?;
        }
    }
    if there("translate_chats")? {
        // One turned off stays so: that also holds for what the app itself translates.
        c.execute("DELETE FROM translate_chats WHERE mode=1 AND substr(chat,1,length(?1))=?1", [&chats])?;
    }
    if there("translate_apps")? {
        c.execute("DELETE FROM translate_apps WHERE app=?1", [app])?;
    }
    Ok(())
}

/// Whether nothing of this is done in `chat`, whoever asks.
fn closed(store: &Store, chat: &str) -> bool {
    chats::without_ai(store.connection(), chat)
}

fn is_group(store: &Store, chat: &str) -> bool {
    if !exists(store, "group_threads") {
        return false;
    }
    let sql = "SELECT 1 FROM group_threads WHERE gid=?1";
    store.connection().query_row(sql, [chat], |_| Ok(())).optional().ok().flatten().is_some()
}

/// Which messages of a chat are translated by themselves.
enum Covered {
    None,
    All,
    From(f64),
}

impl Covered {
    fn has(&self, store: &Store, chat: &str, item: &str) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::From(since) => is_newer(store, chat, item, *since),
        }
    }
    fn is_on(&self) -> bool {
        !matches!(self, Self::None)
    }
}

impl Settings {
    fn load(store: &Store) -> Option<Self> {
        let mut q = store.connection().prepare("SELECT key,value FROM translate_meta").ok()?;
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).ok()?;
        let mut settings = Self::default();
        for (key, value) in rows.flatten() {
            match key.as_str() {
                "on" => settings.on = value == "1",
                "engine" => settings.engine = Engine::named(&value),
                "to" => settings.to = value,
                "never" => settings.never = value.split(' ').filter(|l| !l.is_empty()).map(str::to_owned).collect(),
                "model" => settings.model = value,
                "all" => settings.all = Some(value == "1"),
                "first" => settings.first = value == "1",
                "chinese" => settings.chinese = Some(value == "1"),
                "drafts" => settings.drafts = Engine::named(&value),
                _ => {}
            }
        }
        Some(settings)
    }

    fn save(&self, store: &Store) -> Result<()> {
        let rows = [
            ("on", if self.on { "1" } else { "0" }.to_owned()),
            ("engine", self.engine.map_or("", Engine::name).to_owned()),
            ("to", self.to.clone()),
            ("never", self.never.join(" ")),
            ("model", self.model.clone()),
            ("first", if self.first { "1" } else { "0" }.to_owned()),
            ("drafts", self.drafts.map_or("", Engine::name).to_owned()),
        ];
        let all = self.all.map(|all| ("all", if all { "1" } else { "0" }.to_owned()));
        let chinese = self.chinese.map(|on| ("chinese", if on { "1" } else { "0" }.to_owned()));
        for (key, value) in rows.into_iter().chain(all).chain(chinese) {
            let sql = "INSERT OR REPLACE INTO translate_meta(key,value) VALUES(?1,?2)";
            store.connection().execute(sql, [key, &value]).map_err(internal)?;
        }
        Ok(())
    }

    /// Whether chats are translated where nothing was chosen.
    fn everywhere(&self) -> bool {
        self.all.unwrap_or(self.engine == Some(Engine::Device))
    }

    /// Which messages of `chat` are translated. A chat turned on or off was so for that very engine.
    fn covers(&self, store: &Store, chat: &str) -> Covered {
        let Some(engine) = self.engine.filter(|_| self.on && !closed(store, chat)) else { return Covered::None };
        let sql = "SELECT mode FROM translate_chats WHERE chat=?1 AND engine=?2";
        let mode = store.connection().query_row(sql, [chat, engine.name()], |r| r.get::<_, bool>(0));
        let mode = mode.optional().ok().flatten();
        let kept_out = || {
            // A chat somebody turned off stays off when another engine is chosen.
            let sql = "SELECT 1 FROM translate_chats WHERE chat=?1 AND mode=0";
            store.connection().query_row(sql, [chat], |_| Ok(())).optional().ok().flatten().is_some()
        };
        let all = || self.everywhere() && !channel(chat) || self.covers_app(store, chat, engine);
        if !mode.unwrap_or_else(|| all() && !kept_out()) {
            return Covered::None;
        }
        let sql = "SELECT at FROM translate_since WHERE chat=?1";
        let since = store.connection().query_row(sql, [chat], |r| r.get::<_, f64>(0)).optional().ok().flatten();
        since.filter(|_| mode == Some(true)).map_or(Covered::All, Covered::From)
    }

    /// Whether every chat of the linked app `chat` is from is translated by `engine`.
    fn covers_app(&self, store: &Store, chat: &str, engine: Engine) -> bool {
        let sql = "SELECT 1 FROM translate_apps WHERE app=?1 AND engine=?2";
        let on = |app| store.connection().query_row(sql, [app, engine.name()], |_| Ok(())).optional().ok().flatten();
        chats::app_of(chat).and_then(on).is_some()
    }

    /// The language most of the newest messages others wrote are in, if it is one the reader wants translated. Found
    /// here on the device; no text goes anywhere for it.
    fn foreign(&self, rows: &[Value]) -> Option<&'static str> {
        // Turned off, nothing is offered; where nobody was ever asked, it is.
        if self.to.is_empty() || !(self.on && self.engine.is_some() || self.first && self.engine.is_none()) {
            return None;
        }
        let mut read = 0;
        let mut found: HashMap<&'static str, usize> = HashMap::new();
        for (_, said) in rows.iter().rev().filter_map(|row| words(row, false)).take(GLANCE.0) {
            let start: String = own_words(said).chars().take(GLANCE.1).collect();
            let Some(language) = text::language(&text::take_out(&start).0, &self.to) else { continue };
            read += 1;
            if !self.leaves(said) && !text::same(language, &self.to) && !self.never.iter().any(|l| text::same(l, language)) {
                *found.entry(language).or_default() += 1;
            }
        }
        let (language, count) = found.into_iter().max_by_key(|(language, count)| (*count, *language))?;
        (count * 3 >= read).then_some(language)
    }

    /// Whether turning the chat on would translate `row`: somebody else's words, in a language the reader doesn't read.
    fn left_out(&self, row: &Value) -> bool {
        let Some((_, said)) = words(row, false).filter(|(_, said)| said.chars().count() <= LONG) else { return false };
        let start: String = own_words(said).chars().take(GLANCE.1).collect();
        text::language(&text::take_out(&start).0, &self.to)
            .is_some_and(|from| !text::same(from, &self.to) && !self.never.iter().any(|l| text::same(l, from)))
            && !self.leaves(said)
    }

    /// Whether `said` stays as it is because it has no Chinese characters. To a reader of Chinese that would leave
    /// everything. Somebody who asks for one very message gets it all the same.
    fn leaves(&self, said: &str) -> bool {
        self.chinese == Some(true) && !text::same(&self.to, "zh") && !text::chinese(&text::take_out(own_words(said)).0)
    }
}

/// Whether `||` is ordinary text in this chat, and nothing is hidden there.
fn typed(chat: &str, data: &Value) -> bool {
    let has = |f: &str| data["features"].as_array().is_some_and(|all| all.iter().any(|x| x == f));
    chats::is_linked(chat) && has("format") && !has("hide")
}

/// A channel is written for many, in the languages its owner chose: it is translated only where somebody asks.
fn channel(chat: &str) -> bool {
    chat.starts_with("channel:")
}

impl Translate {
    pub(super) fn load(store: &Store) -> Self {
        let settings = install(store).ok().and_then(|()| Settings::load(store));
        if settings.is_none() {
            crate::log!("translation: off, its tables could not be made");
        }
        Self { settings, relay: relay::Config::load(), ..Self::default() }
    }

    pub(super) fn is_on(&self) -> bool {
        self.settings.is_some()
    }

    fn forget_work(&mut self) {
        self.queue.clear();
        self.arrivals.later.clear();
        self.out = None;
        self.failed.clear();
        self.pause = None;
    }

    fn waits(&self, key: &Key) -> bool {
        self.arrivals.later.iter().any(|(_, later)| later == key) || self.queue.iter().chain(self.out.iter().flat_map(|out| &out.pieces)).any(|p| p.key == *key)
    }
}

/// The messages of a conversation's or a group's view.
fn rows(data: &Value) -> &[Value] {
    ["items", "messages"].iter().find_map(|name| data[*name].as_array()).map_or(&[], Vec::as_slice)
}

/// An item's handle and the words in it: those someone else wrote, or with `own` anybody's.
fn words(row: &Value, own: bool) -> Option<(&str, &str)> {
    let item = row["item_id"].as_str().or_else(|| row["history_id"].as_str())?;
    let theirs = row["direction"] == "in" || row["outgoing"] == false;
    let text = match row["kind"].as_str()? {
        "message" if !row["card"].is_object() && !row["sticker"].is_object() => row["text"].as_str(),
        // A voice message that answers something has the quote as its caption.
        "transfer" => {
            let caption = row["caption"].as_str().filter(|words| words_with_file(words).is_some());
            caption.or_else(|| row["transcript"]["text"].as_str())
        }
        _ => None,
    };
    text.filter(|text| (theirs || own) && !text.trim().is_empty()).map(|text| (item, text))
}

/// What the message of `row` quotes, and what it says to that.
fn quote(row: &Value) -> Option<(String, &str)> {
    let (quote, said) = row["text"].as_str().filter(|text| text.starts_with('>'))?.split_once("\n\n")?;
    let lines: Option<Vec<&str>> = quote.lines().map(|line| line.strip_prefix('>').map(str::trim)).collect();
    Some((lines?.join("\n"), said)).filter(|(quote, _)| !quote.trim().is_empty())
}

/// What somebody wrote, without what they quote: a long quote must not decide which language a message is in.
fn own_words(said: &str) -> &str {
    let parts = said.split_once("\n\n").filter(|(quote, _)| quote.lines().all(|line| line.starts_with('>')));
    parts.map(|(_, own)| own).filter(|own| !own.trim().is_empty()).unwrap_or(said)
}

/// The translation of `said` with its quote written as in every message: engines lose the space or the line between.
fn quoted_again(said: &str, translated: String) -> String {
    if !said.starts_with("> ") {
        return translated;
    }
    if !translated.starts_with('>') {
        // They lose the marks before it as well, and rarely the quote itself: then there is nothing to mark.
        let whole = translated.split("\n\n").count() >= said.split("\n\n").count();
        return match translated.split_once("\n\n").filter(|_| whole) {
            Some((quote, rest)) => {
                let quote: Vec<String> = quote.lines().map(|line| format!("> {}", line.trim())).collect();
                format!("{}\n\n{rest}", quote.join("\n"))
            }
            None => translated,
        };
    }
    let lines: Vec<&str> = translated.lines().collect();
    let end = lines.iter().position(|line| !line.starts_with('>')).unwrap_or(lines.len());
    let quote: Vec<String> = lines[..end].iter().map(|line| format!("> {}", line[1..].trim())).collect();
    let rest = lines[end..].join("\n");
    if rest.trim().is_empty() {
        return translated;
    }
    format!("{}\n\n{}", quote.join("\n"), rest.trim_start_matches('\n'))
}

/// Under which name the words quoted in the message `item` are kept, apart from the message.
fn quote_of(item: &str) -> String {
    format!("q:{item}")
}

/// Whether the quoted words are the beginning of a message on the page, whose own translation the app shows then.
fn on_page(quote: &str, rows: &[Value], covered: impl Fn(&str) -> bool) -> bool {
    let start = quote.trim().trim_end_matches('…').trim_end();
    rows.iter().filter_map(|row| words(row, false).map(|(item, said)| (row, item, said))).any(|(row, item, said)| {
        let said = self::quote(row).map_or(said, |(_, said)| said);
        said.trim_start().starts_with(start) && covered(item)
    })
}

/// The message in the store, as it is now; `None` once it is gone.
fn stored(store: &Store, (chat, item): &Key, group: bool) -> Option<String> {
    if let Some(item) = item.strip_prefix("q:") {
        return stored(store, &(chat.clone(), item.to_owned()), group);
    }
    let c = store.connection();
    if let Some(channel) = chat.strip_prefix("channel:") {
        // An edited one keeps its first name, and its words stand under the newest.
        let mut now = item.clone();
        for _ in 0..16 {
            let sql = "SELECT text FROM feedback_items WHERE channel=?1 AND id=?2 AND state IN(1,3) AND text<>''";
            if let Ok(text) = c.query_row(sql, [channel, &now], |r| r.get(0)) {
                return Some(text);
            }
            let sql = "SELECT now FROM feedback_was WHERE channel=?1 AND old=?2";
            now = c.query_row(sql, [channel, &now], |r| r.get(0)).ok()?;
        }
        return None;
    }
    if group {
        let sql = "SELECT body FROM group_history WHERE gid=?1 AND seq=?2 AND body NOT IN('',char(0))";
        return c.query_row(sql, params![chat, item.strip_prefix('h')?.parse::<i64>().ok()?], |r| r.get(0)).ok();
    }
    let sql = "SELECT body FROM messages WHERE item_id=?1 AND cancelled=0 AND body!='' AND (?2 OR conversation_id=?3)";
    let linked = chats::is_linked(chat);
    let body: String = c.query_row(sql, params![item, linked, chat], |r| r.get(0)).ok()?;
    if !linked {
        // What a voice message says can be taken away or made anew, while the message stays.
        return Some(voice::kept(store, chat, item).map_or(body.clone(), |said| format!("{body}\0{said}")));
    }
    let sql = "SELECT i.body||char(0)||i.extra FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE m.item_id=?1";
    c.query_row(sql, [item], |r| r.get(0)).ok()
}

impl State {
    /// Adds to a chat's view whether it is translated and what there is of it.
    pub(super) fn translate_shown(&self, chat: &str, second: bool, data: &mut Value) {
        let Some(settings) = self.translate.settings.as_ref() else { return };
        // Apps from before single messages could be asked for see what they always did.
        if !second && (!settings.on || settings.engine.is_none() || channel(chat)) {
            return;
        }
        let closed = closed(&self.store, chat);
        // What the app itself translates is its own: it is shown, and can be turned off and on.
        if closed && !chats::gives(self, chat, |language| text::reads(language, &settings.to)) {
            return;
        }
        let covered = settings.covers(&self.store, chat);
        data["translate"] = json!({"on": covered.is_on(), "engine": settings.engine.map(Engine::name)});
        let mut asked: HashSet<String> = HashSet::new();
        if second {
            if matches!(covered, Covered::From(_)) {
                data["translate"]["from"] = json!("next");
            }
            let language = settings.foreign(rows(data)).filter(|_| !closed);
            if closed || language.is_some() {
                let sql = "SELECT 1 FROM translate_hidden WHERE chat=?1";
                let hidden = self.store.connection().query_row(sql, [chat], |_| Ok(())).optional().ok().flatten();
                data["translate"]["hidden"] = json!(hidden.is_some());
            }
            if let Some(language) = language {
                data["translate"]["language"] = json!(language);
            }
            if let Ok(mut q) = self.store.connection().prepare("SELECT item FROM translate_asked WHERE chat=?1") {
                asked.extend(q.query_map([chat], |r| r.get(0)).into_iter().flatten().flatten());
            }
            if let Some(language) = self.translate_write(settings, chat, rows(data), covered.is_on()).filter(|_| !closed) {
                data["translate"]["write"] = json!(language);
            }
        }
        if !covered.is_on() && asked.is_empty() && !(second && chats::is_linked(chat)) {
            return;
        }
        let sql =
            "SELECT text,language,doubtful FROM translate_done WHERE chat=?1 AND item=?2 AND source=?3 AND target=?4";
        let Ok(mut done) = self.store.connection().prepare(sql) else { return };
        let name = if data["items"].is_array() { "items" } else { "messages" };
        // Once translated, the same words serve every message that quotes them.
        let sql = "SELECT text FROM translate_done WHERE chat=?1 AND source=?2 AND target=?3 AND doubtful=0";
        if let Some(mut done) = self.store.connection().prepare(sql).ok().filter(|_| second && covered.is_on()) {
            for row in data[name].as_array_mut().into_iter().flatten() {
                let Some((quote, _)) = quote(row).filter(|(quote, _)| !settings.leaves(quote)) else { continue };
                let found = done.query_row(params![chat, digest(&quote), settings.to], |r| r.get::<_, String>(0));
                if let Some(text) = found.ok().or_else(|| self.translate_given_quote(&covered, chat, row)) {
                    row["quote_translation"] = json!(text);
                }
            }
        }
        let typed = typed(chat, data);
        let hides = |said: &str, text: String| if typed { text } else { text::covered(said, text) };
        let hidden_again = |said: &str, mut shown: Value| {
            shown["text"] = json!(hides(said, shown["text"].as_str().unwrap_or_default().to_owned()));
            shown
        };
        let mut given = false;
        for row in data[name].as_array_mut().into_iter().flatten() {
            let Some((item, text)) = words(row, second) else { continue };
            let wanted = || words(row, false).is_some() && covered.has(&self.store, chat, item) && !settings.leaves(text);
            if !asked.contains(item) && !wanted() {
                if let Some(shown) = self.translate_given_shown(&covered, chat, row, false).filter(|_| second) {
                    row["translation"] = hidden_again(text, shown);
                    given = true;
                }
                continue;
            }
            let (key, source) = ((chat.to_owned(), item.to_owned()), digest(text));
            let ready = done
                .query_row(params![chat, item, source, settings.to], |r| {
                    let mut ready = json!({"state":"ready","text":hides(text, quoted_again(text, r.get(0)?)),"from":r.get::<_, String>(1)?,
                        "to":settings.to});
                    if r.get(2)? {
                        ready["uncertain"] = json!(true);
                    }
                    Ok(ready)
                })
                .ok();
            let failed = || {
                let (_, reason, from) =
                    self.translate.failed.get(&key).filter(|(of, reason, _)| *of == source && *reason != NOTHING)?;
                Some(json!({"state":"failed","reason":reason,"from":from}))
            };
            let waiting = || {
                self.translate.waits(&key).then(|| match self.translate_holds(chat, item) {
                    true => json!({"state":"waiting","new":true}),
                    false => json!({"state":"waiting"}),
                })
            };
            let of_app = || self.translate_given_shown(&covered, chat, row, asked.contains(item)).map(|s| hidden_again(text, s));
            if let Some(shown) = ready.or_else(of_app).or_else(waiting).or_else(failed) {
                row["translation"] = shown;
            }
        }
        if given {
            // Though the chat isn't on: "Show original messages" turns it off.
            data["translate"]["given"] = json!(true);
            // The app left some out: the reader may want those translated too.
            if !closed && self.translate_rest(settings, chat, data) {
                data["translate"]["rest"] = json!(true);
            }
        }
    }

    /// Whether the chat's app left out a message that the reader may want translated. One that has just come isn't
    /// counted yet; when it is time, the open views are looked at again (`translate_pass`).
    fn translate_rest(&self, settings: &Settings, chat: &str, data: &Value) -> bool {
        let sql = "SELECT received_at FROM messages WHERE conversation_id=(SELECT peer FROM szp_apps WHERE app=?1) AND item_id=?2";
        let Some(app) = chats::app_of(chat) else { return false };
        let Ok(mut came) = self.store.connection().prepare(sql) else { return false };
        let now = unix_now();
        let mut next = self.translate.rest_at.get();
        for row in rows(data).iter().rev().filter(|row| row["translation"].is_null() && settings.left_out(row)) {
            let came: f64 = came.query_row(params![app, row["item_id"].as_str()], |r| r.get(0)).unwrap_or(0.0);
            if !(0.0..REST_AFTER).contains(&(now - came)) {
                return true;
            }
            next = Some(next.map_or(came + REST_AFTER, |at| at.min(came + REST_AFTER)));
        }
        self.translate.rest_at.set(next);
        false
    }

    /// `None` when `kind` is not one of these calls.
    pub(super) fn translate_intent(
        &mut self,
        connection: &Connection,
        kind: &str,
        req: &Value,
        reply: Reply,
    ) -> Option<Reply> {
        let voice = kind == "voice_text";
        if !voice && !kind.starts_with("translate_") {
            return Some(reply);
        }
        let client = connection.client();
        let app = client.as_ref().is_some_and(|c| {
            super::mesh::chat_app(&c.app_id)
                && c.capabilities.contains(if voice { voice::CAPABILITY } else { CAPABILITY })
        });
        if !app || self.removed_computer() || !self.translate.is_on() {
            reply.error("not_allowed", None, json!({}));
            return None;
        }
        let device = client.as_ref().is_some_and(|c| c.capabilities.contains(DEVICE));
        let ours = client.as_ref().is_some_and(|c| c.capabilities.contains(OURS));
        let second = client.is_some_and(|c| c.capabilities.contains(SECOND));
        let answer = match kind {
            "voice_text" => self.voice_text(req),
            "translate_state" => Ok(self.translate_state(device, second, ours)),
            "translate_set" => self.translate_set(req, device, second, ours),
            "translate_chat" => self.translate_chat(req, second),
            "translate_app" if second => self.translate_app(req),
            "translate_next" if second => Ok(json!({"job":self.translate_next(device)})),
            "translate_message" if second => self.translate_message(connection.id(), req, device),
            "translate_visible" => self.translate_visible(connection.id(), req, device),
            "translate_retry" => self.translate_retry(connection.id(), req, device),
            // Our server answers later: the reply waits for it.
            "translate_draft" if second => return self.translate_draft(connection.id(), req, device, reply),
            "translate_draft_near" if second => {
                self.translate_draft_near(connection.id(), req["conversation_id"].as_str().unwrap_or_default());
                Ok(json!({}))
            }
            "translate_result" => self.translate_result(req, device),
            _ => Err(IntentError::new("unknown_type")),
        };
        match answer {
            Ok(data) => reply.ok(data),
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
        None
    }

    fn translate_state(&self, device: bool, second: bool, ours: bool) -> Value {
        let settings = self.translate.settings.clone().unwrap_or_default();
        let offered = [
            (Engine::Device, device),
            (Engine::OpenRouter, true),
            (Engine::Relay, ours && self.translate.relay.is_some()),
        ];
        let sql = "SELECT count(*) FROM translate_chats WHERE engine=?1 AND mode=1";
        let engine = settings.engine.map_or("", Engine::name);
        let chats: i64 = self.store.connection().query_row(sql, [engine], |r| r.get(0)).unwrap_or(0);
        let engines: Vec<&str> = offered.iter().filter(|(_, there)| *there).map(|(e, _)| e.name()).collect();
        let mut state = json!({"on":settings.on,"engine":settings.engine.map(Engine::name),"engines":engines,
            "to":settings.to,"never":settings.never,"model":settings.model,"chats":chats,
            "languages":text::LANGUAGES.map(|(code, _)| code)});
        if second {
            state["all"] = json!(settings.everywhere());
            // Who moves to our server keeps the chats that are on: an app offers it without more words then.
            state["keeps"] = json!(true);
            state["first"] = json!(settings.first);
            state["chinese"] = json!(settings.chinese);
            let sql = "SELECT app FROM translate_apps WHERE engine=?1 ORDER BY app";
            let apps = self
                .store
                .connection()
                .prepare(sql)
                .and_then(|mut q| q.query_map([engine], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>());
            state["apps"] = json!(apps.unwrap_or_default());
        }
        state
    }

    fn translate_set(&mut self, req: &Value, device: bool, second: bool, ours: bool) -> Answer {
        let before = self.translate.settings.clone().unwrap_or_default();
        let mut settings = before.clone();
        if let Some(to) = req.get("to") {
            settings.to = to.as_str().and_then(text::known).ok_or_else(|| field("to"))?.to_owned();
        }
        settings.first |= second && req["first"] == true;
        if let Some(never) = req.get("never") {
            let listed = never.as_array().filter(|l| l.len() <= text::LANGUAGES.len()).ok_or_else(|| field("never"))?;
            let read =
                listed.iter().map(|l| l.as_str().and_then(text::known).map(str::to_owned)).collect::<Option<_>>();
            settings.never = read.ok_or_else(|| field("never"))?;
        }
        if let Some(model) = req.get("model") {
            settings.model = model.as_str().filter(|m| ask::model(m)).ok_or_else(|| field("model"))?.to_owned();
        }
        if let Some(engine) = req.get("engine") {
            settings.engine = Some(engine.as_str().and_then(Engine::named).ok_or_else(|| field("engine"))?);
        }
        if let Some(on) = req.get("on") {
            settings.on = on.as_bool().ok_or_else(|| field("on"))?;
        }
        if let Some(all) = req.get("all").filter(|_| second) {
            settings.all = Some(all.as_bool().ok_or_else(|| field("all"))?);
        }
        if let Some(chinese) = req.get("chinese").filter(|_| second) {
            settings.chinese = Some(chinese.as_bool().ok_or_else(|| field("chinese"))?);
        }
        if settings.on && settings.engine.is_none() && device {
            settings.engine = Some(Engine::Device);
        }
        let there = match settings.engine {
            Some(Engine::Device) => device,
            Some(Engine::OpenRouter) => !settings.model.is_empty(),
            Some(Engine::Relay) => self.translate.relay.is_some(),
            None => false,
        };
        if settings.on && !there {
            return Err(field("engine"));
        }
        // Only an app that tells the person what our server is may turn to it.
        if settings.engine == Some(Engine::Relay) && before.engine != settings.engine && !ours {
            return Err(field("engine"));
        }
        if settings.on && settings.to.is_empty() {
            return Err(field("to"));
        }
        // Text leaves the device only after the person said yes to that engine, or to the company behind that model.
        let asks = settings.engine.is_some_and(|e| e != Engine::Device)
            && (settings.engine != before.engine
                || (settings.engine == Some(Engine::OpenRouter) && settings.model != before.model));
        // Nor does a yes for one's own words count for another company.
        if settings.model != before.model && settings.drafts == Some(Engine::OpenRouter) {
            settings.drafts = None;
        }
        // Nor does a yes for some chats count for all of them.
        let more = settings.engine != Some(Engine::Device) && settings.all == Some(true);
        // From the paid service to our own server, which fewer read, the person keeps every chat as it is.
        let freed = settings.engine == Some(Engine::Relay) && before.engine == Some(Engine::OpenRouter);
        if asks && more && !freed && req["all"] != true {
            settings.all = Some(false);
        }
        if (asks || more && before.all != Some(true)) && req["agreed"] != true {
            return Err(IntentError::new("not_allowed"));
        }
        settings.save(&self.store)?;
        if freed {
            let sql = "INSERT INTO translate_chats(chat,engine,mode) SELECT chat,'relay',mode FROM translate_chats
                WHERE engine='openrouter' ON CONFLICT(chat,engine) DO UPDATE SET mode=excluded.mode;
                INSERT OR IGNORE INTO translate_apps(app,engine) SELECT app,'relay' FROM translate_apps WHERE engine='openrouter'";
            self.store.connection().execute_batch(sql).map_err(internal)?;
        }
        if !settings.on {
            self.store.connection().execute("DELETE FROM translate_done", []).map_err(internal)?;
        }
        self.translate.settings = Some(settings);
        self.translate.missing.clear();
        self.translate.forget_work();
        self.changed();
        Ok(self.translate_state(device, second, ours))
    }

    fn translate_chat(&mut self, req: &Value, second: bool) -> Answer {
        let chat = req["conversation_id"].as_str().filter(|c| !c.is_empty() && c.len() <= 512);
        let chat = chat.ok_or_else(|| field("conversation_id"))?;
        if second && req["hide"] == true {
            // The app leaves out its bar there. The chat can still be turned on.
            let sql = "INSERT OR IGNORE INTO translate_hidden(chat) VALUES(?1)";
            self.store.connection().execute(sql, [chat]).map_err(internal)?;
            self.changed();
            return Ok(json!({}));
        }
        let on = req["on"].as_bool().ok_or_else(|| field("on"))?;
        let next = second && on && req["from"] == "next";
        let settings = self.translate.settings.clone().unwrap_or_default();
        if on && closed(&self.store, chat) {
            // Only what the app itself translates is to be had there, and is shown again.
            if !chats::gives(self, chat, |language| text::reads(language, &settings.to)) {
                return Err(IntentError::new("not_allowed"));
            }
            // A bar the person put away stays away.
            let c = self.store.connection();
            let sql = "SELECT 1 FROM translate_hidden WHERE chat=?1";
            let hidden = c.query_row(sql, [chat], |_| Ok(())).optional().map_err(internal)?.is_some();
            c.execute("DELETE FROM translate_chats WHERE chat=?1", [chat]).map_err(internal)?;
            if hidden {
                c.execute("INSERT OR IGNORE INTO translate_hidden(chat) VALUES(?1)", [chat]).map_err(internal)?;
            }
            self.changed();
            return Ok(json!({}));
        }
        // Where nobody was chosen yet, a linked app's own translations are shown, and can be turned off.
        let own = |settings: &Settings| chats::gives(self, chat, |language| text::reads(language, &settings.to));
        let nobody = settings.first && settings.engine.is_none() && (!on || own(&settings));
        let engine = settings.engine.filter(|_| settings.on).map(Engine::name).or(nobody.then_some(""));
        let engine = engine.ok_or_else(|| IntentError::new("not_allowed"))?;
        if !on || !engine.is_empty() {
            let sql = "INSERT OR REPLACE INTO translate_chats(chat,engine,mode) VALUES(?1,?2,?3)";
            self.store.connection().execute(sql, params![chat, engine, on]).map_err(internal)?;
        }
        if on {
            self.store.connection().execute("DELETE FROM translate_chats WHERE chat=?1 AND engine=''", [chat]).map_err(internal)?;
        }
        let sql = "DELETE FROM translate_since WHERE chat=?1";
        self.store.connection().execute(sql, [chat]).map_err(internal)?;
        if next {
            let sql = "INSERT INTO translate_since(chat,at) VALUES(?1,?2)";
            self.store.connection().execute(sql, params![chat, unix_now()]).map_err(internal)?;
        }
        if second && !on {
            // "Show original messages" means all of them, also those somebody tapped.
            let sql = "DELETE FROM translate_asked WHERE chat=?1";
            self.store.connection().execute(sql, [chat]).map_err(internal)?;
        }
        if !on || next {
            self.translate.forget_work();
        }
        self.changed();
        Ok(json!({}))
    }

    /// `translate_app {app, on, agreed}`: all chats of a linked app, those that come later too. A chat turned off stays off.
    fn translate_app(&mut self, req: &Value) -> Answer {
        let app = req["app"].as_str().filter(|app| chats::is_app(self, app)).ok_or_else(|| field("app"))?;
        let on = req["on"].as_bool().ok_or_else(|| field("on"))?;
        if on {
            if closed(&self.store, &format!("app:{app}:")) {
                return Err(IntentError::new("not_allowed"));
            }
            let settings = self.translate.settings.as_ref().filter(|s| s.on);
            let engine = settings.and_then(|s| s.engine).ok_or_else(|| IntentError::new("not_allowed"))?;
            if engine != Engine::Device && req["agreed"] != true {
                return Err(IntentError::new("not_allowed"));
            }
            let sql = "INSERT OR IGNORE INTO translate_apps(app,engine) VALUES(?1,?2)";
            self.store.connection().execute(sql, [app, engine.name()]).map_err(internal)?;
        } else {
            // For every engine: one chosen before must not find it on when it is chosen again.
            let sql = "DELETE FROM translate_apps WHERE app=?1";
            self.store.connection().execute(sql, [app]).map_err(internal)?;
            self.translate.forget_work();
        }
        self.changed();
        Ok(json!({}))
    }

    /// What `items` of `chat` leave to translate, the newest first, as the app `client` was last shown them.
    fn translate_wanted(&self, client: u64, chat: &str, items: &HashSet<&str>, asked: bool) -> Vec<Piece> {
        let Some((group, data)) = self.translate_open(client, chat) else { return Vec::new() };
        self.translate_found(chat, group, data, items, asked)
    }

    /// The same for a view of the chat.
    fn translate_found(&self, chat: &str, group: bool, data: &Value, items: &HashSet<&str>, asked: bool) -> Vec<Piece> {
        let Some(settings) = self.translate.settings.as_ref() else { return Vec::new() };
        let covered = settings.covers(&self.store, chat);
        if !covered.is_on() {
            return Vec::new();
        }
        let mut wanted = Vec::new();
        let never = |from: &str| text::same(from, &settings.to) || settings.never.iter().any(|l| text::same(l, from));
        for row in rows(data).iter().rev().filter(|row| row["translation"]["state"] != "ready") {
            let Some((item, said)) =
                words(row, false).filter(|(i, _)| items.contains(i) && covered.has(&self.store, chat, i))
            else {
                continue;
            };
            if said.chars().count() > if asked { LONGEST } else { LONG } || !asked && settings.leaves(said) {
                continue;
            }
            let (key, source) = ((chat.to_owned(), item.to_owned()), digest(said));
            let out = self.translate.out.iter().flat_map(|o| &o.pieces).any(|p| p.key == key && p.source == source);
            if out || self.translate.failed.get(&key).is_some_and(|(of, ..)| *of == source) {
                continue;
            }
            if let Some(piece) = self.translate_piece(settings, key, said, group, false).filter(|p| !never(&p.from)) {
                wanted.push(piece);
            }
        }
        self.quotes_wanted(settings, chat, group, rows(data), items, &covered, &mut wanted);
        wanted
    }

    /// Adds what messages quote that are not translated themselves: the reader's own, and those in their language.
    #[allow(clippy::too_many_arguments)]
    fn quotes_wanted(
        &self,
        settings: &Settings,
        chat: &str,
        group: bool,
        rows: &[Value],
        items: &HashSet<&str>,
        covered: &Covered,
        wanted: &mut Vec<Piece>,
    ) {
        let never = |from: &str| text::same(from, &settings.to) || settings.never.iter().any(|l| text::same(l, from));
        for row in rows.iter().rev().filter(|row| row["translation"].is_null() && row["quote_translation"].is_null()) {
            let fits = |quoted: &str| quoted.chars().count() <= LONG && !settings.leaves(quoted);
            let Some((quoted, _)) = quote(row).filter(|(quoted, _)| fits(quoted)) else { continue };
            let Some((item, _)) = words(row, true) else { continue };
            let name = quote_of(item);
            if !(items.contains(item) || items.contains(name.as_str())) || !covered.has(&self.store, chat, item) {
                continue;
            }
            let (key, source) = ((chat.to_owned(), name), digest(&quoted));
            let same = |p: &Piece| p.key.0 == chat && (p.source == source || p.key.1 == item);
            let there = wanted.iter().chain(self.translate.out.iter().flat_map(|o| &o.pieces)).any(same);
            let failed = self.translate.failed.get(&key).is_some_and(|(of, ..)| *of == source);
            if there || failed || on_page(&quoted, rows, |item| covered.has(&self.store, chat, item)) {
                continue;
            }
            if let Some(piece) = self.translate_piece(settings, key, &quoted, group, false).filter(|p| !never(&p.from))
            {
                wanted.push(piece);
            }
        }
    }

    /// What `chat` shows the app `client`, and whether it is a group.
    fn translate_open(&self, client: u64, chat: &str) -> Option<(bool, &Value)> {
        self.clients.get(&client).into_iter().flat_map(|c| c.subscriptions.values()).find_map(|s| {
            let open = matches!(s.view, ViewKind::Conversation | ViewKind::GroupConversation);
            let this = open && s.conversation_id.as_deref() == Some(chat);
            s.last.as_ref().filter(|_| this).map(|data| (s.view == ViewKind::GroupConversation, data))
        })
    }

    /// The work for one message; `None` when its language can't be told or it is gone.
    /// Where somebody `asked` for it, a quote in another language is reason enough.
    fn translate_piece(&self, settings: &Settings, key: Key, said: &str, group: bool, asked: bool) -> Option<Piece> {
        let (words, parts) = text::take_out(said);
        let own = text::language(&text::take_out(own_words(said)).0, &settings.to);
        let whole = || text::language(&words, &settings.to).filter(|_| asked);
        let from = own.filter(|own| !asked || !text::same(own, &settings.to)).or_else(whole)?.to_owned();
        let stored = stored(&self.store, &key, group)?;
        let (source, to) = (digest(said), settings.to.clone());
        Some(Piece { key, source, stored, group, from, to, words, parts, asked: false, arrived: false })
    }

    /// `translate_message {conversation_id, item_ids}`: these very messages, whoever wrote them and whether or not the
    /// chat is translated. `nothing` names those already in the reader's language, or in none that can be told, and
    /// `languages` what the others are in: the device may have to get one first.
    fn translate_message(&mut self, client: u64, req: &Value, device: bool) -> Answer {
        let chat = req["conversation_id"].as_str().ok_or_else(|| field("conversation_id"))?;
        if closed(&self.store, chat) {
            return Err(IntentError::new("not_allowed"));
        }
        let items = req["item_ids"].as_array().filter(|i| (1..=VISIBLE).contains(&i.len()));
        let items: HashSet<&str> = items.ok_or_else(|| field("item_ids"))?.iter().filter_map(Value::as_str).collect();
        let mut settings = self.translate.settings.clone().unwrap_or_default();
        if settings.to.is_empty() {
            return Err(field("to"));
        }
        if settings.engine.is_none() && device {
            settings.engine = Some(Engine::Device);
            settings.save(&self.store)?;
            self.translate.settings = Some(settings.clone());
        }
        let there = match settings.engine.ok_or_else(|| field("engine"))? {
            Engine::Device => device,
            Engine::OpenRouter => !settings.model.is_empty(),
            Engine::Relay => self.translate.relay.is_some(),
        };
        if !there {
            return Err(field("engine"));
        }
        install(&self.store).map_err(internal)?;
        let (mut pieces, mut nothing) = (Vec::new(), Vec::new());
        if let Some((group, data)) = self.translate_open(client, chat) {
            for row in rows(data).iter().rev() {
                let Some((item, said)) = words(row, true).filter(|(item, _)| items.contains(item)) else { continue };
                let piece = (said.chars().count() <= LONGEST)
                    .then(|| self.translate_piece(&settings, (chat.to_owned(), item.to_owned()), said, group, true));
                match piece.flatten().filter(|p| !text::same(&p.from, &settings.to)) {
                    Some(piece) => {
                        // The app's own is shown for it: nobody else is asked.
                        let given = || self.translate_given(&Covered::None, chat, item, true).is_some();
                        let ready = row["translation"]["state"] == "ready" || given();
                        pieces.push((Piece { asked: true, ..piece }, ready))
                    }
                    None => nothing.push(item.to_owned()),
                }
            }
        }
        for (piece, _) in &pieces {
            let sql = "INSERT OR IGNORE INTO translate_asked(chat,item) VALUES(?1,?2)";
            self.store.connection().execute(sql, [&piece.key.0, &piece.key.1]).map_err(internal)?;
        }
        let languages: std::collections::BTreeSet<String> = pieces.iter().map(|(p, _)| p.from.clone()).collect();
        self.translate.pause = None;
        self.translate.missing.clear();
        // What a tap asks for doesn't wait for the rest of a chat at our server.
        let ours = settings.engine == Some(Engine::Relay) && pieces.iter().any(|(_, ready)| !ready);
        if let Some(mut out) = self.translate.out.take_if(|o| ours && !o.pieces.iter().any(|p| p.asked)) {
            std::mem::take(&mut out.pieces).into_iter().rev().for_each(|p| self.translate.queue.push_front(p));
        }
        for piece in pieces.into_iter().rev().filter(|(_, ready)| !ready).map(|(piece, _)| piece) {
            self.translate.failed.remove(&piece.key);
            let out = self.translate.out.iter().flat_map(|o| &o.pieces);
            if out.into_iter().any(|p| p.key == piece.key && p.source == piece.source) {
                continue;
            }
            self.translate.queue.retain(|p| p.key != piece.key);
            self.translate.queue.push_front(piece);
        }
        self.translate_again(client, chat);
        self.changed();
        Ok(json!({"job":self.translate_next(device),"nothing":nothing,"languages":languages}))
    }

    fn translate_visible(&mut self, client: u64, req: &Value, device: bool) -> Answer {
        let chat = req["conversation_id"].as_str().ok_or_else(|| field("conversation_id"))?.to_owned();
        let items = req["item_ids"].as_array().filter(|i| i.len() <= VISIBLE).ok_or_else(|| field("item_ids"))?;
        let items: HashSet<&str> = items.iter().filter_map(Value::as_str).collect();
        let before = self.translate.queue.len();
        self.translate.queue.retain(|p| p.asked || p.arrived);
        if items.is_empty() {
            // Closed: what failed is tried again the next time it is on screen.
            self.translate.failed.clear();
            return Ok(json!({"job":self.translate_next(device)}));
        }
        if self.translate.pause.is_some_and(|at| at <= Instant::now()) {
            self.translate.pause = None;
            self.translate.failed.clear();
        }
        // Groups' and linked chats' tables may be newer than the last start.
        install(&self.store).map_err(internal)?;
        if self.translate.pause.is_none() {
            for piece in self.translate_wanted(client, &chat, &items, false) {
                if !self.translate.waits(&piece.key) {
                    self.translate.queue.push_back(piece);
                }
            }
        }
        if before != self.translate.queue.len() || before > 0 {
            self.changed();
        }
        Ok(json!({"job":self.translate_next(device)}))
    }

    /// Somebody tries one message of `chat` again: what else only failed there because the engine was away or busy
    /// comes after it.
    fn translate_again(&mut self, client: u64, chat: &str) {
        let passing = |reason: &str| ["offline", "busy", "day"].contains(&reason);
        let failed = self.translate.failed.iter().filter(|((of, _), (_, reason, _))| of == chat && passing(reason));
        let items: Vec<String> = failed.map(|((_, item), _)| item.clone()).collect();
        self.translate.failed.retain(|(of, _), (_, reason, _)| of != chat || !passing(reason));
        let items = items.iter().map(String::as_str).collect();
        for piece in self.translate_wanted(client, chat, &items, false) {
            if !self.translate.waits(&piece.key) {
                self.translate.queue.push_back(piece);
            }
        }
    }

    fn translate_retry(&mut self, client: u64, req: &Value, device: bool) -> Answer {
        let chat = req["conversation_id"].as_str().ok_or_else(|| field("conversation_id"))?;
        let item = req["item_id"].as_str().ok_or_else(|| field("item_id"))?;
        self.translate.failed.remove(&(chat.to_owned(), item.to_owned()));
        self.translate.pause = None;
        self.translate.missing.clear();
        for piece in self.translate_wanted(client, chat, &HashSet::from([item]), true) {
            self.translate.queue.retain(|p| p.key != piece.key);
            self.translate.queue.push_front(piece);
        }
        self.translate_again(client, chat);
        self.changed();
        Ok(json!({"job":self.translate_next(device)}))
    }

    /// Hands out the next work: to the app as the answer, to the relay from here. Null while there is some out.
    fn translate_next(&mut self, device: bool) -> Value {
        if self.translate.out.as_ref().is_some_and(|out| out.until > Instant::now()) {
            return Value::Null;
        }
        if let Some(out) = self.translate.out.take() {
            self.translate.arrivals.ended(out.began.elapsed(), false);
        }
        let settings = self.translate.settings.clone().unwrap_or_default();
        let Some(engine) = settings.engine else { return Value::Null };
        // Our server takes its time for each: one by one, so that each is seen when it is there.
        let (many, long) = if engine == Engine::OpenRouter { TOGETHER } else { (1, 0) };
        let mut pieces: Vec<Piece> = Vec::new();
        let mut length = 0;
        while let Some(next) = self.translate.queue.front() {
            if !self.translate_still(&settings, next) {
                self.translate.queue.pop_front();
                self.changed();
                continue;
            }
            length += next.words.chars().count();
            if !pieces.is_empty() && (pieces.len() >= many || length > long) {
                break;
            }
            let Some(piece) = self.translate.queue.pop_front() else { break };
            let missing = engine == Engine::Device && self.translate.missing.contains(&piece.from);
            if missing || engine == Engine::Relay && relay::cost(&piece.words) > relay::LONGEST {
                let reason = if missing { "language" } else { "long" };
                self.translate.failed.insert(piece.key.clone(), (piece.source, reason, piece.from));
                self.changed();
                length = 0;
                continue;
            }
            pieces.push(piece);
        }
        if pieces.is_empty() {
            return Value::Null;
        }
        self.translate.serial += 1;
        let id = self.translate.serial;
        let (job, cancel) = match engine {
            Engine::Device if device => {
                let p = &pieces[0];
                (json!({"job":id,"engine":"device","from":p.from,"to":p.to,"text":p.words}), None)
            }
            Engine::Device => return Value::Null,
            Engine::OpenRouter => {
                (json!({"job":id,"engine":"openrouter","body":ask::body(&settings.model, &pieces)}), None)
            }
            Engine::Relay => (Value::Null, self.translate_by_relay(id, &pieces)),
        };
        if engine == Engine::Relay && cancel.is_none() {
            self.translate_failed(pieces, "offline", 60);
            return Value::Null;
        }
        self.translate.arrivals.began(&pieces);
        let began = Instant::now();
        self.translate.out = Some(Out { id, pieces, began, until: began + PATIENCE, cancel, again: false });
        job
    }

    /// Whether `piece` is still to be translated: its message is there as it was, and somebody asked for it or its chat
    /// is still translated.
    fn translate_still(&self, settings: &Settings, piece: &Piece) -> bool {
        let (chat, item) = &piece.key;
        let item = item.strip_prefix("q:").unwrap_or(item);
        stored(&self.store, &piece.key, piece.group).as_ref() == Some(&piece.stored)
            && !closed(&self.store, chat)
            && (piece.asked
                || chats::app_of(chat).is_none_or(|app| chats::is_app(self, app))
                    && settings.covers(&self.store, chat).has(&self.store, chat, item))
    }

    /// The connection to our server went with the network it was on, and so did what was asked over it: that is asked
    /// again, or once there is a network (`there`).
    pub(super) fn translate_network_changed(&mut self, there: bool) {
        self.translate.http = None;
        self.translate.near = None;
        self.translate_draft_ends("offline", |draft| draft.is_with_us());
        // Dropped, it is cancelled, and its connection is not kept.
        if let Some(mut out) = self.translate.out.take_if(|out| out.cancel.is_some()) {
            std::mem::take(&mut out.pieces).into_iter().rev().for_each(|p| self.translate.queue.push_front(p));
        }
        if there && self.translate.settings.as_ref().and_then(|s| s.engine) == Some(Engine::Relay) {
            self.translate_next(false);
        }
    }

    fn translate_by_relay(&mut self, id: u64, pieces: &[Piece]) -> Option<Cancel> {
        if self.mobile_data_off() {
            return None;
        }
        let config = self.translate.relay.as_ref()?;
        let sealed = relay::seal(config, pieces)?;
        self.translate_ask_us(sealed, false, move |state, answer| state.translate_relayed(id, answer))
    }

    /// Asks our server, off the service's thread, and hands its answer to `then`. For a `draft` there may be a connection.
    fn translate_ask_us(
        &mut self,
        sealed: relay::Sealed,
        draft: bool,
        then: impl FnOnce(&mut State, std::result::Result<Vec<String>, relay::Refusal>) + Send + 'static,
    ) -> Option<Cancel> {
        let config = self.translate.relay.as_ref()?;
        let kept = self.translate.http.take().filter(|(.., since)| (unix_now() - since).abs() < QUIET);
        let near = self.translate.near.take_if(|near| draft && kept.is_none() || !near.is_fresh());
        let near = near.filter(draft::Near::is_fresh);
        let (mut http, cancel) = match (kept, &near) {
            (Some((http, cancel, _)), _) => (http, cancel),
            (None, Some(near)) => near.client(config),
            (None, None) => config.client(),
        };
        let (input, back) = (self.input.clone(), cancel.clone());
        let work = move || {
            let began = Instant::now();
            if let Some(opened) = near.and_then(draft::Near::opened) {
                http = opened;
            }
            let mut answer = relay::ask(&mut http, &sealed);
            if matches!(answer, Err(("offline", _))) && began.elapsed() < REFUSED {
                std::thread::sleep(Duration::from_secs(1));
                if !back.is_cancelled() {
                    answer = relay::ask(&mut http, &sealed);
                }
            }
            let _ = input.send(Input::Deferred(Box::new(move |state| {
                if !back.is_cancelled() {
                    state.translate.http = Some((http, back, unix_now()));
                }
                then(state, answer);
            })));
        };
        std::thread::Builder::new().name("szfriends-translate".into()).spawn(work).ok()?;
        Some(cancel)
    }

    fn translate_relayed(&mut self, id: u64, answer: std::result::Result<Vec<String>, relay::Refusal>) {
        let Some(pieces) = self.translate_back(id, answer.is_ok()) else { return };
        match answer {
            Ok(texts) => self.translate_done(pieces, texts),
            Err((reason, wait)) => self.translate_failed(pieces, reason, wait),
        }
        self.translate_next(false);
    }

    /// The pieces of work `id`, unless it is no longer wanted.
    fn translate_back(&mut self, id: u64, worked: bool) -> Option<Vec<Piece>> {
        let mut out = self.translate.out.take_if(|out| out.id == id)?;
        out.cancel = None;
        self.translate.arrivals.ended(out.began.elapsed(), worked);
        Some(std::mem::take(&mut out.pieces))
    }

    fn translate_result(&mut self, req: &Value, device: bool) -> Answer {
        let id = req["job"].as_u64().ok_or_else(|| field("job"))?;
        if let Some(answer) = self.translate_draft_result(id, req) {
            return answer;
        }
        let openrouter = self.translate.settings.as_ref().and_then(|s| s.engine) == Some(Engine::OpenRouter);
        if openrouter && req["error"] == "offline" {
            let model = self.translate.settings.as_ref().map(|s| s.model.clone()).unwrap_or_default();
            let out = self.translate.out.as_mut().filter(|out| out.id == id && !out.again);
            if let Some(out) = out.filter(|out| out.until > Instant::now() + PATIENCE - REFUSED) {
                (out.again, out.until) = (true, Instant::now() + PATIENCE);
                let body = ask::body(&model, &out.pieces);
                return Ok(json!({"job":{"job":id,"engine":"openrouter","body":body,"after":1}}));
            }
        }
        if let Some(mut pieces) = self.translate_back(id, req["error"].is_null()) {
            // The system may know the language better.
            if let (Some(from), [piece]) = (req["from"].as_str().and_then(text::known), &mut pieces[..]) {
                piece.from = from.to_owned();
            }
            let texts = match (req["text"].as_str(), req["content"].as_str()) {
                (Some(text), _) if !openrouter => Some(vec![text.to_owned()]),
                (_, Some(content)) if openrouter => ask::texts(content),
                _ => None,
            };
            match (req["error"].as_str(), texts) {
                (None, Some(texts)) => self.translate_done(pieces, texts),
                (Some("language"), _) => {
                    self.translate.missing.extend(pieces.iter().map(|p| p.from.clone()));
                    self.translate_failed(pieces, "language", 0);
                }
                (Some("same"), _) => self.translate_failed(pieces, NOTHING, 0),
                (Some("key"), _) => self.translate_failed(pieces, "key", 60),
                (Some("credit"), _) => self.translate_failed(pieces, "credit", 60),
                (Some("offline"), _) => self.translate_failed(pieces, "offline", 15),
                (Some("busy"), _) => {
                    let wait = req["retry_after"].as_u64().unwrap_or(60).clamp(10, 3600);
                    self.translate_failed(pieces, "busy", wait);
                }
                _ => self.translate_failed(pieces, "failed", 0),
            }
        }
        Ok(json!({"job":self.translate_next(device)}))
    }

    fn translate_done(&mut self, pieces: Vec<Piece>, texts: Vec<String>) {
        if texts.len() != pieces.len() {
            return self.translate_failed(pieces, "failed", 0);
        }
        for (piece, translated) in pieces.into_iter().zip(texts) {
            // Edited, taken back or deleted while it was away, or its app wants no such thing any more.
            if stored(&self.store, &piece.key, piece.group).as_ref() != Some(&piece.stored) || closed(&self.store, &piece.key.0) {
                continue;
            }
            let Some((text, doubtful)) = text::put_back(&piece.words, &piece.parts, &translated) else {
                self.translate.failed.insert(piece.key, (piece.source, "failed", piece.from));
                continue;
            };
            let text = quoted_again(&piece.words, text);
            let sql = "INSERT OR REPLACE INTO translate_done(chat,item,source,language,target,text,doubtful)
                VALUES(?1,?2,?3,?4,?5,?6,?7)";
            let (chat, item) = &piece.key;
            let row = params![chat, item, piece.source, piece.from, piece.to, text, doubtful];
            let c = self.store.connection();
            if c.execute(sql, row).is_ok() {
                let _ = c.execute("DELETE FROM translate_done WHERE n<=?1", [c.last_insert_rowid() - KEPT]);
            }
        }
        self.changed();
    }

    /// `wait` seconds during which nothing else is tried either.
    fn translate_failed(&mut self, pieces: Vec<Piece>, reason: &'static str, wait: u64) {
        let mut all = pieces;
        if wait > 0 {
            self.translate.pause = Some(Instant::now() + Duration::from_secs(wait));
            all.extend(self.translate.queue.drain(..));
        }
        if reason != NOTHING {
            crate::log!("translation: {} not translated ({reason})", all.len());
        }
        self.translate.failed.extend(all.into_iter().map(|p| (p.key, (p.source, reason, p.from))));
        self.changed();
    }
}
