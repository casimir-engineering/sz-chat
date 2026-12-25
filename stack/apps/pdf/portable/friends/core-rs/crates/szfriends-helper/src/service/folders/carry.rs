//! Folders on every device of the person (`szfriends_core::store::carried`). Between devices a chat goes by a name
//! that each of them can work out, never by its ID here. A chat that is not here yet waits in the folder's list.
//! A picture is the person's own mark on a folder, or on a linked app's tab: no friend and no app ever gets it.
use super::*;
use crate::service::State;
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use szfriends_core::store::carried::{self, FOLDERS};

const ORDER: &str = "fo/order";
const PICTURE: &str = "fo/pic/";
/// Which file shows which folder or app, by the name its picture is carried under.
const FILES: &str = "szchat.folder.pictures.v1";
const WAITING_MAX: usize = 2000;
/// While chats arrive one after the other.
const AGAIN: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(in crate::service) struct Carry {
    /// Moves on with every change; the list says it, so that an app asks for the folders again.
    pub(in crate::service) revision: i64,
    seen: Option<u64>,
    looked: Option<Instant>,
    begun: bool,
    pub(super) mutes: mute::Mutes,
    /// The muted folders as the apps know them.
    pub(super) muted: Vec<(String, Option<i64>)>,
}

#[derive(Serialize, Deserialize)]
struct Shared {
    name: String,
    chats: BTreeSet<String>,
}

fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    parts.iter().for_each(|part| {
        hash.update(part);
        hash.update([0]);
    });
    hex::encode(&hash.finalize()[..16])
}

pub(super) fn read_book(conn: &Connection) -> Result<Book> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key=?1", [KEY], |r| r.get(0)).optional().map_err(internal)?;
    raw.map_or_else(|| Ok(Book::default()), |data| serde_json::from_str(&data).map_err(internal))
}

fn app_name(conn: &Connection, app: &str) -> Result<Option<String>> {
    let sql = "SELECT f.identity_pk,a.source FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer
        WHERE a.app=?1 AND f.identity_pk IS NOT NULL";
    let found = conn.query_row(sql, [app], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)));
    Ok(found.optional().map_err(internal)?.map(|(key, source)| digest(&[&key, source.as_bytes()])))
}

/// What the person's devices call an app's tab: this very link of it, and the app, to find it again when it was linked
/// anew from another place. Not the app when two links of it are here: which one was meant would be a guess.
pub(super) fn tab_name(conn: &Connection, app: &str) -> Result<Option<String>> {
    let linked = linked_tabs(conn)?;
    let Some((_, name, source)) = linked.iter().find(|(id, ..)| id == app) else { return Ok(None) };
    let one = linked.iter().filter(|(.., other)| other == source).count() == 1;
    Ok(Some(format!("{}{name}{}", tree::APP, if one { format!("/{source}") } else { String::new() })))
}

/// The apps linked here: the ID, what the other devices call this link, and which app it is.
pub(super) fn linked_tabs(conn: &Connection) -> Result<Vec<(String, String, String)>> {
    let sql = "SELECT app,source FROM szp_apps WHERE linked=1 ORDER BY app";
    let mut read = conn.prepare(sql).map_err(internal)?;
    let rows = read.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(internal)?;
    let mut linked = vec![];
    for row in rows {
        let (app, source): (String, String) = row.map_err(internal)?;
        if let Some(name) = app_name(conn, &app)?.filter(|_| super::super::plugins::usable(conn, &app)) {
            linked.push((app, name, source));
        }
    }
    Ok(linked)
}

/// Which of them a folder's tab is.
pub(super) fn tab_here<'a>(linked: &'a [(String, String, String)], tab: &str) -> Option<&'a str> {
    let tab = tab.strip_prefix(tree::APP)?;
    let (name, source) = tab.split_once('/').map_or((tab, None), |(name, source)| (name, Some(source)));
    let same = linked.iter().find(|(_, link, _)| link == name).or_else(|| {
        let mut of = linked.iter().filter(|(.., app)| source == Some(app.as_str()));
        of.next().filter(|_| of.next().is_none())
    });
    same.map(|(app, ..)| app.as_str())
}

/// What the person's other devices call this chat.
fn chat_name(conn: &Connection, id: &str) -> Result<Option<String>> {
    if let Some(gid) = id.strip_prefix("group:") {
        return Ok(Some(format!("g{gid}")));
    }
    if let Some(channel) = id.strip_prefix(CHANNEL) {
        return Ok(Some(format!("c{channel}"))); // made from what every device of the person has of it
    }
    if let Some((app, thread)) = id.strip_prefix(super::super::plugins::REF).and_then(|rest| rest.split_once(':')) {
        return Ok(app_name(conn, app)?.map(|name| format!("l{}", digest(&[name.as_bytes(), thread.as_bytes()]))));
    }
    let sql = "SELECT identity_pk FROM friends WHERE conversation_id=?1 AND identity_pk IS NOT NULL";
    let key: Option<Vec<u8>> = conn.query_row(sql, [id], |r| r.get(0)).optional().map_err(internal)?;
    Ok(key.map(|key| format!("p{}", digest(&[&key]))))
}

/// Every chat here by that name.
fn chats_here(conn: &Connection) -> Result<BTreeMap<String, String>> {
    let mut here = BTreeMap::new();
    let mut ids: Vec<String> = vec![];
    let mut read = |sql: &str| -> rusqlite::Result<()> {
        let mut q = conn.prepare(sql)?;
        for id in q.query_map([], |r| r.get(0))? {
            ids.push(id?);
        }
        Ok(())
    };
    read("SELECT conversation_id FROM friends WHERE identity_pk IS NOT NULL").map_err(internal)?;
    let _ = read("SELECT 'group:'||gid FROM group_threads");
    let _ = read("SELECT 'channel:'||id FROM feedback_channels");
    for id in ids {
        if let Some(name) = chat_name(conn, &id)? {
            here.insert(name, id);
        }
    }
    let mut q = conn
        .prepare("SELECT app,thread FROM szp_threads WHERE outgoing=0 UNION SELECT app,thread FROM szp_items ORDER BY 1")
        .map_err(internal)?;
    let threads = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(internal)?;
    let mut last: (String, Option<String>) = Default::default();
    for row in threads {
        let (app, thread) = row.map_err(internal)?;
        if last.0 != app {
            last = (app.clone(), app_name(conn, &app)?);
        }
        if let Some(name) = &last.1 {
            let id = format!("{}{app}:{thread}", super::super::plugins::REF);
            here.insert(format!("l{}", digest(&[name.as_bytes(), thread.as_bytes()])), id);
        }
    }
    Ok(here)
}

/// `edited`: the person changed something here, so the order is theirs too. Whether the others have news.
pub(super) fn export(conn: &Connection, book: &Book, before: &[String], edited: bool) -> Result<bool> {
    let mut news = false;
    for folder in &book.folders {
        let mut chats = book.waiting.get(&folder.id).cloned().unwrap_or_default();
        for id in &folder.chat_ids {
            chats.extend(chat_name(conn, id)?);
        }
        let value = serde_json::to_vec(&Shared { name: folder.name.clone(), chats }).map_err(internal)?;
        news |= carried::put(conn, &format!("{FOLDERS}{}", folder.id), &value).map_err(internal)?;
    }
    let kept = |id: &String| book.folders.iter().any(|f| f.id == *id);
    for id in before.iter().filter(|id| !kept(id)) {
        news |= carried::put(conn, &format!("{FOLDERS}{id}"), b"").map_err(internal)?;
        // An undo may bring back a folder that Assistant deleted.
        if book.manual.as_ref().is_none_or(|m| m.iter().all(|f| f.id != *id)) && files(conn)?.contains_key(id) {
            news |= show(conn, id, None, b"")?;
        }
    }
    if edited {
        news |= tree::record(conn, &book.folders)?;
        let order: Vec<&String> = book.folders.iter().map(|f| &f.id).collect();
        news |= carried::put(conn, ORDER, &serde_json::to_vec(&order).map_err(internal)?).map_err(internal)?;
    }
    Ok(news)
}

fn place(folders: &mut Vec<Folder>, id: &str, name: &str, chats: &BTreeSet<String>, conn: &Connection) -> Result<()> {
    match folders.iter_mut().find(|f| f.id == id) {
        Some(folder) => {
            folder.name = name.to_owned();
            let mut own = BTreeSet::new();
            for chat in &folder.chat_ids {
                if chat_name(conn, chat)?.is_none() {
                    own.insert(chat.clone()); // the other devices cannot know it
                }
            }
            folder.chat_ids = chats.iter().cloned().chain(own).collect();
        }
        None => {
            folders.push(Folder { id: id.to_owned(), name: name.to_owned(), chat_ids: chats.clone(), parent_id: None, tab: None })
        }
    }
    Ok(())
}

/// Two devices made a folder of the same name: one is left, with the chats of both. Every device picks the same one.
/// Which went, and what it is now.
fn join_same_names(folders: &mut Vec<Folder>) -> Vec<(String, String)> {
    let mut joined = vec![];
    let mut at = 0;
    while at < folders.len() {
        let name = folders[at].name.to_lowercase();
        if let Some(other) = (at + 1..folders.len()).find(|i| folders[*i].name.to_lowercase() == name) {
            let second = folders.remove(other);
            let first = &mut folders[at];
            first.chat_ids.extend(second.chat_ids);
            if second.id < first.id {
                joined.push((std::mem::replace(&mut first.id, second.id.clone()), second.id));
                first.name = second.name;
            } else {
                joined.push((second.id, first.id.clone()));
            }
        } else {
            at += 1;
        }
    }
    joined
}

/// Whether the other devices have news of it.
fn import(conn: &Connection, book: &mut Book, news: Vec<(String, Vec<u8>)>) -> Result<bool> {
    let here = chats_here(conn)?;
    let mut gone: Vec<(String, String)> = vec![];
    let known = |folders: &[Folder]| folders.iter().map(|f| f.id.clone()).collect::<HashSet<_>>();
    let mut placed = book.manual.as_deref().map(known).unwrap_or_default();
    placed.retain(|id| !news.iter().any(|(key, _)| key.strip_prefix(tree::PLACE) == Some(id)));
    for (key, value) in news {
        let id = &key[FOLDERS.len()..];
        if key == ORDER || key.starts_with(PICTURE) || key.starts_with(tree::PLACE) {
            continue;
        }
        if value.is_empty() {
            gone.extend(book.folders.iter().filter(|f| f.id == id).map(|f| (f.id.clone(), f.name.to_lowercase())));
            book.folders.retain(|f| f.id != id);
            book.waiting.remove(id);
            if let Some(manual) = &mut book.manual {
                manual.retain(|f| f.id != id);
            }
            continue;
        }
        let Ok(shared) = serde_json::from_slice::<Shared>(&value) else { continue };
        let Ok(name) = name(&shared.name) else { continue };
        let chats: BTreeSet<String> = shared.chats.iter().filter_map(|c| here.get(c).cloned()).collect();
        let waiting = shared.chats.into_iter().filter(|c| !here.contains_key(c)).take(WAITING_MAX).collect();
        place(&mut book.folders, id, &name, &chats, conn)?;
        if let Some(manual) = &mut book.manual {
            place(manual, id, &name, &chats, conn)?;
        }
        book.waiting.insert(id.to_owned(), waiting);
    }
    for (id, waiting) in &mut book.waiting {
        let found: Vec<String> = waiting.iter().filter(|c| here.contains_key(*c)).cloned().collect();
        for chat in &found {
            waiting.remove(chat);
            for folders in [Some(&mut book.folders), book.manual.as_mut()].into_iter().flatten() {
                folders.iter_mut().filter(|f| f.id == *id).for_each(|f| {
                    f.chat_ids.insert(here[chat].clone());
                });
            }
        }
    }
    book.waiting.retain(|_, waiting| !waiting.is_empty());
    let mut joined = join_same_names(&mut book.folders);
    // Another device made one of the two before this one could.
    let same = |name: &str| book.folders.iter().find(|f| f.name.to_lowercase() == name).map(|f| f.id.clone());
    joined.extend(gone.into_iter().filter_map(|(id, name)| Some((id, same(&name)?))));
    let mut told = false;
    for (gone, kept) in joined.iter().filter(|(gone, kept)| gone != kept) {
        told |= tree::joined(conn, gone, kept)?;
        told |= mute::joined(conn, gone, kept)?;
    }
    let order = carried::all(conn, FOLDERS, false).map_err(internal)?.into_iter().find(|(name, _)| name == ORDER);
    let order: Vec<String> = order.and_then(|(_, v)| serde_json::from_slice(&v).ok()).unwrap_or_default();
    book.folders.sort_by_key(|f| order.iter().position(|id| *id == f.id).unwrap_or(usize::MAX));
    tree::read(conn, &mut book.folders)?;
    if let Some(manual) = &mut book.manual {
        join_same_names(manual);
        // Where another device put a folder, it stays after an undo here.
        for folder in manual.iter_mut() {
            let Some(now) = book.folders.iter().find(|f| f.id == folder.id) else { continue };
            if !placed.contains(&folder.id) {
                (folder.parent_id, folder.tab) = (now.parent_id.clone(), now.tab.clone());
            } else if folder.parent_id.is_none() && now.parent_id.is_none() && folder.tab.is_none() {
                // A version before tabs left it out here. Nothing that an undo takes back puts a folder into a tab.
                folder.tab = now.tab.clone();
            }
        }
        tree::in_order(manual);
    }
    Ok(told)
}

/// After every input: what the other devices changed is taken, and chats that have come are put where they belong.
pub(in crate::service) fn pass(state: &mut State) {
    let version = state.store.version();
    let carry = &mut state.carry;
    if carry.seen == Some(version) || carry.looked.is_some_and(|at| at.elapsed() < AGAIN) {
        return;
    }
    carry.looked = Some(Instant::now());
    let begun = std::mem::replace(&mut carry.begun, true);
    if !begun {
        // What the other devices told an older version of this app, which did not know it. `store/presence.rs` tells no
        // friend what was read before this has run, so it has to run once after every start.
        state.devices.engine.apply_pending_events(&state.store);
    }
    match take(state, begun) {
        Ok((changed, news)) => {
            if changed {
                state.carry.revision += 1;
                state.changed();
            }
            if news {
                state.schedule_sync_capture();
            }
        }
        Err(_) => crate::log!("folders: what another device changed could not be taken"),
    }
    mute::news(state);
    state.carry.seen = Some(state.store.version());
}

/// Whether something changed here, and whether the other devices have news.
fn take(state: &mut State, begun: bool) -> Result<(bool, bool)> {
    let conn = state.store.connection();
    let first = !begun && carried::all(conn, FOLDERS, false).map_err(internal)?.is_empty();
    let news = carried::all(conn, FOLDERS, true).map_err(internal)?;
    let mut book = read_book(conn)?;
    // What the other devices told of folders inside folders while this app did not know them.
    let told = !begun && tree::any(conn)?;
    if news.is_empty() && !told && book.waiting.is_empty() && !(first && !book.folders.is_empty()) {
        return Ok((false, false));
    }
    let pictures: Vec<_> = news
        .iter()
        .filter_map(|(name, value)| Some((name.strip_prefix(PICTURE)?.to_owned(), value.clone())))
        .collect();
    let received: Vec<_> = pictures
        .into_iter()
        .map(|(id, jpeg)| {
            let file = (!jpeg.is_empty()).then(|| state.photo_received(&jpeg)).flatten();
            (id, file)
        })
        .collect();
    let tx = conn.unchecked_transaction().map_err(internal)?;
    let before = serde_json::to_string(&(&book.folders, &book.waiting)).map_err(internal)?;
    let ids: Vec<String> = book.folders.iter().map(|f| f.id.clone()).collect();
    let mut told = import(&tx, &mut book, news)?;
    let mut changed = before != serde_json::to_string(&(&book.folders, &book.waiting)).map_err(internal)?;
    let mut shown = files(&tx)?;
    for (id, file) in received {
        let path = file.and_then(|picture| picture.path);
        changed |= match path {
            Some(path) => shown.insert(id, path.clone()) != Some(path),
            None => shown.remove(&id).is_some(),
        };
    }
    if changed {
        book.revision += 1;
        let data = serde_json::to_string(&book).map_err(internal)?;
        tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [KEY, &data]).map_err(internal)?;
        save_files(&tx, &shown)?;
    }
    carried::taken(&tx, FOLDERS).map_err(internal)?;
    told |= export(&tx, &book, &ids, first)?;
    tx.commit().map_err(internal)?;
    if changed {
        state.assistant_tickets = Default::default();
    }
    Ok((changed, told))
}

// Pictures

fn files(conn: &Connection) -> Result<BTreeMap<String, String>> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key=?1", [FILES], |r| r.get(0)).optional().map_err(internal)?;
    Ok(raw.and_then(|data| serde_json::from_str(&data).ok()).unwrap_or_default())
}

fn save_files(conn: &Connection, files: &BTreeMap<String, String>) -> Result<()> {
    let data = serde_json::to_string(files).map_err(internal)?;
    conn.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![FILES, data]).map_err(internal)?;
    Ok(())
}

fn show(conn: &Connection, id: &str, path: Option<String>, jpeg: &[u8]) -> Result<bool> {
    let mut shown = files(conn)?;
    match path {
        Some(path) => shown.insert(id.to_owned(), path),
        None => shown.remove(id),
    };
    save_files(conn, &shown)?;
    carried::put(conn, &format!("{PICTURE}{id}"), jpeg).map_err(internal)
}

/// Where the file of a folder's picture is.
pub(super) fn picture(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(files(conn)?.remove(id))
}
/// The same again, for a folder that comes back.
pub(super) fn picture_again(conn: &Connection, id: &str, path: Option<String>) -> Result<()> {
    if let Some((path, jpeg)) = path.and_then(|path| std::fs::read(&path).ok().map(|jpeg| (path, jpeg))) {
        show(conn, id, Some(path), &jpeg)?;
    }
    Ok(())
}

fn avatar(path: &str) -> Value {
    json!({"kind":"image","path":path})
}

/// `avatar` on the folders that have a picture.
pub(super) fn with_pictures(conn: &Connection, folders: &[Folder]) -> Result<Value> {
    let shown = files(conn)?;
    let mut rows = json!(folders);
    for row in rows.as_array_mut().into_iter().flatten() {
        if let Some(path) = row["id"].as_str().and_then(|id| shown.get(id)) {
            row["avatar"] = avatar(path);
        }
    }
    Ok(rows)
}

/// The picture the person gave a linked app's tab.
pub(in crate::service) fn app_picture(conn: &Connection, app: &str) -> Option<String> {
    let mut shown = files(conn).ok().filter(|f| f.keys().any(|k| k.starts_with("app-")))?;
    shown.remove(&format!("app-{}", app_name(conn, app).ok()??))
}

/// `set_folder_picture`: a folder's, or a linked app's tab.
pub(in crate::service) fn set_picture(state: &mut State, req: &Value) -> Answer {
    let conn = state.store.connection();
    let wrong = |name: &'static str| IntentError::field("not_found", name);
    let id = match (req["folder_id"].as_str(), req["app_id"].as_str()) {
        (Some(id), None) => {
            let found = read_book(conn)?.folders.into_iter().find(|f| f.id == id);
            found.ok_or_else(|| wrong("folder_id"))?.id
        }
        (None, Some(app)) => format!("app-{}", app_name(conn, app)?.ok_or_else(|| wrong("app_id"))?),
        _ => return Err(IntentError::field("invalid_field", "folder_id")),
    };
    let path = state.chosen_photo(&req["picture"])?.and_then(|picture| picture.path);
    let jpeg = match &path {
        Some(path) => std::fs::read(path).map_err(internal)?,
        None => vec![],
    };
    show(conn, &id, path, &jpeg)?;
    state.carry.revision += 1;
    state.changed();
    state.schedule_sync_capture();
    Ok(json!({}))
}
