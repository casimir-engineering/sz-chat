//! A linked app is identified by both the authenticated Friends peer and
//! source. Local labels are never used as routing keys. The projection is
//! derived from the direct history and follows deletion of those messages.
pub(super) mod adding;
mod address;
mod ahead;
mod card;
pub(super) mod chats;
mod coming;
mod connect;
pub(super) mod contacts;
pub(super) mod media;
pub(super) mod link;
mod more;
pub(super) mod importing;
pub(super) mod needs;
mod ends;
mod notes;
mod person;
pub(super) mod shelf;
pub(super) mod storage;

use szfriends_core::store::often::Often;
use super::{hex, intents::Answer, State};
pub(super) use connect::{pass, put_away, resume, silent, Connects};
use rusqlite::{params, CachedStatement, Connection, OptionalExtension, Statement};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use szfriends_core::{
    intents::IntentError,
    presentation::Strings,
    store::{apart, linked, unix_now},
};

type Result<T> = std::result::Result<T, IntentError>;
fn invalid() -> IntentError {
    IntentError::new("invalid_field")
}
fn internal<T>(_: T) -> IntentError {
    IntentError::new("internal")
}
fn conflict() -> IntentError {
    IntentError::new("conflict")
}
fn field<'a>(v: &'a Value, k: &str, n: usize) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| {
            !s.trim().is_empty()
                && s.chars().count() <= n
                && !s.chars().any(|c| {
                    (c.is_control() && !(k == "text" && matches!(c, '\n' | '\r' | '\t')))
                        || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        })
        .ok_or_else(invalid)
}
fn ident<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    let s = field(v, k, 128)?;
    if !s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(invalid());
    }
    Ok(s)
}
fn token(v: &Value, key: &str) -> Result<String> {
    let id = ident(v, key)?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    Ok(id.into())
}
fn query(v: &Value) -> Result<String> {
    let q = v.get("query").and_then(Value::as_str).unwrap_or("").trim();
    if q.chars().count() > 256 {
        return Err(invalid());
    }
    Ok(q.to_lowercase())
}
fn now() -> i64 {
    (unix_now() * 1000.) as i64
}
const MARK: &str = "\nSZP2 ";

// Keep routing fields in the authenticated transport and out of ordinary
// message bubbles, previews and system notification actions.
pub(super) fn display_text(body: &str) -> &str {
    let Some((visible, raw)) = body.rsplit_once(MARK) else { return body };
    let Ok(mut data) = serde_json::from_str::<Value>(raw) else { return body };
    if !data.is_object() {
        return body;
    }
    if !(data["kind"] == "request" || data["kind"] == "action") || !data["text"].is_string() {
        data["text"] = json!(visible.split_once('\n').map_or("", |(_, s)| s));
    }
    if Item::parse(&data).is_ok() {
        visible
    } else {
        body
    }
}

const SCHEMA: &str = "
CREATE TABLE szp_pending(seq INTEGER PRIMARY KEY REFERENCES messages(seq) ON DELETE CASCADE);
CREATE TABLE szp_apps(app TEXT PRIMARY KEY,peer TEXT NOT NULL REFERENCES friends(conversation_id) ON DELETE CASCADE,
 source TEXT NOT NULL,name TEXT NOT NULL,linked INTEGER NOT NULL DEFAULT 0,UNIQUE(peer,source));
CREATE TABLE szp_items(seq INTEGER PRIMARY KEY REFERENCES messages(seq) ON DELETE CASCADE,
 app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,thread TEXT NOT NULL,event TEXT NOT NULL,
 kind INTEGER NOT NULL, outgoing INTEGER NOT NULL, title TEXT NOT NULL,sender TEXT NOT NULL,
 body TEXT NOT NULL,ts INTEGER NOT NULL,replyable INTEGER NOT NULL,target TEXT NOT NULL,
 status TEXT NOT NULL,search TEXT NOT NULL,seen INTEGER NOT NULL DEFAULT 0,
 UNIQUE(app,thread,kind,outgoing,event));
CREATE INDEX szp_recent ON szp_items(app,thread,kind,outgoing,ts DESC,seq DESC);
CREATE INDEX szp_unread ON szp_items(app,thread) WHERE seen=0;
CREATE TRIGGER szp_new AFTER INSERT ON messages WHEN instr(new.body,char(10)||'SZP2 ')>0
 BEGIN INSERT OR IGNORE INTO szp_pending VALUES(new.seq); END;
CREATE TRIGGER szp_cancel AFTER UPDATE OF cancelled ON messages WHEN new.cancelled=1
 BEGIN DELETE FROM szp_items WHERE seq=new.seq; DELETE FROM szp_pending WHERE seq=new.seq; END;
INSERT INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND instr(body,char(10)||'SZP2 ')>0;";

// Version 2: conversation records, the person's own messages from the other
// app, corrections. `twin` joins an own message to the reply sent from here:
// the reply's ID on a message, the message's ID on a reply.
const UPGRADE: &str = "
ALTER TABLE szp_items ADD COLUMN mine INTEGER NOT NULL DEFAULT 0;
ALTER TABLE szp_items ADD COLUMN grp INTEGER NOT NULL DEFAULT 0;
ALTER TABLE szp_items ADD COLUMN rev INTEGER NOT NULL DEFAULT 0;
ALTER TABLE szp_items ADD COLUMN twin TEXT NOT NULL DEFAULT '';
CREATE TABLE szp_threads(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,thread TEXT NOT NULL,
 outgoing INTEGER NOT NULL,seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,event TEXT NOT NULL,
 title TEXT NOT NULL,grp INTEGER NOT NULL,replyable INTEGER NOT NULL,ts INTEGER NOT NULL,
 PRIMARY KEY(app,thread,outgoing));
CREATE INDEX szp_threads_seq ON szp_threads(seq);
CREATE TRIGGER szp_cancel_thread AFTER UPDATE OF cancelled ON messages WHEN new.cancelled=1
 BEGIN DELETE FROM szp_threads WHERE seq=new.seq; END;";

// Version 3: conversations as ordinary chats (`chats.rs`), what else an app says (`more.rs`), its media (`media.rs`).
const CHATS: &str = "
ALTER TABLE szp_items ADD COLUMN extra TEXT NOT NULL DEFAULT '';
ALTER TABLE szp_threads ADD COLUMN extra TEXT NOT NULL DEFAULT '';
ALTER TABLE szp_apps ADD COLUMN level INTEGER NOT NULL DEFAULT 1;
ALTER TABLE szp_apps ADD COLUMN told INTEGER NOT NULL DEFAULT 0;
ALTER TABLE szp_apps ADD COLUMN icon TEXT NOT NULL DEFAULT '';
ALTER TABLE szp_apps ADD COLUMN icon_ts INTEGER NOT NULL DEFAULT 0;
CREATE TABLE szp_chats(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,thread TEXT NOT NULL,
 muted INTEGER NOT NULL DEFAULT 0,hidden INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(app,thread));
CREATE TABLE szp_members(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,thread TEXT NOT NULL,
 member TEXT NOT NULL,name TEXT NOT NULL,picture TEXT NOT NULL,me INTEGER NOT NULL,gone INTEGER NOT NULL,
 ts INTEGER NOT NULL,PRIMARY KEY(app,thread,member));
CREATE TABLE szp_reactions(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,thread TEXT NOT NULL,
 event TEXT NOT NULL,rev INTEGER NOT NULL,data TEXT NOT NULL,PRIMARY KEY(app,thread,event));
CREATE TABLE szp_requests(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,event TEXT NOT NULL,
 name TEXT NOT NULL,picture TEXT NOT NULL,body TEXT NOT NULL,state TEXT NOT NULL,declines INTEGER NOT NULL,
 thread TEXT NOT NULL,rev INTEGER NOT NULL,ts INTEGER NOT NULL,said INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(app,event));
CREATE TABLE szp_actions(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,reply TEXT NOT NULL,
 seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,outgoing INTEGER NOT NULL,thread TEXT NOT NULL,
 event TEXT NOT NULL,action TEXT NOT NULL,data TEXT NOT NULL,ts INTEGER NOT NULL,result TEXT NOT NULL DEFAULT '',
 PRIMARY KEY(app,reply));
CREATE INDEX szp_actions_event ON szp_actions(app,event);
CREATE TABLE szp_media(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,media TEXT NOT NULL,
 part TEXT NOT NULL,state TEXT NOT NULL,path TEXT NOT NULL DEFAULT '',reply TEXT NOT NULL DEFAULT '',
 transfer TEXT NOT NULL DEFAULT '',ts INTEGER NOT NULL,PRIMARY KEY(app,media,part));
CREATE INDEX szp_media_reply ON szp_media(reply);";

// Version 4: how else the app knows a member, and the chat of two with them (`person.rs`); stickers.
const PEOPLE: &str = "
ALTER TABLE szp_members ADD COLUMN username TEXT NOT NULL DEFAULT '';
ALTER TABLE szp_members ADD COLUMN phone TEXT NOT NULL DEFAULT '';
ALTER TABLE szp_members ADD COLUMN chat TEXT NOT NULL DEFAULT '';";

// Version 5: cards (`card.rs`), and the scheme of the links into an app.
const CARDS: &str = "ALTER TABLE szp_apps ADD COLUMN scheme TEXT NOT NULL DEFAULT '';";

// Version 6: the person's own QR code in the app.
const CODE: &str = "ALTER TABLE szp_apps ADD COLUMN contact_code TEXT NOT NULL DEFAULT '';";

// The app wants no translation and no voice to text in its chats. With a time of its own: a record without the word
// changes nothing.
const NO_AI: &str = "
ALTER TABLE szp_apps ADD COLUMN no_ai INTEGER NOT NULL DEFAULT 0;
ALTER TABLE szp_apps ADD COLUMN ai_ts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE szp_apps ADD COLUMN waits_for TEXT NOT NULL DEFAULT '[]';";
/// There is `ai: false`; said by an app that leaves out its buttons for both there.
pub(super) const AI: &str = "chats.ai";

/// A number that rises with every change to what the plugin calls answer.
fn revision_schema() -> String {
    String::from("CREATE TABLE szp_rev(n INTEGER NOT NULL);INSERT INTO szp_rev VALUES(1);")
        + &counted(&["szp_apps", "szp_items", "szp_threads"])
}
fn counted(tables: &[&str]) -> String {
    let mut sql = String::new();
    for table in tables {
        for change in ["INSERT", "UPDATE", "DELETE"] {
            sql += &format!("CREATE TRIGGER {table}_{change} AFTER {change} ON {table} BEGIN {CHANGED}; END;");
        }
    }
    sql
}
const CHANGED: &str = "UPDATE szp_rev SET n=n+1";
fn revision(c: &Connection) -> Result<i64> {
    c.often("SELECT n FROM szp_rev", [], |r| r.get(0)).map_err(internal)
}

/// A linked app `a` of friend `f` that has sent something for its tab: a conversation, a message, its contacts, or its offer
/// to bring older messages, which the person may use before there is any chat.
const USABLE: &str = "f.relation=2 AND f.key_change_pending=0
 AND (EXISTS(SELECT 1 FROM szp_items WHERE app=a.app AND kind=0 AND outgoing=0)
  OR EXISTS(SELECT 1 FROM szp_threads WHERE app=a.app AND outgoing=0)
  OR EXISTS(SELECT 1 FROM szp_members WHERE app=a.app AND thread='contacts')
  OR EXISTS(SELECT 1 FROM szp_imports WHERE app=a.app))";
/// From one chat to the next, not over every message.
const CONVERSATIONS: &str = "SELECT thread FROM (SELECT thread FROM (
 WITH RECURSIVE n(thread) AS (SELECT min(thread) FROM szp_items WHERE app=?1
  UNION ALL SELECT (SELECT min(thread) FROM szp_items WHERE app=?1 AND thread>n.thread) FROM n WHERE n.thread IS NOT NULL)
 SELECT thread FROM n WHERE thread IS NOT NULL
  AND EXISTS(SELECT 1 FROM szp_items i WHERE i.app=?1 AND i.thread=n.thread AND i.kind=0 AND i.outgoing=0))
 UNION SELECT thread FROM szp_threads WHERE app=?1 AND outgoing=0) t
 WHERE NOT EXISTS(SELECT 1 FROM szp_chats h WHERE h.app=?1 AND h.thread=t.thread AND h.hidden=1)";

fn exists(c: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<bool> {
    c.often(&format!("SELECT EXISTS({sql})"), args, |r| r.get(0)).map_err(internal)
}

pub(super) fn sync(c: &Connection) -> Result<()> {
    // Once on a connection is enough: nothing takes the tables away while it is open.
    let ready = needs::read(c)?;
    if ready && !exists(c, "SELECT 1 FROM szp_pending", [])? {
        return Ok(());
    }
    let tx = c.unchecked_transaction().map_err(internal)?;
    if !ready {
        prepare(&tx)?;
    }
    take_pending(&tx)?;
    tx.commit().map_err(internal)
}

/// The tables of this version, made or brought up to date.
fn prepare(tx: &Connection) -> Result<()> {
    if !tx
        .often("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='szp_pending')", [], |r| r.get::<_, bool>(0))
        .map_err(internal)?
    {
        tx.execute_batch(SCHEMA).map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_threads'", [])? {
        tx.execute_batch(UPGRADE).map_err(internal)?;
        // What an earlier version read without knowing these fields is read again.
        let again = linked::carries(&[
            "\"from_me\":true",
            "\"history\":true",
            "\"update\":true",
            "\"group\":true",
            "\"kind\":\"thread\"",
        ]);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_rev'", [])? {
        tx.execute_batch(&revision_schema()).map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_chats'", [])? {
        let tables = ["szp_chats", "szp_members", "szp_reactions", "szp_requests", "szp_actions", "szp_media"];
        tx.execute_batch(&(CHATS.to_owned() + &counted(&tables))).map_err(internal)?;
        let again = linked::carries(more::NEWER);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_members' AND instr(sql,'username')>0", [])? {
        tx.execute_batch(PEOPLE).map_err(internal)?;
        let again = linked::carries(more::NEWEST);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_apps' AND instr(sql,'scheme')>0", [])? {
        tx.execute_batch(CARDS).map_err(internal)?;
        let again = linked::carries(more::CARDS);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_apps' AND instr(sql,'contact_code')>0", [])? {
        tx.execute_batch(CODE).map_err(internal)?;
        let again = linked::carries(more::CODE);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_members' AND instr(sql,'start INTEGER')>0", [])? {
        tx.execute_batch(contacts::START).map_err(internal)?;
        let again = linked::carries(&["\"start\":true"]);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_needs'", [])? {
        tx.execute_batch(&(needs::SCHEMA.to_owned() + &counted(&["szp_needs"]))).map_err(internal)?;
        let again = linked::carries(needs::CARRIED);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_waits'", [])? {
        tx.execute_batch(coming::SCHEMA).map_err(internal)?;
        let again = linked::carries(more::COMING);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_ends'", [])? {
        tx.execute_batch(ends::SCHEMA).map_err(internal)?;
        let again = linked::carries(ends::CARRIED);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_adds'", [])? {
        tx.execute_batch(&(adding::SCHEMA.to_owned() + &counted(&["szp_adds"]))).map_err(internal)?;
        let again = linked::carries(adding::CARRIED);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_apps' AND instr(sql,'no_ai')>0", [])? {
        tx.execute_batch(NO_AI).map_err(internal)?;
        let again = linked::carries(more::AI);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM meta WHERE key='szp.styles'", [])? {
        tx.execute("INSERT INTO meta(key,value) VALUES('szp.styles','1')", []).map_err(internal)?;
        let again = linked::carries(more::STYLES);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM meta WHERE key='szp.translated'", [])? {
        tx.execute("INSERT INTO meta(key,value) VALUES('szp.translated','1')", []).map_err(internal)?;
        let again = linked::carries(more::TRANSLATED);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_imports'", [])? {
        tx.execute_batch(&(importing::SCHEMA.to_owned() + &counted(&["szp_imports"]))).map_err(internal)?;
        let again = linked::carries(importing::CARRIED);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    // Before this, only the app's own list said whom one can write to first, not a group.
    if !exists(tx, "SELECT 1 FROM meta WHERE key='szp.group_start'", [])? {
        tx.execute("INSERT INTO meta(key,value) VALUES('szp.group_start','1')", []).map_err(internal)?;
        let again = linked::carries(&["\"start\":true"]);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    // Until when a message can be taken back there; versions before this one offer it nowhere in such a chat.
    if !exists(tx, "SELECT 1 FROM meta WHERE key='szp.recall_ms'", [])? {
        tx.execute("INSERT INTO meta(key,value) VALUES('szp.recall_ms','1')", []).map_err(internal)?;
        let again = linked::carries(more::RECALL);
        tx.execute(&format!("INSERT OR IGNORE INTO szp_pending SELECT seq FROM messages WHERE cancelled=0 AND {again}"), [])
            .map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_failed'", [])? {
        tx.execute_batch(more::FAILED).map_err(internal)?;
    }
    if !exists(tx, "SELECT 1 FROM sqlite_master WHERE name='szp_member_tag_removed'", [])? {
        tx.execute_batch(contacts::TAG_IDENTITIES).map_err(internal)?;
    }
    needs::again(tx)
}

// Each slot belongs to one fixed SQL write in this drain. Keep a singleton
// on the ordinary execute path. Reuse only from the second visit, without
// displacing statements used by the rest of the connection.
#[derive(Default)]
enum ReplayWrite<'c> {
    #[default]
    First,
    Again,
    Prepared(Statement<'c>),
}

impl<'c> ReplayWrite<'c> {
    fn execute(&mut self, c: &'c Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<usize> {
        if matches!(self, Self::First) {
            *self = Self::Again;
            return c.execute(sql, args);
        }
        if matches!(self, Self::Again) {
            *self = Self::Prepared(c.prepare(sql)?);
        }
        let Self::Prepared(stmt) = self else { unreachable!() };
        let result = stmt.execute(args);
        stmt.clear_bindings();
        result
    }
}

#[derive(Default)]
struct ReplayWrites<'c> {
    app: ReplayWrite<'c>,
    name: ReplayWrite<'c>,
    item: ReplayWrite<'c>,
}

/// What came in since is put where it belongs.
fn take_pending(tx: &Connection) -> Result<()> {
    if !exists(tx, "SELECT 1 FROM szp_pending", [])? {
        return Ok(());
    }
    {
        let mut q=tx.prepare_cached("SELECT m.seq,m.conversation_id,m.direction,m.body FROM szp_pending p JOIN messages m ON m.seq=p.seq ORDER BY p.seq").map_err(internal)?;
        let mut rows = q.query([]).map_err(internal)?;
        let mut writes = ReplayWrites::default();
        while let Some(r) = rows.next().map_err(internal)? {
            let body: String = r.get(3).map_err(internal)?;
            let Some((visible, raw)) = body.rsplit_once(MARK) else { continue };
            let Ok(mut data) = serde_json::from_str::<Value>(raw) else { continue };
            if !data.is_object() {
                continue;
            }
            if !(data["kind"] == "request" || data["kind"] == "action") || !data["text"].is_string() {
        data["text"] = json!(visible.split_once('\n').map_or("", |(_, s)| s));
    }
            let seq = r.get(0).map_err(internal)?;
            let peer: String = r.get(1).map_err(internal)?;
            let outgoing = r.get(2).map_err(internal)?;
            if more::take(tx, seq, &peer, outgoing, &data)? {
                continue;
            }
            let Ok(item) = Item::parse(&data) else { continue };
            item.insert(tx, seq, &peer, outgoing, &mut writes)?;
        }
    }
    tx.execute("DELETE FROM szp_pending", []).map_err(internal).map(drop)
}

const EVENT: i32 = 0;
const REPLY: i32 = 1;
const RESULT: i32 = 2;
const RECORD: i32 = 3;
/// The place of a message that its app removed: shown nowhere, and it keeps that message away.
const GONE: i32 = 4;

struct Item<'a> {
    source: &'a str,
    name: &'a str,
    thread: &'a str,
    event: &'a str,
    kind: i32,
    title: &'a str,
    sender: &'a str,
    body: &'a str,
    ts: i64,
    replyable: bool,
    target: &'a str,
    status: &'a str,
    mine: bool,
    group: bool,
    history: bool,
    /// A correction's version, or 0.
    rev: i64,
    /// The reply this own message is, or empty.
    reply: String,
    /// What newer apps show besides, as JSON, or empty.
    extra: String,
    /// The reply that this one sends again, or empty.
    again: String,
    notice: bool,
    /// Its app takes it out without a trace.
    removed: bool,
    /// It says what became of a picture that was still on its way.
    settles: bool,
    /// How long it stays, and its end.
    expires: Option<(i64, i64)>,
}
impl<'a> Item<'a> {
    fn parse(v: &'a Value) -> Result<Self> {
        let source = ident(v, "source")?;
        let kind = match v["kind"].as_str() {
            Some("event") => EVENT,
            Some("reply") => REPLY,
            Some("result") => RESULT,
            Some("thread") => RECORD,
            _ => return Err(invalid()),
        };
        let sent = matches!(kind, EVENT | RECORD);
        let reply_id = |v| match token(v, "reply_id") {
            Ok(id) if !id.bytes().any(|b| b.is_ascii_uppercase()) => Ok(id),
            _ => Err(invalid()),
        };
        if !sent {
            reply_id(v)?;
        }
        let title = if sent { field(v, "thread", 120)? } else { "" };
        let sender = if kind == EVENT { field(v, "sender", 120)? } else { "" };
        let name = if sent && v.get("app_name").is_some() { field(v, "app_name", 80)? } else { source };
        let time = |key| v[key].as_i64().filter(|t| *t > 0 && *t <= now() + 300_000).ok_or_else(invalid);
        let status = if kind == RESULT {
            match v["status"].as_str() {
                Some(s @ ("failed" | "submitted" | "expired" | "sent" | "gone")) => s,
                _ => return Err(invalid()),
            }
        } else {
            ""
        };
        let mine = kind == EVENT && v["from_me"] == true;
        Ok(Self {
            source,
            name,
            thread: ident(v, "thread_id").and_then(|id| if id == contacts::CONTACTS { Err(invalid()) } else { Ok(id) })?,
            event: ident(v, if sent { "event_id" } else { "reply_id" })?,
            kind,
            title,
            sender,
            body: if matches!(kind, RESULT | RECORD) { "" } else { field(v, "text", 3000)? },
            ts: time("timestamp_ms")?,
            replyable: sent && v["can_reply"] == true,
            target: if sent { "" } else { ident(v, "event_id")? },
            status,
            mine,
            group: sent && v["group"] == true,
            history: kind == EVENT && v["history"] == true,
            rev: if kind == EVENT && v["update"] == true { time("rev")? } else { 0 },
            reply: if mine && v.get("reply_id").is_some() { reply_id(v)? } else { String::new() },
            extra: more::extra(v, kind),
            again: if kind == REPLY { token(v, "again").unwrap_or_default() } else { String::new() },
            notice: kind == EVENT && v["notice"] == true,
            removed: kind == EVENT && v["recalled"] == true && v["removed"] == true,
            settles: coming::said(v),
            expires: ends::time(&v["expires"]),
        })
    }
    fn insert<'c>(
        &self,
        c: &'c Connection,
        seq: i64,
        peer: &str,
        outgoing: bool,
        writes: &mut ReplayWrites<'c>,
    ) -> Result<()> {
        let app = app_id(peer, self.source);
        // Only incoming source events can suggest a folder. The server-side
        // copy of a sent event is also indexed to authenticate reply targets.
        writes.app.execute(
            c,
            "INSERT OR IGNORE INTO szp_apps(app,peer,source,name) VALUES(?1,?2,?3,?4)",
            params![app, peer, self.source, self.name],
        )
        .map_err(internal)?;
        if matches!(self.kind, EVENT | RECORD) {
            writes.name.execute(c, "UPDATE szp_apps SET name=?1 WHERE app=?2 AND name=source", params![self.name, app])
                .map_err(internal)?;
        }
        if self.kind == RECORD {
            let shown = "SELECT extra FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0";
            let picture = |extra: String| {
                let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
                extra["picture"].as_str().unwrap_or("").to_owned()
            };
            let earlier = media::named(c, shown, &[&app, self.thread]);
            let first = !outgoing && self.extra.contains("\"recall_ms\":") && !earlier.contains("\"recall_ms\":");
            let before = picture(earlier);
            c.execute(
                "INSERT INTO szp_threads(app,thread,outgoing,seq,event,title,grp,replyable,ts,extra)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(app,thread,outgoing) DO UPDATE SET seq=excluded.seq,
                event=excluded.event,title=excluded.title,grp=excluded.grp,replyable=excluded.replyable,ts=excluded.ts,
                extra=excluded.extra WHERE excluded.ts>ts OR (excluded.ts=ts AND excluded.seq=seq)",
                params![
                    app,
                    self.thread,
                    outgoing,
                    seq,
                    self.event,
                    self.title,
                    self.group,
                    self.replyable,
                    self.ts,
                    self.extra
                ],
            )
            .map_err(internal)?;
            media::instead(c, &app, &before, &picture(media::named(c, shown, &[&app, self.thread])))?;
            if first {
                more::limited(c, &app, self.thread)?;
            }
            return Ok(());
        }
        let kept_for = self.kind == REPLY || self.kind == EVENT && !outgoing;
        if kept_for && ends::note(c, &app, self.thread, self.event, self.expires)? {
            return Ok(());
        }
        let search = format!("{}\n{}\n{}", self.title, self.sender, self.body).to_lowercase();
        if self.kind == EVENT && !outgoing && self.gone(c, &app, seq)? {
            return Ok(());
        }
        if self.kind == EVENT && self.settled(c, &app, outgoing, &search)? {
            return Ok(());
        }
        let seen = self.kind != EVENT || outgoing || self.mine || self.history || self.rev > 0 || self.notice;
        if !self.history && self.rev == 0 && matches!(self.kind, EVENT | REPLY) {
            c.execute("UPDATE szp_chats SET hidden=0 WHERE app=?1 AND thread=?2 AND hidden=1", params![app, self.thread])
                .map_err(internal)?;
        }
        if !self.again.is_empty() {
            c.execute(
                "DELETE FROM szp_items WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=?3 AND event=?4",
                params![app, self.thread, outgoing, self.again],
            )
            .map_err(internal)?;
        }
        if self.kind == EVENT && !outgoing && !self.history && self.rev == 0 {
            self.keep_below(c, &app)?;
        }
        if self.kind == RESULT && !outgoing {
            // It was handed over, and only now the app knows whether it went out. Or what it said before was wrong.
            c.execute(
                "UPDATE szp_items SET status=?4,extra=?5,ts=?6 WHERE app=?1 AND thread=?2 AND kind=2 AND outgoing=0
                AND event=?3 AND (status='submitted' OR (instr(?5,'\"turn\":')>0 AND ts<=?6))",
                params![app, self.thread, self.event, self.status, self.extra, self.ts],
            )
            .map_err(internal)?;
        }
        let ts = if self.kind == REPLY && outgoing { self.below(c, &app)? } else { self.ts };
        // The same message read again by a newer version only gains what that version knows.
        writes.item.execute(
            c,
            "INSERT INTO szp_items(seq,app,thread,event,kind,outgoing,title,sender,body,ts,replyable,target,status,
            search,seen,mine,grp,rev,twin,extra)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)
            ON CONFLICT DO UPDATE SET mine=excluded.mine,grp=excluded.grp,twin=excluded.twin,extra=excluded.extra,
            seen=max(seen,excluded.seen) WHERE seq=excluded.seq AND rev<=excluded.rev",
            params![
                seq,
                app,
                self.thread,
                self.event,
                self.kind,
                outgoing,
                self.title,
                self.sender,
                self.body,
                ts,
                self.replyable,
                self.target,
                self.status,
                search,
                seen,
                self.mine,
                self.group,
                self.rev,
                self.reply,
                self.extra
            ],
        )
        .map_err(internal)?;
        if self.kind == REPLY && outgoing {
            self.absorb(c, &app)?;
        }
        // A consumed notification action must disappear only in the room
        // it belonged to. API-backed threads can accept subsequent messages.
        if self.kind == RESULT && !outgoing && matches!(self.status, "submitted" | "expired") {
            c.execute(
                "UPDATE szp_items SET replyable=0 WHERE app=?1 AND thread=?2 AND event=?3
                AND kind=0 AND outgoing=0 AND EXISTS(SELECT 1 FROM szp_items WHERE app=?1
                AND thread=?2 AND event=?4 AND target=?3 AND kind=1 AND outgoing=1)",
                params![app, self.thread, self.target, self.event],
            )
            .map_err(internal)?;
        }
        Ok(())
    }

    /// The place a correction gives its message. One without a time of the message carries the moment it was made, as
    /// its version does: that says nothing about the place.
    fn moved(&self) -> Option<i64> {
        (self.rev - self.ts > 60_000).then_some(self.ts)
    }

    /// What was written here stands below all that is there until the app says where it belongs (`settled`).
    fn below(&self, c: &Connection, app: &str) -> Result<i64> {
        let newest = "SELECT coalesce(max(ts),0) FROM szp_items WHERE app=?1 AND thread=?2 AND kind=outgoing";
        let newest: i64 = c.often(newest, params![app, self.thread], |r| r.get(0)).map_err(internal)?;
        // Not one of long ago that another device tells of.
        Ok(if now() - self.ts < 60_000 { self.ts.max(newest + 1) } else { self.ts })
    }

    /// Something new came: what the app has not answered yet goes on standing below it.
    fn keep_below(&self, c: &Connection, app: &str) -> Result<()> {
        c.execute(
            "UPDATE szp_items SET ts=?3+1 WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1 AND ts<=?3 AND twin=''
            AND (SELECT sent_at FROM messages m WHERE m.seq=szp_items.seq)>?4 AND NOT EXISTS(SELECT 1 FROM szp_items r
            WHERE r.app=?1 AND r.thread=?2 AND r.kind=2 AND r.outgoing=0 AND r.event=szp_items.event)",
            params![app, self.thread, self.ts, (now() - chats::PATIENCE) as f64 / 1000.0],
        )
        .map_err(internal)?;
        Ok(())
    }

    /// The app removed this message, now or before. Its row stays without words: the message and corrections of it can
    /// still come, from the app or another of the person's devices, and must not bring it back.
    fn gone(&self, c: &Connection, app: &str, seq: i64) -> Result<bool> {
        let place = "WHERE app=?1 AND thread=?2 AND outgoing=0 AND event=?3";
        let args = params![app, self.thread, self.event];
        if exists(c, &format!("SELECT 1 FROM szp_items {place} AND kind={GONE}"), args)? {
            if self.rev == 0 {
                let found = format!("UPDATE szp_items SET seq=?4 {place} AND kind={GONE}");
                c.execute(&found, params![app, self.thread, self.event, seq]).map_err(internal)?;
            }
            return Ok(true);
        }
        if !self.removed || self.rev == 0 {
            return Ok(false);
        }
        c.execute("DELETE FROM szp_reactions WHERE app=?1 AND thread=?2 AND event=?3", args).map_err(internal)?;
        let emptied = format!(
            "UPDATE szp_items SET kind={GONE},title='',sender='',body='',search='',extra='',twin='',replyable=0,seen=1,rev=?4
            {place} AND kind={EVENT}"
        );
        if c.execute(&emptied, params![app, self.thread, self.event, self.rev]).map_err(internal)? == 0 {
            c.execute(
                &format!(
                    "INSERT INTO szp_items(seq,app,thread,event,kind,outgoing,title,sender,body,ts,replyable,target,
                    status,search,seen,rev) VALUES(?1,?2,?3,?4,{GONE},0,'','','',?5,0,'','','',1,?6)"
                ),
                params![seq, app, self.thread, self.event, self.ts, self.rev],
            )
            .map_err(internal)?;
        }
        Ok(true)
    }

    /// An event about a message already here: a correction, or the person's own reply seen in the other app.
    fn settled(&self, c: &Connection, app: &str, outgoing: bool, search: &str) -> Result<bool> {
        if !outgoing {
            if !self.reply.is_empty() {
                // It stands where the app has it: the app's time replaces the one it was written at.
                let named = c.execute(
                    "UPDATE szp_items SET ts=coalesce((SELECT ts FROM szp_items WHERE app=?2 AND thread=?3 AND kind=0
                    AND outgoing=0 AND event=?1),?5),twin=?1
                    WHERE app=?2 AND thread=?3 AND kind=1 AND outgoing=1 AND event=?4 AND twin<>?1",
                    params![self.event, app, self.thread, self.reply, self.ts],
                );
                if named.map_err(internal)? > 0 {
                    self.keep_below(c, app)?;
                }
            }
            let reply = "FROM szp_items WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1 AND twin=?3";
            if exists(c, &format!("SELECT 1 {reply}"), params![app, self.thread, self.event])? {
                // The reply is the one message kept.
                c.execute(
                    "DELETE FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 AND event=?3",
                    params![app, self.thread, self.event],
                )
                .map_err(internal)?;
                let (before, body, rev): (String, String, i64) = c
                    .often(&format!("SELECT extra,body,rev {reply}"), params![app, self.thread, self.event], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })
                    .map_err(internal)?;
                if self.rev == 0 {
                    if let Some(extra) = media::with_copy(&before, &self.extra, false) {
                        let set = "UPDATE szp_items SET extra=?4 WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1 AND twin=?3";
                        c.execute(set, params![app, self.thread, self.event, extra]).map_err(internal)?;
                    }
                    return Ok(true);
                }
                let extra = media::keep_sent(&self.extra, &before, body == self.body, rev == 0);
                let extra = extra.as_ref().unwrap_or(&self.extra);
                c.execute(
                    "UPDATE szp_items SET body=?4,search=?5,rev=?6,extra=?7,ts=coalesce(?8,ts)
                    WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1 AND twin=?3 AND rev<=?6",
                    params![app, self.thread, self.event, self.body, search, self.rev, extra, self.moved()],
                )
                .map_err(internal)?;
                return Ok(true);
            }
        }
        if self.rev == 0 {
            return Ok(false);
        }
        // Taken back before it was read: nothing is left to read.
        let gone = serde_json::from_str::<Value>(&self.extra).is_ok_and(|extra| extra["recalled"] == true);
        let mut extra = self.extra.clone();
        let before: Option<(String, String)> = c
            .often(
                "SELECT extra,body FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=?3 AND event=?4",
                params![app, self.thread, outgoing, self.event],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?;
        if let Some((before, body)) = before {
            if !self.settles {
                extra = coming::kept(&extra, &before).unwrap_or(extra);
            }
            if body == self.body {
                extra = more::still_translated(&extra, &before).unwrap_or(extra);
            }
        }
        let changed = c
            .execute(
                "UPDATE szp_items SET title=?5,sender=?6,body=?7,search=?8,rev=?9,extra=?10,seen=max(seen,?11),
                ts=coalesce(?12,ts) WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=?3 AND event=?4 AND rev<=?9",
                params![
                    app,
                    self.thread,
                    outgoing,
                    self.event,
                    self.title,
                    self.sender,
                    self.body,
                    search,
                    self.rev,
                    extra,
                    gone,
                    self.moved()
                ],
            )
            .map_err(internal)?;
        Ok(changed > 0
            || exists(
                c,
                "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=?3 AND event=?4",
                params![app, self.thread, outgoing, self.event],
            )?)
    }

    /// A reply whose own message from the other app came first: one message stays, the reply.
    fn absorb(&self, c: &Connection, app: &str) -> Result<()> {
        let args = params![app, self.thread, self.event];
        let own = "FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 AND mine=1 AND twin=?3";
        let found: Option<(String, String, String, i64, String, i64)> = c
            .often(&format!("SELECT event,body,search,rev,extra,ts {own}"), args, |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .optional()
            .map_err(internal)?;
        let Some((event, body, search, rev, copied, ts)) = found else { return Ok(()) };
        c.execute(&format!("DELETE {own}"), args).map_err(internal)?;
        let extra = media::with_copy(&self.extra, &copied, rev > 0);
        c.execute(
            "UPDATE szp_items SET twin=?4,body=CASE WHEN ?7>0 THEN ?5 ELSE body END,
            search=CASE WHEN ?7>0 THEN ?6 ELSE search END,rev=?7,extra=coalesce(?8,extra),ts=?9
            WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1 AND event=?3",
            params![app, self.thread, self.event, event, body, search, rev, extra, ts],
        )
        .map_err(internal)?;
        Ok(())
    }
}

fn app_id(peer: &str, source: &str) -> String {
    hex(&Sha256::digest(format!("szp2\0{peer}\0{source}").as_bytes()))
}

fn apps(state: &State, strings: &Strings) -> Answer {
    let mut q = state.store.connection()
        .prepare_cached(&format!(
            "SELECT a.app,a.peer,a.source,a.name,a.linked,
        (SELECT count(*) FROM (SELECT thread FROM szp_items WHERE app=a.app AND kind=0 AND outgoing=0
          UNION SELECT thread FROM szp_threads WHERE app=a.app AND outgoing=0)),
        a.icon,a.icon_ts,a.contact_code,a.no_ai
        FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer WHERE {USABLE}
        ORDER BY a.linked DESC,a.name,a.app"
        ))
        .map_err(internal)?;
    let mut rows = q.query([]).map_err(internal)?;
    let heard = chats::heard_unread(state)?;
    let mut apps = vec![];
    while let Some(r) = rows.next().map_err(internal)? {
        let app: String = r.get(0).map_err(internal)?;
        let unread = heard.get(&app).copied().unwrap_or(0);
        let own = super::folders::carry::app_picture(state.store.connection(), &app);
        let own_icon = own.is_some();
        let icon = own.or(chats::icon(state, &app, r.get(6).map_err(internal)?, r.get(7).map_err(internal)?));
        let mut row =
            json!({"icon":icon,"own_icon":own_icon,"app_id":app,"peer_id":r.get::<_,String>(1).map_err(internal)?,
         "source":r.get::<_,String>(2).map_err(internal)?,"name":r.get::<_,String>(3).map_err(internal)?,
         "linked":r.get::<_,bool>(4).map_err(internal)?,"unread":unread,
         "thread_count":r.get::<_,i64>(5).map_err(internal)?});
        let code: String = r.get(8).map_err(internal)?;
        if !code.is_empty() {
            row["contact_code"] = json!(code);
        }
        if r.get(9).map_err(internal)? {
            row["ai"] = json!(false);
        }
        adding::describe(state.store.connection(), strings, &mut row);
        apps.push(row);
    }
    Ok(json!({"apps":apps}))
}

/// What a conversation is called and what a reply to it targets.
struct Head {
    title: String,
    event: String,
    replyable: bool,
    group: bool,
}

/// The reads behind one conversation's row, prepared once for a whole list.
struct Threads<'c> {
    record: CachedStatement<'c>,
    event: CachedStatement<'c>,
    newest: CachedStatement<'c>,
    unread: CachedStatement<'c>,
}
impl<'c> Threads<'c> {
    fn new(c: &'c Connection) -> Result<Self> {
        let prepare = |sql| c.prepare_cached(sql).map_err(internal);
        Ok(Self {
            record: prepare(
                "SELECT title,event,replyable,grp FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0",
            )?,
            event: prepare(
                "SELECT title,event,replyable,grp FROM szp_items WHERE app=?1 AND thread=?2
                AND kind=0 AND outgoing=0 AND status<>'said' ORDER BY ts DESC,seq DESC LIMIT 1",
            )?,
            newest: prepare(
                "SELECT sender,body,ts,event,outgoing OR mine,seq FROM szp_items WHERE app=?1 AND thread=?2
                AND kind=outgoing AND (?3='' OR instr(search,?3)>0) ORDER BY ts DESC,seq DESC LIMIT 1",
            )?,
            unread: prepare("SELECT count(*) FROM szp_items WHERE app=?1 AND thread=?2 AND seen=0")?,
        })
    }
    fn head(&mut self, app: &str, thread: &str) -> Result<Option<Head>> {
        let read = |r: &rusqlite::Row| {
            Ok(Head { title: r.get(0)?, event: r.get(1)?, replyable: r.get(2)?, group: r.get(3)? })
        };
        let record = self.record.query_row([app, thread], read).optional().map_err(internal)?;
        let event = self.event.query_row([app, thread], read).optional().map_err(internal)?;
        Ok(match (record, event) {
            (Some(record), Some(event)) => Some(Head { event: event.event, ..record }),
            (record, event) => record.or(event),
        })
    }
    /// A conversation's row with the place it sorts at, if it exists and matches.
    fn row(&mut self, app: &str, thread: &str, term: &str) -> Result<Option<((i64, i64), Value)>> {
        let Some(head) = self.head(app, thread)? else { return Ok(None) };
        let mut find = |term: &str| {
            self.newest
                .query_row([app, thread, term], |r| {
                    let text: String = r.get(1)?;
                    Ok((
                        (r.get::<_, i64>(2)?, r.get::<_, i64>(5)?),
                        r.get::<_, String>(3)?,
                        json!({"sender":r.get::<_,String>(0)?,"text":text.chars().take(320).collect::<String>(),
                            "timestamp_ms":r.get::<_,i64>(2)?,"outgoing":r.get::<_,bool>(4)?}),
                    ))
                })
                .optional()
                .map_err(internal)
        };
        let mut found = find(term)?;
        let mut hit = !term.is_empty() && found.is_some();
        if found.is_none() && !term.is_empty() {
            // A conversation is also found by a title that no message carries.
            if !head.title.to_lowercase().contains(term) {
                return Ok(None);
            }
            hit = false;
            found = find("")?;
        }
        let (at, event, mut row) = found.unwrap_or_else(|| {
            ((0, 0), String::new(), json!({"sender":"","text":"","timestamp_ms":0,"outgoing":false}))
        });
        row["ref"] = json!(format!("app:{app}:{thread}"));
        row["thread_id"] = json!(thread);
        row["title"] = json!(head.title);
        row["event_id"] = json!(head.event);
        row["can_reply"] = json!(head.replyable);
        row["group"] = json!(head.group);
        row["match_id"] = json!(if hit { event } else { String::new() });
        row["unread"] = json!(self.unread.query_row([app, thread], |r| r.get::<_, i64>(0)).map_err(internal)?);
        Ok(Some((at, row)))
    }
}

fn threads(c: &Connection, app: &str, req: &Value) -> Answer {
    let term = query(req)?;
    let offset = req["offset"].as_i64().unwrap_or(0).max(0) as usize;
    let mut q = c.prepare_cached(CONVERSATIONS).map_err(internal)?;
    let names: Vec<String> =
        q.query_map([app], |r| r.get(0)).map_err(internal)?.collect::<rusqlite::Result<_>>().map_err(internal)?;
    let mut read = Threads::new(c)?;
    let mut rows = vec![];
    for name in &names {
        rows.extend(read.row(app, name, &term)?);
    }
    // Newest first, then those without messages by title.
    rows.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x["title"].as_str().cmp(&y["title"].as_str())));
    let more = rows.len() > offset.saturating_add(100);
    let threads: Vec<Value> = rows.into_iter().skip(offset).take(100).map(|(_, row)| row).collect();
    Ok(json!({"threads":threads,"more":more}))
}

pub(super) const REF: &str = "app:";

/// The app and conversation a folder entry names, if that app is linked.
fn linked_ref<'r>(find: &mut Statement, id: &'r str) -> Result<Option<(&'r str, &'r str, String, String)>> {
    let Some((app, thread)) = id.strip_prefix(REF).and_then(|rest| rest.split_once(':')) else { return Ok(None) };
    let row = find.query_row([app], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(internal)?;
    Ok(row.map(|(source, name)| (app, thread, source, name)))
}
fn linked_app(c: &Connection) -> Result<CachedStatement<'_>> {
    c.prepare_cached(&format!(
        "SELECT a.source,a.name FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer
        WHERE a.app=?1 AND a.linked=1 AND {USABLE}"
    ))
    .map_err(internal)
}

/// Whether an app is linked and its chats are shown.
pub(super) fn usable(c: &Connection, app: &str) -> bool {
    linked_app(c).and_then(|mut find| find.exists([app]).map_err(internal)).unwrap_or(false)
}

/// Those of `ids` that name a conversation of a linked app. The caller has synced.
pub(super) fn shown_refs<'r>(
    c: &Connection,
    ids: impl IntoIterator<Item = &'r String>,
) -> Result<std::collections::HashSet<&'r str>> {
    let mut find = linked_app(c)?;
    let mut read = Threads::new(c)?;
    let mut shown = std::collections::HashSet::new();
    for id in ids {
        if let Some((app, thread, ..)) = linked_ref(&mut find, id)? {
            if read.head(app, thread)?.is_some() {
                shown.insert(id.as_str());
            }
        }
    }
    Ok(shown)
}

fn rows(c: &Connection, req: &Value) -> Answer {
    let refs = req["refs"].as_array().filter(|refs| refs.len() <= 2000).ok_or_else(invalid)?;
    let mut find = linked_app(c)?;
    let mut read = Threads::new(c)?;
    let mut rows = vec![];
    for id in refs {
        let id = id.as_str().ok_or_else(invalid)?;
        let Some((app, thread, source, name)) = linked_ref(&mut find, id)? else { continue };
        let Some((_, mut row)) = read.row(app, thread, "")? else { continue };
        row["app_id"] = json!(app);
        row["source"] = json!(source);
        row["app_name"] = json!(name);
        rows.push(row);
    }
    Ok(json!({"rows":rows}))
}

fn history(c: &Connection, app: &str, thread: &str, req: &Value, head: &Head) -> Answer {
    let term = query(req)?;
    let before = req["before"].as_i64().unwrap_or(0);
    // Messages are placed by their time. `before` names one by its seq.
    let place: Option<i64> = c
        .often("SELECT ts FROM szp_items WHERE seq=?1 AND app=?2 AND thread=?3", params![before, app, thread], |r| {
            r.get(0)
        })
        .optional()
        .map_err(internal)?;
    let mut q = c
        .prepare_cached(
            "SELECT i.seq,i.event,i.sender,i.body,i.ts,i.outgoing OR i.mine,
       CASE WHEN i.mine THEN '' WHEN i.outgoing=0 THEN 'received' WHEN i.twin<>'' THEN 'sent' ELSE COALESCE(
       (SELECT status FROM szp_items WHERE app=i.app AND thread=i.thread AND event=i.event AND target=i.target
       AND kind=2 AND outgoing=0),'queued') END
       FROM szp_items i WHERE app=?1 AND thread=?2 AND kind=outgoing
       AND (?3=0 OR CASE WHEN ?5 IS NULL THEN seq<?3 ELSE (ts,seq)<(?5,?3) END)
       AND (?4='' OR instr(search,?4)>0) ORDER BY ts DESC,seq DESC LIMIT 51",
        )
        .map_err(internal)?;
    let mut rows = q.query(params![app, thread, before, term, place]).map_err(internal)?;
    let mut messages = vec![];
    while let Some(r) = rows.next().map_err(internal)? {
        messages.push(
            json!({"seq":r.get::<_,i64>(0).map_err(internal)?,"event_id":r.get::<_,String>(1).map_err(internal)?,
         "sender":r.get::<_,String>(2).map_err(internal)?,"text":r.get::<_,String>(3).map_err(internal)?,
         "timestamp_ms":r.get::<_,i64>(4).map_err(internal)?,"outgoing":r.get::<_,bool>(5).map_err(internal)?,
         "status":r.get::<_,String>(6).map_err(internal)?}),
        );
    }
    let more = messages.len() > 50;
    messages.truncate(50);
    messages.reverse();
    Ok(json!({"messages":messages,"more":more,"title":head.title,"event_id":head.event,"can_reply":head.replyable,
        "group":head.group}))
}

// Only the dedicated source profile can consume replies to its own emitted
// events, and only from its explicitly configured peer.
fn requests(state: &mut State, req: &Value) -> Answer {
    const REPLIES_PER_POLL: i64 = 256;
    let c = state.store.connection();
    let peer = field(req, "peer_id", 256)?;
    apart::gives(c, peer);
    let source = ident(req, "source")?;
    let app = app_id(peer, source);
    let after = state.connects.reply_scans.get(&app).copied().unwrap_or(0);
    let mut q = c
        .prepare_cached(
            "SELECT i.thread,i.target,i.event,i.body,i.ts,i.extra,i.seq FROM szp_items i
       JOIN szp_apps a ON a.app=i.app JOIN friends f ON f.conversation_id=a.peer
       LEFT JOIN szp_items e ON e.app=i.app AND e.thread=i.thread AND e.event=i.target AND e.kind=0 AND e.outgoing=1
       LEFT JOIN szp_threads t ON t.app=i.app AND t.thread=i.thread AND t.outgoing=1
       WHERE a.peer=?1 AND a.source=?2 AND f.relation=2 AND f.key_change_pending=0
       AND (e.seq IS NOT NULL OR t.event=i.target) AND COALESCE(t.replyable,e.replyable)=1
       AND i.kind=1 AND i.outgoing=0 AND NOT EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app
       AND r.thread=i.thread AND r.event=i.event AND r.target=i.target AND r.kind=2 AND r.outgoing=1)
       AND i.seq>?3 ORDER BY i.seq LIMIT ?4",
        )
        .map_err(internal)?;
    let mut rows = q.query(params![peer, source, after, REPLIES_PER_POLL]).map_err(internal)?;
    let mut items = vec![];
    let mut visited = 0;
    let mut last = after;
    while let Some(r) = rows.next().map_err(internal)? {
        visited += 1;
        last = r.get::<_, i64>(6).map_err(internal)?;
        let extra: String = r.get(5).map_err(internal)?;
        let mut one = json!({"source":source,"thread_id":r.get::<_,String>(0).map_err(internal)?,"event_id":r.get::<_,String>(1).map_err(internal)?,
            "reply_id":r.get::<_,String>(2).map_err(internal)?,"text":r.get::<_,String>(3).map_err(internal)?,
            "timestamp_ms":r.get::<_,i64>(4).map_err(internal)?});
        if !extra.is_empty() {
            let extra: Value = serde_json::from_str(&extra).map_err(internal)?;
            if extra["quote"].is_object() {
                one["quote"] = json!({"event_id":extra["quote"]["event_id"]});
            }
            for key in ["mentions", "expires"] {
                if !extra[key].is_null() {
                    one[key] = extra[key].clone();
                }
            }
            // Only for a bridge that asks: an earlier one refuses a reply with a word it doesn't know.
            if req["repeats"] == true && extra["again"].is_string() {
                one["repeats"] = extra["again"].clone();
            }
            if extra["media"].is_object() {
                // Only once the file is whole.
                let file = state.store.transfer(extra["media"]["id"].as_str().unwrap_or("")).ok().flatten();
                let Some(path) = file.and_then(|t| t.received_path).filter(|p| p.is_file()) else { continue };
                one["media"] = extra["media"].clone();
                one["media"]["path"] = json!(path.to_string_lossy());
                if extra["media"]["caption"] == false {
                    one["text"] = json!("");
                }
            }
        }
        items.push((last, one));
    }
    // A recorded path can disappear after receipt. Continue past a full page with missing files,
    // then return to the oldest replies so newly available files can be picked up.
    let next = (visited == REPLIES_PER_POLL && items.len() < visited as usize).then_some(last);
    let mut q = c
        .prepare_cached(
            "SELECT x.thread,x.event,x.reply,x.action,x.data,x.ts,x.seq FROM szp_actions x
            JOIN szp_apps a ON a.app=x.app JOIN friends f ON f.conversation_id=a.peer
            WHERE a.peer=?1 AND a.source=?2 AND f.relation=2 AND f.key_change_pending=0
            AND x.outgoing=0 AND x.result='' ORDER BY x.seq LIMIT 256",
        )
        .map_err(internal)?;
    let mut rows = q.query(params![peer, source]).map_err(internal)?;
    while let Some(r) = rows.next().map_err(internal)? {
        let mut one: Value =
            serde_json::from_str(&r.get::<_, String>(4).map_err(internal)?).unwrap_or_else(|_| json!({}));
        if one["text"].is_null() {
            one["text"] = json!("");
        }
        one["source"] = json!(source);
        one["thread_id"] = json!(r.get::<_, String>(0).map_err(internal)?);
        one["event_id"] = json!(r.get::<_, String>(1).map_err(internal)?);
        one["reply_id"] = json!(r.get::<_, String>(2).map_err(internal)?);
        one["action"] = json!(r.get::<_, String>(3).map_err(internal)?);
        one["timestamp_ms"] = json!(r.get::<_, i64>(5).map_err(internal)?);
        if one["target_reply_id"].is_string() {
            one["event_id"] = json!("");
        }
        items.push((r.get::<_, i64>(6).map_err(internal)?, one));
    }
    items.sort_by_key(|(seq, _)| *seq);
    let (level, can, waits_for): (i64, String, String) = c
        .often("SELECT level,can,waits_for FROM szp_apps WHERE app=?1", [&app], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(internal)?
        .unwrap_or((1, String::new(), String::new()));
    let all = level > 1 && apart::all_may(c, peer);
    let waits_for: Value = serde_json::from_str(&waits_for).ok().filter(|_| !all).unwrap_or_else(|| json!([]));
    // What one of the person's devices can is enough: each message goes only to those that may have it.
    let mut can: Vec<String> = serde_json::from_str(&can).unwrap_or_default();
    can.retain(|one| one != "ai" && !ends::CAN.contains(&one.as_str()));
    let some = |rule| apart::some_may(c, peer, rule);
    if level > 1 && some(apart::Rule { ends: true, no_ai: false }) {
        can.extend(ends::CAN.map(str::to_owned));
    }
    if level > 1 && some(apart::Rule { ends: false, no_ai: true }) {
        can.push("ai".into());
    }
    if let Some(next) = next {
        state.connects.reply_scans.insert(app, next);
    } else {
        state.connects.reply_scans.remove(&app);
    }
    Ok(json!({"level":level,"can":can,"all":all,"waits_for":waits_for,"typing":notes::writing(state, peer, source),"find":adding::searches(state, peer, source),"import":importing::asked(state, peer, source),"replies":items.into_iter().map(|(_, one)| one).collect::<Vec<_>>()}))
}

/// Up to 64 messages of a source in one step.
fn send_all(state: &mut State, req: &Value) -> Answer {
    let peer = field(req, "peer_id", 256)?.to_owned();
    let items = req["items"].as_array().filter(|all| all.len() <= 64).ok_or_else(invalid)?;
    let mut all = vec![];
    for item in items {
        let text = item["text"].as_str().filter(|t| !t.is_empty() && t.len() <= 32768).ok_or_else(invalid)?;
        let press = item["client_token"].as_str().filter(|t| (16..=64).contains(&t.len())).ok_or_else(invalid)?;
        all.push((text.to_owned(), press.to_owned(), item["forget"] == true));
    }
    let accepted = all.len();
    let _ = state.store.begin_batch();
    let mut outcome = Ok(());
    for (text, press, forget) in all {
        if state.store.outbox_entries_with_client_token(&press).unwrap_or_default().is_empty() {
            outcome = state.queue_text(&peer, text, press).and_then(|sent| ends::forget(state, forget, &sent));
            if outcome.is_err() {
                break;
            }
        }
    }
    state.end_store_batch();
    outcome?;
    state.after_send(&peer);
    Ok(json!({"accepted":accepted}))
}

// Clear the dedicated carrier badge only after its last unread
// room. An ordinary chat on that peer must keep its own badge.
fn settle_carrier(state: &mut State, peer: &str) -> Result<()> {
    let c = state.store.connection();
    let quiet = linked::quiet_sql();
    if c.execute(
        &format!("UPDATE friends SET unread_count=0 WHERE conversation_id=?1 AND unread_count>0
        AND NOT EXISTS(SELECT 1 FROM szp_items i JOIN szp_apps a ON i.app=a.app
          WHERE a.peer=?1 AND i.seen=0)
        AND NOT EXISTS(SELECT 1 FROM (SELECT m.seq FROM messages m WHERE m.conversation_id=?1
          AND m.direction=0 AND m.body IS NOT NULL AND m.cancelled=0 AND NOT {quiet} ORDER BY seq DESC
          LIMIT (SELECT unread_count FROM friends WHERE conversation_id=?1)) AS recent
          LEFT JOIN szp_items i ON i.seq=recent.seq WHERE i.seq IS NULL)"),
        [peer],
    )
    .map_err(internal)?
        > 0
    {
        state.notify_read(peer);
        state.changed();
    }
    Ok(())
}

pub(super) fn handle(state: &mut State, kind: &str, req: &Value, strings: &Strings) -> Answer {
    if kind == "plugin_connect" {
        return connect::start(state, req, strings);
    }
    let c = state.store.connection();
    sync(c)?;
    if kind == "plugin_source" {
        return address::own(state, req);
    }
    if kind == "plugin_connections" {
        return connect::list(state);
    }
    if kind == "plugin_apps" {
        return apps(state, strings);
    }
    if kind == "plugin_rows" {
        return rows(c, req);
    }
    if kind == "plugin_requests" {
        return requests(state, req);
    }
    if kind == "plugin_send" {
        return send_all(state, req);
    }
    if kind == "plugin_note" {
        return notes::say(state, req);
    }
    if kind.starts_with("plugin_media_") {
        return media::source_call(state, kind, req);
    }
    let app = ident(req, "app_id")?;
    let (peer, source, linked): (String, String, bool) = c
        .often(
            &format!(
                "SELECT a.peer,a.source,a.linked FROM szp_apps a
       JOIN friends f ON a.peer=f.conversation_id WHERE a.app=?1 AND {USABLE}"
            ),
            [app],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(internal)?
        .ok_or_else(conflict)?;
    if kind == "plugin_link" {
        let enable = req["linked"].as_bool().ok_or_else(invalid)?;
        c.execute("UPDATE szp_apps SET linked=?1 WHERE app=?2", params![enable, app]).map_err(internal)?;
        if enable && !linked {
            connect::read_before(c, &peer)?;
        }
        state.assistant_tickets = Default::default();
        return apps(state, strings);
    }
    if !linked {
        return Err(IntentError::new("not_allowed"));
    }
    if kind == "plugin_threads" {
        return threads(c, app, req);
    }
    if kind == "plugin_contacts" {
        return contacts::list(state, app, req, strings);
    }
    let thread = ident(req, "thread_id")?;
    let head = Threads::new(c)?.head(app, thread)?.ok_or_else(conflict)?;
    match kind {
        "plugin_history" => history(c, app, thread, req, &head),
        "plugin_read" => {
            let seq = req["seq"].as_i64().ok_or_else(invalid)?;
            c.execute(
                "UPDATE szp_items SET seen=1 WHERE app=?1 AND thread=?2 AND seq<=?3 AND seen=0",
                params![app, thread, seq],
            )
            .map_err(internal)?;
            settle_carrier(state, &peer)?;
            Ok(json!({}))
        }
        "plugin_reply" => {
            let id = token(req, "client_token")?.to_ascii_lowercase();
            let text = field(req, "text", 3000)?;
            let prior: Option<(String, String, String)> = c
                .often(
                    "SELECT app,thread,body FROM szp_items WHERE kind=1 AND outgoing=1 AND event=?1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(internal)?;
            if let Some((a, t, b)) = prior {
                if a != app || t != thread || b != text {
                    return Err(conflict());
                }
            } else {
                // The person writes to the conversation. A message that came in meanwhile (the client's `event_id` is
                // then an older one) must not stop them.
                if !head.replyable || head.event.is_empty() {
                    return Err(conflict());
                }
                let target = &head.event;
                let meta = json!({"kind":"reply","source":source,"thread_id":thread,"event_id":target,"reply_id":id,"timestamp_ms":now()});
                let wire = format!("Reply · {}\n{text}{MARK}{meta}", head.title);
                if wire.len() > 32768 {
                    return Err(invalid());
                }
                state.send_text(&peer, wire, format!("szp2.{id}"))?;
            }
            Ok(json!({"status":"queued"}))
        }
        _ => Err(invalid()),
    }
}
