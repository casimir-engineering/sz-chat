//! The person's own stickers, on every device of theirs. What is known of each is a small record in `carried.rs`; its
//! picture is a file here, copied from another own device as files are (`sync/files.rs`), so that it never holds up a
//! message. A sticker's ID is the beginning of its picture's digest: the same one added on two devices is one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::carried::{self, STICKERS};
use super::{sync_log, Result, Store};
use crate::sync::Kind;

/// One each: what is known of the sticker, by its ID.
const ITEM: &str = "sk/i/";
/// When it was last sent, in milliseconds.
const USED: &str = "sk/u/";
/// The pictures a device has, by its key: their IDs one after the other.
const HELD: &str = "sk/h/";

/// Telegram keeps 5 or 10, beside its packs. Here it is the whole collection.
pub const MOST: usize = 200;
pub const RECENT: usize = 30;
pub const SIZE_MAX: u64 = 2_000_000;
pub const TOTAL_MAX: u64 = 100_000_000;
const ENDINGS: [&str; 5] = ["webp", "gif", "png", "jpg", "jpeg"];

#[derive(Clone, Debug, PartialEq)]
pub struct Sticker {
    /// The whole digest of its picture, as files have it (`transfer_files::file_digest`), in hex.
    pub hash: String,
    pub ending: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub moving: bool,
    /// The highest comes first.
    pub order: i64,
}

impl Sticker {
    pub fn id(&self) -> &str {
        &self.hash[..32]
    }
    pub fn digest(&self) -> Option<[u8; 32]> {
        hex::decode(&self.hash).ok()?.try_into().ok()
    }
    /// What it is called when it is sent. Apps know a sticker by it ([`sides`]); to older ones it is a photo.
    pub fn file_name(&self) -> String {
        format!("sticker-{}x{}.{}", self.width, self.height, self.ending)
    }
    fn read(id: &str, value: &[u8]) -> Option<Self> {
        let said: Value = serde_json::from_slice(value).ok()?;
        let side = |key: &str| said[key].as_u64().and_then(|n| u32::try_from(n).ok());
        let one = Self {
            hash: said["hash"].as_str()?.to_owned(),
            ending: said["ending"].as_str()?.to_owned(),
            size: said["size"].as_u64()?,
            width: side("width")?,
            height: side("height")?,
            moving: said["moving"] == true,
            order: said["order"].as_i64()?,
        };
        let sides = 1..=8192;
        let good = one.digest().is_some()
            && one.hash.is_ascii()
            && one.id() == id
            && ENDINGS.contains(&one.ending.as_str())
            && (1..=SIZE_MAX).contains(&one.size)
            && sides.contains(&one.width)
            && sides.contains(&one.height);
        good.then_some(one)
    }
}

/// The ending of a picture that can be a sticker.
pub fn ending(name: &str) -> Option<&'static str> {
    let end = name.rsplit_once('.')?.1.to_ascii_lowercase();
    ENDINGS.into_iter().find(|e| *e == end)
}

/// The width and height in the name of a sticker sent to a friend or a group.
pub fn sides(name: &str) -> Option<(u32, u32)> {
    let middle = name.strip_prefix("sticker-")?.rsplit_once('.')?.0;
    ending(name)?;
    let (width, height) = middle.split_once('x')?;
    let side = |text: &str| text.parse::<u32>().ok().filter(|n| (1..=8192).contains(n) && !text.starts_with('+'));
    Some((side(width)?, side(height)?))
}

/// Once per start. A version of this app that knew no stickers took what the other devices told of them for done, and
/// set no register. What a register already stands above stays done.
pub fn prepare(conn: &Connection) -> Result<()> {
    conn.execute(
        "UPDATE sync_events SET applied=0 WHERE kind=?1 AND subject LIKE 'sk/%' AND applied=1 AND body IS NOT NULL
         AND NOT EXISTS(SELECT 1 FROM sync_registers r WHERE r.key='s/'||sync_events.subject
           AND (r.lamport>sync_events.lamport OR r.lamport=sync_events.lamport AND r.author>=sync_events.author))",
        [Kind::Setting as i64],
    )?;
    Ok(())
}

/// The person's stickers, in their order.
pub fn all(conn: &Connection) -> Result<Vec<Sticker>> {
    let rows = carried::all(conn, STICKERS, false)?;
    let mut list: Vec<Sticker> =
        rows.iter().filter_map(|(name, value)| Sticker::read(name.strip_prefix(ITEM)?, value)).collect();
    list.sort_by(|a, b| b.order.cmp(&a.order).then_with(|| a.hash.cmp(&b.hash)));
    Ok(list)
}

pub fn get(conn: &Connection, id: &str) -> Option<Sticker> {
    let sql = "SELECT value FROM carried WHERE name=?1";
    let value: Vec<u8> = conn.query_row(sql, [format!("{ITEM}{id}")], |r| r.get(0)).ok()?;
    Sticker::read(id, &value)
}

/// Those sent last, the last one first.
pub fn recent(conn: &Connection, list: &[Sticker]) -> Result<Vec<String>> {
    let rows = carried::all(conn, STICKERS, false)?;
    let used: BTreeMap<&str, i64> = rows
        .iter()
        .filter_map(|(name, value)| Some((name.strip_prefix(USED)?, std::str::from_utf8(value).ok()?.parse().ok()?)))
        .collect();
    let mut last: Vec<(i64, &str)> = list.iter().filter_map(|s| Some((*used.get(s.id())?, s.id()))).collect();
    last.sort_by(|a, b| b.cmp(a));
    Ok(last.into_iter().take(RECENT).map(|(_, id)| id.to_owned()).collect())
}

pub fn save(conn: &Connection, one: &Sticker) -> Result<()> {
    let value = json!({"hash": one.hash, "ending": one.ending, "size": one.size, "width": one.width, "height": one.height,
        "moving": one.moving, "order": one.order});
    carried::put(conn, &format!("{ITEM}{}", one.id()), value.to_string().as_bytes()).map(drop)
}

/// It goes from the recent ones too.
pub fn remove(conn: &Connection, id: &str) -> Result<()> {
    carried::put(conn, &format!("{ITEM}{id}"), b"")?;
    if sent_at(conn, id).is_some() {
        carried::put(conn, &format!("{USED}{id}"), b"")?;
    }
    Ok(())
}

pub fn sent_at(conn: &Connection, id: &str) -> Option<i64> {
    let sql = "SELECT value FROM carried WHERE name=?1";
    let value: Vec<u8> = conn.query_row(sql, [format!("{USED}{id}")], |r| r.get(0)).ok()?;
    std::str::from_utf8(&value).ok()?.parse().ok()
}

pub fn sent(conn: &Connection, id: &str, at_ms: i64) -> Result<()> {
    carried::put(conn, &format!("{USED}{id}"), at_ms.to_string().as_bytes()).map(drop)
}

/// Its place in the list counted from 0, by a number between its neighbours'. Without room between them, all are numbered anew.
pub fn place(conn: &Connection, id: &str, index: usize) -> Result<bool> {
    let mut list = all(conn)?;
    let Some(from) = list.iter().position(|s| s.id() == id) else { return Ok(false) };
    let mut one = list.remove(from);
    let index = index.min(list.len());
    if index == from {
        return Ok(true);
    }
    let above = index.checked_sub(1).map(|i| list[i].order);
    let below = list.get(index).map(|s| s.order);
    const GAP: i64 = 1_000_000;
    let order = match (above, below) {
        (None, Some(below)) => below.saturating_add(GAP),
        (Some(above), None) => above.saturating_sub(GAP),
        (Some(above), Some(below)) => below + (above.saturating_sub(below)) / 2,
        (None, None) => one.order,
    };
    if above.is_none_or(|a| order < a) && below.is_none_or(|b| order > b) {
        one.order = order;
        save(conn, &one)?;
        return Ok(true);
    }
    list.insert(index, one);
    let first = list.iter().map(|s| s.order).max().unwrap_or(0);
    for (at, one) in list.iter_mut().enumerate() {
        one.order = first.saturating_sub(GAP.saturating_mul(at as i64));
        save(conn, one)?;
    }
    Ok(true)
}

fn folder(state_dir: &Path) -> PathBuf {
    state_dir.join("stickers")
}

/// Where its picture is or will be.
pub fn path(state_dir: &Path, one: &Sticker) -> PathBuf {
    folder(state_dir).join(format!("{}.{}", one.id(), one.ending))
}

/// Its picture, if it is here.
pub fn picture(state_dir: &Path, one: &Sticker) -> Option<PathBuf> {
    let path = path(state_dir, one);
    let here = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == one.size);
    here.then_some(path)
}

/// What a sent sticker's file is called, beside the pictures of the collection: `sent-` and the picture's name. It is no
/// second name (hard link) and in no folder of its own: the Mac and Windows apps open neither.
const SENT: &str = "sent-";

/// A file of its own with the same bytes and the same time. Where the disk can (APFS) it takes no room.
pub(crate) fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(to);
    let made = std::fs::copy(from, to).and_then(|_| {
        let file = std::fs::OpenOptions::new().write(true).open(to)?;
        if let Ok(time) = std::fs::metadata(from).and_then(|m| m.modified()) {
            let _ = file.set_modified(time);
        }
        // Before the only other one may go.
        file.sync_all()
    });
    if made.is_err() {
        let _ = std::fs::remove_file(to);
    }
    made
}

/// The picture to send it from: messages keep pointing there, also when the sticker is removed from the collection.
pub fn to_send(state_dir: &Path, one: &Sticker) -> Option<PathBuf> {
    let picture = picture(state_dir, one)?;
    Some(beside(state_dir, &picture).unwrap_or(picture))
}

/// The copy of `picture` that messages keep.
fn beside(state_dir: &Path, picture: &Path) -> Option<PathBuf> {
    let size = std::fs::symlink_metadata(picture).ok().filter(|m| m.is_file())?.len();
    let path = folder(state_dir).join(format!("{SENT}{}", picture.file_name()?.to_str()?));
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == size) {
        return Some(path);
    }
    let part = path.with_extension("part");
    if copy(picture, &part).and_then(|()| std::fs::rename(&part, &path)).is_err() {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    Some(path)
}

/// Messages of library 71, or sent when there was no room for a copy, point at the collection's own picture (`place`
/// empty), those of 72 and 73 at a second name in `sent`. They get the copy before that file goes. `None`: not all of
/// them have it, so the file stays.
fn let_go(store: &Store, picture: &Path, place: &str) -> Option<()> {
    // `_` is either system's separator.
    let tail = format!("%stickers_{place}{}", picture.file_name()?.to_str()?);
    let sql = "SELECT EXISTS(SELECT 1 FROM transfers WHERE outgoing=1 AND source_path LIKE ?1)";
    if !store.conn.query_row(sql, [&tail], |r| r.get::<_, bool>(0)).ok()? {
        return Some(());
    }
    let path = beside(&store.state_dir, picture)?;
    let time = super::transfer_files::modified_ns;
    // Not every disk keeps the time exactly, and a file with another time than the message knows counts as changed.
    let sql = "UPDATE transfers SET source_path=?2,
        source_mtime_ns=CASE WHEN source_mtime_ns=?3 THEN ?4 ELSE source_mtime_ns END
        WHERE outgoing=1 AND source_path LIKE ?1";
    store.conn.execute(sql, params![tail, path.to_str()?, time(picture), time(&path)]).ok().map(drop)
}

/// Set once everything 72 and 73 stored is put right.
const RIGHT: &str = "stickers/own_files";
/// For one pass: the chats wait for it.
const RIGHT_TIME: Duration = Duration::from_millis(150);

/// Libraries 72 and 73 gave sent stickers, and those in chats that came from the collection, second names. The Mac and
/// Windows apps don't open a file that has any, the collection's own included. This is what is left to put right.
#[derive(Debug, Default)]
pub struct PutRight {
    /// The last one is next.
    files: Vec<PathBuf>,
    failed: bool,
}

impl PutRight {
    /// `None` if there is nothing to do. What fails is tried again at the next start.
    pub fn new(store: &Store) -> Option<Self> {
        let old = folder(&store.state_dir).join("sent");
        let sent = std::fs::read_dir(&old).into_iter().flatten().flatten().map(|file| file.path());
        if !old.exists() && matches!(sync_log::state(&store.conn, RIGHT), Ok(rusqlite::types::Value::Integer(1))) {
            return None;
        }
        let list = all(&store.conn).unwrap_or_default();
        let mut this = Self::default();
        this.files.extend(list.iter().rev().filter_map(|one| picture(&store.state_dir, one)));
        let sql = "SELECT received_path FROM transfers WHERE file_name GLOB 'sticker-*' AND received_path IS NOT NULL
            ORDER BY created_at";
        let received = store.conn.prepare(sql).and_then(|mut q| {
            let rows = q.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        });
        this.failed = received.is_err();
        // Those in the person's own folders were never given second names.
        let ours = received.unwrap_or_default().into_iter().map(PathBuf::from).filter(|p| p.starts_with(&store.state_dir));
        this.files.extend(ours);
        this.files.retain(|path| path.is_file() && may_have_names(path));
        this.files.extend(sent);
        Some(this)
    }

    /// As much as fits in a moment. Whether that was all.
    pub fn go_on(&mut self, store: &Store) -> bool {
        let begun = Instant::now();
        let old = folder(&store.state_dir).join("sent");
        while let Some(path) = self.files.pop() {
            let done = if path.parent() == Some(&old) {
                let part = path.extension().is_some_and(|end| end == "part");
                (part || let_go(store, &path, "sent_").is_some()) && std::fs::remove_file(&path).is_ok()
            } else {
                // Hidden: beside a received file any other name may be somebody's file.
                let part = super::destination::part_path(&path);
                let made = copy(&path, &part).and_then(|()| std::fs::rename(&part, &path)).is_ok();
                if !made {
                    let _ = std::fs::remove_file(&part);
                }
                made
            };
            self.failed |= !done;
            if begun.elapsed() >= RIGHT_TIME && !self.files.is_empty() {
                return false;
            }
        }
        // Only when it is empty.
        let _ = std::fs::remove_dir(&old);
        if !self.failed {
            let _ = sync_log::set_state(&store.conn, RIGHT, rusqlite::types::Value::Integer(1));
        }
        true
    }
}

/// Whether the file has several names, or the system doesn't say.
fn may_have_names(path: &Path) -> bool {
    #[cfg(unix)]
    return std::fs::symlink_metadata(path).is_ok_and(|m| std::os::unix::fs::MetadataExt::nlink(&m) > 1);
    #[cfg(not(unix))]
    path.is_file()
}

pub fn digest_of(path: &Path) -> Option<[u8; 32]> {
    super::transfer_files::file_digest(path, u64::MAX).ok()
}

/// Keeps the picture at `from`, which has its size and digest: a copy of it, or with `take` the file itself, which
/// needs no room for a second one.
pub fn keep(state_dir: &Path, one: &Sticker, from: &Path, take: bool) -> std::io::Result<()> {
    if picture(state_dir, one).is_some() {
        return Ok(());
    }
    std::fs::create_dir_all(folder(state_dir))?;
    let path = path(state_dir, one);
    let part = path.with_extension("part");
    if !(take && std::fs::rename(from, &part).is_ok()) {
        if let Err(error) = std::fs::copy(from, &part) {
            let _ = std::fs::remove_file(&part);
            return Err(error);
        }
    }
    let whole = digest_of(&part).is_some_and(|d| Some(d) == one.digest());
    if !whole {
        let _ = std::fs::remove_file(&part);
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    std::fs::rename(part, path)
}

/// Once per start: pictures of stickers that were removed. Until then, Undo has them.
pub fn clean(store: &Store) {
    let Ok(list) = all(&store.conn) else { return };
    let kept: Vec<PathBuf> = list.iter().map(|one| path(&store.state_dir, one)).collect();
    for file in std::fs::read_dir(folder(&store.state_dir)).into_iter().flatten().flatten() {
        let path = file.path();
        let name = file.file_name();
        let sent = name.to_str().is_some_and(|name| name.starts_with(SENT) && !name.ends_with(".part"));
        if !sent && !kept.contains(&path) && path.is_file() && let_go(store, &path, "").is_some() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Tells the other devices which pictures this one has. Whether that was news.
pub fn tell(store: &Store, device: &[u8; 32]) -> Result<bool> {
    let list = all(&store.conn)?;
    let here = list.iter().filter(|one| picture(&store.state_dir, one).is_some());
    let mut ids: Vec<[u8; 16]> = here.filter_map(|one| hex::decode(one.id()).ok()?.try_into().ok()).collect();
    ids.sort_unstable();
    let name = format!("{HELD}{}", hex::encode(device));
    let sql = "SELECT EXISTS(SELECT 1 FROM carried WHERE name=?1)";
    if ids.is_empty() && !store.conn.query_row(sql, params![name], |r| r.get::<_, bool>(0))? {
        return Ok(false);
    }
    carried::put(&store.conn, &name, &ids.concat())
}

/// The devices that say they have a picture.
fn holders(rows: &[(String, Vec<u8>)], id: &str) -> Vec<[u8; 32]> {
    let Ok(id) = hex::decode(id) else { return vec![] };
    rows.iter()
        .filter(|(_, ids)| ids.chunks_exact(16).any(|one| one == id))
        .filter_map(|(name, _)| hex::decode(name.strip_prefix(HELD)?).ok()?.try_into().ok())
        .collect()
}

/// Which pictures may be copied here now, and whether any came. The service keeps it up to date.
#[derive(Debug, Default)]
pub struct Copies {
    /// On a network without data limits all of them come. Else only those in `shown`.
    pub all: bool,
    /// Those the person has on the screen, which come first.
    pub shown: std::collections::BTreeSet<String>,
    /// Pictures came since the service last looked.
    pub came: bool,
    /// Stickers in chats whose picture could not be put there (`sync/chat_stickers.rs`): not again before the next start.
    pub(crate) refused: std::collections::BTreeSet<String>,
}

/// Those whose picture is on another device and not here, as files to copy: who has them, and what they are.
pub(crate) fn wanted(store: &Store, me: [u8; 32], copies: &Copies) -> Vec<super::sync_files::SyncFile> {
    if !copies.all && copies.shown.is_empty() {
        return vec![];
    }
    let mut missing: Vec<Sticker> = all(&store.conn)
        .unwrap_or_default()
        .into_iter()
        .filter(|one| copies.all || copies.shown.contains(one.id()))
        .filter(|one| picture(&store.state_dir, one).is_none())
        .collect();
    missing.sort_by_key(|one| !copies.shown.contains(one.id()));
    if missing.is_empty() {
        return vec![];
    }
    let rows = carried::all(&store.conn, STICKERS, false).unwrap_or_default();
    let file = |one: Sticker| {
        let holders: Vec<_> = holders(&rows, one.id()).into_iter().filter(|h| *h != me).collect();
        (!holders.is_empty()).then(|| super::sync_files::SyncFile {
            transfer_id: one.id().to_owned(),
            conversation_id: String::new(),
            item_id: None,
            // Nobody but the person's own devices is asked for it.
            outgoing: true,
            state: 0,
            file_name: one.file_name(),
            uniform_type: None,
            size: one.size,
            digest: one.digest().unwrap_or_default().to_vec(),
            created_at: 0.0,
            holders,
        })
    };
    missing.into_iter().filter_map(file).collect()
}
