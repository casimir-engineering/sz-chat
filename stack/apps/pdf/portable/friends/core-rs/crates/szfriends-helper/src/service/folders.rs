//! Per-profile conversation folders. No network or history subscription is
//! involved, including when constructing an OpenRouter request.
pub(super) mod agents;
mod assistant;
pub(super) mod carry;
pub(super) mod mute;
mod settings;
mod tree;

use super::intents::Answer;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use szfriends_core::{intents::IntentError, store::new_identifier};

const KEY: &str = "szchat.folders.v1";
/// A folder can be put in a linked app's tab, or be told to stay in Chats.
pub(super) const TABS: &str = "chat.folders.tabs";
pub(super) const MUTE: &str = "chat.folders.mute";
/// `set_muted` takes `always_notify`: a chat can be excepted before its folder is muted.
pub(super) const ALWAYS: &str = "chat.notify.always";
type Result<T> = std::result::Result<T, IntentError>;

fn invalid() -> IntentError {
    IntentError::new("invalid_field")
}
fn internal<T>(_: T) -> IntentError {
    IntentError::new("internal")
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Folder {
    id: String,
    name: String,
    chat_ids: BTreeSet<String>,
    /// The folder it is in ([`tree`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    /// Where the person put it, if it is in no folder: Chats or a linked app's tab, by the name that every device of
    /// theirs has for it ([`tree::CHATS`], `carry::tab_name`). None: they never said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tab: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Book {
    revision: u64,
    folders: Vec<Folder>,
    // The state we'd have had without the assistant. Mirroring only manual
    // changes here bounds undo space to one extra copy regardless of run count.
    manual: Option<Vec<Folder>>,
    undo_count: u64,
    #[serde(default)]
    originals: std::collections::BTreeMap<String, (Value, Value)>,
    /// Chats of a folder that another of the person's devices has and this one does not have yet (`carry.rs`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    waiting: std::collections::BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deleted: Vec<tree::Deleted>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Setting {
        key: String,
        value: String,
        before: Value,
        label: String,
    },
    Create {
        name: String,
        #[serde(default)]
        chat_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
        /// `chats` or a linked app's ID, for one that is in no folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
    },
    Rename {
        folder_id: String,
        name: String,
    },
    Delete {
        folder_id: String,
    },
    Add {
        folder_id: String,
        chat_ids: Vec<String>,
    },
    Remove {
        folder_id: String,
        chat_ids: Vec<String>,
    },
    Set {
        folder_id: String,
        chat_ids: Vec<String>,
    },
    Move {
        folder_id: String,
        index: usize,
    },
    /// Into another folder, or out to the top without `parent_id`, and to a position among those there.
    Place {
        folder_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    /// A folder deleted on this device.
    Restore {
        folder_id: String,
    },
}

pub(super) fn name(text: &str) -> Result<String> {
    let clean = text.trim();
    if clean.is_empty() || clean.chars().count() > 80 || unsafe_text(text, false) {
        return Err(invalid());
    }
    Ok(clean.to_owned())
}

fn unsafe_text(s: &str, multiline: bool) -> bool {
    s.chars().any(|c| {
        (c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'|'\u{feff}')
    })
}

fn is_ref(id: &str) -> bool {
    id.starts_with(super::plugins::REF)
}
/// A channel's chat (`service/feedback/chat.rs`).
const CHANNEL: &str = "channel:";
/// Neither a linked app's chat nor a channel exists for Assistant and agents.
fn not_for_agents(id: &str) -> bool {
    is_ref(id) || id.starts_with(CHANNEL)
}
fn channel_here(conn: &Connection, id: &str) -> bool {
    let sql = "SELECT 1 FROM feedback_channels WHERE id=?1";
    conn.prepare(sql).and_then(|mut read| read.exists([id])).unwrap_or(false)
}

/// The linked apps' chats that are in a folder.
pub(super) fn linked_chats(conn: &Connection) -> HashSet<String> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key=?1", [KEY], |row| row.get(0)).optional().ok().flatten();
    let book: Book = raw.and_then(|data| serde_json::from_str(&data).ok()).unwrap_or_default();
    book.folders.into_iter().flat_map(|folder| folder.chat_ids).filter(|id| is_ref(id)).collect()
}

pub(super) fn check_chats(conn: &Connection, ids: &[String], joined: bool) -> Result<()> {
    let mut direct = conn
        .prepare(if joined {
            "SELECT 1 FROM friends WHERE conversation_id=?1 AND relation=2 AND key_change_pending=0 AND NOT EXISTS(SELECT 1 FROM szp_apps a WHERE a.peer=?1 AND (EXISTS(SELECT 1 FROM szp_items i WHERE i.app=a.app AND i.kind=0 AND i.outgoing=0) OR EXISTS(SELECT 1 FROM szp_threads t WHERE t.app=a.app AND t.outgoing=0)))"
        } else {
            "SELECT 1 FROM friends WHERE conversation_id=?1"
        })
        .map_err(internal)?;
    let mut groups = if ids.iter().any(|id| id.starts_with("group:")) {
        Some(
            conn.prepare(if joined {
                "SELECT 1 FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NULL"
            } else {
                "SELECT 1 FROM group_threads WHERE gid=?1"
            })
            .map_err(|_| invalid())?,
        )
    } else {
        None
    };
    let mut seen = HashSet::new();
    // `joined` is what Assistant may work with: never a linked app's conversation.
    let refs = ids.iter().filter(|id| !joined && is_ref(id));
    let shown = if refs.clone().next().is_some() { super::plugins::shown_refs(conn, refs)? } else { HashSet::new() };
    for id in ids {
        if id.is_empty() || id.len() > 256 || !seen.insert(id) {
            return Err(invalid());
        }
        if is_ref(id) {
            if !shown.contains(id.as_str()) {
                return Err(invalid());
            }
            continue;
        }
        if let Some(channel) = id.strip_prefix(CHANNEL) {
            if joined || !channel_here(conn, channel) {
                return Err(invalid());
            }
            continue;
        }
        let exists = match id.strip_prefix("group:") {
            Some(gid) => groups.as_mut().ok_or_else(invalid)?.exists([gid]),
            None => direct.exists([id]),
        };
        if !exists.map_err(internal)? {
            return Err(invalid());
        }
    }
    Ok(())
}

/// The tab an app names for a folder, by the name it is kept under.
fn tab_of(conn: &Connection, parent: &Option<String>, tab: &Option<String>) -> Result<Option<String>> {
    let Some(tab) = tab else { return Ok(None) };
    if parent.is_some() {
        return Err(invalid());
    }
    if tab == tree::CHATS {
        return Ok(Some(tab.clone()));
    }
    carry::tab_name(conn, tab)?.ok_or_else(|| IntentError::field("not_found", "tab")).map(Some)
}

fn position(items: &[Folder], id: &str) -> Result<usize> {
    items.iter().position(|f| f.id == id).ok_or_else(invalid)
}

/// `before`: the folders as they were. A name is there once in all, not once in each folder: released apps make one
/// folder of two with the same name (`carry.rs`).
fn validate(items: &[Folder], before: &[Folder]) -> Result<()> {
    if items.len() > 1024 {
        return Err(invalid());
    }
    let mut names: std::collections::HashMap<String, &Folder> = Default::default();
    for folder in items {
        if let Some(other) = names.insert(folder.name.to_lowercase(), folder) {
            let had = |f: &Folder| before.iter().any(|b| b.id == f.id && b.name == f.name);
            let there = if had(folder) { folder } else { other };
            let mut error = IntentError::field("name_taken", "name");
            error.details.insert("folder_id".into(), json!(there.id));
            error.details.insert("name".into(), json!(there.name));
            return Err(error);
        }
    }
    Ok(())
}

// The user may reuse a name the agent freed. Keep the user-chosen name,
// and restore any displaced original under an unambiguous alternate name.
fn reserve(items: &mut [Folder], keep: &str, desired: &str) {
    let Some(i) = items.iter().position(|f| f.id != keep && f.name.to_lowercase() == desired.to_lowercase()) else {
        return;
    };
    let prefix: String = desired.chars().take(68).collect();
    for n in 2.. {
        let candidate = format!("{prefix} ({n})");
        if !items.iter().any(|f| f.name.to_lowercase() == candidate.to_lowercase()) {
            items[i].name = candidate;
            break;
        }
    }
}

fn edit(
    conn: &Connection,
    folders: &mut Vec<Folder>,
    mut manual: Option<&mut Vec<Folder>>,
    action: &Action,
) -> Result<()> {
    use Action::*;
    let id = match action {
        Setting { .. } => return Ok(()),
        Create { name: raw, chat_ids, parent_id, tab } => {
            check_chats(conn, chat_ids, false)?;
            let tab = tab_of(conn, parent_id, tab)?;
            let chat_ids = chat_ids.iter().cloned().collect();
            let folder = Folder { id: new_identifier(), name: name(raw)?, chat_ids, parent_id: None, tab };
            if let Some(base) = manual {
                reserve(base, &folder.id, &folder.name);
                base.push(folder.clone());
                // Not into a folder that Assistant made: an undo takes that one away.
                let _ = tree::place(base, &folder.id, parent_id.as_deref(), None);
            }
            folders.push(folder.clone());
            return tree::place(folders, &folder.id, parent_id.as_deref(), None);
        }
        Place { folder_id, parent_id, tab, index } => {
            let tab = tab_of(conn, parent_id, tab)?;
            if let Some(base) = manual {
                let _ = tree::put(base, folder_id, parent_id.as_deref(), *index, &tab);
            }
            return tree::put(folders, folder_id, parent_id.as_deref(), *index, &tab);
        }
        Restore { .. } => return Err(invalid()), // `Book::restore`
        Rename { folder_id, .. }
        | Delete { folder_id }
        | Add { folder_id, .. }
        | Remove { folder_id, .. }
        | Set { folder_id, .. }
        | Move { folder_id, .. } => folder_id,
    };
    let i = position(folders, id)?;
    if matches!(action, Delete { .. }) {
        tree::take_out(folders, id);
        if let Some(base) = manual {
            tree::take_out(base, id)
        }
        return Ok(());
    }
    if let Move { index, .. } = action {
        if *index >= folders.len() {
            return Err(invalid());
        }
        if let Some(base) = manual {
            let _ = tree::shift(base, id, *index);
        }
        return tree::shift(folders, id, *index);
    }
    let current = &mut folders[i];
    let mut prior = None;
    if let Some(base) = manual.as_mut() {
        let j = match position(base, id) {
            Ok(j) => j,
            Err(_) => {
                // A user has adopted a newly created folder. Preserve manual
                // additions or renames, not the model's original memberships.
                if matches!(action, Remove { .. }) {
                    usize::MAX
                } else {
                    reserve(base, id, &current.name);
                    base.push(Folder { chat_ids: BTreeSet::new(), ..current.clone() });
                    base.len() - 1
                }
            }
        };
        if let Rename { name: raw, .. } = action {
            reserve(base, id, &name(raw)?)
        }
        prior = base.get_mut(j);
    }
    match action {
        Rename { name: raw, .. } => {
            current.name = name(raw)?;
            if let Some(f) = prior {
                f.name = current.name.clone()
            }
        }
        Add { chat_ids, .. } | Remove { chat_ids, .. } | Set { chat_ids, .. } => {
            // Conversations of an app that is not linked now, and channels the person left, are never listed,
            // so an editor's selection cannot hold them. They stay members.
            let hidden = if matches!(action, Set { .. }) { hidden_refs(conn, &current.chat_ids)? } else { vec![] };
            if !matches!(action, Remove { .. }) {
                let new: Vec<_> = chat_ids.iter().filter(|id| !hidden.contains(id)).cloned().collect();
                check_chats(conn, &new, false)?
            }
            if chat_ids.is_empty() && !matches!(action, Set { .. }) {
                return Err(invalid());
            }
            let replacement: BTreeSet<_> = chat_ids.iter().cloned().chain(hidden).collect();
            if let Some(f) = prior {
                match action {
                    Add { .. } => f.chat_ids.extend(replacement.iter().cloned()),
                    Remove { .. } => f.chat_ids.retain(|id| !replacement.contains(id)),
                    // An editor submits the entire selection. Only the changes
                    // made by hand should survive an Undo All.
                    _ => {
                        f.chat_ids.extend(replacement.difference(&current.chat_ids).cloned());
                        for id in current.chat_ids.difference(&replacement) {
                            f.chat_ids.remove(id);
                        }
                    }
                }
            }
            match action {
                Add { .. } => current.chat_ids.extend(replacement),
                Remove { .. } => current.chat_ids.retain(|id| !replacement.contains(id)),
                _ => current.chat_ids = replacement,
            }
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

fn hidden_refs(conn: &Connection, ids: &BTreeSet<String>) -> Result<Vec<String>> {
    let left = |id: &&String| id.strip_prefix(CHANNEL).is_some_and(|channel| !channel_here(conn, channel));
    let mut hidden: Vec<String> = ids.iter().filter(left).cloned().collect();
    let refs = ids.iter().filter(|id| is_ref(id));
    if refs.clone().next().is_some() {
        let shown = super::plugins::shown_refs(conn, refs.clone())?;
        hidden.extend(refs.filter(|id| !shown.contains(id.as_str())).cloned());
    }
    Ok(hidden)
}

impl Book {
    fn snapshot(&self, conn: &Connection) -> Result<Value> {
        let mut folders = self.folders.clone();
        for folder in &mut folders {
            let hidden = hidden_refs(conn, &folder.chat_ids)?;
            folder.chat_ids.retain(|id| !hidden.contains(id));
        }
        let all = tree::all_chats(&folders);
        let mut rows = carry::with_pictures(conn, &folders)?;
        let linked = if folders.iter().any(|f| f.tab.is_some()) { carry::linked_tabs(conn)? } else { vec![] };
        for (row, folder) in rows.as_array_mut().into_iter().flatten().zip(&folders) {
            if let Some(tab) = &folder.tab {
                // Not linked now: in Chats, until it is again.
                row["tab"] = json!(carry::tab_here(&linked, tab).unwrap_or(tree::CHATS));
            }
            row["all_chat_ids"] = json!(row["id"].as_str().and_then(|id| all.get(id)));
        }
        mute::describe(conn, &folders, &mut rows);
        Ok(json!({"revision":self.revision,"folders":rows,"can_undo":self.manual.is_some(),"undo_count":self.undo_count}))
    }
    fn apply(&mut self, conn: &Connection, actions: &[Action], agent: bool, current: &Value) -> Result<Value> {
        if actions.is_empty() || actions.len() > 512 {
            return Err(invalid());
        }
        let before = self.folders.clone();
        let prior = self.originals.clone();
        let patch = settings::apply(self, current, actions, agent)?;
        for action in actions {
            let tab = matches!(action, Action::Create { tab: Some(_), .. } | Action::Place { tab: Some(_), .. });
            if agent && (tab || matches!(action, Action::Move { .. } | Action::Set { .. } | Action::Restore { .. })) {
                return Err(invalid());
            }
            match action {
                Action::Restore { folder_id } => {
                    self.restore(conn, folder_id)?;
                    continue;
                }
                Action::Delete { folder_id } => self.remember(conn, folder_id)?,
                _ => {}
            }
            let manual = if agent { None } else { self.manual.as_mut() };
            edit(conn, &mut self.folders, manual, action)?;
        }
        self.forget_old(actions.iter().filter(|a| matches!(a, Action::Delete { .. })).count());
        tree::in_order(&mut self.folders);
        if let Some(manual) = &mut self.manual {
            tree::in_order(manual);
        }
        validate(&self.folders, &before)?;
        if agent && (before != self.folders || prior != self.originals) {
            self.manual.get_or_insert(before);
            self.undo_count += 1;
        }
        if self.manual.as_ref() == Some(&self.folders) && self.originals.is_empty() {
            self.manual = None;
            self.undo_count = 0
        }
        Ok(patch)
    }
}

pub(super) fn handle(state: &mut super::State, kind: &str, request: &Value) -> Answer {
    let conn = state.store.connection();
    super::plugins::sync(conn)?;
    let tx = conn.unchecked_transaction().map_err(internal)?;
    if matches!(kind, "assistant_agents" | "assistant_agent_save" | "assistant_agent_delete") {
        return agents::manage(tx, &mut state.assistant_tickets, kind, request);
    }
    let raw: Option<String> =
        tx.query_row("SELECT value FROM meta WHERE key=?1", [KEY], |row| row.get(0)).optional().map_err(internal)?;
    let mut book: Book = match raw {
        Some(data) => serde_json::from_str(&data).map_err(internal)?,
        None => Book::default(),
    };
    settings::forget_removed(&mut book);
    let before: Vec<String> = book.folders.iter().map(|f| f.id.clone()).collect();
    if kind == "chat_folders" {
        return book.snapshot(&tx);
    }
    if request["revision"].as_u64() != Some(book.revision) {
        return Err(IntentError::new("conflict"));
    }
    let current = settings::current(state);
    let patch = match kind {
        "assistant_prepare" | "assistant_plan" => {
            return state.assistant_tickets.prompt(&tx, book, kind, request, &current)
        }
        "chat_folders_apply" => {
            let actions: Vec<Action> = serde_json::from_value(request["actions"].clone()).map_err(|_| invalid())?;
            let agent = request["agent"].as_bool().ok_or_else(invalid)?;
            if agent {
                state.assistant_tickets.approve(&tx, request, book.revision)?;
                if actions.is_empty() {
                    return book.snapshot(&tx);
                }
            }
            book.apply(&tx, &actions, agent, &current)?
        }
        "chat_folders_undo" => {
            book.folders = book.manual.take().ok_or_else(|| IntentError::new("conflict"))?;
            tree::in_order(&mut book.folders);
            book.undo_count = 0;
            settings::restore(&mut book, &current)
        }
        _ => return Err(invalid()),
    };
    #[cfg(feature = "online")]
    let was_muted = state.folder_is_muted();
    let next = settings::save(&tx, state.mesh.settings, &patch)?;
    book.revision += 1;
    let data = serde_json::to_string(&book).map_err(internal)?;
    if data.len() > 6 * 1024 * 1024 {
        return Err(invalid());
    }
    tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [KEY, &data]).map_err(internal)?;
    carry::export(&tx, &book, &before, true)?;
    tx.commit().map_err(internal)?;
    state.assistant_tickets = Default::default();
    settings::refresh(state, next, &patch);
    state.carry.revision += 1;
    state.changed();
    state.schedule_sync_capture();
    mute::news(state);
    // Chats that came into a muted folder or left it, or it is gone.
    #[cfg(feature = "online")]
    if was_muted || state.folder_is_muted() {
        state.mutes_changed();
    }
    book.snapshot(state.store.connection())
}
