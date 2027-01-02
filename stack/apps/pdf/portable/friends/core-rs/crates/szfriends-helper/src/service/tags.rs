//! Private profile-local conversation labels. Only native chat clients can request a snapshot or edit.
use super::intents::Answer;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use szfriends_core::{
    intents::IntentError,
    store::{fold, new_identifier},
};

pub(super) const CAPABILITY: &str = "chat.tags";
pub(super) const INTENTS: &[&str] = &["chat_tags", "chat_tags_apply"];

const KEY: &str = "szchat.tags.v1";
const MAX_TAGS: usize = 128;
const MAX_ACTIONS: usize = 64;
const MAX_TARGETS_PER_ACTION: usize = 512;
const MAX_MEMBERSHIPS: usize = 8192;

type Result<T> = std::result::Result<T, IntentError>;

#[derive(Clone, Deserialize, PartialEq, Serialize)]
struct Tag {
    id: String,
    name: String,
    chat_ids: BTreeSet<String>,
}

#[derive(Default, Deserialize, Serialize)]
struct Book {
    revision: u64,
    tags: Vec<Tag>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    Create {
        name: String,
        #[serde(default)]
        chat_ids: Vec<String>,
    },
    Rename {
        tag_id: String,
        name: String,
    },
    Delete {
        tag_id: String,
    },
    Add {
        tag_id: String,
        chat_ids: Vec<String>,
    },
    Remove {
        tag_id: String,
        chat_ids: Vec<String>,
    },
}

fn invalid() -> IntentError {
    IntentError::new("invalid_field")
}

fn internal<T>(_: T) -> IntentError {
    IntentError::new("internal")
}

fn name(raw: &str) -> Result<String> {
    let name = super::folders::name(raw)?;
    if fold(&name).trim().is_empty() {
        return Err(IntentError::field("invalid_field", "name"));
    }
    Ok(name)
}

fn check_targets(conn: &Connection, ids: &[String]) -> Result<()> {
    let unique: HashSet<_> = ids.iter().collect();
    if ids.len() > MAX_TARGETS_PER_ACTION
        || ids.len() != unique.len()
        || ids.iter().any(|id| id.is_empty() || id.len() > 256 || id.starts_with("channel:"))
    {
        return Err(IntentError::field("invalid_field", "chat_ids"));
    }
    let native: Vec<_> = ids.iter().filter(|id| !linked_target(id)).cloned().collect();
    let linked: Vec<_> = ids.iter().filter(|id| id.starts_with(super::plugins::REF)).cloned().collect();
    let contacts: Vec<_> = ids.iter().filter(|id| id.starts_with(super::plugins::contacts::TAG_REF)).collect();
    if !native.is_empty() {
        super::folders::check_chats(conn, &native, false)?;
    }
    if linked.len() != visible_refs(conn, &linked)?.len()
        || contacts.len() != super::plugins::contacts::tag_targets(conn, contacts.iter().copied())?.len()
    {
        return Err(IntentError::field("invalid_field", "chat_ids"));
    }
    Ok(())
}

fn linked_target(id: &str) -> bool {
    id.starts_with(super::plugins::REF) || id.starts_with(super::plugins::contacts::TAG_REF)
}

/// Match the linked app's current identity and omit locally hidden chats from tag projections.
fn visible_refs<'a>(conn: &Connection, ids: impl IntoIterator<Item = &'a String>) -> Result<HashSet<&'a str>> {
    let mut ids = ids.into_iter().peekable();
    if ids.peek().is_none() {
        return Ok(HashSet::new());
    }
    let shown = super::plugins::shown_refs(conn, ids)?;
    let mut hidden =
        conn.prepare_cached("SELECT 1 FROM szp_chats WHERE app=?1 AND thread=?2 AND hidden=1").map_err(internal)?;
    let mut visible = HashSet::new();
    for id in shown {
        let (app, thread) = id
            .strip_prefix(super::plugins::REF)
            .and_then(|ref_id| ref_id.split_once(':'))
            .ok_or_else(|| internal(()))?;
        if !hidden.exists([app, thread]).map_err(internal)? {
            visible.insert(id);
        }
    }
    Ok(visible)
}

impl Book {
    fn load(conn: &Connection) -> Result<Self> {
        let raw: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key=?1", [KEY], |row| row.get(0))
            .optional()
            .map_err(internal)?;
        match raw {
            Some(data) => serde_json::from_str(&data).map_err(internal),
            None => Ok(Self::default()),
        }
    }

    fn visible_linked<'a>(&'a self, conn: &Connection) -> Result<HashSet<&'a str>> {
        let ids: HashSet<_> =
            self.tags.iter().flat_map(|tag| &tag.chat_ids).filter(|id| id.starts_with(super::plugins::REF)).collect();
        visible_refs(conn, ids)
    }

    fn snapshot(&self, conn: &Connection) -> Answer {
        let visible = self.visible_linked(conn)?;
        let contact_ids: HashSet<_> = self
            .tags
            .iter()
            .flat_map(|tag| &tag.chat_ids)
            .filter(|id| id.starts_with(super::plugins::contacts::TAG_REF))
            .collect();
        let contacts = super::plugins::contacts::tag_targets(conn, contact_ids)?;
        let aliases: std::collections::BTreeMap<_, _> =
            contacts.iter().filter_map(|(&id, alias)| alias.as_ref().map(|chat| (id, chat))).collect();
        let tags: Vec<_> = self
            .tags
            .iter()
            .map(|tag| {
                let chat_ids: Vec<_> = tag
                    .chat_ids
                    .iter()
                    .filter(|id| {
                        !linked_target(id) || visible.contains(id.as_str()) || contacts.contains_key(id.as_str())
                    })
                    .collect();
                json!({"id":tag.id,"name":tag.name,"chat_ids":chat_ids})
            })
            .collect();
        Ok(json!({"revision":self.revision,"tags":tags,"contact_aliases":aliases}))
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.tags.iter().position(|tag| tag.id == id).ok_or_else(|| IntentError::field("not_found", "tag_id"))
    }

    fn edit(&mut self, conn: &Connection, action: Action) -> Result<()> {
        match action {
            Action::Create { name: raw, chat_ids } => {
                check_targets(conn, &chat_ids)?;
                self.tags.push(Tag {
                    id: new_identifier(),
                    name: name(&raw)?,
                    chat_ids: chat_ids.into_iter().collect(),
                });
            }
            Action::Rename { tag_id, name: raw } => {
                let index = self.index(&tag_id)?;
                self.tags[index].name = name(&raw)?;
            }
            Action::Delete { tag_id } => {
                let index = self.index(&tag_id)?;
                self.tags.remove(index);
            }
            Action::Add { tag_id, chat_ids } => {
                let index = self.index(&tag_id)?;
                check_targets(conn, &chat_ids)?;
                self.tags[index].chat_ids.extend(chat_ids);
            }
            Action::Remove { tag_id, chat_ids } => {
                if chat_ids.len() > MAX_TARGETS_PER_ACTION {
                    return Err(IntentError::field("invalid_field", "chat_ids"));
                }
                let index = self.index(&tag_id)?;
                for id in chat_ids {
                    self.tags[index].chat_ids.remove(&id);
                }
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.tags.len() > MAX_TAGS || self.tags.iter().map(|tag| tag.chat_ids.len()).sum::<usize>() > MAX_MEMBERSHIPS
        {
            return Err(invalid());
        }
        let mut names = HashSet::new();
        if self.tags.iter().any(|tag| !names.insert(fold(&tag.name))) {
            return Err(IntentError::field("name_taken", "name"));
        }
        Ok(())
    }
}

pub(super) fn snapshot(conn: &Connection) -> Answer {
    let book = Book::load(conn)?;
    if book.tags.iter().any(|tag| tag.chat_ids.iter().any(|id| linked_target(id))) {
        super::plugins::sync(conn)?;
        return Book::load(conn)?.snapshot(conn);
    }
    book.snapshot(conn)
}

/// The caller has authenticated a native client or validated a separately confirmed Assistant proposal.
pub(super) fn apply(conn: &Connection, revision: u64, actions: Vec<Action>) -> Answer {
    if actions.is_empty() || actions.len() > MAX_ACTIONS {
        return Err(invalid());
    }
    super::plugins::sync(conn)?;
    let tx = conn.unchecked_transaction().map_err(internal)?;
    let mut book = Book::load(&tx)?;
    if revision != book.revision {
        return Err(IntentError::new("stale"));
    }
    let before = book.tags.clone();
    for action in actions {
        book.edit(&tx, action)?;
    }
    // Release a name only if the complete stored tag lost its last assignment in this batch.
    let assigned: HashSet<_> =
        before.iter().filter(|tag| !tag.chat_ids.is_empty()).map(|tag| tag.id.as_str()).collect();
    book.tags.retain(|tag| !tag.chat_ids.is_empty() || !assigned.contains(tag.id.as_str()));
    book.validate()?;
    if before != book.tags {
        save_next(&tx, &mut book)?;
    }
    let result = book.snapshot(&tx)?;
    tx.commit().map_err(internal)?;
    Ok(result)
}

/// Called inside connector replay after authoritative contact removals have been accepted.
pub(super) fn detach_contacts(conn: &Connection, detached: &HashSet<String>) -> Result<()> {
    if detached.is_empty() {
        return Ok(());
    }
    let mut book = Book::load(conn)?;
    let mut changed = false;
    book.tags.retain_mut(|tag| {
        let before = tag.chat_ids.len();
        tag.chat_ids.retain(|id| !detached.contains(id));
        changed |= tag.chat_ids.len() != before;
        before == 0 || !tag.chat_ids.is_empty()
    });
    if changed {
        save_next(conn, &mut book)?;
    }
    Ok(())
}

fn save_next(conn: &Connection, book: &mut Book) -> Result<()> {
    book.revision = book.revision.checked_add(1).ok_or_else(|| internal(()))?;
    let data = serde_json::to_string(book).map_err(internal)?;
    conn.execute("INSERT OR REPLACE INTO meta(key,value) VALUES (?1,?2)", params![KEY, data]).map_err(internal)?;
    Ok(())
}

pub(super) fn handle(conn: &Connection, kind: &str, frame: &Value) -> Answer {
    if kind == "chat_tags" {
        return snapshot(conn);
    }
    let revision = frame["revision"].as_u64().ok_or_else(invalid)?;
    let actions = frame["actions"].as_array().filter(|actions| actions.len() <= MAX_ACTIONS).ok_or_else(invalid)?;
    let actions = actions
        .iter()
        .map(|action| Action::deserialize(action).map_err(|_| invalid()))
        .collect::<Result<Vec<Action>>>()?;
    apply(conn, revision, actions)
}
