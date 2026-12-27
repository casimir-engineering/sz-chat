//! What a linked app's connector and this person's devices tell each other of the moment (plugins/PROTOCOL.md, **Notes of
//! the moment**): on a PING, over a live session only. Nothing of it is kept, sent later or wakes a device; the newest
//! counts. Times travel as how long ago they were, so that two clocks need not agree.
use super::link::{PATIENT, SILENT, SLEPT};
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use szfriends_core::session::monotonic_now;
use szfriends_core::wire::status::shows;

/// How old the app's look that found all well may be. After that nobody knows, and a minute later that is told. In a
/// quiet app one look a minute is usual, and it takes up to 80 seconds more until it is known here.
const CONFIRMED: i64 = 150_000;

/// How long its word stays once the session that brought it is gone: another one brings it again. That something is wrong
/// stays until this device itself knows that the computer is gone.
const PASSED_ON: Duration = Duration::from_secs(20);
const WRONG_STAYS: Duration = Duration::from_millis(SILENT as u64);
/// After this device was away: once the computer answers, time for a newer word than the one from before.
const NEWER: Duration = Duration::from_secs(5);
/// How long the word that somebody writes counts, and how often it is said again while it goes on.
const WRITES: Duration = Duration::from_secs(12);
const WRITES_AGAIN: Duration = Duration::from_secs(4);

/// Whether messages come in over there, in this device's own time.
#[derive(Clone, PartialEq)]
struct Link {
    state: &'static str,
    since: Option<i64>,
    checked: Option<i64>,
    /// When the app said it. Bridges until 28 December don't tell.
    said: Option<i64>,
}

#[derive(Default)]
pub(super) struct Notes {
    /// What our own app said last, for one device and source, and its number.
    ours: BTreeMap<(String, String), (Link, u64)>,
    number: u64,
    /// The newest number each session was sent, by source.
    sent: HashMap<u64, BTreeMap<String, u64>>,
    /// When this was last looked at: every second, unless this device slept.
    at: i64,
    /// What linked apps said, by app.
    heard: BTreeMap<String, Heard>,
    /// Who writes, by app and chat: from the app to this device, or from a device to the app.
    writing: BTreeMap<(String, String), Writes>,
    /// Chats in which devices were told that the person writes, and when.
    told: BTreeMap<(String, String), (bool, Instant)>,
}

struct Writes {
    name: String,
    recording: bool,
    until: Instant,
    /// The newest message in the chat then: whoever wrote the next one has stopped.
    after: i64,
}

struct Heard {
    peer: String,
    link: Link,
    /// Since when it is not `ok`, and when it first said the state it is in, by this device's clock. Saying it again is
    /// no news.
    began: i64,
    said: i64,
    /// When the app last confirmed an `ok`: when it really looked, if it tells that, else when it said so. Unknown with
    /// older bridges and libraries: then an `ok` counts until its computer says otherwise.
    confirmed: Option<i64>,
    /// It came in since this device was last away. An `ok` from before that counts for nothing.
    current: bool,
    /// What is shown of it: `ok` only while that is confirmed, and `quiet`, nothing at all, for what isn't known or
    /// may be a short interruption. How long it starts is for the app over there to say, as
    /// it may take many minutes; its computer's silence is seen from here (`link`).
    shown: &'static str,
    session: u64,
    gone: Option<Instant>,
    /// It is from before this device was away, and the computer has answered since then only.
    held: Option<Instant>,
}

fn state_of(v: &Value) -> Option<&'static str> {
    ["ok", "starting", "down"].into_iter().find(|state| v["state"] == *state)
}

/// `plugin_note {peer_id, source, link: {state, since_ms?, checked_ms?, said_ms?}}`: the connector's word for one of its
/// devices.
pub(super) fn say(state: &mut State, req: &Value) -> Answer {
    let peer = field(req, "peer_id", 256)?.to_owned();
    let source = ident(req, "source")?.to_owned();
    if req["typing"].is_object() {
        return say_writing(state, &peer, &source, &req["typing"]);
    }
    if req["import"].is_object() {
        return importing::say(state, &peer, &source, &req["import"]);
    }
    if req["found"].is_object() {
        return adding::say(state, &peer, &source, &req["found"]);
    }
    let v = &req["link"];
    let time = |key: &str| v[key].as_i64().filter(|at| *at > 0);
    let state_now = state_of(v).ok_or_else(invalid)?;
    let link = Link { state: state_now, since: time("since_ms"), checked: time("checked_ms"), said: time("said_ms") };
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
            let note = json!({"source":source,"link":{"state":link.state,"since_ago_ms":ago(link.since),
                "checked_ago_ms":ago(link.checked),"said_ago_ms":ago(link.said)}});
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
            let Ok(source) = ident(&note, "source") else { continue };
            let app = app_id(&peer, source);
            if note["typing"].is_object() {
                news |= hear_writing(state, &app, &note["typing"]);
                continue;
            }
            if note["import"].is_object() {
                news |= importing::hear(state, &peer, source, &note["import"]);
                continue;
            }
            if note["find"].is_object() {
                adding::asked(state, &peer, source, &note["find"]);
                continue;
            }
            if note["found"].is_object() {
                news |= adding::found(state, &app, &note["found"]);
                continue;
            }
            let Some(said) = state_of(&note["link"]) else { continue };
            let linked = "SELECT 1 FROM szp_apps WHERE app=?1 AND linked=1";
            if !exists(state.store.connection(), linked, [&app]).unwrap_or(false) {
                continue;
            }
            let at = |key: &str| note["link"][key].as_i64().filter(|ago| *ago >= 0).map(|ago| now().saturating_sub(ago));
            let (since, checked) = (at("since_ago_ms"), at("checked_ago_ms"));
            let link = Link { state: said, since, checked, said: at("said_ago_ms") };
            let confirmed = link.checked.or(link.said).filter(|_| link.state == "ok");
            let before = state.connects.notes.heard.remove(&app);
            let went_on = before.as_ref().filter(|b| b.held.is_none() && b.link.state != "ok" && link.state != "ok");
            let began = went_on.map_or(link.since.unwrap_or(now()), |before| before.began);
            let same = before.as_ref().filter(|before| before.link.state == link.state);
            let said = same.map_or(now(), |before| before.said);
            let shown = before.as_ref().map_or("quiet", |before| before.shown);
            let (link_now, peer) = (link.clone(), peer.clone());
            let (gone, held) = (None, None);
            let current = true;
            let heard = Heard { peer, link: link_now, began, said, confirmed, current, shown, session: id, gone, held };
            state.connects.notes.heard.insert(app, heard);
            news |= before.is_none_or(|before| before.link != link);
        }
    }
    let mut notes = std::mem::take(&mut state.connects.notes);
    let held = notes.heard.len();
    notes.heard.retain(|_, heard| {
        if !state.sessions.map.contains_key(&heard.session) {
            heard.gone.get_or_insert_with(Instant::now);
        }
        let stays = if heard.link.state == "ok" { PASSED_ON } else { WRONG_STAYS };
        heard.gone.is_none_or(|at| at.elapsed() < stays)
    });
    news |= notes.heard.len() != held;
    for (app, heard) in &mut notes.heard {
        // Its computer sends a word once on each connection: one that answers and brings no other confirms this one.
        if heard.held.is_some() && !super::link::sure(state, &heard.peer) {
            heard.held = Some(Instant::now());
        }
        heard.held = heard.held.filter(|at| at.elapsed() < NEWER);
        let shown = match (heard.link.state, now() - heard.began) {
            _ if heard.held.is_some() => "quiet",
            ("ok", _) if !heard.current => "quiet",
            ("ok", _) => match heard.confirmed.map(|at| now() - at) {
                None | Some(0..=CONFIRMED) => "ok",
                Some(ago) if ago > CONFIRMED + PATIENT => "starting",
                Some(_) => "quiet", // also after the clock was set back
            },
            // Somebody whose own message waits wants to know why.
            (said, ..=PATIENT)
                if matches!(heard.shown, "starting" | "down") || chats::own_waits(state, Some(app), None) =>
            {
                said
            }
            (_, ..=PATIENT) => "quiet",
            (said, _) => said,
        };
        news |= std::mem::replace(&mut heard.shown, shown) != shown;
    }
    let writing = notes.writing.len();
    notes.writing.retain(|_, writes| writes.until > Instant::now());
    news |= notes.writing.len() != writing;
    state.connects.notes = notes;
    if news {
        state.changed();
    }
}

impl Notes {
    /// This device was away: what the apps said before may be over.
    pub(super) fn away(&mut self) {
        for heard in self.heard.values_mut() {
            (heard.held, heard.shown) = (Some(Instant::now()), "quiet");
            (heard.link.checked, heard.confirmed, heard.current) = (None, None, false); // hours ago, maybe
        }
    }
}

impl State {
    /// Every second.
    pub(in crate::service) fn notes_tick(&mut self) {
        let before = std::mem::replace(&mut self.connects.notes.at, now());
        // A phone's app in the background is told nothing (`send`), and everything once it is back.
        if self.phone_in_background() || !(0..=SLEPT).contains(&(now() - before)) {
            self.connects.notes.away();
        }
        hear(self);
        send(self);
        tell_writing(self);
        adding::tick(self);
        importing::tick(self);
    }
}

/// The app's own word, where nothing is wrong on the way to it. False: nothing is known, so nothing is shown. A word that
/// something is wrong doesn't stand against a message that came in after it (`came`), and that message alone is no
/// confirmation either.
pub(super) fn join(state: &State, app: &str, row: &mut Value, came: Option<i64>) -> bool {
    let Some(heard) = state.connects.notes.heard.get(app) else { return false };
    let link = &heard.link;
    row["state"] = json!(heard.shown);
    match heard.shown {
        "ok" => {
            if let Some(checked) = link.checked {
                row["checked_ms"] = json!(checked);
            }
        }
        "starting" | "down" if came.is_none_or(|came| came < heard.said) => {
            row["cause"] = json!("app");
            if let Some(since) = heard.confirmed.or(link.since).or((link.state == "starting").then_some(heard.began)) {
                row["since_ms"] = json!(since);
            }
        }
        _ => return false,
    }
    true
}

// Somebody writes. The same note both ways: `{"source","typing":{"thread","what":"text"|"voice"|"none","name"?}}`. Never over
// the relay, as between friends: when packets go would tell it.

fn note_writing(state: &mut State, peer: &str, source: &str, about: &Value) {
    let note = json!({"source":source,"typing":about}).to_string();
    for id in state.status_sessions() {
        if state.routes.asleep(id) {
            continue;
        }
        let Some(session) = state.sessions.map.get_mut(&id) else { continue };
        let relay = session.meta.race_route(&session.channel) == szfriends_core::wire::RouteMethod::Relay;
        if relay || session.conversation.as_deref() != Some(peer) {
            continue;
        }
        session.channel.send_note(note.clone().into_bytes(), monotonic_now());
        state.flush_writes(id);
    }
}

/// `plugin_note {peer_id, source, typing: {thread, what, name?}}`: somebody writes in the app over there.
fn say_writing(state: &mut State, peer: &str, source: &str, v: &Value) -> Answer {
    let what = ["text", "voice", "none"].into_iter().find(|what| v["what"] == *what).ok_or_else(invalid)?;
    let mut about = json!({"thread":ident(v, "thread")?,"what":what});
    if let Some(name) = more::line(v, "name", 120) {
        about["name"] = json!(name);
    }
    note_writing(state, peer, source, &about);
    Ok(json!({}))
}

fn newest(state: &State, app: &str, thread: &str) -> i64 {
    let c = state.store.connection();
    let sql = "SELECT COALESCE(max(seq),0) FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0";
    c.query_row(sql, [app, thread], |r| r.get(0)).unwrap_or(0)
}

/// On a device: from its linked app. At the app: from one of the person's devices.
fn hear_writing(state: &mut State, app: &str, v: &Value) -> bool {
    let Ok(thread) = ident(v, "thread") else { return false };
    let known = "SELECT 1 FROM szp_threads WHERE app=?1 AND thread=?2";
    let key = (app.to_owned(), thread.to_owned());
    let recording = match v["what"].as_str() {
        Some("text") => false,
        Some("voice") => true,
        _ => return state.connects.notes.writing.remove(&key).is_some(),
    };
    if state.connects.notes.writing.len() >= 256 || !exists(state.store.connection(), known, [app, thread]).unwrap_or(false) {
        return false;
    }
    let after = newest(state, app, thread);
    let name = more::line(v, "name", 120).unwrap_or_default();
    let writes = Writes { name: name.clone(), recording, until: Instant::now() + WRITES, after };
    let before = state.connects.notes.writing.insert(key, writes);
    before.is_none_or(|before| before.name != name || before.recording != recording || before.after != after)
}

/// For the chat's views: who writes there now. Only if the person lets others see it of them too.
pub(super) fn who_writes(state: &State, app: &str, thread: &str) -> Option<(String, bool)> {
    let writes = state.connects.notes.writing.get(&(app.to_owned(), thread.to_owned()))?;
    let there = state.shows_writing() && writes.until > Instant::now() && newest(state, app, thread) == writes.after;
    there.then(|| (writes.name.clone(), writes.recording))
}

/// For the app over there: the chats in which this device's person writes.
pub(super) fn writing(state: &State, peer: &str, source: &str) -> Vec<Value> {
    let app = app_id(peer, source);
    let there = state.connects.notes.writing.iter().filter(|((of, _), writes)| *of == app && writes.until > Instant::now());
    there.map(|((_, thread), writes)| json!({"thread_id":thread,"what":if writes.recording { "voice" } else { "text" }})).collect()
}

/// The person writes here, in a chat whose app can show that.
fn tell_writing(state: &mut State) {
    let now: BTreeMap<(String, String), bool> = state
        .writes_linked()
        .into_iter()
        .filter_map(|(chat, recording)| {
            let (app, thread) = chat.strip_prefix(REF)?.split_once(':')?;
            Some(((app.to_owned(), thread.to_owned()), recording))
        })
        .collect();
    let told = std::mem::take(&mut state.connects.notes.told);
    if now.is_empty() && told.is_empty() {
        return;
    }
    let mut kept = BTreeMap::new();
    let ended = told.keys().filter(|key| !now.contains_key(*key)).map(|key| (key.clone(), None)).collect::<Vec<_>>();
    for ((app, thread), recording) in ended.into_iter().chain(now.into_iter().map(|(key, recording)| (key, Some(recording)))) {
        let key = (app, thread);
        if let (Some(recording), Some((before, at))) = (recording, told.get(&key)) {
            if recording == *before && at.elapsed() < WRITES_AGAIN {
                kept.insert(key, (recording, *at));
                continue;
            }
        }
        let c = state.store.connection();
        let of = "SELECT a.peer,a.source FROM szp_apps a JOIN szp_threads t ON t.app=a.app WHERE a.app=?1 AND a.linked=1
            AND t.thread=?2 AND t.outgoing=0 AND instr(t.extra,'\"typing\"')>0";
        let of: Option<(String, String)> =
            c.query_row(of, [&key.0, &key.1], |r| Ok((r.get(0)?, r.get(1)?))).optional().unwrap_or_default();
        let Some((peer, source)) = of else { continue };
        let what = match recording {
            Some(true) => "voice",
            Some(false) => "text",
            None => "none",
        };
        note_writing(state, &peer, &source, &json!({"thread":key.1,"what":what}));
        if let Some(recording) = recording {
            kept.insert(key, (recording, Instant::now()));
        }
    }
    state.connects.notes.told = kept;
}
