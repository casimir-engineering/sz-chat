//! Shared folders on disk (ADR 0029): the grants this device keeps (`shared-folders.json`), and what a friend may see
//! of them. Every path a friend names is checked here: relative components only, resolved to its real path, and
//! served only while that real path is still inside the folder granted, so neither `..` nor a symbolic link leads
//! out. Nothing inside the Friends home is ever served. Listings and copies leave symbolic links out.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

/// The grants file in the state directory: this device's own paths, never synced.
pub const GRANTS_FILE: &str = "shared-folders.json";
/// Entries one listing asked for whole holds at most, over all its pages (a listing asked page by page has no
/// limit), and files one copy offers at most.
pub const LIST_MAX: usize = 20_000;
pub const COPY_FILES_MAX: usize = 10_000;
/// How deep a copied folder is walked.
const DEPTH_MAX: usize = 64;

/// One folder a friend may browse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub folder_id: String,
    pub kind: GrantKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantKind {
    /// A real folder, by its real path when it was granted.
    Folder(PathBuf),
    /// A list under one name ("Unified Download"): files and folders the app gathers from many places.
    List { name: String, items: Vec<PathBuf> },
}

impl Grant {
    pub fn name(&self) -> String {
        match &self.kind {
            GrantKind::Folder(path) => path
                .file_name()
                .map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()),
            GrantKind::List { name, .. } => name.clone(),
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            GrantKind::Folder(_) => "folder",
            GrantKind::List { .. } => "list",
        }
    }

    fn to_json(&self) -> Value {
        match &self.kind {
            GrantKind::Folder(path) => json!({"id": self.folder_id, "path": path}),
            GrantKind::List { name, items } => json!({"id": self.folder_id, "name": name, "items": items}),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let folder_id = value["id"].as_str()?.to_owned();
        let kind = match value.get("path").and_then(Value::as_str) {
            Some(path) => GrantKind::Folder(PathBuf::from(path)),
            None => GrantKind::List {
                name: value["name"].as_str()?.to_owned(),
                items: value["items"].as_array()?.iter().filter_map(|i| Some(PathBuf::from(i.as_str()?))).collect(),
            },
        };
        Some(Self { folder_id, kind })
    }
}

/// Every friend's grants, by conversation.
#[derive(Debug, Default)]
pub struct Grants {
    pub by_conversation: BTreeMap<String, Vec<Grant>>,
}

impl Grants {
    pub fn load(state_dir: &Path) -> Self {
        let Some(value) = read_json(&state_dir.join(GRANTS_FILE)) else { return Self::default() };
        let mut by_conversation = BTreeMap::new();
        for (conversation, grants) in value["friends"].as_object().into_iter().flatten() {
            let grants: Vec<Grant> = grants.as_array().into_iter().flatten().filter_map(Grant::from_json).collect();
            if !grants.is_empty() {
                by_conversation.insert(conversation.clone(), grants);
            }
        }
        Self { by_conversation }
    }

    pub fn save(&self, state_dir: &Path) -> std::io::Result<()> {
        let friends: serde_json::Map<String, Value> = self
            .by_conversation
            .iter()
            .map(|(c, grants)| (c.clone(), Value::Array(grants.iter().map(Grant::to_json).collect())))
            .collect();
        write_json(&state_dir.join(GRANTS_FILE), &json!({"version": 1, "friends": friends}))
    }

    pub fn find(&self, conversation: &str, folder_id: &str) -> Option<&Grant> {
        self.by_conversation.get(conversation)?.iter().find(|g| g.folder_id == folder_id)
    }
}

/// Reads a small JSON file of the state directory; `None` when missing or unreadable.
pub fn read_json(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&szfriends_core::store::moved::brought_along(text, path)).ok()
}

/// Writes a small JSON file of the state directory whole: 0600, renamed over the old one.
pub fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, value.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, path)
}

/// The Friends home's real path: never served, even inside a folder that holds it.
pub fn home(state_dir: &Path) -> PathBuf {
    fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf())
}

/// Why a grant was refused: `file_missing` (not there, or not a folder) or `not_allowed` (inside the Friends home).
pub fn check_folder(path: &str, state_dir: &Path) -> Result<PathBuf, &'static str> {
    let real = fs::canonicalize(path).map_err(|_| "file_missing")?;
    if !real.is_dir() {
        return Err("file_missing");
    }
    if real.starts_with(home(state_dir)) {
        return Err("not_allowed");
    }
    Ok(real)
}

/// A list's items as given: absolute paths, kept even when missing now (the app sends the list again as it changes),
/// but never one inside the Friends home.
pub fn check_items(items: &[String], state_dir: &Path) -> Result<Vec<PathBuf>, &'static str> {
    let home = home(state_dir);
    items
        .iter()
        .map(|item| {
            let path = PathBuf::from(item);
            let real = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if real.starts_with(&home) {
                return Err("not_allowed");
            }
            Ok(path)
        })
        .collect()
}

/// What a friend's path names.
#[derive(Debug)]
pub enum Target {
    /// A real file or folder, and its path under the grant (`/`-separated) for copies.
    Real { path: PathBuf, name: String },
    /// A list's top level: its items.
    ListTop,
}

/// The path's components, or `None` for one a friend may not send: empty, `.`, `..`, or with `\` or NUL.
fn components(path: &str) -> Option<Vec<&str>> {
    if path.is_empty() {
        return Some(Vec::new());
    }
    let parts: Vec<&str> = path.split('/').collect();
    let bad = |p: &&str| p.is_empty() || *p == "." || *p == ".." || p.contains('\\') || p.contains('\0');
    (parts.len() <= DEPTH_MAX && !parts.iter().any(bad)).then_some(parts)
}

/// `path` joined under `base`, resolved, and still inside `base` (itself a real path) and outside the Friends home.
fn inside(base: &Path, parts: &[&str], home: &Path) -> Option<PathBuf> {
    let base = fs::canonicalize(base).ok()?;
    let mut joined = base.clone();
    for part in parts {
        let component = Path::new(part);
        if component.components().count() != 1 || !matches!(component.components().next(), Some(Component::Normal(_))) {
            return None;
        }
        joined.push(part);
    }
    let real = fs::canonicalize(&joined).ok()?;
    (real.starts_with(&base) && !real.starts_with(home)).then_some(real)
}

/// A list's items by the names a friend sees: each item's own name, " (2)" and on for a name already taken.
pub fn list_names(items: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut taken: HashSet<String> = HashSet::new();
    let mut named = Vec::new();
    for item in items {
        let Some(base) = item.file_name().and_then(|n| n.to_str()) else { continue };
        let mut name = base.to_owned();
        let mut n = 2;
        while taken.contains(&name) {
            let (stem, ext) = match base.rfind('.') {
                Some(dot) if dot > 0 => (&base[..dot], &base[dot..]),
                _ => (base, ""),
            };
            name = format!("{stem} ({n}){ext}");
            n += 1;
        }
        taken.insert(name.clone());
        named.push((name, item.clone()));
    }
    named
}

/// Resolves a friend's `path` in `grant`; `None` (answered `not_found`) for anything not inside it.
pub fn resolve(grant: &Grant, path: &str, state_dir: &Path) -> Option<Target> {
    let parts = components(path)?;
    let home = home(state_dir);
    match &grant.kind {
        // A granted folder later replaced by a link to elsewhere serves nothing.
        GrantKind::Folder(root) if fs::canonicalize(root).ok().as_ref() != Some(root) => None,
        GrantKind::Folder(root) => {
            let real = inside(root, &parts, &home)?;
            let name = parts.last().map_or_else(|| grant.name(), |p| (*p).to_owned());
            Some(Target::Real { path: real, name })
        }
        GrantKind::List { items, .. } => {
            let Some((first, rest)) = parts.split_first() else { return Some(Target::ListTop) };
            let (_, item) = list_names(items).into_iter().find(|(name, _)| name == first)?;
            let real = inside(&item, rest, &home)?;
            let name = rest.last().map_or_else(|| (*first).to_owned(), |p| (*p).to_owned());
            Some(Target::Real { path: real, name })
        }
    }
}

/// One entry as a friend sees it; `None` for a symbolic link or anything but a file or folder.
pub fn entry(name: &str, path: &Path) -> Option<Value> {
    let metadata = fs::symlink_metadata(path).ok()?;
    let modified = metadata.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
    let modified = modified.map_or(0, |d| d.as_secs());
    if metadata.is_dir() {
        Some(json!({"name": name, "kind": "folder", "modified": modified}))
    } else if metadata.is_file() {
        Some(json!({"name": name, "kind": "file", "size": metadata.len(), "modified": modified}))
    } else {
        None
    }
}

/// What `target` holds: a folder's entries by name, a list's items in the list's order (the app's: Unified Download
/// is newest first); never the Friends home `home`.
pub fn list(grant: &Grant, target: &Target, home: &Path) -> Option<Vec<Value>> {
    let mut entries: Vec<(String, Value)> = Vec::new();
    match target {
        Target::ListTop => {
            let GrantKind::List { items, .. } = &grant.kind else { return None };
            for (name, item) in list_names(items) {
                // The item itself may be a link the app gathered; what it names is what is shared.
                let real = fs::canonicalize(&item).ok().filter(|r| !r.starts_with(home));
                if let Some(value) = real.as_deref().and_then(|r| entry(&name, r)) {
                    entries.push((name, value));
                }
            }
            return Some(entries.into_iter().map(|(_, v)| v).collect());
        }
        Target::Real { path, .. } => {
            for found in fs::read_dir(path).ok()?.flatten() {
                let Ok(name) = found.file_name().into_string() else { continue };
                if found.path().starts_with(home) {
                    continue;
                }
                if let Some(value) = entry(&name, &found.path()) {
                    entries.push((name, value));
                }
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Some(entries.into_iter().map(|(_, v)| v).collect())
}

/// The files of a copy: each real path and its path under what was asked (`name/sub/file`), and their bytes.
pub type CopyFiles = (Vec<(PathBuf, String)>, u64);

/// The files a copy of `target` offers. `Err("too_many_files")` past [`COPY_FILES_MAX`].
pub fn files_to_copy(grant: &Grant, target: &Target, home: &Path) -> Result<CopyFiles, &'static str> {
    let mut walk = Walk { home, files: Vec::new(), bytes: 0 };
    match target {
        Target::ListTop => {
            let GrantKind::List { items, name } = &grant.kind else { return Err("not_found") };
            for (item_name, item) in list_names(items) {
                if let Ok(real) = fs::canonicalize(&item) {
                    walk.add(&real, format!("{name}/{item_name}"), 0)?;
                }
            }
        }
        Target::Real { path, name } => walk.add(path, name.clone(), 0)?,
    }
    Ok((walk.files, walk.bytes))
}

/// A copy's walk: regular files and folders only (no links), never into the Friends home.
struct Walk<'a> {
    home: &'a Path,
    files: Vec<(PathBuf, String)>,
    bytes: u64,
}

impl Walk<'_> {
    fn add(&mut self, path: &Path, rel: String, depth: usize) -> Result<(), &'static str> {
        let Ok(metadata) = fs::symlink_metadata(path) else { return Ok(()) };
        if path.starts_with(self.home) {
            return Ok(());
        }
        if metadata.is_file() {
            if self.files.len() >= COPY_FILES_MAX {
                return Err("too_many_files");
            }
            self.bytes += metadata.len();
            self.files.push((path.to_path_buf(), rel));
        } else if metadata.is_dir() && depth < DEPTH_MAX {
            let mut children: Vec<_> = fs::read_dir(path).map_err(|_| "not_found")?.flatten().collect();
            children.sort_by_key(|c| c.file_name());
            for child in children {
                let Ok(name) = child.file_name().into_string() else { continue };
                self.add(&child.path(), format!("{rel}/{name}"), depth + 1)?;
            }
        }
        Ok(())
    }
}

/// Where a copied file goes under the destination: `rel`'s folders when every component is one a friend may send
/// (checked again here: the friend's device chose them), else nothing but the file's own name.
pub fn copy_folder(destination: &Path, rel: &str) -> PathBuf {
    match components(rel) {
        Some(parts) if parts.len() > 1 => {
            let mut folder = destination.to_path_buf();
            for part in &parts[..parts.len() - 1] {
                folder.push(part);
            }
            folder
        }
        _ => destination.to_path_buf(),
    }
}
