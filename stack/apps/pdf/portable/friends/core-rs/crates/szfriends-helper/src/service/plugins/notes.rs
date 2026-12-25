//! What a linked app's connector and this person's devices tell each other of the moment (plugins/PROTOCOL.md, **Notes of
//! the moment**): on a PING, over a live session only. Nothing of it is kept, sent later or wakes a device; the newest
//! counts. Times travel as how long ago they were, so that two clocks need not agree.
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use szfriends_core::session::monotonic_now;
use szfriends_core::wire::status::shows;

/// How old the app's word that all is well may be. After that only what this device knows itself counts.
const FRESH: Duration = Duration::from_secs(300);

/// How long its word stays once the session that brought it is gone: another one brings it again.
const PASSED_ON: Duration = Duration::from_secs(20);

/// Whether messages come in over there, in this device's own time.
#[derive(Clone, PartialEq)]
struct Link {
    state: &'static str,
    since: Option<i64>,
    checked: Option<i64>,
}

#[derive(Default)]
pub(super) struct Notes {
    /// What our own app said last, for one device and source, and its number.
    ours: BTreeMap<(String, String), (Link, u64)>,
    number: u64,
    /// The newest number each session was sent, by source.
    sent: HashMap<u64, BTreeMap<String, u64>>,
    /// What linked apps said, by app.
    heard: BTreeMap<String, Heard>,
}

struct Heard {
    link: Link,
    at: Instant,
    session: u64,
    gone: Option<Instant>,
}

fn state_of(v: &Value) -> Option<&'static str> {
    ["ok", "starting", "down"].into_iter().find(|state| v["state"] == *state)
}

/// `plugin_note {peer_id, source, link: {state, since_ms?, checked_ms?}}`: the connector's word for one of its devices.
pub(super) fn say(state: &mut State, req: &Value) -> Answer {
    let peer = field(req, "peer_id", 256)?.to_owned();
    let source = ident(req, "source")?.to_owned();
    let v = &req["link"];
    let time = |key: &str| v[key].as_i64().filter(|at| *at > 0);
    let link = Link { state: state_of(v).ok_or_else(invalid)?, since: time("since_ms"), checked: time("checked_ms") };
    let notes = &mut state.connects.notes;
    if notes.ours.get(&(peer.clone(), source.clone())).is_none_or(|(before, _)| *before != link) {
        notes.number += 1;
        notes.ours.insert((peer, source), (link, notes.number));
        send(state);
    }
    Ok(json!({}))
}

/// To every session of a device that understands it and whose app is not a phone's in the background: that one hears it
/// once it is in front again.
fn send(state: &mut State) {
    if state.connects.notes.ours.is_empty() {
        return;
    }
    let mut notes = std::mem::take(&mut state.connects.notes);
    notes.sent.retain(|id, _| state.sessions.map.contains_key(id));
    for id in state.status_sessions() {
        if !state.routes.shows(id, shows::NOTES) || state.routes.asleep(id) {
            notes.sent.remove(&id);
            continue;
        }
        let Some(session) = state.sessions.map.get_mut(&id) else { continue };
        let Some(peer) = session.conversation.clone() else { continue };
        let sent = notes.sent.entry(id).or_default();
        for ((_, source), (link, number)) in notes.ours.iter().filter(|((to, _), _)| *to == peer) {
            if sent.get(source) == Some(number) {
                continue;
            }
            let ago = |at: Option<i64>| at.map(|at| (now() - at).max(0));
            let note = json!({"source":source,"link":{"state":link.state,"since_ago_ms":ago(link.since),"checked_ago_ms":ago(link.checked)}});
            if session.channel.send_note(note.to_string().into_bytes(), monotonic_now()) {
                sent.insert(source.clone(), *number);
            }
        }
        state.flush_writes(id);
    }
    state.connects.notes = notes;
}

fn hear(state: &mut State) {
    let ids: Vec<u64> = state.sessions.map.keys().copied().collect();
    let mut news = false;
    for id in ids {
        let said = state.sessions.map.get_mut(&id).map(|s| s.channel.take_peer_notes()).unwrap_or_default();
        if said.is_empty() {
            continue;
        }
        let Some(peer) = state.carrier_conversation(id).map(str::to_owned) else { continue };
        for note in said {
            let Ok(note) = serde_json::from_slice::<Value>(&note) else { continue };
            let (Ok(source), Some(said)) = (ident(&note, "source"), state_of(&note["link"])) else { continue };
            let app = app_id(&peer, source);
            let linked = "SELECT 1 FROM szp_apps WHERE app=?1 AND linked=1";
            if !exists(state.store.connection(), linked, [&app]).unwrap_or(false) {
                continue;
            }
            let at = |key: &str| note["link"][key].as_i64().filter(|ago| *ago >= 0).map(|ago| now().saturating_sub(ago));
            let link = Link { state: said, since: at("since_ago_ms"), checked: at("checked_ago_ms") };
            let heard = Heard { link: link.clone(), at: Instant::now(), session: id, gone: None };
            let before = state.connects.notes.heard.insert(app, heard);
            news |= before.is_none_or(|before| before.link != link);
        }
    }
    let mut notes = std::mem::take(&mut state.connects.notes);
    let held = notes.heard.len();
    notes.heard.retain(|_, heard| {
        if !state.sessions.map.contains_key(&heard.session) {
            heard.gone.get_or_insert_with(Instant::now);
        }
        heard.gone.is_none_or(|at| at.elapsed() < PASSED_ON)
    });
    news |= notes.heard.len() != held;
    state.connects.notes = notes;
    if news {
        state.changed();
    }
}

impl State {
    /// Every second.
    pub(in crate::service) fn notes_tick(&mut self) {
        hear(self);
        send(self);
    }
}

/// The app's own word joins what this device knows of the way to it, where that way is good. The worse of the two counts.
pub(super) fn join(state: &State, app: &str, row: &mut Value) {
    let Some(heard) = state.connects.notes.heard.get(app).filter(|_| row["state"] == "ok") else { return };
    let (link, fresh) = (&heard.link, heard.at.elapsed() < FRESH);
    if link.state == "ok" {
        if let Some(checked) = link.checked.filter(|_| fresh) {
            row["checked_ms"] = json!(checked);
        }
        return;
    }
    row["state"] = json!(link.state);
    if let Some(since) = link.since.filter(|_| link.state == "down") {
        row["since_ms"] = json!(since);
    }
}
