//! Automatic translation (sz-translate/PROTOCOL.md): what others wrote, in the reader's language. Off until the person
//! turns it on. The library picks what is worth translating among what is on screen, keeps the results and hands out
//! the work one piece at a time; an engine does it: the app with what its system offers (`device`), OpenRouter with the
//! person's own key (`openrouter`, sent by the app), or our relay (`relay`). There is never a silent change from one to
//! another, and what leaves the device does so only for chats turned on one by one. Compiled in with the `translate`
//! feature only, which SZ Chat's builds turn on. Nothing of a text or a chat is ever logged.
mod ask;
mod relay;
mod text;
pub(super) mod voice;

use super::plugins::chats;
use super::views::ViewKind;
use super::{intents::Answer, Input, State};
use crate::server::{Connection, Reply};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use szfriends_core::intents::IntentError;
use szfriends_core::store::Store;
use szfriends_online::host::https::{Cancel, Http};

pub(super) const CAPABILITY: &str = "translate.v1";
/// Said by an app whose device can translate by itself.
const DEVICE: &str = "translate.device";

/// Longer ones only when the person asks for one.
const LONG: usize = 4000;
const LONGEST: usize = 8000;
/// What one request to a service holds.
const TOGETHER: (usize, usize) = (10, 4000);
const VISIBLE: usize = 40;
const KEPT: i64 = 20_000;
/// An app that has not answered by then never will.
const PATIENCE: Duration = Duration::from_secs(90);

/// There was nothing to translate after all: the message is shown as it is.
const NOTHING: &str = "same";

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
}

/// The piece of work an engine has now.
struct Out {
    id: u64,
    pieces: Vec<Piece>,
    until: Instant,
    cancel: Option<Cancel>,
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
    http: Option<(Http, Cancel)>,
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
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS translate_meta(key TEXT PRIMARY KEY NOT NULL,value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_chats(chat TEXT NOT NULL,engine TEXT NOT NULL,mode INTEGER NOT NULL,
 PRIMARY KEY(chat,engine)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translate_done(n INTEGER PRIMARY KEY AUTOINCREMENT,chat TEXT NOT NULL,item TEXT NOT NULL,
 source BLOB NOT NULL,language TEXT NOT NULL,target TEXT NOT NULL,text TEXT NOT NULL,doubtful INTEGER NOT NULL,
 UNIQUE(item,chat));
CREATE TRIGGER IF NOT EXISTS translate_friend AFTER DELETE ON friends
 BEGIN DELETE FROM translate_chats WHERE chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS translate_removed AFTER UPDATE OF relation ON friends WHEN new.relation>=3
 BEGIN DELETE FROM translate_chats WHERE chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS translate_edited AFTER UPDATE OF body,cancelled ON messages
 WHEN old.body IS NOT new.body OR new.cancelled=1
 BEGIN DELETE FROM translate_done WHERE item=old.item_id; END;
CREATE TRIGGER IF NOT EXISTS translate_deleted AFTER DELETE ON messages
 BEGIN DELETE FROM translate_done WHERE item=old.item_id; END;";

/// Tables that come into being later than this one's, and what is forgotten with their rows. A group message's handle
/// is its row's number, which a later message can be given again.
const LATER: [(&str, &str); 4] = [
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
    Ok(())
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
        ];
        for (key, value) in rows {
            let sql = "INSERT OR REPLACE INTO translate_meta(key,value) VALUES(?1,?2)";
            store.connection().execute(sql, [key, &value]).map_err(internal)?;
        }
        Ok(())
    }

    /// Whether the messages of `chat` are translated: with the device's own engine unless it was turned off there, with
    /// one the text leaves for only where it was turned on for that very engine.
    fn covers(&self, store: &Store, chat: &str) -> bool {
        let Some(engine) = self.engine.filter(|_| self.on && !channel(chat)) else { return false };
        let sql = "SELECT mode FROM translate_chats WHERE chat=?1 AND engine=?2";
        let mode = store.connection().query_row(sql, [chat, engine.name()], |r| r.get::<_, bool>(0));
        mode.optional().ok().flatten().unwrap_or(engine == Engine::Device)
    }
}

/// A channel is written for many, in the languages its owner chose.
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
        self.out = None;
        self.failed.clear();
        self.pause = None;
    }

    fn waits(&self, key: &Key) -> bool {
        self.queue.iter().chain(self.out.iter().flat_map(|out| &out.pieces)).any(|p| p.key == *key)
    }
}

/// The messages of a conversation's or a group's view.
fn rows(data: &Value) -> &[Value] {
    ["items", "messages"].iter().find_map(|name| data[*name].as_array()).map_or(&[], Vec::as_slice)
}

/// An item's handle and the words someone else wrote in it.
fn words(row: &Value) -> Option<(&str, &str)> {
    let item = row["item_id"].as_str().or_else(|| row["history_id"].as_str())?;
    let theirs = row["direction"] == "in" || row["outgoing"] == false;
    let text = match row["kind"].as_str()? {
        "message" if !row["card"].is_object() && !row["sticker"].is_object() => row["text"].as_str(),
        "transfer" => row["caption"].as_str().filter(|c| !c.is_empty()).or_else(|| row["transcript"]["text"].as_str()),
        _ => None,
    };
    text.filter(|text| theirs && !text.trim().is_empty()).map(|text| (item, text))
}

/// The message in the store, as it is now; `None` once it is gone.
fn stored(store: &Store, (chat, item): &Key, group: bool) -> Option<String> {
    let c = store.connection();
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
    pub(super) fn translate_shown(&self, chat: &str, data: &mut Value) {
        let Some(settings) = self.translate.settings.as_ref().filter(|s| s.on && !channel(chat)) else { return };
        let Some(engine) = settings.engine else { return };
        let on = settings.covers(&self.store, chat);
        data["translate"] = json!({"on": on, "engine": engine.name()});
        if !on {
            return;
        }
        let sql =
            "SELECT text,language,doubtful FROM translate_done WHERE chat=?1 AND item=?2 AND source=?3 AND target=?4";
        let Ok(mut done) = self.store.connection().prepare(sql) else { return };
        let name = if data["items"].is_array() { "items" } else { "messages" };
        for row in data[name].as_array_mut().into_iter().flatten() {
            let Some((item, text)) = words(row) else { continue };
            let (key, source) = ((chat.to_owned(), item.to_owned()), digest(text));
            let ready = done
                .query_row(params![chat, item, source, settings.to], |r| {
                    let mut ready = json!({"state":"ready","text":r.get::<_, String>(0)?,"from":r.get::<_, String>(1)?,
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
            let waiting = || self.translate.waits(&key).then(|| json!({"state":"waiting"}));
            if let Some(shown) = ready.or_else(waiting).or_else(failed) {
                row["translation"] = shown;
            }
        }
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
        let device = client.is_some_and(|c| c.capabilities.contains(DEVICE));
        let answer = match kind {
            "voice_text" => self.voice_text(req),
            "translate_state" => Ok(self.translate_state(device)),
            "translate_set" => self.translate_set(req, device),
            "translate_chat" => self.translate_chat(req),
            "translate_visible" => self.translate_visible(connection.id(), req, device),
            "translate_retry" => self.translate_retry(connection.id(), req, device),
            "translate_result" => self.translate_result(req, device),
            _ => Err(IntentError::new("unknown_type")),
        };
        match answer {
            Ok(data) => reply.ok(data),
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
        None
    }

    fn translate_state(&self, device: bool) -> Value {
        let settings = self.translate.settings.clone().unwrap_or_default();
        let offered =
            [(Engine::Device, device), (Engine::OpenRouter, true), (Engine::Relay, self.translate.relay.is_some())];
        let sql = "SELECT count(*) FROM translate_chats WHERE engine=?1 AND mode=1";
        let engine = settings.engine.map_or("", Engine::name);
        let chats: i64 = self.store.connection().query_row(sql, [engine], |r| r.get(0)).unwrap_or(0);
        let engines: Vec<&str> = offered.iter().filter(|(_, there)| *there).map(|(e, _)| e.name()).collect();
        json!({"on":settings.on,"engine":settings.engine.map(Engine::name),"engines":engines,"to":settings.to,
            "never":settings.never,"model":settings.model,"chats":chats,"languages":text::LANGUAGES.map(|(code, _)| code)})
    }

    fn translate_set(&mut self, req: &Value, device: bool) -> Answer {
        let before = self.translate.settings.clone().unwrap_or_default();
        let mut settings = before.clone();
        if let Some(to) = req.get("to") {
            settings.to = to.as_str().and_then(text::known).ok_or_else(|| field("to"))?.to_owned();
        }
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
        if settings.on && settings.to.is_empty() {
            return Err(field("to"));
        }
        // Text leaves the device only after the person said yes to that engine, or to the company behind that model.
        let asks = settings.engine.is_some_and(|e| e != Engine::Device)
            && (settings.engine != before.engine
                || (settings.engine == Some(Engine::OpenRouter) && settings.model != before.model));
        if asks && req["agreed"] != true {
            return Err(IntentError::new("not_allowed"));
        }
        settings.save(&self.store)?;
        if !settings.on {
            self.store.connection().execute("DELETE FROM translate_done", []).map_err(internal)?;
        }
        self.translate.settings = Some(settings);
        self.translate.missing.clear();
        self.translate.forget_work();
        self.changed();
        Ok(self.translate_state(device))
    }

    fn translate_chat(&mut self, req: &Value) -> Answer {
        let chat = req["conversation_id"].as_str().filter(|c| !c.is_empty() && c.len() <= 512);
        let chat = chat.ok_or_else(|| field("conversation_id"))?;
        let on = req["on"].as_bool().ok_or_else(|| field("on"))?;
        let settings = self.translate.settings.as_ref().filter(|s| s.on);
        let engine = settings.and_then(|s| s.engine).ok_or_else(|| IntentError::new("not_allowed"))?;
        let sql = "INSERT OR REPLACE INTO translate_chats(chat,engine,mode) VALUES(?1,?2,?3)";
        self.store.connection().execute(sql, params![chat, engine.name(), on]).map_err(internal)?;
        if !on {
            self.translate.forget_work();
        }
        self.changed();
        Ok(json!({}))
    }

    /// What `items` of `chat` leave to translate, the newest first, as the app `client` was last shown them.
    fn translate_wanted(&self, client: u64, chat: &str, items: &HashSet<&str>, asked: bool) -> Vec<Piece> {
        let Some(settings) = self.translate.settings.as_ref() else { return Vec::new() };
        if !settings.covers(&self.store, chat) {
            return Vec::new();
        }
        let shown = self.clients.get(&client).into_iter().flat_map(|c| c.subscriptions.values()).find_map(|s| {
            let open = matches!(s.view, ViewKind::Conversation | ViewKind::GroupConversation);
            let this = open && s.conversation_id.as_deref() == Some(chat);
            s.last.as_ref().filter(|_| this).map(|data| (s.view == ViewKind::GroupConversation, data))
        });
        let Some((group, data)) = shown else { return Vec::new() };
        let mut wanted = Vec::new();
        for row in rows(data).iter().rev().filter(|row| row["translation"]["state"] != "ready") {
            let Some((item, said)) = words(row).filter(|(item, _)| items.contains(item)) else { continue };
            if said.chars().count() > if asked { LONGEST } else { LONG } {
                continue;
            }
            let (key, source) = ((chat.to_owned(), item.to_owned()), digest(said));
            let out = self.translate.out.iter().flat_map(|o| &o.pieces).any(|p| p.key == key && p.source == source);
            if out || self.translate.failed.get(&key).is_some_and(|(of, ..)| *of == source) {
                continue;
            }
            let (words, parts) = text::take_out(said);
            let Some(from) = text::language(&words, &settings.to) else { continue };
            if text::same(from, &settings.to) || settings.never.iter().any(|l| text::same(l, from)) {
                continue;
            }
            let Some(stored) = stored(&self.store, &key, group) else { continue };
            let (from, to) = (from.to_owned(), settings.to.clone());
            wanted.push(Piece { key, source, stored, group, from, to, words, parts });
        }
        wanted
    }

    fn translate_visible(&mut self, client: u64, req: &Value, device: bool) -> Answer {
        let chat = req["conversation_id"].as_str().ok_or_else(|| field("conversation_id"))?.to_owned();
        let items = req["item_ids"].as_array().filter(|i| i.len() <= VISIBLE).ok_or_else(|| field("item_ids"))?;
        let items: HashSet<&str> = items.iter().filter_map(Value::as_str).collect();
        let before = self.translate.queue.len();
        self.translate.queue.clear();
        if items.is_empty() {
            // Closed: what failed is tried again the next time it is on screen.
            self.translate.failed.clear();
            return Ok(json!({"job":null}));
        }
        if self.translate.pause.is_some_and(|at| at <= Instant::now()) {
            self.translate.pause = None;
            self.translate.failed.clear();
        }
        // Groups' and linked chats' tables may be newer than the last start.
        install(&self.store).map_err(internal)?;
        if self.translate.pause.is_none() {
            self.translate.queue = self.translate_wanted(client, &chat, &items, false).into();
        }
        if before != self.translate.queue.len() || before > 0 {
            self.changed();
        }
        Ok(json!({"job":self.translate_next(device)}))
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
        self.changed();
        Ok(json!({"job":self.translate_next(device)}))
    }

    /// Hands out the next work: to the app as the answer, to the relay from here. Null while there is some out.
    fn translate_next(&mut self, device: bool) -> Value {
        if self.translate.out.as_ref().is_some_and(|out| out.until > Instant::now()) {
            return Value::Null;
        }
        self.translate.out = None;
        let settings = self.translate.settings.clone().unwrap_or_default();
        let Some(engine) = settings.engine.filter(|_| settings.on) else { return Value::Null };
        let (many, long) = if engine == Engine::Device { (1, 0) } else { TOGETHER };
        let mut pieces: Vec<Piece> = Vec::new();
        let mut length = 0;
        while let Some(next) = self.translate.queue.front() {
            length += next.words.chars().count();
            if !pieces.is_empty() && (pieces.len() >= many || length > long) {
                break;
            }
            let Some(piece) = self.translate.queue.pop_front() else { break };
            if engine == Engine::Device && self.translate.missing.contains(&piece.from) {
                self.translate.failed.insert(piece.key.clone(), (piece.source, "language", piece.from));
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
        self.translate.out = Some(Out { id, pieces, until: Instant::now() + PATIENCE, cancel });
        job
    }

    fn translate_by_relay(&mut self, id: u64, pieces: &[Piece]) -> Option<Cancel> {
        if self.mobile_data_off() {
            return None;
        }
        let config = self.translate.relay.as_ref()?;
        let sealed = relay::seal(config, pieces)?;
        let (mut http, cancel) = self.translate.http.take().unwrap_or_else(|| config.client());
        let (input, back) = (self.input.clone(), cancel.clone());
        let work = move || {
            let answer = relay::ask(&mut http, &sealed);
            let _ = input.send(Input::Deferred(Box::new(move |state| {
                if !back.is_cancelled() {
                    state.translate.http = Some((http, back));
                }
                state.translate_relayed(id, answer);
            })));
        };
        std::thread::Builder::new().name("szfriends-translate".into()).spawn(work).ok()?;
        Some(cancel)
    }

    fn translate_relayed(&mut self, id: u64, answer: std::result::Result<Vec<String>, relay::Refusal>) {
        let Some(pieces) = self.translate_back(id) else { return };
        match answer {
            Ok(texts) => self.translate_done(pieces, texts),
            Err((reason, wait)) => self.translate_failed(pieces, reason, wait),
        }
        self.translate_next(false);
    }

    /// The pieces of work `id`, unless it is no longer wanted.
    fn translate_back(&mut self, id: u64) -> Option<Vec<Piece>> {
        let mut out = self.translate.out.take_if(|out| out.id == id)?;
        out.cancel = None;
        Some(std::mem::take(&mut out.pieces))
    }

    fn translate_result(&mut self, req: &Value, device: bool) -> Answer {
        let id = req["job"].as_u64().ok_or_else(|| field("job"))?;
        let openrouter = self.translate.settings.as_ref().and_then(|s| s.engine) == Some(Engine::OpenRouter);
        if let Some(mut pieces) = self.translate_back(id) {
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
            // Edited, taken back or deleted while it was away.
            if stored(&self.store, &piece.key, piece.group).as_ref() != Some(&piece.stored) {
                continue;
            }
            let Some((text, doubtful)) = text::put_back(&piece.words, &piece.parts, &translated) else {
                self.translate.failed.insert(piece.key, (piece.source, "failed", piece.from));
                continue;
            };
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
