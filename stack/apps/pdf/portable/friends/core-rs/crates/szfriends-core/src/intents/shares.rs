//! The shared-folders intents (ADR 0029, PROTOCOL.md § Shared folders): the owner's `set_shared_folders` and
//! `list_shared_folders`, the friend's `browse_shared`, `stat_shared` and `copy_shared`. Fields only: whether a path
//! exists, is a folder, or lies inside the Friends home is the helper's to check when it acts.

use serde_json::Value;

use super::{person, required, Intent, IntentError, IntentState, Result};

/// Folders one friend may be given at once, and items in one list folder ("Unified Download").
pub const SHARED_FOLDERS_MAX: usize = 64;
pub const LIST_ITEMS_MAX: usize = 100_000;
/// A path as the app gives it, and a path inside a shared folder as a friend asks for it.
const PATH_MAX: usize = 4096;
const NAME_MAX: usize = 200;

/// One folder given to a friend: a real folder, or a list of files and folders under one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SharedFolder {
    Folder { path: String },
    List { name: String, items: Vec<String> },
}

fn absolute(value: &Value, field: &'static str) -> Result<String> {
    match value.as_str() {
        Some(path) if !path.is_empty() && path.len() <= PATH_MAX && std::path::Path::new(path).is_absolute() => {
            Ok(path.to_owned())
        }
        _ => Err(IntentError::field("invalid_field", field)),
    }
}

fn folder(value: &Value) -> Result<SharedFolder> {
    if let Some(path) = value.get("path") {
        return Ok(SharedFolder::Folder { path: absolute(path, "folders")? });
    }
    let name = value.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    let items = value.get("items").and_then(Value::as_array);
    match items {
        Some(items) if !name.is_empty() && name.chars().count() <= NAME_MAX && items.len() <= LIST_ITEMS_MAX => {
            let items = items.iter().map(|item| absolute(item, "folders")).collect::<Result<Vec<_>>>()?;
            Ok(SharedFolder::List { name: name.to_owned(), items })
        }
        _ => Err(IntentError::field("invalid_field", "folders")),
    }
}

/// A path inside a shared folder: relative, `/`-separated, `""` for the folder itself. The owner's helper checks it
/// again against its own folder; here only its form.
fn inside_path(frame: &Value) -> Result<String> {
    match frame.get("path") {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(path)) if path.len() <= PATH_MAX && !path.starts_with('/') => Ok(path.clone()),
        _ => Err(IntentError::field("invalid_field", "path")),
    }
}

fn folder_id(frame: &Value) -> Result<String> {
    required(frame, "folder_id", 64)
}

pub(super) fn parse_shares(kind: &str, frame: &Value, state: &dyn IntentState) -> Result<Intent> {
    Ok(match kind {
        "list_shared_folders" => Intent::ListSharedFolders,
        "set_shared_folders" => {
            let (conversation_id, _) = person(frame, state)?;
            let folders = match frame.get("folders").and_then(Value::as_array) {
                Some(folders) if folders.len() <= SHARED_FOLDERS_MAX => {
                    folders.iter().map(folder).collect::<Result<Vec<_>>>()?
                }
                _ => return Err(IntentError::field("invalid_field", "folders")),
            };
            Intent::SetSharedFolders { conversation_id, folders }
        }
        "browse_shared" => {
            let (conversation_id, _) = person(frame, state)?;
            let folder_id = match frame.get("folder_id") {
                None | Some(Value::Null) => None,
                Some(_) => Some(folder_id(frame)?),
            };
            let from = match frame.get("from") {
                None | Some(Value::Null) => None,
                Some(value) => Some(value.as_u64().ok_or_else(|| IntentError::field("invalid_field", "from"))?),
            };
            Intent::BrowseShared { conversation_id, folder_id, path: inside_path(frame)?, from }
        }
        "stat_shared" => {
            let (conversation_id, _) = person(frame, state)?;
            Intent::StatShared { conversation_id, folder_id: folder_id(frame)?, path: inside_path(frame)? }
        }
        _ => {
            let (conversation_id, _) = person(frame, state)?;
            let destination = match frame.get("destination") {
                None | Some(Value::Null) => None,
                Some(value) => Some(absolute(value, "destination")?),
            };
            Intent::CopyShared { conversation_id, folder_id: folder_id(frame)?, path: inside_path(frame)?, destination }
        }
    })
}
