//! The owner's side of shared folders (ADR 0029): what each friend may browse, set and listed by the app, and copies
//! of what they no longer may stopped.

use serde_json::{json, Value};
use szfriends_core::intents::{IntentError, SharedFolder};
use szfriends_core::store::{new_identifier, Relation, TransferState};

use super::shares_fs::{self, Grant, GrantKind, Grants};
use super::State;

impl State {
    pub(super) fn grants(&mut self) -> &mut Grants {
        let state_dir = self.store.state_dir().to_path_buf();
        self.shares.grants.get_or_insert_with(|| Grants::load(&state_dir))
    }

    /// set_shared_folders: what this friend may browse from now on; what they no longer may stops at once.
    pub(crate) fn set_shared_folders(
        &mut self,
        conversation: &str,
        folders: Vec<SharedFolder>,
    ) -> Result<Value, IntentError> {
        let person = self.store.person_with_conversation(conversation).ok().flatten();
        if !person.is_some_and(|p| p.relation == Relation::Friend) {
            return Err(IntentError::new("not_friends"));
        }
        let state_dir = self.store.state_dir().to_path_buf();
        let old = self.grants().by_conversation.get(conversation).cloned().unwrap_or_default();
        let mut grants = Vec::new();
        for folder in folders {
            let kind = match folder {
                SharedFolder::Folder { path } => match shares_fs::check_folder(&path, &state_dir) {
                    Ok(real) => GrantKind::Folder(real),
                    Err(code) => return Err(IntentError::field(code, "folders")),
                },
                SharedFolder::List { name, items } => match shares_fs::check_items(&items, &state_dir) {
                    Ok(items) => GrantKind::List { name, items },
                    Err(code) => return Err(IntentError::new(code)),
                },
            };
            // A folder still given keeps its id; a list keeps its own by name.
            let same = |g: &&Grant| match (&g.kind, &kind) {
                (GrantKind::Folder(a), GrantKind::Folder(b)) => a == b,
                (GrantKind::List { name: a, .. }, GrantKind::List { name: b, .. }) => a == b,
                _ => false,
            };
            let folder_id =
                old.iter().find(same).map_or_else(|| new_identifier()[..16].to_owned(), |g| g.folder_id.clone());
            if !grants.iter().any(|g: &Grant| g.folder_id == folder_id) {
                grants.push(Grant { folder_id, kind });
            }
        }
        let gone: Vec<String> = old
            .iter()
            .filter(|o| !grants.iter().any(|g| g.folder_id == o.folder_id))
            .map(|o| o.folder_id.clone())
            .collect();
        let result: Vec<Value> =
            grants.iter().map(|g| json!({"folder_id": g.folder_id, "name": g.name(), "kind": g.kind_name()})).collect();
        if grants.is_empty() {
            self.grants().by_conversation.remove(conversation);
        } else {
            self.grants().by_conversation.insert(conversation.to_owned(), grants);
        }
        let saved = self.grants().save(&state_dir);
        saved.map_err(|_| IntentError::new("internal"))?;
        self.shares.staging.retain(|s| !(s.conversation == conversation && gone.contains(&s.folder_id)));
        let stopped: Vec<String> = (self.shares.sent.iter())
            .filter(|(_, (c, f, _))| c == conversation && gone.contains(f))
            .map(|(t, _)| t.clone())
            .collect();
        for transfer in stopped {
            self.stop_shared_copy(&transfer);
        }
        Ok(json!({"folders": result}))
    }

    /// A copy of a folder no longer shared: cancelled where it has not finished, as Cancel would.
    fn stop_shared_copy(&mut self, transfer: &str) {
        self.shares.sent.remove(transfer);
        let state = self.store.transfer(transfer).ok().flatten().map(|r| r.state);
        if !matches!(state, Some(TransferState::Queued | TransferState::Offered | TransferState::Sending)) {
            return;
        }
        let Ok(record) = self.store.cancel_transfer(transfer) else { return };
        for session in self.sessions.map.values_mut() {
            session.senders.remove(transfer);
            session.block_senders.remove(transfer);
        }
        self.queue_answer(&record.conversation_id, json!({"frame": "cancel", "transfer_id": transfer}));
        self.save_shares();
        self.changed();
    }

    /// list_shared_folders: every friend's folders, as Settings shows them.
    pub(crate) fn list_shared_folders(&mut self) -> Value {
        let grants = self.grants().by_conversation.clone();
        let friends: Vec<Value> = grants
            .iter()
            .map(|(conversation, grants)| {
                let person = self.store.person_with_conversation(conversation).ok().flatten();
                let folders: Vec<Value> = grants
                    .iter()
                    .map(|g| {
                        let (path, items) = match &g.kind {
                            GrantKind::Folder(path) => (json!(path), Value::Null),
                            GrantKind::List { items, .. } => (Value::Null, json!(items.len())),
                        };
                        json!({"folder_id": g.folder_id, "name": g.name(), "kind": g.kind_name(), "path": path,
                               "items": items})
                    })
                    .collect();
                json!({"conversation_id": conversation, "name": person.and_then(|p| p.name), "folders": folders})
            })
            .collect();
        json!({"friends": friends})
    }
}
