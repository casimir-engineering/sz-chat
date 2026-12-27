//! "My stickers" (`szfriends_core::store::stickers`): the calls of the apps, and which stickers in a chat are among them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};
use szfriends_core::intents::IntentError;
use szfriends_core::store::carried::{self, STICKERS};
use szfriends_core::store::stickers::{self, Sticker, MOST, SIZE_MAX, TOTAL_MAX};
use szfriends_core::store::unix_now;

use super::auto_files::Network;
use super::intents::Answer;
use super::State;

pub(super) const CAPABILITY: &str = "stickers";
/// `sticker_add` takes a picture's `path` too, and photos in chats say when they are among the stickers.
pub(super) const FROM_FILE: &str = "stickers.file";
pub(super) const CALLS: [&str; 5] = ["stickers", "stickers_shown", "sticker_add", "sticker_remove", "sticker_place"];
/// While many come one after the other.
const AGAIN: Duration = Duration::from_secs(1);
const TELL_AGAIN: Duration = Duration::from_secs(5);
/// More than one screen of the panel.
const SHOWN_MOST: usize = 60;
const STEP: i64 = 1_000_000;

/// A picture as it was when it was read.
struct Read {
    changed: Option<SystemTime>,
    size: u64,
    hash: String,
}

#[derive(Default)]
pub(super) struct Stickers {
    /// Moves on with every change; the list says it, so that an app asks again.
    revision: i64,
    begun: bool,
    /// What earlier versions stored so that some apps can't open it.
    right: Option<stickers::PutRight>,
    seen: Option<u64>,
    looked: Option<Instant>,
    /// What the records said then.
    known: Vec<u8>,
    /// Pictures of stickers in open chats. By their ID one can be added.
    read: RefCell<HashMap<PathBuf, Read>>,
    /// How large the photos in open chats are, looked up once: a chat is drawn again and again, and a file may lie on a
    /// slow disk or on one that is gone.
    sizes: RefCell<HashMap<PathBuf, Option<u64>>>,
    /// What each app has on the screen in its open panel.
    shown: BTreeMap<u64, Vec<String>>,
    /// Pictures came that the other devices do not know of yet.
    untold: bool,
    told: Option<Instant>,
    /// Removed since the start, with when they were sent: Undo brings them back.
    removed: HashMap<String, (Sticker, Option<i64>)>,
}

fn internal<T>(_: T) -> IntentError {
    IntentError::new("internal")
}
fn unknown() -> IntentError {
    IntentError::field("not_found", "sticker_id")
}
fn full(field: &'static str) -> IntentError {
    IntentError::field("limit", field)
}
fn now_ms() -> i64 {
    (unix_now() * 1000.0) as i64
}

/// The format, width and height of a picture that can be a sticker, and whether it moves.
fn facts(bytes: &[u8], path: &Path) -> Option<(&'static str, u32, u32, bool)> {
    let (width, height) = super::plugins::media::sides(path.to_str()?)?;
    let has = |mark: &[u8]| bytes.windows(mark.len()).filter(|w| *w == mark).take(2).count();
    let (ending, moving) = if bytes.starts_with(b"GIF8") {
        ("gif", has(&[0x21, 0xf9, 0x04]) > 1)
    } else if bytes.starts_with(b"RIFF") {
        ("webp", bytes.get(12..16) == Some(b"VP8X") && bytes.get(20).is_some_and(|flags| flags & 2 != 0))
    } else if bytes.starts_with(b"\x89PNG") {
        ("png", has(b"acTL") > 0)
    } else {
        ("jpg", false)
    };
    let sides = 1..=8192;
    (sides.contains(&width) && sides.contains(&height)).then_some((ending, width, height, moving))
}

impl Stickers {
    pub(super) fn revision(&self) -> i64 {
        self.revision
    }

    /// The digest of a picture that can be a sticker. Read once, as long as the file stays the same.
    fn hash(&self, path: &str) -> Option<String> {
        let path = Path::new(path);
        let about = std::fs::metadata(path).ok().filter(|m| m.is_file() && (1..=SIZE_MAX).contains(&m.len()))?;
        let mut read = self.read.borrow_mut();
        let same = |one: &&Read| one.size == about.len() && one.changed == about.modified().ok();
        if let Some(one) = read.get(path).filter(same) {
            return Some(one.hash.clone());
        }
        let hash = hex::encode(stickers::digest_of(path)?);
        read.insert(path.to_owned(), Read { changed: about.modified().ok(), size: about.len(), hash: hash.clone() });
        Some(hash)
    }

    fn size(&self, path: &str) -> Option<u64> {
        let about = || std::fs::metadata(path).ok().map(|m| m.len());
        *self.sizes.borrow_mut().entry(PathBuf::from(path)).or_insert_with(about)
    }

    fn path_of(&self, id: &str) -> Option<PathBuf> {
        self.read.borrow().iter().find(|(path, one)| one.hash.starts_with(id) && path.is_file()).map(|(path, _)| path.clone())
    }
}

/// Which pictures may be copied now. All come by themselves only where data has no limit, which a phone has to know for
/// sure; else just the ones the person is looking at.
fn copies(state: &mut State) {
    let all = state.photo_network() == Some(Network::Wifi);
    let clients = &state.clients;
    state.stickers.shown.retain(|client, _| clients.contains_key(client));
    let shown: BTreeSet<String> = state.stickers.shown.values().flatten().cloned().collect();
    let copies = &mut state.devices.engine.sticker_copies;
    if copies.all == all && copies.shown == shown {
        return;
    }
    for id in shown.difference(&copies.shown) {
        state.pulls.try_now(id);
    }
    (copies.all, copies.shown) = (all, shown);
    // One on its way that may not come any more stops, and what arrived of it waits.
    let ids: Vec<String> = stickers::all(state.store.connection()).unwrap_or_default().iter().map(|s| s.id().to_owned()).collect();
    let wanted = state.devices.engine.files_wanted(&state.store);
    for id in ids.iter().filter(|id| !wanted.iter().any(|f| f.transfer_id == **id)) {
        state.pull_not_wanted(id);
        for exchange in state.devices.exchanges.values_mut() {
            exchange.stop_copy(id);
        }
    }
    state.pump_sync();
    state.reconsider_pulls();
}

/// After every input: what another device changed, or a picture that came, is news to the apps here.
pub(super) fn pass(state: &mut State) {
    copies(state);
    let version = state.store.version();
    let came = state.devices.engine.sticker_copies.came;
    let area = &mut state.stickers;
    if area.seen == Some(version) && !came && !area.untold && area.right.is_none() || area.looked.is_some_and(|at| at.elapsed() < AGAIN) {
        return;
    }
    area.looked = Some(Instant::now());
    let me = state.devices.engine.device_key();
    if !std::mem::replace(&mut area.begun, true) {
        stickers::clean(&state.store);
        area.untold = true;
        area.right = stickers::PutRight::new(&state.store);
    }
    if came {
        area.untold = true;
        area.revision += 1;
        state.devices.engine.sticker_copies.came = false;
        state.changed();
    }
    if let Some(right) = &mut state.stickers.right {
        if right.go_on(&state.store) {
            state.stickers.right = None;
        }
        state.stickers.revision += 1;
        state.changed();
    }
    let area = &state.stickers;
    let due = area.untold && area.told.is_none_or(|at| at.elapsed() >= TELL_AGAIN);
    if due {
        state.stickers.untold = false;
        state.stickers.told = Some(Instant::now());
        if stickers::tell(&state.store, &me).unwrap_or(false) {
            state.schedule_sync_capture();
        }
    }
    look(state);
    // Last, so that what this changes is looked at again: there may be more of them.
    if state.devices.engine.stickers_in_chats(&state.store) {
        state.changed();
    }
}

fn look(state: &mut State) {
    // Which device has which pictures changes nothing in the apps.
    let mine = |name: &str| !name.starts_with("sk/h/");
    let mut known = vec![];
    for (name, value) in carried::all(state.store.connection(), STICKERS, false).unwrap_or_default() {
        if mine(&name) {
            known.extend(name.into_bytes());
            known.extend(value);
            known.push(0);
        }
    }
    if known != state.stickers.known {
        state.stickers.known = known;
        state.stickers.revision += 1;
        state.changed();
    }
    state.stickers.seen = Some(state.store.version());
}

fn snapshot(state: &State) -> Answer {
    let conn = state.store.connection();
    let list = stickers::all(conn).map_err(internal)?;
    let rows: Vec<Value> = list
        .iter()
        .map(|one| {
            json!({"id": one.id(), "path": stickers::picture(state.store.state_dir(), one), "width": one.width,
                "height": one.height, "moving": one.moving, "size": one.size})
        })
        .collect();
    let recent = stickers::recent(conn, &list).map_err(internal)?;
    Ok(json!({"revision": state.stickers.revision, "stickers": rows, "recent": recent, "max": MOST}))
}

pub(super) fn answer(state: &mut State, client: u64, kind: &str, req: &Value) -> Answer {
    if kind == "stickers" {
        look(state);
        return snapshot(state);
    }
    if kind == "stickers_shown" {
        let bad = || IntentError::field("invalid_field", "sticker_ids");
        let ids = req["sticker_ids"].as_array().filter(|ids| ids.len() <= SHOWN_MOST).ok_or_else(bad)?;
        let ids: Option<Vec<String>> = ids.iter().map(|id| id.as_str().map(str::to_owned)).collect();
        state.stickers.shown.insert(client, ids.ok_or_else(bad)?);
        copies(state);
        return Ok(json!({}));
    }
    // A picture that is in no chat as a sticker: one the app made or that the person chose.
    let file = match &req["path"] {
        Value::String(path) if kind == "sticker_add" => Some(PathBuf::from(path)),
        _ => None,
    };
    let id = match &file {
        Some(path) => id_of(path).ok_or_else(|| IntentError::field("invalid_field", "path"))?,
        None => req["sticker_id"].as_str().filter(|id| id.len() == 32).ok_or_else(unknown)?.to_owned(),
    };
    let index = req["index"].as_u64().map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    let conn = state.store.connection();
    match kind {
        "sticker_add" => add(state, &id, index, file)?,
        "sticker_remove" => {
            let one = stickers::get(conn, &id).ok_or_else(unknown)?;
            let sent = stickers::sent_at(conn, &id);
            stickers::remove(conn, &id).map_err(internal)?;
            state.stickers.removed.insert(id.clone(), (one, sent));
        }
        _ => {
            let index = index.ok_or_else(|| IntentError::field("invalid_field", "index"))?;
            if !stickers::place(conn, &id, index).map_err(internal)? {
                return Err(unknown());
            }
        }
    }
    let _ = stickers::tell(&state.store, &state.devices.engine.device_key());
    state.schedule_sync_capture();
    look(state);
    let mut answer = snapshot(state)?;
    if kind == "sticker_add" {
        answer["added"] = json!(id);
    }
    Ok(answer)
}

/// Of a picture that can be a sticker.
fn id_of(path: &Path) -> Option<String> {
    let about = std::fs::metadata(path).ok().filter(|m| m.is_file() && (1..=SIZE_MAX).contains(&m.len()))?;
    path.is_absolute().then_some(about)?;
    facts(&std::fs::read(path).ok()?, path)?;
    Some(hex::encode(stickers::digest_of(path)?)[..32].to_owned())
}

/// `file`: the picture, where no chat has it.
fn add(state: &mut State, id: &str, index: Option<usize>, file: Option<PathBuf>) -> Result<(), IntentError> {
    let conn = state.store.connection();
    let list = stickers::all(conn).map_err(internal)?;
    let here = list.iter().any(|one| one.id() == id);
    if !here {
        let folder = state.store.state_dir();
        let removed = state.stickers.removed.get(id).cloned();
        let (mut one, sent, from) = match removed {
            Some((one, sent)) => (one, sent, None),
            None => {
                let path = file.clone().or_else(|| state.stickers.path_of(id)).ok_or_else(unknown)?;
                let bytes = std::fs::read(&path).map_err(|_| unknown())?;
                let hash = hex::encode(stickers::digest_of(&path).ok_or_else(unknown)?);
                let (ending, width, height, moving) = facts(&bytes, &path).filter(|_| hash.starts_with(id)).ok_or_else(unknown)?;
                let size = bytes.len() as u64;
                (Sticker { hash, ending: ending.into(), size, width, height, moving, order: 0 }, None, Some(path))
            }
        };
        if list.len() >= MOST {
            return Err(full("stickers"));
        }
        if list.iter().map(|s| s.size).sum::<u64>() + one.size > TOTAL_MAX {
            return Err(full("sticker_space"));
        }
        one.order = now_ms().saturating_mul(1000).max(list.first().map_or(0, |s| s.order).saturating_add(STEP));
        if let Some(from) = from {
            stickers::keep(folder, &one, &from, false).map_err(|_| IntentError::new("disk_full"))?;
        }
        stickers::save(conn, &one).map_err(internal)?;
        if let Some(at) = sent {
            stickers::sent(conn, id, at).map_err(internal)?;
        }
    }
    if here || index.is_some() {
        stickers::place(conn, id, index.unwrap_or(0)).map_err(internal)?;
    }
    // One whose picture was still on another device.
    if let Some((from, one)) = file.zip(stickers::get(conn, id)) {
        if stickers::picture(state.store.state_dir(), &one).is_none() {
            stickers::keep(state.store.state_dir(), &one, &from, false).map_err(|_| IntentError::new("disk_full"))?;
            state.stickers.revision += 1;
            state.changed();
        }
    }
    state.stickers.removed.remove(id);
    Ok(())
}

/// `send_sticker` as the `send_files` it is in every kind of chat.
pub(super) fn to_send(state: &mut State, req: &Value) -> Answer {
    let id = req["sticker_id"].as_str().ok_or_else(unknown)?;
    let one = stickers::get(state.store.connection(), id).ok_or_else(unknown)?;
    let path = stickers::to_send(state.store.state_dir(), &one).ok_or_else(|| IntentError::new("unavailable"))?;
    let _ = stickers::sent(state.store.connection(), id, now_ms());
    state.schedule_sync_capture();
    look(state);
    Ok(json!({"type": "send_files", "conversation_id": req["conversation_id"], "client_token": req["client_token"],
        "files": [{"path": path, "display_name": one.file_name()}]}))
}

impl State {
    /// Friends' stickers are known by their name, those of linked apps by what the app said. Both say whether they are
    /// among the person's own. A photo says so only when it is.
    pub(super) fn mark_stickers(&self, data: &mut Value) {
        let mut own: Option<BTreeSet<u64>> = None;
        for key in ["items", "messages"] {
            for item in data[key].as_array_mut().into_iter().flatten().filter(|item| item["kind"] == "transfer") {
                if item["sticker"] != true {
                    let Some((width, height)) = item["file"]["name"].as_str().and_then(stickers::sides) else {
                        self.mark_photo(item, &mut own);
                        continue;
                    };
                    item["sticker"] = json!(true);
                    (item["width"], item["height"]) = (json!(width), json!(height));
                } else if item["width"].is_null() {
                    let (width, height) = (item["thumbnail"]["width"].clone(), item["thumbnail"]["height"].clone());
                    (item["width"], item["height"]) = (width, height);
                }
                let file = &item["file"];
                let picture = file["name"].as_str().and_then(stickers::ending).and(file["path"].as_str());
                if let Some(hash) = picture.and_then(|path| self.stickers.hash(path)) {
                    let id = &hash[..32];
                    item["my_sticker"] = json!(stickers::get(self.store.connection(), id).is_some());
                    item["sticker_id"] = json!(id);
                }
            }
        }
    }

    /// Only one as large as a sticker, to the byte, is read. `own`: how large they are.
    fn mark_photo(&self, item: &mut Value, own: &mut Option<BTreeSet<u64>>) {
        let file = &item["file"];
        let Some(path) = file["name"].as_str().and_then(stickers::ending).and(file["path"].as_str()) else { return };
        let conn = self.store.connection();
        let own = own.get_or_insert_with(|| stickers::all(conn).unwrap_or_default().iter().map(|s| s.size).collect());
        if own.is_empty() || !self.stickers.size(path).is_some_and(|size| own.contains(&size)) {
            return;
        }
        if let Some(id) = self.stickers.hash(path).map(|hash| hash[..32].to_owned()) {
            if stickers::get(conn, &id).is_some() {
                item["my_sticker"] = json!(true);
                item["sticker_id"] = json!(id);
            }
        }
    }
}
