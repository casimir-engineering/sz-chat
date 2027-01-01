//! Connecting an app from the code its source shows: the friend request, the
//! pair message once it is accepted, and the link when the app's first event
//! arrives. One connection waits at a time.
use szfriends_core::store::often::Often;
use super::*;
use crate::nearby::quic::PeerAddr;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use szfriends_core::presentation::mentions::{key_from_string, key_string};
use szfriends_core::store::{sync_history, OutboxEvent, OutboxKind, Relation, Store};
use szfriends_core::sync::read_marker;
use szfriends_identity::friends_id::WordList;

const KEY: &str = "szchat.connections.v1";
const LIFETIME: i64 = 600_000;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Requested,
    /// The pair message went out.
    Accepted,
    Connected,
    /// Another of the person's devices connects it: linked here with the source's first message.
    Elsewhere,
    /// The source did not accept the code.
    Refused,
    Expired,
}

#[derive(Clone, Serialize, Deserialize)]
struct Connect {
    source: String,
    name: String,
    friends_id: String,
    /// The one identity key that may answer.
    key: String,
    /// Empty once it was sent.
    code: String,
    peer: String,
    /// The newest message here before this connection: an earlier refusal does not count.
    since: i64,
    at: i64,
    stage: Stage,
    /// Where the code said the source is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reach: Option<Reach>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Reach {
    endpoint: String,
    relay: Option<String>,
    direct: Vec<SocketAddr>,
}

/// Loaded once, so the pass after every input costs nothing while no code is waiting.
#[derive(Default)]
pub(crate) struct Connects {
    /// What is known of the devices of those that get an app's messages from here.
    known: Option<[u8; 20]>,
    all: Vec<Connect>,
    seen: Option<u64>,
    /// Up to which message a refusal was looked for, by friend and request.
    unrefused: std::cell::RefCell<std::collections::BTreeMap<(String, String, i64), i64>>,
    /// The store as `adopt` last read it.
    adopted: Option<u64>,
    /// The store as `revision` was last read, and that number.
    read: Option<u64>,
    revision: i64,
    /// Last reply candidate inspected for sources whose page included missing files.
    pub(super) reply_scans: std::collections::HashMap<String, i64>,
    /// Files the screen misses (`media.rs`), and the store as they were last looked at.
    pub(super) wants: std::cell::RefCell<std::collections::BTreeSet<super::media::Want>>,
    /// App, chat and message whose text is only begun, on screen now.
    pub(super) rests: std::cell::RefCell<std::collections::BTreeSet<(String, String, String)>>,
    /// Files that come from another of the person's devices (`media.rs`).
    pub(super) copying: super::media::Copying,
    pub(super) media_seen: Option<(u64, Option<crate::service::auto_files::Network>)>,
    pub(super) cancel_retry: Option<std::time::Instant>,
    pub(super) left: super::ahead::Left,
    /// Deletions of another device whose chat was not here, and the newest message they were looked for in.
    pub(super) deleted: Option<(Vec<(String, i64)>, i64)>,
    /// The message that the one being sent answers.
    pub(in crate::service) quoting: Option<String>,
    /// When a view changes by itself: a request that nobody answered in time.
    pub(in crate::service) due: std::cell::RefCell<Option<i64>>,
    /// The numbers on the apps' tabs, and the store and the folders as they were counted.
    pub(super) heard: Option<((u64, i64), std::collections::HashMap<String, i64>)>,
    pub(super) links: super::link::Links,
    pub(super) notes: super::notes::Notes,
    pub(super) adding: super::adding::Adding,
    pub(super) importing: super::importing::Importing,
    /// The store as `ends.rs` last looked at it, and when the next message has its end.
    pub(super) ends: (Option<u64>, Option<i64>),
}

impl Connects {
    pub(crate) fn load(store: &Store) -> Self {
        let raw: Option<String> = store
            .connection()
            .query_row("SELECT value FROM meta WHERE key=?1", [KEY], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        Self { all: raw.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default(), ..Self::default() }
    }
    pub(crate) fn revision(&self) -> i64 {
        self.revision
    }
    /// The apps that have the person's code and have given nothing yet, each with a row of its own.
    pub(super) fn begun(&self, c: &Connection) -> Result<Vec<String>> {
        let begun = self.all.iter().filter(|c| c.stage == Stage::Accepted);
        begun
            .map(|item| {
                let app = app_id(&item.peer, &item.source);
                let row = "INSERT OR IGNORE INTO szp_apps(app,peer,source,name)
                    SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM friends WHERE conversation_id=?2)";
                c.execute(row, params![app, item.peer, item.source, item.name]).map_err(internal)?;
                Ok(app)
            })
            .collect()
    }
    /// A contact that is only an app's sender: its acceptance is no news about a person.
    pub(crate) fn carries(&self, conversation: &str) -> bool {
        self.all.iter().any(|c| c.peer == conversation)
    }
}

fn save(state: &mut State) -> Result<()> {
    let data = serde_json::to_string(&state.connects.all).map_err(internal)?;
    state
        .store
        .connection()
        .execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [KEY, &data])
        .map_err(internal)?;
    state.store.connection().execute(CHANGED, []).map_err(internal)?;
    state.connects.seen = None;
    Ok(())
}

/// After a start: the sources are where their codes said.
pub(in crate::service) fn resume(state: &mut State) {
    for item in state.connects.all.clone() {
        let Some(reach) = item.reach else { continue };
        if let Some((key, id)) = key_from_string(&item.key).zip(key_from_string(&reach.endpoint)) {
            state.know_source(key, &item.peer, PeerAddr { id, direct: reach.direct, relay: reach.relay }, false);
        }
    }
    let synced = sync(state.store.connection()).is_ok();
    super::media::finish_cancellations(state);
    if synced {
        super::media::resume(state);
    }
}

/// Contacts that are only the sender of an app the person connects by its code, on any of their devices: never a chat.
pub(in crate::service) fn put_away(state: &State) -> Vec<String> {
    let away = |item: &&Connect| !matches!(item.stage, Stage::Refused | Stage::Expired);
    state.connects.all.iter().filter(away).map(|item| item.peer.clone()).collect()
}

/// Those of them with no app linked here: no news either.
pub(in crate::service) fn silent(state: &State, conversation: &str) -> bool {
    put_away(state).iter().any(|peer| peer == conversation)
        && !exists(
            state.store.connection(),
            &format!(
                "SELECT 1 FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer
                WHERE a.peer=?1 AND a.linked=1 AND {USABLE}"
            ),
            [conversation],
        )
        .unwrap_or(false)
}

/// Apps another of the person's devices connected show here too. Unlinking one here closes it only here.
fn adopt(state: &mut State) -> Result<()> {
    let c = state.store.connection();
    let noted = linked::noted_senders(c).map_err(internal)?;
    let mut changed = false;
    for (peer, source) in &noted {
        let all = &mut state.connects.all;
        all.retain(|i| i.peer != *peer || i.source != *source || !matches!(i.stage, Stage::Refused | Stage::Expired));
        let key = state.store.person_with_conversation(peer).ok().flatten().and_then(|p| p.identity_key);
        if let Some(key) = key.filter(|_| !all.iter().any(|i| i.peer == *peer && i.source == *source)) {
            all.push(Connect {
                source: source.clone(),
                name: source.clone(),
                friends_id: String::new(),
                key: key_string(&key),
                code: String::new(),
                peer: peer.clone(),
                since: 0,
                at: 0,
                stage: Stage::Elsewhere,
                reach: None,
            });
        }
        changed = true;
    }
    if state.connects.all.iter().any(|i| i.stage == Stage::Elsewhere) {
        sync(c)?;
        for item in state.connects.all.iter_mut().filter(|i| i.stage == Stage::Elsewhere) {
            if usable(c, item, false)? {
                let app = app_id(&item.peer, &item.source);
                c.execute("UPDATE szp_apps SET linked=1 WHERE app=?1", [&app]).map_err(internal)?;
                item.name =
                    c.often("SELECT name FROM szp_apps WHERE app=?1", [&app], |r| r.get(0)).map_err(internal)?;
                item.stage = Stage::Connected;
                state.assistant_tickets = Default::default();
                changed = true;
            }
        }
    }
    if changed {
        save(state)?;
        state.changed();
    }
    let c = state.store.connection();
    for (peer, source) in &noted {
        linked::mark_sender(c, peer, source).map_err(internal)?;
        linked::forget_noted_sender(c, peer).map_err(internal)?;
    }
    Ok(())
}

/// What the person read on another device is read here.
fn read_elsewhere(c: &Connection) -> Result<()> {
    let peers: Vec<String> = c
        .prepare_cached("SELECT DISTINCT a.peer FROM szp_apps a WHERE EXISTS(SELECT 1 FROM szp_items WHERE app=a.app AND seen=0)")
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
        .map_err(internal)?;
    for peer in peers {
        let Some((at, item)) = read_marker(c, &peer) else { continue };
        read_until(c, &peer, at, &item)?;
    }
    Ok(())
}

fn read_until(c: &Connection, peer: &str, at: f64, item: &str) -> Result<()> {
    c.execute(
        "UPDATE szp_items SET seen=1 WHERE seen=0 AND app IN(SELECT app FROM szp_apps WHERE peer=?1)
        AND EXISTS(SELECT 1 FROM messages m WHERE m.seq=szp_items.seq
        AND (m.received_at<?2 OR (m.received_at=?2 AND m.item_id<=?3)))",
        params![peer, at, item],
    )
    .map(drop)
    .map_err(internal)
}

/// What the person read in the contact's own chat, before its app was linked, is read in the app's chats as well: the
/// person's other devices hear of it as read, and must not take marks away later.
pub(super) fn read_before(c: &Connection, peer: &str) -> Result<()> {
    let unread: i64 = c
        .often("SELECT unread_count FROM friends WHERE conversation_id=?1", [peer], |r| r.get(0))
        .map_err(internal)?;
    let read = sync_history::incoming_item(c, peer, unread.max(0) as u64).map_err(internal)?;
    read.map_or(Ok(()), |item| read_until(c, peer, item.received_at, &item.item_id))
}

/// The conversation with the source, once it is a friend.
fn friend(state: &State, wanted: &Connect) -> Option<String> {
    let person = state.store.person_with_identity_key(&key_from_string(&wanted.key)?).ok().flatten()?;
    (person.relation == Relation::Friend).then_some(person.conversation_id)
}

/// A request that no longer leads anywhere does not stay in the chat list.
fn withdraw(state: &mut State, old: &Connect) {
    if old.stage == Stage::Requested {
        let _ = state.cancel_request(&old.peer);
    }
}

/// The same source with a new Friends ID: the code just read has the current one, so a request to the old one ends.
fn renamed(state: &mut State, peer: &str, friends_id: &str) -> Result<()> {
    let Some(mut person) = state.store.person_with_conversation(peer).ok().flatten() else { return Ok(()) };
    let asked = person.relation == Relation::OutgoingRequest;
    if person.friends_id.as_deref() == Some(friends_id) || !(asked || person.relation == Relation::Removed) {
        return Ok(());
    }
    if asked {
        // Not `cancel_request`: its notice could reach the source after the new request.
        state.store.delete_id_request(peer).map_err(internal)?;
        for entry in state.store.pending_outbox(peer).unwrap_or_default() {
            if entry.kind == OutboxKind::Request {
                let _ = state.store.apply_outbox_event(&entry.entry_id, OutboxEvent::Refused);
            }
        }
        person.relation = Relation::Removed;
    }
    person.friends_id = Some(friends_id.to_owned());
    state.store.save_person(&person).map_err(internal)
}

pub(super) fn start(state: &mut State, req: &Value, strings: &Strings) -> Answer {
    let source = ident(req, "source")?.to_owned();
    let name = field(req, "name", 80)?.trim().to_owned();
    let code = token(req, "code")?;
    let friends_id = WordList::bundled()
        .and_then(|list| list.normalized_id(req["friends_id"].as_str()?))
        .ok_or_else(|| IntentError::field("id_invalid", "friends_id"))?;
    let key = req["key"].as_str().and_then(key_from_string).ok_or_else(|| IntentError::field("invalid_field", "key"))?;
    if code.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(invalid());
    }
    let addr = address::read(req, state.notify.test_home)?;
    sync(state.store.connection())?;
    let since = state
        .store
        .connection()
        .query_row("SELECT coalesce(max(seq),0) FROM messages", [], |r| r.get(0))
        .map_err(internal)?;
    if let Some(known) = state.store.person_with_identity_key(&key).ok().flatten() {
        // A source that has since dropped this contact does not say so, and
        // one that still has it accepts at once: always ask again.
        if known.relation == Relation::Friend {
            state.remove_friend(&known.conversation_id, false)?;
        }
        renamed(state, &known.conversation_id, &friends_id)?;
    }
    let answer = state.add_from_mention(&friends_id, key, &name, strings, None)?;
    let peer = answer["conversation_id"].as_str().unwrap_or_default().to_owned();
    match &addr {
        Some(addr) => state.know_source(key, &peer, addr.clone(), true),
        None => state.forget_source(&key),
    }
    let key = key_string(&key);
    let reach = addr.map(|a| Reach { endpoint: key_string(&a.id), relay: a.relay, direct: a.direct });
    let next = Connect { source, name, friends_id, key, code, peer, since, at: now(), stage: Stage::Requested, reach };
    let (kept, old) = std::mem::take(&mut state.connects.all)
        .into_iter()
        // One that has let this person in stays, also while it has sent nothing yet.
        .partition(|c| matches!(c.stage, Stage::Accepted | Stage::Connected | Stage::Elsewhere) && (c.key != next.key || c.source != next.source));
    state.connects.all = kept;
    let old: Vec<Connect> = old;
    for c in old.iter().filter(|c| c.peer != next.peer) {
        withdraw(state, c);
    }
    linked::mark_sender(state.store.connection(), &next.peer, &next.source).map_err(internal)?;
    state.connects.all.push(next);
    save(state)?;
    advance(state);
    Ok(json!({"status":"requested"}))
}

pub(super) fn list(state: &State) -> Answer {
    let c = state.store.connection();
    let mut connections = vec![];
    let newest = state.connects.all.iter().map(|item| item.at).max().unwrap_or(0);
    for item in &state.connects.all {
        let late = now() - item.at > LIFETIME;
        let status = match item.stage {
            // Unlinked since, or the sender is no longer a contact.
            Stage::Connected if !usable(c, item, true)? => continue,
            Stage::Elsewhere => continue,
            Stage::Connected => "connected",
            // Nobody waits for this one any more: another code was read since. It still links with its first message.
            _ if item.at < newest => continue,
            Stage::Refused => "refused",
            Stage::Expired => "expired",
            // It has answered, and gives its chats once all the person's devices are updated.
            Stage::Accepted
                if exists(c, "SELECT 1 FROM szp_apps WHERE app=?1 AND no_ai=1", [app_id(&item.peer, &item.source)])? =>
            {
                "accepted"
            }
            _ if late => "expired",
            Stage::Requested => "requested",
            Stage::Accepted => "accepted",
        };
        let mut row = json!({"source":item.source,"name":item.name,"status":status});
        if !item.peer.is_empty() {
            row["peer_id"] = json!(item.peer);
        }
        if item.stage == Stage::Connected {
            row["app_id"] = json!(app_id(&item.peer, &item.source));
        }
        connections.push(row);
    }
    Ok(json!({"connections":connections}))
}

fn usable(c: &Connection, item: &Connect, linked: bool) -> Result<bool> {
    exists(
        c,
        &format!(
            "SELECT 1 FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer
            WHERE a.app=?1 AND a.linked>=?2 AND {USABLE}"
        ),
        params![app_id(&item.peer, &item.source), linked],
    )
}

/// After every input: what came in is sorted into its conversations, and the
/// chat apps' lists are sent again if that changed anything.
pub(in crate::service) fn pass(state: &mut State) {
    super::media::retry_cancellations(state);
    if state.connects.adopted != Some(state.store.version()) {
        let _ = adopt(state);
        state.connects.adopted = Some(state.store.version());
    }
    advance(state);
    super::ends::pass(state);
    // Another of a person's devices can have what waits for them.
    let given = szfriends_core::store::apart::given(state.store.connection());
    if !given.is_empty() {
        let known = szfriends_core::store::apart::known(state.store.connection());
        if state.connects.known.replace(known).is_some_and(|before| before != known) {
            for conversation in given {
                state.deliver_to(&conversation);
            }
        }
    }
    if state.connects.due.borrow().is_some_and(|at| now() > at) {
        *state.connects.due.borrow_mut() = None;
        state.changed();
    }
    if !state.clients.values().any(|c| c.is_chat_app()) {
        return;
    }
    if state.connects.read != Some(state.store.version()) {
        let _ = sync(state.store.connection()).and_then(|()| super::chats::settle_deleted(state));
        let _ = super::chats::settle_reads(state);
        let _ = super::chats::greet(state);
    }
    super::media::pass(state);
    let _ = count_tabs(state);
    if state.connects.read == Some(state.store.version()) {
        return;
    }
    let c = state.store.connection();
    let revision = sync(c).and_then(|()| read_elsewhere(c)).and_then(|()| revision(c));
    state.connects.read = Some(state.store.version());
    if let Ok(revision) = revision {
        if revision != state.connects.revision {
            state.connects.revision = revision;
            state.changed();
        }
    }
}

/// Muting is no change to a linked app, but it changes the number on its tab: then the apps ask again too.
fn count_tabs(state: &mut State) -> Result<()> {
    let at = (state.store.version(), state.carry.revision);
    if state.connects.heard.as_ref().is_some_and(|(counted, _)| *counted == at) {
        return Ok(());
    }
    let now = super::chats::heard_unread(state)?;
    let news = state.connects.heard.as_ref().is_some_and(|(_, before)| *before != now);
    state.connects.heard = Some((at, now));
    if news {
        state.store.connection().execute(CHANGED, []).map_err(internal)?;
    }
    Ok(())
}

/// Moves the waiting connections on.
fn advance(state: &mut State) {
    // An app that was here before counts as connected at once; the source's refusal can still follow.
    let open = |c: &Connect| match c.stage {
        Stage::Requested | Stage::Accepted => true,
        Stage::Connected => now() - c.at <= LIFETIME,
        _ => false,
    };
    let seen = state.connects.seen == Some(state.store.version());
    let mut looked = false;
    for at in 0..state.connects.all.len() {
        let Some(mut item) = state.connects.all.get(at).filter(|c| open(c)).cloned() else { continue };
        // Only a request ends by itself, without anything coming in.
        let late = item.stage == Stage::Requested && now() - item.at > LIFETIME;
        if seen && !late {
            continue;
        }
        looked = true;
        let before = item.stage;
        if step(state, &mut item, late).is_ok() && item.stage != before {
            state.connects.all[at] = item;
            let _ = save(state);
        }
    }
    if looked {
        state.connects.seen = Some(state.store.version());
    }
}

fn refused(state: &State, item: &Connect) -> Result<bool> {
    let c = state.store.connection();
    let newest: i64 = c.often("SELECT coalesce(max(seq),0) FROM messages", [], |r| r.get(0)).map_err(internal)?;
    let mut unrefused = state.connects.unrefused.borrow_mut();
    let looked = unrefused.entry((item.peer.clone(), item.source.clone(), item.since)).or_insert(item.since);
    let after = if *looked > newest { item.since } else { *looked };
    let mut q = c
        .prepare_cached(&format!(
            "SELECT body FROM messages WHERE +conversation_id=?1 AND direction=0 AND seq>?2 AND {}",
            linked::carries(&["\"kind\":\"refused\""])
        ))
        .map_err(internal)?;
    let mut rows = q.query(params![item.peer, after]).map_err(internal)?;
    while let Some(r) = rows.next().map_err(internal)? {
        let body: String = r.get(0).map_err(internal)?;
        let raw = body.rsplit_once(MARK).map_or("", |(_, raw)| raw);
        let Ok(data) = serde_json::from_str::<Value>(raw) else { continue };
        if data["kind"] == "refused" && data["source"] == item.source {
            return Ok(true);
        }
    }
    *looked = newest;
    Ok(false)
}

fn step(state: &mut State, item: &mut Connect, late: bool) -> Result<()> {
    if item.stage == Stage::Requested {
        if late {
            withdraw(state, item);
            item.code.clear();
            item.stage = Stage::Expired;
            return Ok(());
        }
        let Some(peer) = friend(state, item) else { return Ok(()) };
        let meta = json!({"kind":"pair","source":item.source,"code":item.code,"timestamp_ms":now()});
        let token = format!("szp2.pair.{}.{}", item.code, item.at);
        if state.store.outbox_entries_with_client_token(&token).unwrap_or_default().is_empty() {
            state.send_text(&peer, format!("Connect {}{MARK}{meta}", item.name), token)?;
        }
        // The app may never have read the last hello, or dropped it with the device: it gets a new one.
        sync(state.store.connection())?;
        let again = "UPDATE szp_apps SET told=0 WHERE app=?1";
        state.store.connection().execute(again, [app_id(&peer, &item.source)]).map_err(internal)?;
        item.peer = peer;
        item.code.clear();
        item.stage = Stage::Accepted;
    }
    let c = state.store.connection();
    if item.stage == Stage::Connected && !refused(state, item)? {
        return Ok(());
    }
    if state.store.person_with_conversation(&item.peer).ok().flatten().is_none_or(|p| p.relation != Relation::Friend) {
        item.stage = Stage::Expired;
        return Ok(());
    }
    if refused(state, item)? {
        // The source has dropped this contact already.
        let _ = state.remove_friend(&item.peer, false);
        item.stage = Stage::Refused;
        return Ok(());
    }
    sync(c)?;
    // The person confirmed this app from this sender, so a first event after the ten minutes still links it.
    if usable(c, item, false)? {
        c.execute("UPDATE szp_apps SET linked=1 WHERE app=?1", [app_id(&item.peer, &item.source)]).map_err(internal)?;
        item.stage = Stage::Connected;
        state.assistant_tickets = Default::default();
    }
    Ok(())
}
