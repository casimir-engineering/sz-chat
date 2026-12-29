//! Messages of a linked app that disappear by themselves, and what was read over there (plugins/PROTOCOL.md, **Messages
//! that disappear** and **Read in the other app**). At its end a message goes with everything it left here: words, files,
//! reactions, every correction and the raw text it came in. Only its name stays for a while and keeps it away.
use szfriends_core::store::often::Often;
use super::chats::{self, App};
use super::*;
use std::collections::HashSet;
use szfriends_core::presentation::LinkedApp;

/// What this library tells a linked app that it takes.
pub(super) const CAN: [&str; 2] = ["expires", "read"];
/// The longest time a message may have, in seconds: a year.
const LONGEST: i64 = 31_536_000;
/// How long the name of one that has ended is kept.
const REMEMBERED: i64 = 90 * 86_400_000;

// `at`: its end, or 0 while its time does not run yet. `gone`: 1 it has ended, 2 something of it came again since.
pub(super) const SCHEMA: &str = "CREATE TABLE szp_ends(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,
 thread TEXT NOT NULL,event TEXT NOT NULL,after INTEGER NOT NULL,at INTEGER NOT NULL DEFAULT 0,
 gone INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(app,thread,event));
CREATE INDEX szp_ends_at ON szp_ends(gone,at);
CREATE TABLE szp_reads(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,thread TEXT NOT NULL,
 event TEXT NOT NULL,rev INTEGER NOT NULL,done INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(app,thread));
CREATE TABLE szp_forget(item TEXT PRIMARY KEY NOT NULL);
ALTER TABLE szp_apps ADD COLUMN can TEXT NOT NULL DEFAULT '';";
pub(super) const CARRIED: &[&str] = &["\"expires\":{", "\"expires_s\":", "\"kind\":\"read\"", "\"can\":["];

/// How long a message has: milliseconds, and its end if that is known.
pub(super) fn time(v: &Value) -> Option<(i64, i64)> {
    let after = v["after_s"].as_i64().filter(|s| (1..=LONGEST).contains(s))?;
    Some((after * 1000, v["at_ms"].as_i64().filter(|at| *at > 0).map_or(0, |at| at.min(now() + after * 1000))))
}
/// The same for what is written in a chat.
pub(super) fn of_chat(v: &Value) -> Option<i64> {
    v["expires_s"].as_i64().filter(|s| (1..=LONGEST).contains(s))
}

/// Takes the time of a message. True: it has ended, and nothing of it is shown.
pub(super) fn note(c: &Connection, app: &str, thread: &str, event: &str, time: Option<(i64, i64)>) -> Result<bool> {
    let key = params![app, thread, event];
    let gone: Option<i64> = c
        .often("SELECT gone FROM szp_ends WHERE app=?1 AND thread=?2 AND event=?3", key, |r| r.get(0))
        .optional()
        .map_err(internal)?;
    if gone.is_some_and(|gone| gone > 0) {
        c.execute("UPDATE szp_ends SET gone=2 WHERE app=?1 AND thread=?2 AND event=?3", key).map_err(internal)?;
        return Ok(true);
    }
    let Some((after, at)) = time else { return Ok(false) };
    // The earliest end counts: a later word never keeps a message longer.
    c.execute(
        "INSERT INTO szp_ends(app,thread,event,after,at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO UPDATE SET
        after=min(after,excluded.after),at=CASE WHEN at=0 OR excluded.at=0 THEN max(at,excluded.at) ELSE min(at,excluded.at) END",
        params![app, thread, event, after, at],
    )
    .map_err(internal)?;
    let over = "SELECT 1 FROM szp_ends WHERE app=?1 AND thread=?2 AND event=?3 AND at>0 AND at<=?4";
    exists(c, over, params![app, thread, event, now()])
}

/// `{"kind":"read"}`: everything up to this message was read over there.
pub(super) fn take_read(c: &Connection, app: &str, thread: &str, event: &str, v: &Value) -> Result<()> {
    let Some(rev) = v["rev"].as_i64().filter(|n| *n > 0 && *n <= now() + 300_000) else { return Ok(()) };
    c.execute(
        "INSERT INTO szp_reads(app,thread,event,rev) VALUES(?1,?2,?3,?4) ON CONFLICT DO UPDATE SET event=excluded.event,
        rev=excluded.rev,done=0 WHERE excluded.rev>rev",
        params![app, thread, event, rev],
    )
    .map_err(internal)?;
    Ok(())
}

/// `names`: whether those it names count.
pub(super) fn take_can(c: &Connection, app: &str, v: &Value, names_too: bool) -> Result<()> {
    let known: Vec<&str> = v["can"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| s.len() <= 32).take(32).collect();
    let names = v["waits_for"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let names: Vec<String> = names.take(10).map(|name| name.chars().filter(|c| !c.is_control()).take(64).collect()).collect();
    let sql = "UPDATE szp_apps SET can=?2,waits_for=CASE WHEN ?4 THEN ?3 ELSE waits_for END WHERE app=?1";
    c.execute(sql, params![app, json!(known).to_string(), json!(names).to_string(), names_too]).map_err(internal)?;
    Ok(())
}

/// A message's `expires` for the views.
pub(super) fn shown(state: &State, app: &str, thread: &str, names: [&str; 2]) -> Option<Value> {
    let c = state.store.connection();
    c.often(
        "SELECT min(after),max(at) FROM szp_ends WHERE app=?1 AND thread=?2 AND event IN(?3,?4) AND event<>''",
        params![app, thread, names[0], names[1]],
        |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?)),
    )
    .ok()
    .and_then(|(after, at)| Some(json!({"after_s":after? / 1000,"at_ms":at.filter(|at| *at > 0)})))
}

/// After every change of the store, and once a message's time is over.
pub(super) fn pass(state: &mut State) {
    let version = state.store.version();
    let due = state.connects.ends.1.is_some_and(|at| at <= now());
    if state.connects.ends.0 == Some(version) && !due {
        return;
    }
    let _ = settle(state);
    state.connects.ends.0 = Some(state.store.version());
}

fn settle(state: &mut State) -> Result<()> {
    let c = state.store.connection();
    if !szfriends_core::store::often::there(c, "szp_ends") {
        return Ok(());
    }
    read_there(state)?;
    sent(state)?;
    let c = state.store.connection();
    let clock = now();
    // The time of a message runs from when it is read, on whichever device that was; that of one's own from when it is
    // known to have gone out, so that nothing goes away unsent.
    let begins = format!(
        "UPDATE szp_ends SET at=?1+after WHERE at=0 AND gone=0 AND EXISTS(SELECT 1 FROM szp_items i WHERE i.app=szp_ends.app
        AND i.thread=szp_ends.thread AND i.event=szp_ends.event AND ((i.kind=0 AND i.outgoing=0 AND i.seen=1)
        OR (i.kind=1 AND i.outgoing=1 AND {})))",
        chats::went()
    );
    c.execute(&begins, [clock])
    .map_err(internal)?;
    c.execute("DELETE FROM szp_ends WHERE gone=1 AND at<?1", [clock - REMEMBERED]).map_err(internal)?;
    let over: Vec<(String, String, String)> = c
        .prepare_cached("SELECT app,thread,event FROM szp_ends WHERE gone=2 OR (gone=0 AND at>0 AND at<=?1) LIMIT 200")
        .and_then(|mut q| q.query_map([clock], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .map_err(internal)?;
    let mut chats: Vec<(String, String)> = vec![];
    // In one step, so that the file is cleaned once for all of them.
    let several = !over.is_empty() && state.store.begin_batch().is_ok();
    let mut outcome = Ok(());
    for (id, thread, event) in over {
        outcome = end(state, &id, &thread, &event);
        if outcome.is_err() {
            break;
        }
        if !chats.contains(&(id.clone(), thread.clone())) {
            chats.push((id, thread));
        }
    }
    if several {
        state.end_store_batch();
    }
    outcome?;
    for (id, thread) in &chats {
        quiet(state, id, thread)?;
        state.changed();
    }
    let next = "SELECT min(CASE WHEN gone=2 THEN 1 ELSE at END) FROM szp_ends WHERE gone=2 OR (gone=0 AND at>0)";
    state.connects.ends.1 = state.store.connection().often(next, [], |r| r.get(0)).map_err(internal)?;
    Ok(())
}

fn end(state: &mut State, id: &str, thread: &str, event: &str) -> Result<()> {
    let c = state.store.connection();
    let (peer, source): (String, String) =
        c.often("SELECT peer,source FROM szp_apps WHERE app=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(internal)?;
    let mut names = HashSet::from([event.to_owned()]);
    let twins: Vec<(String, String)> = c
        .prepare_cached("SELECT event,twin FROM szp_items WHERE app=?1 AND thread=?2 AND kind IN(0,1) AND (event=?3 OR twin=?3)")
        .and_then(|mut q| q.query_map([id, thread, event], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(internal)?;
    names.extend(twins.into_iter().flat_map(|(a, b)| [a, b]).filter(|name| !name.is_empty()));
    let app = App { facts: LinkedApp { id: id.to_owned(), source, ..LinkedApp::default() }, peer };
    chats::delete(state, &app, thread, Some(names.clone()), None, true)?;
    let c = state.store.connection();
    for name in &names {
        for table in ["szp_reactions", "szp_waits"] {
            c.execute(&format!("DELETE FROM {table} WHERE app=?1 AND thread=?2 AND event=?3"), params![id, thread, name]).map_err(internal)?;
        }
        c.execute(
            "INSERT INTO szp_ends(app,thread,event,after,at,gone) VALUES(?1,?2,?3,0,?4,1) ON CONFLICT DO UPDATE SET gone=1,at=excluded.at",
            params![id, thread, name, now()],
        )
        .map_err(internal)?;
    }
    Ok(())
}

/// The chat's notification goes once nothing in it is unread any more.
fn quiet(state: &mut State, id: &str, thread: &str) -> Result<()> {
    if !exists(state.store.connection(), "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND seen=0", [id, thread])? {
        state.notify_read(&format!("{REF}{id}:{thread}"));
    }
    Ok(())
}

/// What was read in the other app is read here, on all of the person's devices.
fn read_there(state: &mut State) -> Result<()> {
    let said: Vec<(String, String, i64, i64)> = state
        .store
        .connection()
        .prepare_cached(
            "SELECT r.app,r.thread,i.ts,i.seq FROM szp_reads r CROSS JOIN szp_items i ON i.app=r.app AND i.thread=r.thread
            AND ((i.kind=0 AND i.outgoing=0 AND i.event=r.event) OR (i.kind=1 AND i.outgoing=1 AND i.twin=r.event)) WHERE r.done=0",
        )
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
        .map_err(internal)?;
    if said.is_empty() {
        return Ok(());
    }
    let apps = chats::linked_apps(state, None)?;
    for (id, thread, ts, seq) in said {
        let c = state.store.connection();
        let read = "UPDATE szp_items SET seen=1 WHERE app=?1 AND thread=?2 AND seen=0 AND (ts<?3 OR (ts=?3 AND seq<=?4))";
        let news = c.execute(read, params![id, thread, ts, seq]).map_err(internal)?;
        // The mark for the other devices has only the time: one of the same moment that is still unread stays so.
        let more = exists(c, "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND seen=0 AND ts=?3", params![id, thread, ts])?;
        let ts = ts - i64::from(more);
        c.execute("UPDATE szp_reads SET done=1 WHERE app=?1 AND thread=?2", [&id, &thread]).map_err(internal)?;
        if news == 0 {
            continue;
        }
        if let Some(app) = apps.iter().find(|app| app.facts.id == id) {
            told(state, app, &thread, ts)?;
        }
        quiet(state, &id, &thread)?;
        state.changed();
    }
    Ok(())
}

fn told(state: &mut State, app: &App, thread: &str, ts: i64) -> Result<()> {
    if let Some(mark) = chats::mark(state, app, thread) {
        let _ = linked::mark_read(state.store.connection(), &mark, ts);
    }
    settle_carrier(state, &app.peer)
}

/// How long a message has that is written in this chat now.
pub(super) fn here(c: &Connection, app: &str, thread: &str) -> Option<i64> {
    let extra = media::named(c, "SELECT extra FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0", &[app, thread]);
    of_chat(&serde_json::from_str(&extra).unwrap_or_default())
}

/// `forget` on what a source sends: its words leave this profile once the device has them. That it was sent stays known.
pub(super) fn forget(state: &State, wanted: bool, sent: &Value) -> Result<()> {
    if let Some(item) = sent["message_id"].as_str().filter(|_| wanted) {
        let c = state.store.connection();
        c.execute("INSERT OR IGNORE INTO szp_forget(item) VALUES(?1)", [item]).map_err(internal)?;
    }
    Ok(())
}
fn sent(state: &State) -> Result<()> {
    let c = state.store.connection();
    let had: Vec<(String, String, String)> = c
        .prepare_cached(
            "SELECT f.item,m.conversation_id,m.body FROM szp_forget f JOIN outbox o ON o.item_id=f.item
            JOIN messages m ON m.conversation_id=o.conversation_id AND m.item_id=f.item WHERE o.state=3 LIMIT 500",
        )
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .map_err(internal)?;
    if had.is_empty() {
        return Ok(());
    }
    // An answer is still checked against the message it belongs to, so its row stays, without words. A correction has
    // none of its own: it changed that one.
    c.execute_batch("PRAGMA secure_delete=ON").map_err(internal)?;
    let tx = c.unchecked_transaction().map_err(internal)?;
    for (item, peer, body) in had {
        let raw = body.rsplit_once(MARK).map_or("", |(_, raw)| raw);
        let data: Value = serde_json::from_str(raw).unwrap_or_default();
        let word = |key: &str| data[key].as_str().unwrap_or("");
        tx.execute(
            "UPDATE szp_items SET title='',sender='',body='',search='',extra='' WHERE app=?1 AND thread=?2 AND event=?3 AND outgoing=1 AND kind=0",
            params![app_id(&peer, word("source")), word("thread_id"), word("event_id")],
        )
        .map_err(internal)?;
        for sql in [
            "DELETE FROM szp_pending WHERE seq IN(SELECT seq FROM messages WHERE item_id=?1)",
            "UPDATE messages SET body='' WHERE item_id=?1",
            "DELETE FROM szp_forget WHERE item=?1",
        ] {
            tx.execute(sql, [&item]).map_err(internal)?;
        }
    }
    if exists(&tx, "SELECT 1 FROM sqlite_master WHERE type='table' AND name='search'", [])? {
        tx.execute_batch("INSERT INTO search(search) VALUES('rebuild')").map_err(internal)?;
    }
    tx.commit().map_err(internal)?;
    let _ = c.often("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok(())
}
