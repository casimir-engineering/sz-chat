//! A linked app is identified by both the authenticated Friends peer and
//! source. Local labels are never used as routing keys. The projection is
//! derived from the direct history and follows deletion of those messages.
use super::{hex, intents::Answer, State};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use szfriends_core::{intents::IntentError, store::unix_now};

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
    data["text"] = json!(visible.split_once('\n').map_or("", |(_, s)| s));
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

pub(super) fn sync(c: &Connection) -> Result<()> {
    let tx = c.unchecked_transaction().map_err(internal)?;
    if !tx
        .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='szp_pending')", [], |r| r.get::<_, bool>(0))
        .map_err(internal)?
    {
        tx.execute_batch(SCHEMA).map_err(internal)?;
    }
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM szp_pending)", [], |r| r.get::<_, bool>(0)).map_err(internal)? {
        return tx.commit().map_err(internal);
    }
    {
        let mut q=tx.prepare("SELECT m.seq,m.conversation_id,m.direction,m.body FROM szp_pending p JOIN messages m ON m.seq=p.seq ORDER BY p.seq").map_err(internal)?;
        let mut rows = q.query([]).map_err(internal)?;
        while let Some(r) = rows.next().map_err(internal)? {
            let body: String = r.get(3).map_err(internal)?;
            let Some((visible, raw)) = body.rsplit_once(MARK) else { continue };
            let Ok(mut data) = serde_json::from_str::<Value>(raw) else { continue };
            if !data.is_object() {
                continue;
            }
            data["text"] = json!(visible.split_once('\n').map_or("", |(_, s)| s));
            let Ok(item) = Item::parse(&data) else { continue };
            item.insert(
                &tx,
                r.get(0).map_err(internal)?,
                &r.get::<_, String>(1).map_err(internal)?,
                r.get(2).map_err(internal)?,
            )?;
        }
    }
    tx.execute("DELETE FROM szp_pending", []).map_err(internal)?;
    tx.commit().map_err(internal)
}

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
}
impl<'a> Item<'a> {
    fn parse(v: &'a Value) -> Result<Self> {
        let source = ident(v, "source")?;
        let kind = match v["kind"].as_str() {
            Some("event") => 0,
            Some("reply") => 1,
            Some("result") => 2,
            _ => return Err(invalid()),
        };
        if kind != 0 {
            let reply = token(v, "reply_id")?;
            if reply.bytes().any(|b| b.is_ascii_uppercase()) {
                return Err(invalid());
            }
        }
        let title = if kind == 0 { field(v, "thread", 120)? } else { "" };
        let sender = if kind == 0 { field(v, "sender", 120)? } else { "" };
        let name = if kind == 0 && v.get("app_name").is_some() { field(v, "app_name", 80)? } else { source };
        let ts = v["timestamp_ms"].as_i64().filter(|t| *t > 0 && *t <= now() + 300_000).ok_or_else(invalid)?;
        let status = if kind == 2 {
            match v["status"].as_str() {
                Some(s @ ("failed" | "submitted" | "expired" | "sent")) => s,
                _ => return Err(invalid()),
            }
        } else {
            ""
        };
        Ok(Self {
            source,
            name,
            thread: ident(v, "thread_id")?,
            event: ident(v, if kind == 0 { "event_id" } else { "reply_id" })?,
            kind,
            title,
            sender,
            body: if kind == 2 { "" } else { field(v, "text", 3000)? },
            ts,
            replyable: kind == 0 && v["can_reply"] == true,
            target: if kind == 0 { "" } else { ident(v, "event_id")? },
            status,
        })
    }
    fn insert(&self, c: &Connection, seq: i64, peer: &str, outgoing: bool) -> Result<()> {
        let app = hex(&Sha256::digest(format!("szp2\0{peer}\0{}", self.source).as_bytes()));
        // Only incoming source events can suggest a folder. The server-side
        // copy of a sent event is also indexed to authenticate reply targets.
        c.execute(
            "INSERT OR IGNORE INTO szp_apps(app,peer,source,name) VALUES(?1,?2,?3,?4)",
            params![app, peer, self.source, self.name],
        )
        .map_err(internal)?;
        if self.kind == 0 {
            c.execute("UPDATE szp_apps SET name=?1 WHERE app=?2 AND name=source", params![self.name, app])
                .map_err(internal)?;
        }
        let search = format!("{}\n{}\n{}", self.title, self.sender, self.body).to_lowercase();
        c.execute("INSERT OR IGNORE INTO szp_items(seq,app,thread,event,kind,outgoing,title,sender,body,ts,replyable,target,status,search,seen)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            params![seq,app,self.thread,self.event,self.kind,outgoing,self.title,self.sender,self.body,self.ts,
            self.replyable,self.target,self.status,search,self.kind!=0||outgoing]).map_err(internal)?;
        // A consumed notification action must disappear only in the room
        // it belonged to. API-backed threads can accept subsequent messages.
        if self.kind == 2 && !outgoing && matches!(self.status, "submitted" | "expired") {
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
}

fn apps(c: &Connection) -> Answer {
    let mut q = c
        .prepare(
            "SELECT a.app,a.peer,a.source,a.name,a.linked,
        (SELECT count(*) FROM szp_items WHERE app=a.app AND seen=0),
        (SELECT count(DISTINCT thread) FROM szp_items WHERE app=a.app AND kind=0 AND outgoing=0)
        FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer WHERE f.relation=2 AND f.key_change_pending=0
        AND EXISTS(SELECT 1 FROM szp_items WHERE app=a.app AND kind=0 AND outgoing=0)
        ORDER BY a.linked DESC,a.name,a.app",
        )
        .map_err(internal)?;
    let mut rows = q.query([]).map_err(internal)?;
    let mut apps = vec![];
    while let Some(r) = rows.next().map_err(internal)? {
        apps.push(
            json!({"app_id":r.get::<_,String>(0).map_err(internal)?,"peer_id":r.get::<_,String>(1).map_err(internal)?,
         "source":r.get::<_,String>(2).map_err(internal)?,"name":r.get::<_,String>(3).map_err(internal)?,
         "linked":r.get::<_,bool>(4).map_err(internal)?,"unread":r.get::<_,i64>(5).map_err(internal)?,
         "thread_count":r.get::<_,i64>(6).map_err(internal)?}),
        );
    }
    Ok(json!({"apps":apps}))
}

fn threads(c: &Connection, app: &str, req: &Value) -> Answer {
    let term = query(req)?;
    let offset = req["offset"].as_i64().unwrap_or(0).max(0);
    let mut q = c
        .prepare(
            "WITH latest AS (
       SELECT thread,MAX(seq) AS n FROM szp_items WHERE app=?1 AND kind=outgoing
       AND (?2='' OR instr(search,?2)>0) GROUP BY thread)
       SELECT i.thread,h.title,h.event,h.replyable,i.sender,i.body,i.ts,i.event,
       (SELECT count(*) FROM szp_items u WHERE u.app=?1 AND u.thread=i.thread AND u.seen=0), i.outgoing
       FROM latest JOIN szp_items i ON i.seq=latest.n
       JOIN szp_items h ON h.seq=(SELECT seq FROM szp_items WHERE app=?1 AND thread=i.thread AND kind=0 AND outgoing=0
        ORDER BY ts DESC,seq DESC LIMIT 1) ORDER BY i.ts DESC, i.seq DESC LIMIT 101 OFFSET ?3",
        )
        .map_err(internal)?;
    let mut rows = q.query(params![app, term, offset]).map_err(internal)?;
    let mut threads = vec![];
    while let Some(r) = rows.next().map_err(internal)? {
        let text: String = r.get(5).map_err(internal)?;
        threads.push(json!({"thread_id":r.get::<_,String>(0).map_err(internal)?,"title":r.get::<_,String>(1).map_err(internal)?,
         "event_id":r.get::<_,String>(2).map_err(internal)?,"can_reply":r.get::<_,bool>(3).map_err(internal)?,
         "sender":r.get::<_,String>(4).map_err(internal)?,"text":text.chars().take(320).collect::<String>(),
         "timestamp_ms":r.get::<_,i64>(6).map_err(internal)?,"match_id":if term.is_empty(){String::new()}else{r.get::<_,String>(7).map_err(internal)?},
         "unread":r.get::<_,i64>(8).map_err(internal)?,"outgoing":r.get::<_,bool>(9).map_err(internal)?}));
    }
    let more = threads.len() > 100;
    threads.truncate(100);
    Ok(json!({"threads":threads,"more":more}))
}

fn history(c: &Connection, app: &str, thread: &str, req: &Value, head: &(String, String, bool)) -> Answer {
    let term = query(req)?;
    let before = req["before"].as_i64().unwrap_or(0);
    let mut q = c
        .prepare(
            "SELECT i.seq,i.event,i.sender,i.body,i.ts,i.outgoing,
       CASE WHEN i.outgoing=0 THEN 'received' ELSE COALESCE(
       (SELECT status FROM szp_items WHERE app=i.app AND thread=i.thread AND event=i.event AND target=i.target
       AND kind=2 AND outgoing=0),'queued') END
       FROM szp_items i WHERE app=?1 AND thread=?2 AND kind=outgoing AND (?3=0 OR seq<?3)
       AND (?4='' OR instr(search,?4)>0) ORDER BY seq DESC LIMIT 51",
        )
        .map_err(internal)?;
    let mut rows = q.query(params![app, thread, before, term]).map_err(internal)?;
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
    Ok(json!({"messages":messages,"more":more,"title":head.0,"event_id":head.1,"can_reply":head.2}))
}

// Only the dedicated source profile can consume replies to its own emitted
// events, and only from its explicitly configured peer.
fn requests(c: &Connection, req: &Value) -> Answer {
    let peer = field(req, "peer_id", 256)?;
    let source = ident(req, "source")?;
    let mut q = c
        .prepare(
            "SELECT i.thread,i.target,i.event,i.body,i.ts FROM szp_items i
       JOIN szp_apps a ON a.app=i.app JOIN friends f ON f.conversation_id=a.peer
       JOIN szp_items e ON e.app=i.app AND e.thread=i.thread AND e.event=i.target AND e.kind=0 AND e.outgoing=1
       WHERE a.peer=?1 AND a.source=?2 AND f.relation=2 AND f.key_change_pending=0 AND e.replyable=1
       AND i.kind=1 AND i.outgoing=0 AND NOT EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app
       AND r.thread=i.thread AND r.event=i.event AND r.target=i.target AND r.kind=2 AND r.outgoing=1)
       ORDER BY i.seq LIMIT 32",
        )
        .map_err(internal)?;
    let mut rows = q.query(params![peer, source]).map_err(internal)?;
    let mut items = vec![];
    while let Some(r) = rows.next().map_err(internal)? {
        items.push(json!({"source":source,"thread_id":r.get::<_,String>(0).map_err(internal)?,"event_id":r.get::<_,String>(1).map_err(internal)?,
            "reply_id":r.get::<_,String>(2).map_err(internal)?,"text":r.get::<_,String>(3).map_err(internal)?,
            "timestamp_ms":r.get::<_,i64>(4).map_err(internal)?}));
    }
    Ok(json!({"replies":items}))
}

pub(super) fn handle(state: &mut State, kind: &str, req: &Value) -> Answer {
    let c = state.store.connection();
    sync(c)?;
    if kind == "plugin_apps" {
        return apps(c);
    }
    if kind == "plugin_requests" {
        return requests(c, req);
    }
    let app = ident(req, "app_id")?;
    let (peer, source, linked): (String, String, bool) = c
        .query_row(
            "SELECT a.peer,a.source,a.linked FROM szp_apps a
       JOIN friends f ON a.peer=f.conversation_id WHERE a.app=?1 AND f.relation=2 AND f.key_change_pending=0
       AND EXISTS(SELECT 1 FROM szp_items WHERE app=a.app AND kind=0 AND outgoing=0)",
            [app],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(internal)?
        .ok_or_else(conflict)?;
    if kind == "plugin_link" {
        let enable = req["linked"].as_bool().ok_or_else(invalid)?;
        c.execute("UPDATE szp_apps SET linked=?1 WHERE app=?2", params![enable, app]).map_err(internal)?;
        state.assistant_tickets = Default::default();
        return apps(c);
    }
    if !linked {
        return Err(IntentError::new("not_allowed"));
    }
    if kind == "plugin_threads" {
        return threads(c, app, req);
    }
    let thread = ident(req, "thread_id")?;
    let head: (String, String, bool) = c
        .query_row(
            "SELECT title,event,replyable FROM szp_items WHERE app=?1 AND thread=?2
        AND kind=0 AND outgoing=0 ORDER BY ts DESC,seq DESC LIMIT 1",
            params![app, thread],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(internal)?
        .ok_or_else(conflict)?;
    match kind {
        "plugin_history" => history(c, app, thread, req, &head),
        "plugin_read" => {
            let seq = req["seq"].as_i64().ok_or_else(invalid)?;
            c.execute(
                "UPDATE szp_items SET seen=1 WHERE app=?1 AND thread=?2 AND seq<=?3 AND seen=0",
                params![app, thread, seq],
            )
            .map_err(internal)?;
            // Clear the dedicated carrier badge only after its last unread
            // room. An ordinary chat on that peer must keep its own badge.
            if c.execute(
                "UPDATE friends SET unread_count=0 WHERE conversation_id=?1 AND unread_count>0
                AND NOT EXISTS(SELECT 1 FROM szp_items i JOIN szp_apps a ON i.app=a.app
                  WHERE a.peer=?1 AND i.seen=0)
                AND NOT EXISTS(SELECT 1 FROM (SELECT m.seq FROM messages m WHERE m.conversation_id=?1
                  AND m.direction=0 AND m.body IS NOT NULL AND m.cancelled=0 ORDER BY seq DESC
                  LIMIT (SELECT unread_count FROM friends WHERE conversation_id=?1)) AS recent
                  LEFT JOIN szp_items i ON i.seq=recent.seq WHERE i.seq IS NULL)",
                [&peer],
            )
            .map_err(internal)?
                > 0
            {
                state.notify_read(&peer);
                state.changed();
            }
            Ok(json!({}))
        }
        "plugin_reply" => {
            let id = token(req, "client_token")?.to_ascii_lowercase();
            let target = ident(req, "event_id")?;
            let text = field(req, "text", 3000)?;
            let prior: Option<(String, String, String, String)> = c
                .query_row(
                    "SELECT app,thread,target,body FROM szp_items WHERE kind=1 AND outgoing=1 AND event=?1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(internal)?;
            if let Some((a, t, e, b)) = prior {
                if a != app || t != thread || e != target || b != text {
                    return Err(conflict());
                }
            } else {
                if !head.2 || head.1 != target {
                    return Err(conflict());
                }
                let meta = json!({"kind":"reply","source":source,"thread_id":thread,"event_id":target,"reply_id":id,"timestamp_ms":now()});
                let wire = format!("Reply · {}\n{text}{MARK}{meta}", head.0);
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
