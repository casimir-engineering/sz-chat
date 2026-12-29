//! A linked app that can't go on without the person: signed out over there, or something to confirm on their phone
//! (PROTOCOL.md § A linked app needs the person). One request per app, held as it is now and never as history.
use szfriends_core::store::often::Often;
use super::chats::{act, reference, unknown, App};
use super::*;
use szfriends_core::presentation::SnapshotBuilder;

pub(in crate::service) const CAPABILITY: &str = "needs_you";
/// Before the app's ID, as the thread of its notification.
pub(in crate::service) const THREAD: &str = "needs:";
/// Only there an app can be opened.
const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));

// Version 7. `posted`: the notification that this device showed for it.
pub(super) const SCHEMA: &str = "
CREATE TABLE szp_needs(app TEXT PRIMARY KEY NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,id TEXT NOT NULL,
 rev INTEGER NOT NULL,done INTEGER NOT NULL,title TEXT NOT NULL,body TEXT NOT NULL,desktop TEXT NOT NULL,
 open TEXT NOT NULL,thread TEXT NOT NULL,since INTEGER NOT NULL,reminder INTEGER NOT NULL,
 posted TEXT NOT NULL DEFAULT '');";
pub(super) const CARRIED: &[&str] = &["\"needs_you\":{"];

/// An app's bare scheme (`example://`), if one may open it.
pub(super) fn opens(v: &Value) -> Option<&str> {
    let all = v.as_str()?;
    card::scheme(&json!(all.strip_suffix("://")?)).filter(|s| s.len() <= 31).map(|_| all)
}

/// What the app's record says of it. The newest counts, in whatever order they come.
pub(super) fn take(c: &Connection, app: &str, v: &Value) -> Result<()> {
    let (Ok(id), Some(rev)) = (ident(v, "id"), v["rev"].as_i64().filter(|n| *n > 0 && *n <= now() + 300_000)) else {
        return Ok(());
    };
    let done = v["done"] == true;
    let words = |key, most| more::line(v, key, most).unwrap_or_default();
    let (title, text) = (words("title", 120), words("text", 500));
    if !done && title.is_empty() {
        return Ok(());
    }
    let thread = ident(v, "thread_id").unwrap_or("");
    let open = opens(&v["open"]).filter(|_| thread.is_empty()).unwrap_or("");
    let since = v["since_ms"].as_i64().filter(|n| *n > 0 && *n <= now() + 300_000).unwrap_or(rev);
    let reminder = v["reminder"].as_i64().unwrap_or(0).clamp(0, 2);
    c.execute(
        "INSERT INTO szp_needs(app,id,rev,done,title,body,desktop,open,thread,since,reminder)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT DO UPDATE SET id=excluded.id,rev=excluded.rev,
        done=excluded.done,title=excluded.title,body=excluded.body,desktop=excluded.desktop,open=excluded.open,
        thread=excluded.thread,since=excluded.since,reminder=excluded.reminder WHERE excluded.rev>rev",
        params![app, id, rev, done, title, text, words("text_desktop", 500), open, thread, since, reminder],
    )
    .map_err(internal)?;
    Ok(())
}

/// Once per start, the requests among the newest messages: an earlier version that ran in between passed over them, and one
/// that has ended would stay open here. Reading one twice changes nothing.
pub(super) fn again(c: &Connection) -> Result<()> {
    if read(c)? {
        return Ok(());
    }
    let carried = linked::carries(&[CARRIED, adding::CARRIED, importing::CARRIED, more::AI].concat());
    c.execute_batch(&format!(
        "CREATE TEMP TABLE szp_needs_read(at INTEGER); INSERT OR IGNORE INTO szp_pending
        SELECT seq FROM messages WHERE seq>(SELECT coalesce(max(seq),0)-5000 FROM messages) AND cancelled=0 AND {carried}"
    ))
    .map_err(internal)
}

/// Whether this connection has done that.
pub(super) fn read(c: &Connection) -> Result<bool> {
    exists(c, "SELECT 1 FROM sqlite_temp_master WHERE name='szp_needs_read'", [])
}

/// What is open now, for the apps.
fn rows(state: &State) -> Result<Vec<Value>> {
    let c = state.store.connection();
    let mut out = vec![];
    for App { facts, .. } in chats::linked_apps(state, None)? {
        let held = c
            .often(
                "SELECT id,rev,title,body,desktop,open,thread,since,reminder FROM szp_needs WHERE app=?1 AND done=0",
                [&facts.id],
                |r| {
                    let [title, phone, desktop, open, thread] =
                        [2, 3, 4, 5, 6].map(|at| r.get::<_, String>(at).unwrap_or_default());
                    let text = if PHONE || desktop.is_empty() { phone } else { desktop };
                    let row = json!({"app_id":facts.id,"app_name":facts.name,"id":r.get::<_, String>(0)?,
                        "rev":r.get::<_, i64>(1)?,"title":title,"text":text,"since_ms":r.get::<_, i64>(7)?,
                        "reminder":r.get::<_, i64>(8)?});
                    Ok((row, open, thread))
                },
            )
            .optional()
            .map_err(internal)?;
        let Some((mut row, open, thread)) = held else { continue };
        if !open.is_empty() {
            row["can_tap"] = json!(true);
            if PHONE {
                row["open"] = json!(open);
            }
        }
        if !thread.is_empty() {
            let chat = reference(&facts.id, &thread);
            if chats::shown(state, &chat)?.is_some() {
                row["chat"] = json!(chat);
                row["can_tap"] = json!(true);
            }
        }
        out.push(row);
    }
    Ok(out)
}

/// Whether an open request leads to this chat: its own notification speaks for the messages there.
pub(super) fn covers(state: &State, app: &str, thread: &str) -> bool {
    let open = "SELECT 1 FROM szp_needs WHERE app=?1 AND thread=?2 AND done=0";
    state.clients.values().any(|c| c.audience.has(CAPABILITY))
        && known(state)
        && exists(state.store.connection(), open, [app, thread]).unwrap_or(false)
}

/// Since when the app has an open request.
pub(super) fn since(state: &State, app: &str) -> Option<i64> {
    let open = "SELECT since FROM szp_needs WHERE app=?1 AND done=0";
    state.store.connection().often(open, [app], |r| r.get(0)).ok()
}

fn known(state: &State) -> bool {
    szfriends_core::store::often::there(state.store.connection(), "szp_needs")
}

/// Beside the rows of the chat list.
pub(super) fn describe(state: &State, builder: &SnapshotBuilder, list: &mut Value) {
    if builder.audience().has(CAPABILITY) {
        if let Some(rows) = rows(state).ok().filter(|rows| !rows.is_empty()) {
            list["needs_you"] = json!(rows);
        }
    }
}

/// What to announce now, each once, and the notifications (their threads) that say something old.
pub(in crate::service) fn news(state: &State, may_post: bool) -> (Vec<Value>, Vec<String>) {
    if !known(state) {
        return Default::default();
    }
    let c = state.store.connection();
    let open = rows(state).unwrap_or_default();
    let posted: Vec<(String, String)> = c
        .prepare_cached("SELECT app,posted FROM szp_needs WHERE posted<>''")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    let mut old = vec![];
    for (app, _) in posted.iter().filter(|(app, _)| !open.iter().any(|row| row["app_id"] == app.as_str())) {
        let _ = c.execute("UPDATE szp_needs SET posted='' WHERE app=?1", [app]);
        old.push(format!("{THREAD}{app}"));
    }
    if !may_post || !state.clients.values().any(|c| c.audience.has(CAPABILITY)) {
        return (vec![], old);
    }
    let mut new = vec![];
    for row in open {
        let app = row["app_id"].as_str().unwrap_or("").to_owned();
        let what = format!("{}:{}", row["id"].as_str().unwrap_or(""), row["reminder"]);
        if !posted.contains(&(app.clone(), what.clone())) {
            let _ = c.execute("UPDATE szp_needs SET posted=?2 WHERE app=?1", [&app, &what]);
            new.push(row);
        }
    }
    (new, old)
}

/// `needs_you_tap {app_id, event_id}`: the person wants to do it now, so the app may ask over there once more.
pub(super) fn tap(state: &mut State, req: &Value) -> Answer {
    let app = req["app_id"].as_str().unwrap_or("").to_owned();
    let id = ident(req, "event_id")?.to_owned();
    if !known(state) || chats::linked_apps(state, Some(&app))?.is_empty() {
        return Err(unknown());
    }
    let open = "SELECT 1 FROM szp_needs WHERE app=?1 AND id=?2 AND done=0";
    if !exists(state.store.connection(), open, [&app, &id])? {
        return Err(IntentError::new("stale"));
    }
    if !rows(state)?.iter().any(|row| row["app_id"] == app.as_str() && row["can_tap"] == true) {
        return Err(IntentError::new("unavailable"));
    }
    // As a wish that every connector's helper passes on already; without a chat it can mean nothing else.
    act(state, &app, "", &id, "resolve", json!({}), &media::new_id())?;
    Ok(json!({}))
}
