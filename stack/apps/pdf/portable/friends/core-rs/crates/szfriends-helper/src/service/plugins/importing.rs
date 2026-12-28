//! Older messages that a linked app takes from the person's phone (PROTOCOL.md § Bringing older messages): what the app
//! offers and where it stands is kept, as its newest record says it; the checks, the start and the numbers of the moment
//! travel as notes over a live session and are held in memory only.
use super::chats::{act, unknown, App};
use super::*;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use szfriends_core::presentation::{ImportNews, SnapshotBuilder};
use szfriends_core::session::monotonic_now;

pub(in crate::service) const CAPABILITY: &str = "history_import";
/// Before the app's ID, as the thread of its notification.
pub(in crate::service) const THREAD: &str = "import:";
/// Only there an app can be opened.
const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));
const IPHONE: bool = cfg!(target_os = "ios");
/// What was heard with a check open counts as long as this, and the checks are over this long after the last question.
const FRESH: Duration = Duration::from_secs(8);
const LOOKS: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_secs(2);
/// A start that the computer said nothing about in this time didn't begin.
const START: Duration = Duration::from_secs(20);
/// One try to reach the computer.
const REACH: Duration = Duration::from_secs(2);
const TOLD_WITHIN: i64 = 24 * 3600 * 1000;
const WAYS: [&str; 4] = ["wifi", "hotspot", "other_phone", "direct"];
const STATES: [&str; 9] = ["none", "waiting", "running", "quiet", "ended", "interrupted", "expired", "reading", "done"];
const REASONS: [&str; 6] = ["phone_network", "computer_network", "computer_slept", "computer_vpn", "full", "by_person"];
const OLDER: [&str; 3] = ["chats_done", "chats_open", "messages_added"];
const CHECKS: [&str; 5] = ["chat", "signed_in", "room", "computer_vpn", "busy"];

// `said`: the app's record. `seen`: the run whose page was closed here, `later`: the offer. `answered`: the run that the
// person answered here. `mine`: the run that was started here. `posted`: the notification shown here.
pub(super) const SCHEMA: &str = "
CREATE TABLE szp_imports(app TEXT PRIMARY KEY NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,rev INTEGER NOT NULL,
 said TEXT NOT NULL,since INTEGER NOT NULL,worked INTEGER NOT NULL DEFAULT 0,seen TEXT NOT NULL DEFAULT '',
 later INTEGER NOT NULL DEFAULT 0,answered TEXT NOT NULL DEFAULT '',mine TEXT NOT NULL DEFAULT '',
 posted TEXT NOT NULL DEFAULT '');";
pub(super) const CARRIED: &[&str] = &["\"history_import\":{"];

#[derive(Default)]
pub(super) struct Importing {
    /// On a device, by app.
    here: BTreeMap<String, Here>,
    /// The first message of an app that came, by app.
    began: std::cell::RefCell<BTreeMap<String, i64>>,
    /// Beside the app, by app and device: what the pages there ask for.
    asks: BTreeMap<String, Asks>,
}

#[derive(Default)]
struct Here {
    look: Option<Look>,
    start: Option<Start>,
    /// The start that didn't begin, and why.
    refused: Option<(String, String)>,
    /// The newest check of the computer.
    check: Option<(Instant, Value)>,
    /// The numbers of a run, by its ID.
    now: Option<(String, Value)>,
    room: Option<i64>,
    reach: Arc<Mutex<Reach>>,
    /// The way for which all was ready, and when; or what was missing.
    ready: Option<(Instant, String, Option<&'static str>)>,
}

struct Look {
    way: &'static str,
    first: bool,
    began: Instant,
    asked: Instant,
    said: Option<Instant>,
}

struct Start {
    id: String,
    note: Value,
    began: Instant,
    said: Option<Instant>,
}

#[derive(Default)]
struct Reach {
    trying: bool,
    /// The addresses that were tried, whether one answered, and when.
    tried: Option<(Vec<IpAddr>, bool, Instant)>,
    got_through: Option<Instant>,
}

#[derive(Default)]
struct Asks {
    look: Option<(Value, Instant)>,
    start: Option<(Value, Instant)>,
}

// The app's record.

fn one_of<const N: usize>(v: &Value, all: [&'static str; N]) -> Option<&'static str> {
    all.into_iter().find(|one| v == one)
}

fn lines(v: &Value) -> Vec<String> {
    let all = v.as_array().into_iter().flatten().take(8);
    all.filter_map(|one| more::line(&json!({"t":one}), "t", 200)).collect()
}

/// The words of one language, or what differs on an iPhone.
fn words(v: &Value) -> Value {
    let mut out = json!({});
    for key in ["first", "others", "one", "help"] {
        if v[key].is_array() {
            out[key] = json!(lines(&v[key]));
        }
    }
    if let Some(page) = more::line(v, "page", 200) {
        out["page"] = json!(page);
    }
    out
}

fn offered(v: &Value) -> Option<Value> {
    let mut all = json!({});
    for (language, said) in v["words"].as_object()?.iter().take(20).filter(|(key, _)| key.len() <= 35) {
        let mut one = words(said);
        if said["iphone"].is_object() {
            one["iphone"] = words(&said["iphone"]);
        }
        all[language.to_lowercase()] = one;
    }
    if !all["en"]["first"].is_array() {
        return None;
    }
    let ways: Vec<&str> = WAYS.into_iter().filter(|way| v["ways"].as_array().is_some_and(|ways| ways.iter().any(|one| one == way))).collect();
    let mut out = json!({"place":one_of(&v["place"], ["server"]).unwrap_or("computer"),"ways":ways,
        "needs_chat":v["needs_chat"] == true,"words":all});
    if let Some(open) = needs::opens(&v["open"]) {
        out["open"] = json!(open);
    }
    Some(out)
}

/// What the app's record says of it. The newest counts, in whatever order they come.
pub(super) fn take(c: &Connection, app: &str, v: &Value) -> Result<()> {
    let time = |key: &str| v[key].as_i64().filter(|at| *at > 0);
    let Some(rev) = time("rev").filter(|at| *at <= now() + 300_000) else { return Ok(()) };
    let mut said = json!({"state":one_of(&v["state"], STATES).unwrap_or("none")});
    // Without a word that we know, there is nothing to begin and nothing to show.
    if let Some(offer) = offered(&v["offer"]) {
        said["offer"] = offer;
    }
    if let Ok(id) = token(v, "id") {
        said["id"] = json!(id);
        said["first"] = json!(v["first"] == true);
        if let Some(way) = one_of(&v["way"], WAYS) {
            said["way"] = json!(way);
        }
        if let Ok(thread) = ident(v, "thread_id") {
            said["thread"] = json!(thread);
        }
        if let Some(reason) = one_of(&v["reason"], REASONS) {
            said["reason"] = json!(reason);
        }
        for (key, name) in [("since_ms", "since"), ("offer_ends_ms", "offer_ends"), ("received", "received"), ("chats", "chats"), ("room_low", "room_low")] {
            if let Some(n) = v[key].as_i64().filter(|n| *n >= 0) {
                said[name] = json!(n);
            }
        }
    } else {
        said["state"] = json!("none");
    }
    // What goes on being read further back, days after a copy, also while a later one runs or came to nothing.
    let older = OLDER.map(|key| v["older"][key].as_i64().filter(|n| *n >= 0));
    if let [Some(done), Some(open), Some(added)] = older {
        said["older"] = json!({OLDER[0]:done,OLDER[1]:open,OLDER[2]:added});
    }
    // 2: a later copy, for which the person chose the chats. The first one is of one chat.
    let worked = i64::from(said["state"] == "done" && said["chats"] != 0) * if said["first"] == false { 2 } else { 1 };
    // The phone came back within the same run: what was answered or closed was about its end.
    let on = ["waiting", "running", "quiet"].iter().any(|state| said["state"] == *state);
    c.execute(
        "INSERT INTO szp_imports(app,rev,said,since,worked) VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO UPDATE SET
        rev=excluded.rev,said=excluded.said,worked=max(worked,excluded.worked),
        answered=CASE WHEN ?6 THEN '' ELSE answered END,seen=CASE WHEN ?6 AND instr(said,'\"state\":\"ended\"')+
        instr(said,'\"state\":\"interrupted\"')>0 THEN '' ELSE seen END WHERE excluded.rev>rev",
        params![app, rev, said.to_string(), now(), worked, on],
    )
    .map_err(internal)?;
    Ok(())
}

// What it is now.

struct Kept {
    rev: i64,
    said: Value,
    since: i64,
    worked: bool,
    /// A later copy did.
    all: bool,
    seen: String,
    later: bool,
    answered: String,
    mine: String,
}

fn known(c: &Connection) -> bool {
    exists(c, "SELECT 1 FROM sqlite_master WHERE name='szp_imports'", []).unwrap_or(false)
}

/// Only for an app that offers it.
fn kept(c: &Connection, app: &str) -> Result<Option<Kept>> {
    let sql = "SELECT rev,said,since,worked,seen,later,answered,mine FROM szp_imports WHERE app=?1";
    let found = c
        .query_row(sql, [app], |r| {
            Ok(Kept {
                rev: r.get(0)?,
                said: serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or_default(),
                since: r.get(2)?,
                worked: r.get(3)?,
                all: r.get::<_, i64>(3)? > 1,
                seen: r.get(4)?,
                later: r.get(5)?,
                answered: r.get(6)?,
                mine: r.get(7)?,
            })
        })
        .optional()
        .map_err(internal)?;
    Ok(found.filter(|kept| kept.said["offer"].is_object()))
}

/// Whether nothing came for this chat from before its app was connected, though the app can still bring it: `oldest` is
/// the time of the chat's first message here. `history` says nothing of it: a new device gets everything so. After a copy
/// of what the person chose a chat has what they wanted. Not where they deleted it, nor for a contact added or let in here.
pub(super) fn lacks_older(state: &State, app: &App, thread: &str, oldest: i64) -> bool {
    const DAY: f64 = 24.0 * 3600.0;
    let (c, id) = (state.store.connection(), app.facts.id.as_str());
    let new = "SELECT 1 FROM szp_adds WHERE app=?1 AND thread=?2 AND state='accepted' UNION ALL SELECT 1 FROM szp_requests WHERE app=?1 AND thread=?2";
    let whole = |kept: &Kept| kept.all || kept.worked && kept.said["state"] == "done" && kept.said["chats"] != 0 && kept.said["first"] == false;
    let can_come = known(c) && matches!(kept(c, id), Ok(Some(kept)) if !whole(&kept));
    if !can_come || exists(c, new, [id, thread]).unwrap_or(true) || chats::was_deleted(state, app, thread) {
        return false;
    }
    // Of this app alone: others can come through the same computer. There can be many messages, so its first is kept.
    let mut began = state.connects.importing.began.borrow_mut();
    let first = "SELECT i.seq,m.sent_at FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE i.app=?1 AND i.seq=?2";
    let find = "SELECT i.seq,min(m.sent_at) FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE i.app=?1";
    let row = |r: &rusqlite::Row| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?));
    let held = began.get(id).and_then(|seq| c.query_row(first, params![id, seq], row).ok());
    let Some((seq, at)) = held.or_else(|| c.query_row(find, [id], row).ok()) else { return false };
    began.insert(id.to_owned(), seq);
    oldest as f64 / 1000.0 > at - DAY
}

/// The state that counts here, with the ID of its run: a start that is on its way comes before what was.
fn stands<'v>(kept: &'v Kept, here: Option<&'v Here>) -> (&'v str, &'v str) {
    let id = kept.said["id"].as_str().unwrap_or("");
    match here.and_then(|here| here.start.as_ref()) {
        Some(start) if start.id != id => ("checking", &start.id),
        _ => (kept.said["state"].as_str().unwrap_or("none"), id),
    }
}

fn busy(state: &str) -> bool {
    ["checking", "waiting", "running", "quiet", "reading"].contains(&state)
}

/// The words for this device: for the first chat, for the others, or for one chat.
fn describe_words(row: &mut Value, offer: &Value, locale: &str, first: bool, chat: Option<&str>) {
    let locale = locale.replace('_', "-").to_lowercase();
    let mut names: Vec<&str> = vec![];
    let mut rest = locale.as_str();
    loop {
        names.push(rest);
        // Taiwan and Hong Kong write the traditional signs, whether their system says so or not.
        if rest.starts_with("zh") && ["-tw", "-hk", "-mo"].iter().any(|place| rest.ends_with(place)) {
            names.push("zh-hant");
        }
        let Some((shorter, _)) = rest.rsplit_once('-') else { break };
        rest = shorter;
    }
    names.push("en");
    let Some(said) = names.into_iter().map(|name| &offer["words"][name]).find(|said| said["first"].is_array()) else { return };
    let get = |key: &str| Some(&said["iphone"][key]).filter(|v| IPHONE && !v.is_null()).unwrap_or(&said[key]);
    let steps = match chat.filter(|_| get("one").is_array()) {
        Some(chat) => {
            let named = get("one").as_array().into_iter().flatten().filter_map(Value::as_str);
            json!(named.map(|line| line.replace("{chat}", chat)).collect::<Vec<_>>())
        }
        None if !first && get("others").is_array() => get("others").clone(),
        None => get("first").clone(),
    };
    row["steps"] = steps;
    row["help"] = if get("help").is_array() { get("help").clone() } else { json!([]) };
    if get("page").is_string() {
        row["page"] = get("page").clone();
    }
}

/// The app's row. `chat`: the one that is asked about, if any. `moment`: with the numbers of now.
fn row(state: &State, app: &App, kept: &Kept, locale: &str, chat: Option<&str>, moment: bool) -> Result<Value> {
    let c = state.store.connection();
    let id = app.facts.id.as_str();
    let here = state.connects.importing.here.get(id);
    let (offer, (stands, run)) = (&kept.said["offer"], stands(kept, here));
    let starting = stands == "checking";
    let thread = match here.and_then(|here| here.start.as_ref()).filter(|_| starting) {
        Some(start) => start.note["thread"].as_str(),
        None => kept.said["thread"].as_str(),
    };
    // A computer that has no Wi-Fi can't join a phone's hotspot.
    let check = here.and_then(|here| here.check.as_ref()).map(|(_, check)| check);
    let mut ways = offer["ways"].clone();
    if let Some(ways) = ways.as_array_mut().filter(|_| check.is_some_and(|check| check["wifi"] == false)) {
        ways.retain(|way| way != "hotspot");
    }
    let first = match stands {
        "none" => !kept.worked,
        "checking" => here.and_then(|here| here.start.as_ref()).is_some_and(|start| start.note["first"] == true),
        _ => kept.said["first"] == true,
    };
    let mut out = json!({"app_id":id,"app_name":app.facts.name,"rev":kept.rev,"state":stands,"first":first,
        "place":offer["place"],"ways":ways});
    if kept.said["older"].is_object() {
        out["older"] = kept.said["older"].clone();
    }
    if !run.is_empty() {
        out["id"] = json!(run);
        if !starting {
            for (key, name) in [("since", "since_ms"), ("way", "way"), ("reason", "reason"), ("received", "received_bytes"), ("chats", "chats_filled")] {
                if !kept.said[key].is_null() {
                    out[name] = kept.said[key].clone();
                }
            }
            if stands == "waiting" && kept.said["offer_ends"].is_i64() {
                out["offer_ends_ms"] = kept.said["offer_ends"].clone();
            }
            if stands == "ended" && kept.answered == run {
                out["answered"] = json!(true);
            }
        } else if let Some(start) = here.and_then(|here| here.start.as_ref()) {
            out["way"] = start.note["way"].clone();
        }
        if let Some(thread) = thread {
            out["conversation_id"] = json!(chats::reference(id, thread));
        }
    }
    if let Some((_, now)) = here.filter(|_| moment).and_then(|here| here.now.as_ref()).filter(|(of, _)| of == run) {
        for (key, name) in [("received", "received_bytes"), ("chats", "chats_filled")] {
            if now[key].is_i64() {
                out[name] = now[key].clone();
            }
        }
    }
    if let Some(room) = here.filter(|_| moment).and_then(|here| here.room) {
        out["room_bytes"] = json!(room);
    }
    if let Some((id, why)) = here.and_then(|here| here.refused.as_ref()).filter(|_| !busy(stands)) {
        for of_the_last in ["id", "since_ms", "way", "reason", "received_bytes", "chats_filled", "answered", "conversation_id"] {
            out.as_object_mut().map(|out| out.remove(of_the_last));
        }
        out["refused"] = json!({"id":id,"why":why});
        out["state"] = json!("none");
        out["first"] = json!(!kept.worked);
    }
    if stands == "none" && kept.later || !run.is_empty() && kept.seen == run {
        out["seen"] = json!(true);
    }
    if !busy(stands) && ways_left(&out) {
        out["can_start"] = json!(true);
    }
    if offer["needs_chat"] == true && !kept.worked {
        out["needs_chat"] = json!(true);
    }
    let loading = !exists(c, "SELECT 1 FROM szp_members WHERE app=?1 AND thread=?2", [id, contacts::CONTACTS])?;
    out["contacts"] = json!(if loading { "loading" } else { "ready" });
    if loading {
        out["contacts_since_ms"] = json!(kept.since);
    }
    if PHONE && offer["open"].is_string() {
        out["open"] = offer["open"].clone();
    }
    // The run's own chat, or the one asked about before there is a run.
    let of_run = thread.filter(|_| busy(stands)).map(|thread| chats::reference(id, thread));
    let title = match of_run.as_deref().or(chat) {
        Some(chat) => chats::shown(state, chat)?.map(|chat| chat.title),
        None => None,
    };
    let first = if busy(stands) { first } else { !kept.worked };
    describe_words(&mut out, offer, locale, first, title.as_deref());
    Ok(out)
}

fn ways_left(row: &Value) -> bool {
    row["ways"].as_array().is_some_and(|ways| !ways.is_empty())
}

/// Beside the rows of the chat list.
pub(super) fn describe(state: &State, builder: &SnapshotBuilder, list: &mut Value) {
    if !builder.audience().has(CAPABILITY) || !known(state.store.connection()) {
        return;
    }
    let mut rows = vec![];
    for app in chats::linked_apps(state, None).unwrap_or_default() {
        if let Ok(Some(kept)) = kept(state.store.connection(), &app.facts.id) {
            rows.extend(row(state, &app, &kept, &builder.audience().locale, None, false).ok());
        }
    }
    if !rows.is_empty() {
        list["history_import"] = json!(rows);
    }
}

// The calls.

fn wrong(field: &'static str) -> IntentError {
    IntentError::field("invalid_field", field)
}

/// `import_state`, `import_start`, `import_answer`, `import_left`, `import_seen`: only from the person's own app.
pub(in crate::service) fn intent(state: &mut State, client: u64, kind: &str, req: &Value) -> Answer {
    let own = state.clients.get(&client).is_some_and(|c| c.is_chat_app() && c.audience.has(CAPABILITY));
    if !own || state.removed_computer() {
        return Err(IntentError::new("not_allowed"));
    }
    sync(state.store.connection())?;
    let id = ident(req, "app_id").map_err(|_| wrong("app_id"))?;
    let app = chats::linked_apps(state, Some(id))?.pop().ok_or_else(|| IntentError::field("not_found", "app_id"))?;
    let kept = kept(state.store.connection(), id)?.ok_or_else(|| IntentError::new("unavailable"))?;
    let chat = match &req["conversation_id"] {
        Value::Null => None,
        chat => {
            let thread = chat.as_str().and_then(|chat| chat.strip_prefix(REF)?.strip_prefix(id)?.strip_prefix(':'));
            let thread = thread.filter(|thread| !thread.is_empty() && *thread != contacts::CONTACTS).ok_or_else(|| wrong("conversation_id"))?;
            let chat = chats::reference(id, thread);
            chats::shown(state, &chat)?.ok_or_else(|| IntentError::field("not_found", "conversation_id"))?;
            Some((chat, thread.to_owned()))
        }
    };
    match kind {
        "import_state" => look(state, client, &app, &kept, chat, req),
        "import_start" => start(state, &app, &kept, chat, req),
        "import_answer" | "import_left" => answer(state, &app, &kept, kind, req),
        "import_seen" => {
            let c = state.store.connection();
            match &req["import_id"] {
                Value::Null => c.execute("UPDATE szp_imports SET later=1 WHERE app=?1", [id]),
                _ => {
                    let run = token(req, "import_id").map_err(|_| wrong("import_id"))?;
                    if let Some(here) = state.connects.importing.here.get_mut(id) {
                        here.refused.take_if(|(of, _)| *of == run);
                    }
                    c.execute("UPDATE szp_imports SET seen=?2 WHERE app=?1", [id, &run])
                }
            }
            .map_err(internal)?;
            state.changed();
            Ok(json!({}))
        }
        _ => Err(unknown()),
    }
}

fn look(state: &mut State, client: u64, app: &App, kept: &Kept, chat: Option<(String, String)>, req: &Value) -> Answer {
    let id = app.facts.id.clone();
    let locale = state.clients.get(&client).map(|c| c.audience.locale.clone()).unwrap_or_default();
    let chat = chat.as_ref().map(|(chat, _)| chat.as_str());
    let v = &req["check"];
    if !v.is_object() {
        return row(state, app, kept, &locale, chat, true);
    }
    let way = one_of(&v["way"], WAYS).filter(|way| kept.said["offer"]["ways"].as_array().is_some_and(|ways| ways.iter().any(|one| one == way)));
    let way = way.ok_or_else(|| wrong("check.way"))?;
    let first = v["first"].as_bool().unwrap_or(!kept.worked);
    let here = state.connects.importing.here.entry(id.clone()).or_default();
    let clock = Instant::now();
    match &mut here.look {
        Some(look) if look.way == way && look.first == first && look.asked.elapsed() < LOOKS => look.asked = clock,
        look => {
            *look = Some(Look { way, first, began: clock, asked: clock, said: None });
            here.check = None;
            here.reach = Default::default();
        }
    }
    let fresh = here.look.as_ref().is_some_and(|look| look.said.is_none());
    if fresh && !tell(state, app) {
        // The computer isn't connected now: look for it at once.
        state.schedule_reconsider_after(0.0);
        state.reach_online();
    }
    let platform = &state.routes.platform;
    let known = |key: &str, else_: Option<bool>| v[key].as_bool().or(else_);
    let phone = Phone { wifi: known("wifi", platform.wifi), vpn: known("vpn", platform.vpn.is_some().then_some(true)), may_look: known("may_look", None) };
    let needs_chat = kept.said["offer"]["needs_chat"] == true && !kept.worked && chat.is_none();
    let here = state.connects.importing.here.get_mut(&id).ok_or_else(|| IntentError::new("internal"))?;
    let (checks, missing) = here.checks(way, needs_chat, &phone);
    here.ready = Some((clock, way.to_owned(), missing));
    let mut out = row(state, app, kept, &locale, chat, true)?;
    out["checks"] = json!(checks);
    out["ready"] = json!(missing.is_none());
    Ok(out)
}

/// What only the app knows of this phone.
struct Phone {
    wifi: Option<bool>,
    vpn: Option<bool>,
    may_look: Option<bool>,
}

impl Here {
    /// The checks in their order up to the first that isn't good, and its name.
    fn checks(&mut self, way: &str, needs_chat: bool, phone: &Phone) -> (Vec<Value>, Option<&'static str>) {
        let mut out = vec![];
        let began = self.look.as_ref().map_or_else(Instant::now, |look| look.began);
        let heard = self.check.as_ref().filter(|(at, _)| at.elapsed() < FRESH).map(|(_, check)| check.clone());
        let Some(check) = heard else {
            let state = if began.elapsed() < FRESH { "looking" } else { "missing" };
            return (vec![json!({"check":"computer","state":state})], Some("computer"));
        };
        out.push(json!({"check":"computer","state":"ok"}));
        let mut room = json!({"check":"room","state":"ok"});
        for key in ["free", "needed"] {
            if check[key].is_i64() {
                room[format!("{key}_bytes")] = check[key].clone();
            }
        }
        let small = check["free"].as_i64().zip(check["needed"].as_i64()).is_some_and(|(free, needed)| free < needed);
        let mut facts = vec![
            ("chat", !needs_chat, json!({})),
            ("signed_in", check["signed_in"] != false, json!({})),
            ("room", !small, room),
            ("computer_vpn", check["vpn"] != true, json!({})),
        ];
        // With the hotspot on, a phone usually isn't on a Wi-Fi.
        if way == "wifi" {
            facts.push(("wifi", phone.wifi != Some(false), json!({})));
        }
        if matches!(way, "wifi" | "hotspot") {
            facts.push(("may_look", phone.may_look != Some(false), json!({})));
        }
        for (name, good, mut one) in facts {
            // Only what somebody has to do is worth a line of its own.
            if good && matches!(name, "chat" | "may_look") {
                continue;
            }
            one["check"] = json!(name);
            one["state"] = json!(if good { "ok" } else { "missing" });
            out.push(one);
            if !good {
                return (out, Some(name));
            }
        }
        let (name, state) = match way {
            "other_phone" => ("other_phone", if check["other_phone"] == true { "ok" } else { "missing" }),
            "direct" => return (out, None),
            _ => self.reached(way, &check, phone),
        };
        let mut last = json!({"check":name,"state":state});
        if name == "other_phone" {
            let web = |page: &&str| page.starts_with("http://") || page.starts_with("https://");
            let page = check["page"].as_str().filter(web).filter(|page| page.len() <= 300 && !page.chars().any(char::is_control));
            if let Some(page) = page {
                last["other_phone_page"] = json!(page);
            }
        }
        out.push(last);
        (out, (state != "ok").then_some(name))
    }

    /// Whether this phone gets through to the computer, and if not, the likeliest cause. Tries again meanwhile.
    fn reached(&mut self, way: &str, check: &Value, phone: &Phone) -> (&'static str, &'static str) {
        try_to_reach(&self.reach, check);
        let reach = self.reach.lock().unwrap_or_else(|e| e.into_inner());
        let name = if way == "hotspot" { "joined" } else { "reached" };
        if reach.got_through.is_some_and(|at| at.elapsed() < FRESH) {
            return (name, "ok");
        }
        let Some((addresses, ..)) = reach.tried.as_ref().filter(|(_, through, at)| !through && at.elapsed() < FRESH) else {
            return (name, "looking");
        };
        if way == "hotspot" {
            return (name, "missing");
        }
        if phone.vpn == Some(true) {
            return ("phone_vpn", "missing");
        }
        (if addresses.iter().any(|to| near(*to)) { "kept_apart" } else { "other_network" }, "missing")
    }
}

/// An address in a home network. The person's phone is sent nowhere else.
fn at_home(to: IpAddr) -> bool {
    match to {
        IpAddr::V4(to) => to.is_private() || to.is_link_local(),
        IpAddr::V6(to) => (to.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Whether this device would go to `to` from an address of the same range. Sends nothing.
fn near(to: IpAddr) -> bool {
    let from = || -> std::io::Result<IpAddr> {
        let socket = UdpSocket::bind(if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
        socket.connect((to, 9))?;
        Ok(socket.local_addr()?.ip())
    };
    match (from(), to) {
        (Ok(IpAddr::V4(from)), IpAddr::V4(to)) => from.octets()[..3] == to.octets()[..3],
        (Ok(IpAddr::V6(from)), IpAddr::V6(to)) => from.segments()[..4] == to.segments()[..4],
        _ => false,
    }
}

/// Tries all addresses at once, beside everything else, if no try is on its way and the last one isn't new.
fn try_to_reach(reach: &Arc<Mutex<Reach>>, check: &Value) {
    let said = |key: &str| check[key].as_str().filter(|s| (16..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()));
    let port = check["port"].as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port >= 1024);
    let (Some(word), Some(answer), Some(port)) = (said("word"), said("answer"), port) else { return };
    let addresses: Vec<IpAddr> = check["addresses"].as_array().into_iter().flatten().filter_map(|one| one.as_str()?.parse().ok()).filter(|to| at_home(*to)).take(6).collect();
    {
        let mut held = reach.lock().unwrap_or_else(|e| e.into_inner());
        if held.trying || held.tried.as_ref().is_some_and(|(_, _, at)| at.elapsed() < Duration::from_millis(1500)) {
            return;
        }
        held.trying = true;
    }
    let (reach, word, answer) = (reach.clone(), format!("{word}\n"), format!("{answer}\n"));
    std::thread::spawn(move || {
        let tries: Vec<_> = addresses
            .iter()
            .map(|to| {
                let (to, word, answer) = (SocketAddr::new(*to, port), word.clone(), answer.clone());
                std::thread::spawn(move || answers(to, &word, &answer).unwrap_or(false))
            })
            .collect();
        // All of them are waited for: each ends by itself.
        let through = tries.into_iter().map(|one| one.join().unwrap_or(false)).fold(false, |any, one| any | one);
        let mut held = reach.lock().unwrap_or_else(|e| e.into_inner());
        held.trying = false;
        held.tried = Some((addresses, through, Instant::now()));
        if through {
            held.got_through = Some(Instant::now());
        }
    });
}

fn answers(to: SocketAddr, word: &str, answer: &str) -> std::io::Result<bool> {
    let end = Instant::now() + REACH;
    let mut stream = TcpStream::connect_timeout(&to, REACH)?;
    stream.set_write_timeout(Some(REACH))?;
    stream.write_all(word.as_bytes())?;
    let mut heard = vec![];
    while heard.len() < answer.len() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        stream.set_read_timeout(Some(left))?;
        let mut some = [0; 80];
        let n = stream.read(&mut some)?;
        if n == 0 {
            return Ok(false);
        }
        heard.extend_from_slice(&some[..n]);
    }
    Ok(heard == answer.as_bytes())
}

fn start(state: &mut State, app: &App, kept: &Kept, chat: Option<(String, String)>, req: &Value) -> Answer {
    let id = app.facts.id.clone();
    let way = one_of(&req["way"], WAYS).ok_or_else(|| wrong("way"))?;
    let first = req["first"].as_bool().ok_or_else(|| wrong("first"))?;
    let here = state.connects.importing.here.entry(id.clone()).or_default();
    let (stands, run) = stands(kept, Some(here));
    if busy(stands) {
        let mut error = IntentError::new("busy");
        error.details.insert("id".into(), json!(run));
        return Err(error);
    }
    let not_ready = |check: Option<&str>| {
        let mut error = IntentError::new("not_ready");
        if let Some(check) = check {
            error.details.insert("check".into(), json!(check));
        }
        error
    };
    if kept.said["offer"]["needs_chat"] == true && !kept.worked && chat.is_none() {
        return Err(not_ready(Some("chat")));
    }
    match here.ready.take() {
        Some((at, checked, None)) if at.elapsed() < LOOKS && checked == way => {}
        Some((at, checked, missing)) if at.elapsed() < LOOKS && checked == way => return Err(not_ready(missing)),
        _ => return Err(not_ready(None)),
    }
    let new = media::new_id();
    let mut note = json!({"id":new,"way":way,"first":first});
    if let Some((_, thread)) = chat {
        note["thread"] = json!(thread);
    }
    here.refused = None;
    here.now = None;
    here.start = Some(Start { id: new.clone(), note, began: Instant::now(), said: None });
    let c = state.store.connection();
    c.execute("UPDATE szp_imports SET mine=?2 WHERE app=?1", [&id, &new]).map_err(internal)?;
    tell(state, app);
    state.changed();
    Ok(json!({"id":new}))
}

fn answer(state: &mut State, app: &App, kept: &Kept, kind: &str, req: &Value) -> Answer {
    let id = app.facts.id.as_str();
    let run = token(req, "import_id").map_err(|_| wrong("import_id"))?;
    let (stands, now) = stands(kept, state.connects.importing.here.get(id));
    let left = kind == "import_left";
    let fits = if left { ["running", "quiet", "interrupted", "ended"].contains(&stands) } else { stands == "ended" };
    if now != run || !fits {
        return Err(IntentError::new("stale"));
    }
    let text = match req["finished"].as_bool() {
        _ if left => "left",
        Some(true) => "finished",
        Some(false) => "again",
        None => return Err(wrong("finished")),
    };
    if !left {
        if kept.answered == run {
            return Ok(json!({}));
        }
    }
    act(state, id, contacts::CONTACTS, &run, "import_answer", json!({"text":text}), &media::new_id())?;
    if !left {
        let c = state.store.connection();
        c.execute("UPDATE szp_imports SET answered=?2 WHERE app=?1", [id, &run]).map_err(internal)?;
    }
    state.changed();
    Ok(json!({}))
}

// Notes of the moment, on a device.

fn send(state: &mut State, peer: &str, note: &Value) -> bool {
    let note = note.to_string();
    let mut went = false;
    for id in state.status_sessions() {
        let Some(session) = state.sessions.map.get_mut(&id).filter(|s| s.conversation.as_deref() == Some(peer)) else { continue };
        went |= session.channel.send_note(note.as_bytes().to_vec(), monotonic_now());
        state.flush_writes(id);
    }
    went
}

/// Says what the page here asks for. False: the computer isn't connected.
fn tell(state: &mut State, app: &App) -> bool {
    let id = app.facts.id.as_str();
    let Some(here) = state.connects.importing.here.get(id) else { return false };
    let mut ask = json!({});
    if let Some(look) = &here.look {
        ask["look"] = json!({"way":look.way,"first":look.first});
    }
    if let Some(start) = &here.start {
        ask["start"] = start.note.clone();
    }
    let went = send(state, &app.peer, &json!({"source":app.facts.source,"import":ask}));
    if let Some(here) = state.connects.importing.here.get_mut(id).filter(|_| went) {
        let clock = Some(Instant::now());
        here.look.iter_mut().for_each(|look| look.said = clock);
        here.start.iter_mut().for_each(|start| start.said = clock);
    }
    went
}

/// Every second.
pub(super) fn tick(state: &mut State) {
    state.connects.importing.asks.retain(|_, asks| {
        asks.look.take_if(|(_, at)| at.elapsed() >= LOOKS);
        asks.start.take_if(|(_, at)| at.elapsed() >= FRESH);
        asks.look.is_some() || asks.start.is_some()
    });
    let mut news = false;
    let mut due = vec![];
    for (id, here) in &mut state.connects.importing.here {
        here.look.take_if(|look| look.asked.elapsed() >= LOOKS);
        if here.start.as_ref().is_some_and(|start| start.began.elapsed() >= START) {
            here.refused = here.start.take().map(|start| (start.id, "no_answer".to_owned()));
            news = true;
        }
        let last = [here.look.as_ref().map(|look| look.said), here.start.as_ref().map(|start| start.said)];
        if last.into_iter().flatten().any(|said| said.is_none_or(|at| at.elapsed() >= AGAIN)) {
            due.push(id.clone());
        }
    }
    for id in due {
        if let Some(app) = chats::linked_apps(state, Some(&id)).ok().and_then(|mut found| found.pop()) {
            tell(state, &app);
        }
    }
    if news {
        state.changed();
    }
}

/// A record came: a start that it speaks of has begun.
pub(in crate::service) fn settle(state: &mut State) {
    if state.connects.importing.here.values().all(|here| here.start.is_none() && here.refused.is_none()) {
        return;
    }
    let ids: Vec<String> = state.connects.importing.here.keys().cloned().collect();
    for id in ids {
        let Ok(Some(kept)) = kept(state.store.connection(), &id) else { continue };
        let Some(here) = state.connects.importing.here.get_mut(&id) else { continue };
        if let Some(run) = kept.said["id"].as_str().filter(|_| kept.said["state"] != "none") {
            here.start.take_if(|start| start.id == run);
            here.refused.take_if(|(of, _)| of == run);
        }
    }
}

/// `{"source","import"}` from the app over there.
fn heard(state: &mut State, app: &str, v: &Value) -> bool {
    if !kept(state.store.connection(), app).is_ok_and(|kept| kept.is_some()) {
        return false;
    }
    let here = state.connects.importing.here.entry(app.to_owned()).or_default();
    if v["check"].is_object() {
        here.check = Some((Instant::now(), v["check"].clone()));
    }
    if let Some(room) = v["room"].as_i64().or(v["check"]["free"].as_i64()).filter(|n| *n >= 0) {
        here.room = Some(room);
    }
    if v["begins"] == true {
        // It is on it, and takes longer: the time for its answer begins anew.
        if let Some(start) = here.start.as_mut().filter(|start| v["id"] == start.id.as_str()) {
            start.began = Instant::now();
        }
    } else if let Ok(id) = token(v, "id") {
        here.now = Some((id, json!({"received":v["received"],"chats":v["chats"]})));
    }
    let refused = &v["refused"];
    if here.start.as_ref().is_some_and(|start| refused["id"] == start.id.as_str()) {
        let why = one_of(&refused["why"], CHECKS).unwrap_or("other").to_owned();
        here.refused = here.start.take().map(|start| (start.id, why));
        return true;
    }
    false
}

// Beside the app.

/// `{"source","import"}`: on a device what the app says, beside the app what a device asks.
pub(super) fn hear(state: &mut State, peer: &str, source: &str, v: &Value) -> bool {
    let app = app_id(peer, source);
    if !v["look"].is_object() && !v["start"].is_object() {
        return heard(state, &app, v);
    }
    let friend = "SELECT 1 FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer WHERE a.app=?1 AND f.relation=2 AND f.key_change_pending=0";
    let all = &state.connects.importing.asks;
    if !exists(state.store.connection(), friend, [&app]).unwrap_or(false) || all.len() >= 64 && !all.contains_key(&app) {
        return false;
    }
    let asks = state.connects.importing.asks.entry(app).or_default();
    if let Some(way) = one_of(&v["look"]["way"], WAYS) {
        asks.look = Some((json!({"way":way,"first":v["look"]["first"] == true}), Instant::now()));
    }
    let start = &v["start"];
    if let (Ok(id), Some(way)) = (token(start, "id"), one_of(&start["way"], WAYS)) {
        let mut one = json!({"id":id,"way":way,"first":start["first"] == true});
        if let Ok(thread) = ident(start, "thread") {
            one["thread"] = json!(thread);
        }
        asks.start = Some((one, Instant::now()));
    }
    false
}

/// For the app: what the pages of this device ask for.
pub(super) fn asked(state: &State, peer: &str, source: &str) -> Value {
    let asks = state.connects.importing.asks.get(&app_id(peer, source));
    let one = |ask: Option<&(Value, Instant)>, longest| ask.filter(|(_, at)| at.elapsed() < longest).map(|(ask, _)| ask.clone());
    let mut out = json!({});
    if let Some(look) = one(asks.and_then(|asks| asks.look.as_ref()), LOOKS) {
        out["look"] = look;
    }
    if let Some(start) = one(asks.and_then(|asks| asks.start.as_ref()), FRESH) {
        out["start"] = start;
    }
    out
}

/// `plugin_note {peer_id, source, import}`: the app's word of the moment.
pub(super) fn say(state: &mut State, peer: &str, source: &str, v: &Value) -> Answer {
    let went = send(state, peer, &json!({"source":source,"import":v}));
    Ok(json!({"went":went}))
}

// Notifications.

/// What to say now, each once, and the notifications (their threads) that say something old.
pub(in crate::service) fn news(state: &State, may_post: bool, locale: &str) -> (Vec<(ImportNews, Value)>, Vec<String>) {
    let c = state.store.connection();
    if !known(c) {
        return Default::default();
    }
    let (mut new, mut old) = (vec![], vec![]);
    let shown = may_post && state.clients.values().any(|c| c.audience.has(CAPABILITY));
    for app in chats::linked_apps(state, None).unwrap_or_default() {
        let id = app.facts.id.as_str();
        let Ok(Some(kept)) = kept(c, id) else { continue };
        let said = |key: &str| kept.said[key].as_str().unwrap_or("").to_owned();
        let (run, stands) = (said("id"), said("state"));
        let low = kept.said["room_low"].as_i64().filter(|_| ["running", "quiet"].contains(&stands.as_str()));
        let what = match stands.as_str() {
            "ended" if kept.answered != run => "ended".to_owned(),
            "interrupted" | "expired" | "done" if kept.seen != run => stands.clone(),
            _ => low.map_or(String::new(), |n| format!("room{n}")),
        };
        let before: String = c.query_row("SELECT posted FROM szp_imports WHERE app=?1", [id], |r| r.get(0)).unwrap_or_default();
        let now_ = if what.is_empty() { String::new() } else { format!("{run}:{what}") };
        if before == now_ {
            continue;
        }
        let recent = now() - kept.rev < TOLD_WITHIN;
        if !now_.is_empty() && recent && !shown {
            continue;
        }
        if c.execute("UPDATE szp_imports SET posted=?2 WHERE app=?1", [id, &now_]).is_err() {
            continue;
        }
        if !before.is_empty() {
            old.push(format!("{THREAD}{id}"));
        }
        if now_.is_empty() || !recent {
            continue;
        }
        let chat = kept.said["thread"].as_str().map(|thread| chats::reference(id, thread));
        let chat = chat.and_then(|chat| chats::shown(state, &chat).ok().flatten()).map(|chat| chat.title);
        let Ok(row) = row(state, &app, &kept, locale, None, false) else { continue };
        let what = ImportNews {
            app: app.facts.name.clone(),
            what,
            reason: said("reason"),
            hotspot: said("way") == "hotspot",
            other_phone: said("way") == "other_phone",
            server: kept.said["offer"]["place"] == "server",
            here: kept.mine == run,
            first: kept.said["first"] == true,
            chats: kept.said["chats"].as_i64(),
            chat,
            key: now_,
        };
        new.push((what, row));
    }
    (new, old)
}
