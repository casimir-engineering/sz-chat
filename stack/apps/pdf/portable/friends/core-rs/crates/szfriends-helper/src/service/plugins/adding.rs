//! Adding a contact in a linked app (PROTOCOL.md § Adding a contact): a page searches for one person, and one tap there
//! sends one request. What was typed and who was found is held in memory with the page, and goes with it.
use super::chats::{act, unknown, App};
use super::*;
use crate::service::views::{Subscription, ViewKind};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};
use szfriends_core::presentation::{
    Adding as Stand, AddingFacts, AddingOffers, AddingPerson, AddingRequest, LinkedApp, SnapshotBuilder,
};
use szfriends_core::session::monotonic_now;

pub(in crate::service) const CAPABILITY: &str = "contacts.add";
/// Before a request's ID, as the key of the notification that it was accepted.
pub(in crate::service) const ACCEPTED: &str = "request_accepted:";
/// A search is said again until it is answered, and no longer than this.
const AGAIN: Duration = Duration::from_secs(3);
const LONGEST: Duration = Duration::from_secs(60);
/// A device that was just opened needs a moment to be connected.
const CONNECTS: Duration = Duration::from_secs(8);
/// Beside the app: how long its answer is kept for a device that asks again, and for how many.
const KEPT: Duration = Duration::from_secs(120);
const ASKING: usize = 64;
/// A request without a word about it for longer may have gone out.
const SENT_WITHIN: i64 = 600_000;

// Version 8. `add_contact`: what the app takes, or empty. `rev`: of the app's newest word on what became of the request, 0
// while only its result is known. `dismissed`: on this device. `said`: its notification was shown.
pub(super) const SCHEMA: &str = "
ALTER TABLE szp_apps ADD COLUMN add_contact TEXT NOT NULL DEFAULT '';
CREATE TABLE szp_adds(app TEXT NOT NULL REFERENCES szp_apps(app) ON DELETE CASCADE,id TEXT NOT NULL,
 name TEXT NOT NULL,picture TEXT NOT NULL,state TEXT NOT NULL,ends INTEGER NOT NULL DEFAULT 0,words TEXT NOT NULL DEFAULT '',
 contact TEXT NOT NULL DEFAULT '',thread TEXT NOT NULL DEFAULT '',ts INTEGER NOT NULL,rev INTEGER NOT NULL DEFAULT 0,
 dismissed INTEGER NOT NULL DEFAULT 0,said INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(app,id));";
pub(super) const CARRIED: &[&str] = &["\"add_contact\":{", "\"contact_request\":{"];

/// Ends in which nothing was sent: the page that is open tells it, and only without one the list does.
const NOTHING: &str = "'contact','asked','later','needs_you','changed','refused','expired'";

#[derive(Default)]
pub(super) struct Adding {
    /// By the name that their subscription has for them.
    pages: BTreeMap<String, Page>,
    number: u64,
    /// Beside the app: who is looked for, by app. One for each of the person's devices, as each is a contact of its own.
    asks: BTreeMap<String, Ask>,
}

struct Page {
    app: App,
    phone: bool,
    stage: Stage,
}

enum Stage {
    Idle,
    Searching(Search),
    Found(Found),
    /// Without anybody: what to say, until when, and the app's words.
    Said(Stand, Option<i64>, String),
    /// The request with this ID.
    Sent(String, Found),
}

struct Search {
    id: String,
    note: Value,
    began: Instant,
    said: Option<Instant>,
}

#[derive(Clone, Default)]
struct Found {
    found_id: String,
    name: String,
    picture: String,
    line: String,
    me: bool,
    contact: Option<String>,
    is_contact: bool,
    asked: bool,
    unsure: bool,
}

struct Ask {
    id: String,
    find: Value,
    began: Instant,
    answer: Option<Value>,
}

/// What the app's record offers, as it is kept, or empty.
pub(super) fn offered(v: &Value) -> String {
    let v = &v["add_contact"];
    let by: Vec<Value> = ["username", "phone"]
        .iter()
        .filter(|by| v["by"].as_array().is_some_and(|all| all.iter().any(|one| one == **by)))
        .map(|by| json!([by, more::line(&v["labels"], by, 40).unwrap_or_default()]))
        .collect();
    if by.is_empty() {
        return String::new();
    }
    let most = |key: &str, most: i64| v[key].as_i64().unwrap_or(0).clamp(0, most);
    json!({"by":by,"asks":v["asks"]==true,"greeting":most("greeting",200),"own_greeting":v["own_greeting"]==true,
        "remark":most("remark",64)})
    .to_string()
}

fn offers(c: &Connection, app: &str) -> Option<AddingOffers> {
    let kept: String = c.query_row("SELECT add_contact FROM szp_apps WHERE app=?1", [app], |r| r.get(0)).ok()?;
    let v: Value = serde_json::from_str(&kept).ok()?;
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    Some(AddingOffers {
        by: v["by"].as_array()?.iter().map(|one| (text(&one[0]), text(&one[1]))).collect(),
        asks: v["asks"] == true,
        greeting: v["greeting"].as_i64().unwrap_or(0),
        own_greeting: v["own_greeting"] == true,
        remark: v["remark"].as_i64().unwrap_or(0),
    })
}

/// Beside the app in `plugin_apps`, for those who have the page.
pub(super) fn describe(c: &Connection, strings: &Strings, row: &mut Value) {
    if !strings.audience().has(CAPABILITY) {
        return;
    }
    if let Some(offers) = row["app_id"].as_str().and_then(|app| offers(c, app)) {
        let builder = SnapshotBuilder::new(strings.audience().clone(), None);
        row["add_contact"] = json!({"by":builder.adding_by(&offers),"asks":offers.asks});
    }
}

/// The app's word on what became of a request, on every device.
pub(super) fn take(c: &Connection, app: &str, v: &Value) -> Result<()> {
    let time = |key: &str| v[key].as_i64().filter(|at| *at > 0 && *at <= now() + 300_000);
    let state = ["waiting", "accepted", "declined", "expired"].into_iter().find(|state| v["state"] == *state);
    let (Ok(id), Some(rev), Some(state), Some(name)) = (token(v, "id"), time("rev"), state, more::line(v, "name", 120)) else {
        return Ok(());
    };
    // The app's `expired` is not the one of a result, with which nothing was sent.
    let state = if state == "expired" { "ran_out" } else { state };
    c.execute(
        "INSERT INTO szp_adds(app,id,name,picture,state,contact,thread,ts,rev) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8)
        ON CONFLICT DO UPDATE SET name=excluded.name,picture=excluded.picture,state=excluded.state,contact=excluded.contact,
        thread=excluded.thread,ts=excluded.ts,rev=excluded.rev,ends=0,words='' WHERE excluded.rev>rev",
        params![
            app,
            id,
            name,
            more::picture_id(&v["picture"]).unwrap_or(""),
            state,
            ident(v, "contact").unwrap_or(""),
            ident(v, "thread_id").unwrap_or(""),
            rev
        ],
    )
    .map_err(internal)?;
    Ok(())
}

/// The result of a request that this device sent. A later one takes the place of `unsure`.
pub(super) fn result(c: &Connection, app: &str, id: &str, status: &str, add: &Value) -> Result<()> {
    let state = match add["is"].as_str() {
        Some("sent") => "waiting",
        Some("added") => "accepted",
        Some("waiting") => "asked",
        Some(is @ ("contact" | "later" | "needs_you" | "changed" | "refused" | "expired" | "unsure")) => is,
        _ => match status {
            "sent" => "waiting",
            "failed" | "expired" => "expired",
            "gone" => "refused",
            _ => "unsure",
        },
    };
    c.execute(
        "UPDATE szp_adds SET state=?3,ends=?4,words=?5,contact=?6,thread=?7,said=max(said,?3='accepted')
        WHERE app=?1 AND id=?2 AND rev=0 AND state<>?3",
        params![
            app,
            id,
            state,
            add["until_ms"].as_i64().unwrap_or(0).max(0),
            more::line(add, "words", 240).unwrap_or_default(),
            ident(add, "contact").unwrap_or(""),
            ident(add, "thread_id").unwrap_or("")
        ],
    )
    .map_err(internal)?;
    Ok(())
}

fn known(c: &Connection) -> bool {
    exists(c, "SELECT 1 FROM sqlite_master WHERE name='szp_adds'", []).unwrap_or(false)
}

// The page.

/// `subscribe` with this view, `find_contact`, `add_contact`: only from a page of the person's own app.
pub(in crate::service) fn intent(state: &mut State, client: u64, kind: &str, req: &Value) -> Answer {
    let own = state.clients.get(&client).is_some_and(|c| c.is_chat_app() && c.audience.has(CAPABILITY));
    if !own || state.removed_computer() {
        return Err(IntentError::new("not_allowed"));
    }
    sync(state.store.connection())?;
    match kind {
        "subscribe" => open(state, client, &req["params"]),
        "find_contact" => find(state, client, req),
        _ => add(state, client, req),
    }
}

fn open(state: &mut State, client: u64, params: &Value) -> Answer {
    let id = ident(params, "app_id").map_err(|_| IntentError::field("invalid_field", "params.app_id"))?;
    let app = chats::linked_apps(state, Some(id))?.pop().ok_or_else(|| IntentError::field("not_found", "params.app_id"))?;
    if offers(state.store.connection(), id).is_none() {
        return Err(IntentError::new("unavailable"));
    }
    let pages = &mut state.connects.adding;
    pages.number += 1;
    let page = format!("adding-{}", pages.number);
    pages.pages.insert(page.clone(), Page { app, phone: false, stage: Stage::Idle });
    let mut shown = Subscription::new(ViewKind::AddContact, None);
    shown.highlight = Some(page);
    let subscription = state.subscribe(client, shown).ok_or_else(|| IntentError::new("internal"))?;
    Ok(json!({"subscription":subscription}))
}

/// The page that this client has open for the app; the newest, if two are.
fn page<'p>(state: &'p mut State, client: u64, app: &str) -> Result<(String, &'p mut Page)> {
    let open: Vec<&String> = state.clients.get(&client).into_iter().flat_map(|c| c.subscriptions.values()).filter_map(names).collect();
    let pages = &mut state.connects.adding.pages;
    let newest = pages.iter().filter(|(id, page)| page.app.facts.id == app && open.contains(id));
    let number = |id: &str| id.rsplit('-').next().and_then(|n| n.parse::<u64>().ok());
    let id = newest.map(|(id, _)| id.clone()).max_by_key(|id| number(id)).ok_or_else(|| IntentError::new("stale"))?;
    let page = pages.get_mut(&id).ok_or_else(|| IntentError::new("stale"))?;
    Ok((id, page))
}

fn names(shown: &Subscription) -> Option<&String> {
    shown.highlight.as_ref().filter(|_| shown.view == ViewKind::AddContact)
}

fn wrong(field: &'static str) -> IntentError {
    IntentError::field("invalid_field", field)
}

/// Whether the page waits for the app.
fn busy(c: &Connection, page: &Page) -> bool {
    match &page.stage {
        Stage::Searching(_) => true,
        Stage::Sent(id, _) => request(c, &page.app, id).is_ok_and(|r| r.is_some_and(|r| r.0.state == Stand::Sending)),
        _ => false,
    }
}

fn find(state: &mut State, client: u64, req: &Value) -> Answer {
    let app = ident(req, "app_id").map_err(|_| wrong("app_id"))?;
    let offers = offers(state.store.connection(), app).ok_or_else(|| IntentError::new("unavailable"))?;
    let by = req["by"].as_str().filter(|by| offers.by.iter().any(|(one, _)| one == by)).ok_or_else(|| wrong("by"))?;
    let mut value = field(req, "value", 64).map_err(|_| wrong("value"))?.trim().to_owned();
    let mut note = json!({"id":media::new_id(),"by":by});
    if by == "phone" {
        let country = req["country"].as_str().filter(|c| (1..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit()));
        note["country"] = json!(country.ok_or_else(|| wrong("country"))?);
        if value.chars().any(|c| c.is_alphabetic()) {
            return Err(wrong("value"));
        }
        value.retain(|c| c.is_ascii_digit());
        if !(3..=15).contains(&value.len()) {
            return Err(wrong("value"));
        }
    }
    note["value"] = json!(value);
    let (id, _) = page(state, client, app)?;
    let shown = &state.connects.adding.pages[&id];
    if busy(state.store.connection(), shown) {
        return Err(IntentError::new("busy"));
    }
    let search = Search { id: note["id"].as_str().unwrap_or("").to_owned(), note, began: Instant::now(), said: None };
    let stage = Stage::Searching(search);
    turn(state, &id, stage, Some(by == "phone"));
    if !tell(state, &id) {
        state.schedule_reconsider_after(0.0);
        state.reach_online();
    }
    state.changed();
    Ok(json!({}))
}

/// Shows something else on the page, and lets go of the one it showed.
fn turn(state: &mut State, id: &str, stage: Stage, phone: Option<bool>) {
    let Some(page) = state.connects.adding.pages.get_mut(id) else { return };
    page.phone = phone.unwrap_or(page.phone);
    let before = std::mem::replace(&mut page.stage, stage);
    let app = page.app.facts.id.clone();
    if let Stage::Found(found) | Stage::Sent(_, found) = before {
        let kept = match &page.stage {
            Stage::Found(now) | Stage::Sent(_, now) => now.picture == found.picture,
            _ => false,
        };
        if !kept {
            let _ = forget(state, &app, &found.picture);
        }
    }
}

/// The picture of somebody who was only looked at.
fn forget(state: &mut State, app: &str, picture: &str) -> Result<()> {
    let c = state.store.connection();
    let used = "SELECT 1 FROM szp_adds WHERE app=?1 AND picture=?2 UNION SELECT 1 FROM szp_members WHERE app=?1 AND picture=?2
        UNION SELECT 1 FROM szp_requests WHERE app=?1 AND picture=?2 UNION SELECT 1 FROM szp_threads WHERE app=?1 AND instr(extra,?2)>0";
    if picture.is_empty() || exists(c, used, [app, picture])? {
        return Ok(());
    }
    state.connects.wants.borrow_mut().retain(|want| want.app != app || want.media != picture);
    let _ = media::stop(state, app, picture);
    let c = state.store.connection();
    if let Some(path) = media::here(&media::held(c, app, picture, "original")) {
        media::forget(state, Path::new(&path));
    }
    c.execute("DELETE FROM szp_media WHERE app=?1 AND media=?2", [app, picture]).map_err(internal)?;
    Ok(())
}

/// Says what is looked for to the app, over every live session with it. False: there is none.
fn tell(state: &mut State, id: &str) -> bool {
    let Some(page) = state.connects.adding.pages.get_mut(id) else { return false };
    let Stage::Searching(search) = &mut page.stage else { return false };
    let note = json!({"source":page.app.facts.source,"find":search.note}).to_string();
    let peer = page.app.peer.clone();
    let went = send(state, &peer, &note);
    if let Some(Page { stage: Stage::Searching(search), .. }) = state.connects.adding.pages.get_mut(id).filter(|_| went) {
        search.said = Some(Instant::now());
    }
    went
}

fn send(state: &mut State, peer: &str, note: &str) -> bool {
    let mut went = false;
    for id in state.status_sessions() {
        let Some(session) = state.sessions.map.get_mut(&id).filter(|s| s.conversation.as_deref() == Some(peer)) else { continue };
        went |= session.channel.send_note(note.as_bytes().to_vec(), monotonic_now());
        state.flush_writes(id);
    }
    went
}

/// Every second.
pub(super) fn tick(state: &mut State) {
    state.connects.adding.asks.retain(|_, ask| ask.began.elapsed() < KEPT);
    if state.connects.adding.pages.is_empty() {
        return;
    }
    let open: Vec<String> = state.clients.values().flat_map(|c| c.subscriptions.values()).filter_map(names).cloned().collect();
    let all: Vec<String> = state.connects.adding.pages.keys().cloned().collect();
    for id in all {
        if !open.contains(&id) {
            turn(state, &id, Stage::Idle, None);
            state.connects.adding.pages.remove(&id);
            continue;
        }
        let page = &state.connects.adding.pages[&id];
        let (began, said) = match &page.stage {
            Stage::Searching(search) => (search.began, search.said),
            Stage::Sent(request, _) => {
                // Told here, so the list needs no line for it.
                let told = format!("UPDATE szp_adds SET dismissed=1 WHERE app=?1 AND id=?2 AND dismissed=0 AND state IN ({NOTHING})");
                let _ = state.store.connection().execute(&told, [&page.app.facts.id, request]);
                continue;
            }
            _ => continue,
        };
        if said.is_none_or(|at| at.elapsed() >= AGAIN) {
            tell(state, &id);
        }
        let end = match said {
            None if began.elapsed() >= CONNECTS => Stand::Offline,
            _ if began.elapsed() >= LONGEST => Stand::NoAnswer,
            _ => continue,
        };
        turn(state, &id, Stage::Said(end, None, String::new()), None);
        state.changed();
    }
}

/// `{"source","found"}` from the app over there.
pub(super) fn found(state: &mut State, app: &str, v: &Value) -> bool {
    let waits = |page: &Page| page.app.facts.id == app && matches!(&page.stage, Stage::Searching(s) if v["id"] == s.id.as_str());
    let Some(id) = state.connects.adding.pages.iter().find(|(_, page)| waits(page)).map(|(id, _)| id.clone()) else { return false };
    let until = v["until_in_ms"].as_i64().filter(|n| (0..=366 * 86_400_000).contains(n)).map(|n| now() + n);
    let said = |stand| Stage::Said(stand, until, more::line(v, "words", 240).unwrap_or_default());
    let stage = match v["is"].as_str() {
        Some("person") => one(&v["person"]).map_or_else(|| said(Stand::NoAnswer), Stage::Found),
        Some("none") => said(Stand::Nobody),
        Some("later") => said(Stand::Later),
        Some("needs_you") => said(Stand::NeedsYou),
        Some("refused") => said(Stand::Refused),
        _ => said(Stand::NoAnswer),
    };
    turn(state, &id, stage, None);
    true
}

fn one(v: &Value) -> Option<Found> {
    let contact = ident(v, "contact").ok().map(str::to_owned);
    Some(Found {
        found_id: token(v, "found_id").ok()?,
        name: more::line(v, "name", 120)?,
        picture: more::picture_id(&v["picture"]).unwrap_or("").to_owned(),
        line: more::line(v, "line", 120).unwrap_or_default(),
        me: v["me"] == true,
        is_contact: contact.is_some() || v["contact"] == true,
        contact,
        asked: v["request"] == "waiting",
        unsure: v["request"] == "unsure",
    })
}

fn add(state: &mut State, client: u64, req: &Value) -> Answer {
    let app = ident(req, "app_id").map_err(|_| wrong("app_id"))?.to_owned();
    let request = token(req, "request_id").ok().filter(|id| !id.bytes().any(|b| b.is_ascii_uppercase()));
    let request = request.ok_or_else(|| wrong("request_id"))?;
    let c = state.store.connection();
    if exists(c, "SELECT 1 FROM szp_adds WHERE app=?1 AND id=?2", [&app, &request])? {
        return Ok(json!({}));
    }
    let offers = offers(c, &app).ok_or_else(|| IntentError::new("unavailable"))?;
    let mut more = json!({"text":""});
    for (key, name, most) in [("greeting", "text", offers.greeting), ("remark", "remark", offers.remark)] {
        if req[key].as_str().is_some_and(|said| !said.trim().is_empty()) {
            more[name] = json!(field(req, key, most as usize).map_err(|_| wrong(key))?.trim());
        } else if !req[key].is_null() && !req[key].is_string() {
            return Err(wrong(key));
        }
    }
    let (id, page) = page(state, client, &app)?;
    let found = match &page.stage {
        Stage::Found(found) if req["found_id"] == found.found_id.as_str() && !(found.me || found.is_contact || found.asked) => found.clone(),
        _ => return Err(IntentError::new("stale")),
    };
    if chats::linked_apps(state, Some(&app))?.is_empty() {
        return Err(IntentError::new("unavailable"));
    }
    let c = state.store.connection();
    c.execute(
        "INSERT INTO szp_adds(app,id,name,picture,state,ts) VALUES(?1,?2,?3,?4,'sending',?5)",
        params![app, request, found.name, found.picture, now()],
    )
    .map_err(internal)?;
    if let Err(error) = act(state, &app, contacts::CONTACTS, &found.found_id, "add", more, &request) {
        let _ = state.store.connection().execute("DELETE FROM szp_adds WHERE app=?1 AND id=?2", [&app, &request]);
        return Err(error);
    }
    turn(state, &id, Stage::Sent(request, found), None);
    state.changed();
    Ok(json!({}))
}

/// `None`: it is closed.
pub(in crate::service) fn view(state: &State, builder: &SnapshotBuilder, shown: &Subscription, time: f64) -> Option<Value> {
    let page = state.connects.adding.pages.get(names(shown)?)?;
    let c = state.store.connection();
    let app = &page.app.facts;
    let mut facts = AddingFacts {
        app: app.clone(),
        offers: offers(c, &app.id).unwrap_or_default(),
        phone: page.phone,
        ..AddingFacts::default()
    };
    let mut member = None;
    let mut person = |found: &Found, facts: &mut AddingFacts| {
        facts.person = Some(AddingPerson {
            found_id: found.found_id.clone(),
            name: found.name.clone(),
            picture: media::picture(state, &app.id, &found.picture),
            line: found.line.clone(),
            me: found.me,
            contact: found.is_contact,
            asked: found.asked,
            unsure: found.unsure,
        });
        member = found.contact.clone();
    };
    match &page.stage {
        Stage::Idle => {}
        Stage::Searching(_) => facts.state = Stand::Searching,
        Stage::Found(found) => {
            facts.state = Stand::Found;
            person(found, &mut facts);
        }
        Stage::Said(stand, until, words) => {
            (facts.state, facts.until, facts.words) = (*stand, *until, words.clone());
        }
        Stage::Sent(id, found) => {
            let mut found = found.clone();
            let (sent, contact) = request(c, &page.app, id).ok()??;
            found.contact = contact;
            (facts.state, facts.until, facts.words, facts.asked) = (sent.state, sent.until, sent.words, true);
            if sent.contact || sent.asked {
                facts.state = Stand::Found;
                (found.is_contact, found.asked) = (sent.contact, sent.asked);
            }
            person(&found, &mut facts);
        }
    }
    wake(state, facts.until);
    facts.message = member
        .filter(|member| contacts::can_message(c, &app.id, member))
        .map(|member| (chats::reference(&app.id, contacts::CONTACTS), member));
    Some(builder.adding_view(&facts, time))
}

/// Shows it again at that time.
fn wake(state: &State, at: Option<i64>) {
    if let Some(at) = at.filter(|at| *at > now()) {
        let mut due = state.connects.due.borrow_mut();
        *due = Some(due.map_or(at, |due| due.min(at)));
    }
}

// The requests that went out.

/// One, with the contact it became.
fn request(c: &Connection, app: &App, id: &str) -> Result<Option<(AddingRequest, Option<String>)>> {
    Ok(requests(c, app, Some(id))?.pop())
}

fn requests(c: &Connection, app: &App, only: Option<&str>) -> Result<Vec<(AddingRequest, Option<String>)>> {
    let id = &app.facts.id;
    let mut q = c
        .prepare(
            "SELECT id,name,picture,state,ends,words,contact,thread,ts FROM szp_adds WHERE app=?1 AND (id=?2 OR (?2 IS NULL
            AND dismissed=0 AND state<>'accepted')) ORDER BY ts DESC LIMIT 200",
        )
        .map_err(internal)?;
    let rows = q.query_map(params![id, only], |r| {
        let [name, picture, state, words, contact, thread] =
            [1, 2, 3, 5, 6, 7].map(|at| r.get::<_, String>(at).unwrap_or_default());
        let (until, at): (i64, i64) = (r.get(4)?, r.get(8)?);
        let stand = match state.as_str() {
            "sending" if now() - at < SENT_WITHIN => Stand::Sending,
            "waiting" => Stand::Waiting,
            "accepted" => Stand::Added,
            "declined" => Stand::Declined,
            "ran_out" => Stand::RanOut,
            "later" => Stand::Later,
            "needs_you" => Stand::NeedsYou,
            "changed" => Stand::Changed,
            "refused" => Stand::Refused,
            "expired" => Stand::Expired,
            "contact" | "asked" => Stand::Found,
            _ => Stand::Unsure,
        };
        let made = AddingRequest {
            id: format!("{}{id}:{}", chats::REQUEST, r.get::<_, String>(0)?),
            app: app.facts.clone(),
            name,
            // Its name here, for `shown`.
            picture: Some(picture),
            at,
            state: stand,
            contact: state == "contact",
            asked: state == "asked",
            until: (until > 0).then_some(until),
            words,
            opened: Some(thread).filter(|thread| state == "accepted" && !thread.is_empty()),
        };
        Ok((made, Some(contact).filter(|contact| !contact.is_empty())))
    });
    let found = rows.map_err(internal)?.collect::<rusqlite::Result<_>>().map_err(internal);
    found
}

/// With the picture, and the chat once it is here.
fn shown(state: &State, app: &LinkedApp, mut r: AddingRequest) -> AddingRequest {
    let c = state.store.connection();
    r.picture = media::picture(state, &app.id, r.picture.as_deref().unwrap_or(""));
    let here = |thread: &String| Threads::new(c).and_then(|mut t| t.head(&app.id, thread)).is_ok_and(|head| head.is_some());
    r.opened = r.opened.filter(here).map(|thread| chats::reference(&app.id, &thread));
    if r.state == Stand::Sending {
        wake(state, Some(r.at + SENT_WITHIN));
    }
    wake(state, r.until);
    r
}

/// Those that the list shows, for an app that has the page.
pub(super) fn listed(state: &State, builder: &SnapshotBuilder) -> Vec<AddingRequest> {
    if !builder.audience().has(CAPABILITY) {
        return vec![];
    }
    let told = |id: &str| state.connects.adding.pages.values().any(|page| matches!(&page.stage, Stage::Sent(sent, _) if id.ends_with(sent.as_str())));
    let mut out = vec![];
    for app in chats::linked_apps(state, None).unwrap_or_default() {
        for (request, _) in requests(state.store.connection(), &app, None).unwrap_or_default() {
            let nothing = !matches!(request.state, Stand::Sending | Stand::Waiting | Stand::Declined | Stand::RanOut | Stand::Unsure);
            if !(nothing && told(&request.id)) {
                out.push(shown(state, &app.facts, request));
            }
        }
    }
    out
}

/// The request that `id` names, whatever became of it. `None`: it isn't one that the person sent.
pub(super) fn sent(state: &State, id: &str) -> Option<AddingRequest> {
    let (app, id) = id.strip_prefix(chats::REQUEST)?.split_once(':')?;
    let app = chats::linked_apps(state, Some(app)).ok()?.pop()?;
    let (request, _) = request(state.store.connection(), &app, id).ok()??;
    Some(shown(state, &app.facts, request))
}

/// "Remove from list", on this device. Nothing is withdrawn over there.
pub(super) fn dismiss(state: &mut State, request: &AddingRequest) -> Answer {
    if request.state == Stand::Sending {
        return Err(IntentError::new("busy"));
    }
    let (app, id) = request.id.strip_prefix(chats::REQUEST).and_then(|rest| rest.split_once(':')).ok_or_else(unknown)?;
    let c = state.store.connection();
    c.execute("UPDATE szp_adds SET dismissed=1 WHERE app=?1 AND id=?2", [app, id]).map_err(internal)?;
    state.changed();
    Ok(json!({}))
}

/// Accepted requests that nobody was told of yet, each once.
pub(in crate::service) fn accepted(state: &State) -> Vec<AddingRequest> {
    let c = state.store.connection();
    if !known(c) {
        return vec![];
    }
    let new: Vec<(String, String, i64)> = c
        .prepare("SELECT app,id,ts FROM szp_adds WHERE said=0 AND state='accepted'")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    let mut out = vec![];
    for (app, id, ts) in new {
        let Some(request) = sent(state, &format!("{}{app}:{id}", chats::REQUEST)) else { continue };
        let _ = c.execute("UPDATE szp_adds SET said=1 WHERE app=?1 AND id=?2", [&app, &id]);
        if now() - ts < chats::PATIENCE {
            out.push(request);
        }
    }
    out
}

/// Whether the notification that somebody accepted still says something: about their chat, until one of them writes there.
pub(super) fn tells(c: &Connection, app: &str, thread: &str) -> bool {
    let new = "SELECT 1 FROM szp_adds a WHERE a.app=?1 AND a.thread=?2 AND a.state='accepted' AND a.said=1 AND a.rev>0
        AND NOT EXISTS(SELECT 1 FROM szp_items i WHERE i.app=a.app AND i.thread=a.thread AND i.ts>a.ts)";
    known(c) && exists(c, new, [app, thread]).unwrap_or(false)
}

// Beside the app.

/// `{"source","find"}` from one of the person's devices. The answer to one that was answered goes out again.
pub(super) fn asked(state: &mut State, peer: &str, source: &str, v: &Value) {
    let app = app_id(peer, source);
    let friend = "SELECT 1 FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer WHERE a.app=?1 AND f.relation=2 AND f.key_change_pending=0";
    let (Ok(id), Ok(value), Some(by)) = (token(v, "id"), field(v, "value", 64), ["username", "phone"].into_iter().find(|by| v["by"] == *by)) else {
        return;
    };
    if !exists(state.store.connection(), friend, [&app]).unwrap_or(false) {
        return;
    }
    let asks = &mut state.connects.adding.asks;
    if let Some(ask) = asks.get(&app).filter(|ask| ask.id == id) {
        if let Some(answer) = ask.answer.clone() {
            answer_with(state, peer, source, &answer);
        }
        return;
    }
    if asks.len() >= ASKING && !asks.contains_key(&app) {
        return;
    }
    let mut find = json!({"id":id,"by":by,"value":value});
    if let Some(country) = v["country"].as_str().filter(|c| (1..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit())) {
        find["country"] = json!(country);
    }
    asks.insert(app, Ask { id, find, began: Instant::now(), answer: None });
}

/// For the app: whom one of the person's devices looks for.
pub(super) fn searches(state: &State, peer: &str, source: &str) -> Vec<Value> {
    let ask = state.connects.adding.asks.get(&app_id(peer, source));
    ask.filter(|ask| ask.answer.is_none() && ask.began.elapsed() < LONGEST).map(|ask| ask.find.clone()).into_iter().collect()
}

/// `plugin_note {peer_id, source, found}`: the app's answer.
pub(super) fn say(state: &mut State, peer: &str, source: &str, v: &Value) -> Answer {
    let id = token(v, "id")?;
    let Some(ask) = state.connects.adding.asks.get_mut(&app_id(peer, source)).filter(|ask| ask.id == id) else {
        return Ok(json!({}));
    };
    ask.answer = Some(v.clone());
    answer_with(state, peer, source, v);
    Ok(json!({}))
}

fn answer_with(state: &mut State, peer: &str, source: &str, answer: &Value) {
    send(state, peer, &json!({"source":source,"found":answer}).to_string());
}
