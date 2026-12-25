//! A picture of a linked app that isn't here yet: an empty one stands in its place until it comes, or until nobody can
//! expect it any more (PROTOCOL.md § Pictures on their way).
use super::chats::App;
use super::*;
use szfriends_core::presentation::{OnlineReach, RouteKind, SnapshotBuilder};

/// How long a picture is waited for once it was looked for, without a word from the app.
const PATIENCE: i64 = 600_000;
/// How long the app has once somebody tapped "Try again".
const ASKED: i64 = 180_000;

pub(super) const SCHEMA: &str = "CREATE TABLE szp_waits(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,
 thread TEXT NOT NULL,event TEXT NOT NULL,rev INTEGER NOT NULL,at INTEGER NOT NULL,PRIMARY KEY(app,thread,event));
CREATE TABLE szp_faces(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,media TEXT NOT NULL,
 before TEXT NOT NULL,PRIMARY KEY(app,media));";

pub(super) fn take(v: &Value) -> Option<Value> {
    let kind = v["kind"].as_str().filter(|kind| ["photo", "video", "sticker"].contains(kind))?;
    let mut out = json!({"kind":kind,"state":if v["state"] == "failed" { "failed" } else { "waiting" }});
    for side in ["width", "height"] {
        if let Some(n) = v[side].as_u64().filter(|n| (1..=100_000).contains(n)) {
            out[side] = json!(n);
        }
    }
    if v["caption"] == false {
        out["caption"] = json!(false);
    }
    Some(out)
}

/// Whether an update says what became of the picture. One in words alone leaves it as it was.
pub(super) fn said(v: &Value) -> bool {
    ["media", "card", "coming"].iter().any(|key| v.get(key).is_some())
}

/// `extra` of an update that says nothing of it, with what was there before.
pub(super) fn kept(extra: &str, before: &str) -> Option<String> {
    let before: Value = serde_json::from_str(before).ok()?;
    let mut extra: Value = if extra.is_empty() { json!({}) } else { serde_json::from_str(extra).ok()? };
    if !before["coming"].is_object() || extra["recalled"] == true {
        return None;
    }
    extra["coming"] = before["coming"].clone();
    Some(extra.to_string())
}

pub(super) struct Place<'a> {
    /// The conversation that carries the app's.
    pub peer: &'a str,
    pub app: &'a str,
    pub thread: &'a str,
    pub event: &'a str,
    pub rev: i64,
}

/// Whether the app was looked for in vain. Before that nobody knows.
fn away(state: &State, peer: &str) -> bool {
    if link::down(state, peer) {
        return true;
    }
    let Ok(Some(person)) = state.store.person_with_conversation(peer) else { return false };
    let facts = state.person_facts(&person);
    facts.route_kind == RouteKind::Offline && matches!(facts.online_reach, OnlineReach::Unknown | OnlineReach::Unreachable)
}

enum Now {
    /// Until then.
    Waiting(i64),
    /// Whether the app may be asked again.
    Failed(bool),
}

fn now_of(state: &State, at: &Place, coming: &Value) -> Now {
    let c = state.store.connection();
    let asked: Option<(String, i64)> = c
        .query_row(
            "SELECT result,ts FROM szp_actions WHERE app=?1 AND thread=?2 AND event=?3 AND action='load' AND outgoing=1
            ORDER BY ts DESC,seq DESC LIMIT 1",
            [at.app, at.thread, at.event],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    if let Some((_, ts)) = asked.as_ref().filter(|(result, ts)| result.is_empty() && now() - ts <= ASKED) {
        // It still gets there, and what then comes is shown.
        return if away(state, at.peer) { Now::Failed(true) } else { Now::Waiting(ts + ASKED) };
    }
    let gone = asked.as_ref().is_some_and(|(result, _)| result == "gone");
    if coming["state"] == "failed" {
        return Now::Failed(!gone);
    }
    let _ = c.execute(
        "INSERT INTO szp_waits(app,thread,event,rev,at) VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT DO UPDATE SET rev=excluded.rev,at=excluded.at WHERE rev<excluded.rev",
        params![at.app, at.thread, at.event, at.rev, now()],
    );
    let since = c
        .query_row("SELECT at FROM szp_waits WHERE app=?1 AND thread=?2 AND event=?3", [at.app, at.thread, at.event], |r| r.get(0))
        .unwrap_or_else(|_| now());
    // Asked since then: that is over, and brought nothing.
    if asked.is_some_and(|(_, ts)| ts >= since) {
        return Now::Failed(!gone);
    }
    match now() - since < PATIENCE {
        true => Now::Waiting(since + PATIENCE),
        false => Now::Failed(true),
    }
}

/// The item's `coming`, and whether it offers "Try again".
pub(super) fn show(state: &State, builder: &SnapshotBuilder, at: &Place, coming: &Value, loads: bool) -> (Value, bool) {
    let mut out = json!({"kind":coming["kind"],"state":"waiting","label":null,"width":coming["width"],"height":coming["height"]});
    match now_of(state, at, coming) {
        Now::Waiting(until) => {
            let mut due = state.connects.due.borrow_mut();
            *due = Some(due.map_or(until, |d| d.min(until)));
            (out, false)
        }
        Now::Failed(again) => {
            out["state"] = json!("failed");
            out["label"] = json!(builder.linked_coming("failed", ""));
            (out, again && loads)
        }
    }
}

/// The end of a text of which only the beginning is here. The app is asked for the rest by itself, once.
pub(super) fn rest(state: &State, builder: &SnapshotBuilder, app: &str, at: &Place, loads: bool) -> (Value, bool) {
    match now_of(state, at, &Value::Null) {
        Now::Waiting(until) => {
            let asked = "SELECT 1 FROM szp_actions a JOIN szp_waits w ON w.app=a.app AND w.thread=a.thread AND w.event=a.event
                WHERE a.app=?1 AND a.thread=?2 AND a.event=?3 AND a.action='load' AND a.outgoing=1 AND a.ts>=w.at";
            if loads && !exists(state.store.connection(), asked, params![at.app, at.thread, at.event]).unwrap_or(true) {
                state.connects.rests.borrow_mut().insert((at.app.to_owned(), at.thread.to_owned(), at.event.to_owned()));
            }
            let mut due = state.connects.due.borrow_mut();
            *due = Some(due.map_or(until, |d| d.min(until)));
            (json!({"state":"waiting","label":builder.linked_coming("rest", "")}), false)
        }
        Now::Failed(again) => (json!({"state":"failed","label":builder.linked_coming("rest_there", app)}), again && loads),
    }
}

/// Whether the app is to be asked now. An error: there is nothing to ask for, or nobody to ask.
pub(super) fn ask(state: &State, builder: &SnapshotBuilder, app: &App, at: &Place, coming: &Value) -> Result<bool> {
    if !coming.is_object() {
        return Err(IntentError::new("stale"));
    }
    match now_of(state, at, coming) {
        Now::Waiting(_) => return Ok(false),
        Now::Failed(false) => return Err(IntentError::new("unavailable")),
        Now::Failed(true) => {}
    }
    if away(state, at.peer) {
        let away = builder.linked_coming("away", &app.facts.name);
        return Err(IntentError::new("unavailable").worded(szfriends_core::intents::Wording::Said(away)));
    }
    Ok(true)
}
