//! `storage` and `clear_storage`: what the photos, voice messages and files of each chat take on this device, and
//! deleting them. Only what lies in the app's own folder counts: a file in Downloads, or one sent from where the person
//! keeps it, is theirs. No message is ever deleted here.

use rusqlite::params;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use szfriends_core::presentation::SnapshotBuilder;
use szfriends_core::store::groups::files;
use szfriends_core::store::sync_log::YOU;

use super::{chats, internal, media, now, sync, IntentError, Result, State};
use crate::service::intents::Answer;

pub(in crate::service) const CAPABILITY: &str = "storage.chats";
pub(super) const INTENTS: [&str; 2] = ["storage", "clear_storage"];
const KINDS: [&str; 3] = ["media", "voice", "files"];
/// Transfer states in `transfers`: delivered and received. Every other one is still needed, or has no file.
const DONE: [i64; 2] = [5, 6];
const GROUP: &str = "group:";

/// One file of a chat in the app's own folder.
struct Kept {
    chat: String,
    /// Index in [`KINDS`].
    kind: usize,
    path: PathBuf,
    size: u64,
    /// It stays: it is on its way, or nothing would bring it back.
    stays: bool,
    /// A linked app's: the app and the file there.
    linked: Option<(String, String)>,
    /// A group's: the file there.
    group: Option<String>,
}

/// A path in the app's folder `root` that is a file now, and its size.
fn inside(root: &Path, path: &Path) -> Option<u64> {
    let within =
        path.starts_with(root) && !path.components().any(|part| part == Component::ParentDir);
    let meta = std::fs::symlink_metadata(path)
        .ok()
        .filter(|m| within && m.is_file())?;
    Some(meta.len())
}

fn all(state: &State, builder: &SnapshotBuilder) -> Result<Vec<Kept>> {
    let c = state.store.connection();
    let root = state.store.state_dir();
    let kind_of = |name: &str| builder.kind_of_file(name).map_or(2, usize::from);
    let mut found = vec![];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    sync(c)?;
    // Linked chats first: their files came as transfers of the app too.
    for [app, thread, media, path, name, kind] in chats::kept_media(state)? {
        let path = PathBuf::from(path);
        let Some(size) = inside(&root.join("received").join("linked"), &path) else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let kind = match kind.as_str() {
            "photo" | "video" | "gif" => 0,
            "voice" => 1,
            _ => kind_of(&name),
        };
        found.push(Kept {
            chat: chats::reference(&app, &thread),
            kind,
            path,
            size,
            stays: false,
            linked: Some((app, media)),
            group: None,
        });
    }
    for file in state.store.stored_group_files() {
        let Some(size) = inside(&root.join("received").join("groups"), &file.path) else {
            continue;
        };
        if !seen.insert(file.path.clone()) {
            continue;
        }
        let kind = match file.kind.as_str() {
            "photo" | "video" => 0,
            "voice" => 1,
            _ => kind_of(&file.name),
        };
        found.push(Kept {
            chat: format!("{GROUP}{}", file.gid),
            kind,
            path: file.path,
            size,
            stays: file.stays,
            linked: None,
            group: Some(file.fid),
        });
    }
    let sql = format!(
        "SELECT transfer_id, conversation_id, outgoing, state, file_name, received_path FROM transfers
        WHERE conversation_id NOT IN (SELECT f.conversation_id FROM friends f JOIN szp_apps a ON a.peer=f.conversation_id)
        AND {} AND {}",
        files::hidden(c),
        files::no_copies(c)
    );
    let mut q = c.prepare(&sql).map_err(internal)?;
    let rows = q
        .query_map([], |r| {
            let row: (String, String, bool, i64, String, Option<String>) = (
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            );
            Ok(row)
        })
        .map_err(internal)?;
    for row in rows {
        let (id, chat, outgoing, at, name, received) = row.map_err(internal)?;
        let own = state
            .store
            .transfer(&id)
            .ok()
            .flatten()
            .filter(|_| outgoing)
            .and_then(|t| state.store.sent_from(&t));
        for (path, folder) in received
            .map(PathBuf::from)
            .map(|p| (p, "received"))
            .into_iter()
            .chain(own.map(|p| (p, "Outgoing")))
        {
            let Some(size) = inside(&root.join(folder), &path) else {
                continue;
            };
            if !seen.insert(path.clone()) {
                continue;
            }
            // What the person sent has its only copy here, as far as anybody can tell.
            let stays = outgoing || chat == YOU || !DONE.contains(&at);
            found.push(Kept {
                chat: chat.clone(),
                kind: kind_of(&name),
                path,
                size,
                stays,
                linked: None,
                group: None,
            });
        }
    }
    Ok(found)
}

pub(super) fn answer(state: &mut State, client: u64, call: &str, req: &Value) -> Answer {
    let builder = chats::builder_for(state, client);
    if call == "storage" {
        storage(state, &builder)
    } else {
        clear(state, &builder, req)
    }
}

fn storage(state: &mut State, builder: &SnapshotBuilder) -> Answer {
    let mut chats: BTreeMap<String, ([u64; 3], u64, u64)> = BTreeMap::new();
    let mut counted = 0;
    for file in all(state, builder)? {
        let (kinds, stay, count) = chats.entry(file.chat).or_default();
        counted += file.size;
        if file.stays {
            *stay += file.size;
        } else {
            kinds[file.kind] += file.size;
            *count += 1;
        }
    }
    let world = state.world();
    let mut rows = vec![];
    for (id, ([media, voice, files], stay, count)) in chats {
        let person = world
            .people
            .iter()
            .chain(&world.you)
            .find(|p| p.conversation_id == id);
        let row = match (person, id.strip_prefix(GROUP)) {
            (Some(person), _) => Some(builder.storage_person(person)),
            (None, Some(gid)) => state.store.group_card(gid).map(|mut card| {
                card["conversation_id"] = json!(id);
                card
            }),
            (None, None) => chats::shown(state, &id)?.map(|chat| builder.storage_linked(&chat)),
        };
        // Somebody who is no friend anymore: what they sent counts below.
        let Some(mut row) = row else {
            counted -= media + voice + files + stay;
            continue;
        };
        row["media_bytes"] = json!(media);
        row["voice_bytes"] = json!(voice);
        row["files_bytes"] = json!(files);
        row["kept_bytes"] = json!(stay);
        row["count"] = json!(count);
        rows.push((media + voice + files, stay, row));
    }
    rows.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    let root = state.store.state_dir();
    let messages: u64 = ["", "-wal", "-shm"]
        .iter()
        .filter_map(|end| std::fs::metadata(root.join(format!("friends.sqlite{end}"))).ok())
        .map(|m| m.len())
        .sum();
    let ours = ["received", "outgoing", "thumbnails", "pictures"];
    let folders = std::fs::read_dir(root).into_iter().flatten().flatten();
    let folders =
        folders.filter(|f| ours.contains(&f.file_name().to_string_lossy().to_lowercase().as_str()));
    let folders: u64 = folders.map(|f| size_of(&f.path(), 0)).sum();
    let rows: Vec<Value> = rows.into_iter().map(|(_, _, row)| row).collect();
    Ok(
        json!({"chats": rows, "messages_bytes": messages, "other_bytes": folders.saturating_sub(counted)}),
    )
}

fn size_of(folder: &Path, deep: usize) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let size = |entry: std::fs::DirEntry| match entry.metadata() {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() && deep < 8 => size_of(&entry.path(), deep + 1),
        _ => 0,
    };
    entries.flatten().map(size).sum()
}

fn clear(state: &mut State, builder: &SnapshotBuilder, req: &Value) -> Answer {
    let field = |name| IntentError::field("invalid_field", name);
    let kinds = req["kinds"]
        .as_array()
        .filter(|k| !k.is_empty())
        .ok_or_else(|| field("kinds"))?;
    let kinds: Option<Vec<usize>> = kinds
        .iter()
        .map(|kind| KINDS.iter().position(|k| kind == *k))
        .collect();
    let kinds = kinds.ok_or_else(|| field("kinds"))?;
    // Only a request that leaves it out means every chat; an empty or a wrong one means none.
    let only = match req.get("conversation_id") {
        None => None,
        Some(id) => Some(
            id.as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| field("conversation_id"))?
                .to_owned(),
        ),
    };
    if let Some(id) = &only {
        let known = state
            .store
            .person_with_conversation(id)
            .ok()
            .flatten()
            .is_some()
            || id == YOU;
        let known = known || id.strip_prefix(GROUP).is_some_and(|gid| state.store.has_group(gid));
        if !known && chats::shown(state, id)?.is_none() {
            return Err(IntentError::field("not_found", "conversation_id"));
        }
    }
    let (mut freed, mut kept) = (0, 0);
    for file in all(state, builder)? {
        if !kinds.contains(&file.kind) || only.as_ref().is_some_and(|id| *id != file.chat) {
            continue;
        }
        if file.stays || std::fs::remove_file(&file.path).is_err() {
            kept += 1;
            continue;
        }
        freed += file.size;
        if let Some(fid) = &file.group {
            // It waits for a tap now, too.
            state.store.want_group_file(fid, false).map_err(internal)?;
        }
        if let Some((app, id)) = &file.linked {
            // It waits for a tap now: a small photo would otherwise come again as soon as it is seen.
            let sql = "UPDATE szp_media SET state=?3,path='',transfer='',ts=?4 WHERE app=?1 AND media=?2 AND part='original'";
            state
                .store
                .connection()
                .execute(sql, params![app, id, media::CLEARED, now()])
                .map_err(internal)?;
        }
        if let Some(folder) = file
            .path
            .parent()
            .filter(|f| f.parent().is_some_and(|p| p.ends_with("received/linked")))
        {
            let _ = std::fs::remove_dir(folder);
        }
    }
    state.changed();
    Ok(json!({"freed_bytes": freed, "kept": kept}))
}
