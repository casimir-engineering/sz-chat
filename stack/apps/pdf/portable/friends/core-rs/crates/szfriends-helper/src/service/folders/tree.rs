//! Folders inside folders. Where a folder is, is a record of its own (`fo/in/<id>`) beside its name and chats: an older
//! app writes those anew without knowing of parents, and leaves a record it does not know alone. Every device works the
//! same tree out of the same records, in whatever order they came.
use super::*;
use std::collections::{BTreeMap, HashMap};
use szfriends_core::store::carried::{self, FOLDERS};

pub(super) const PLACE: &str = "fo/in/";
/// In place of a folder: Chats itself, or a linked app's tab with this before its name. To a helper that knows neither
/// it is a folder that is gone, so there the folder is at the top.
pub(super) const CHATS: &str = "chats";
pub(super) const APP: &str = "app-";
fn is_tab(place: &str) -> bool {
    place == CHATS || place.starts_with(APP)
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Place {
    #[serde(rename = "in")]
    parent: Option<String>,
    at: i64,
}
type Places = BTreeMap<String, Place>;

fn places(conn: &Connection) -> Result<Places> {
    let kept = carried::all(conn, FOLDERS, false).map_err(internal)?.into_iter();
    let read = |(name, value): (String, Vec<u8>)| {
        Some((name.strip_prefix(PLACE)?.to_owned(), serde_json::from_slice(&value).ok()?))
    };
    Ok(kept.filter_map(read).collect())
}
fn write(conn: &Connection, id: &str, place: &Place) -> Result<bool> {
    let value = serde_json::to_vec(place).map_err(internal)?;
    carried::put(conn, &format!("{PLACE}{id}"), &value).map_err(internal)
}
pub(super) fn any(conn: &Connection) -> Result<bool> {
    Ok(!places(conn)?.is_empty())
}

struct Tree {
    parents: HashMap<String, String>,
    /// Of the folders that are in no other one, where the person put them.
    tabs: HashMap<String, String>,
    over: HashSet<String>,
}

/// The parent of each folder, and the moves that do not count. Moves made on two devices apart can close a loop: the one
/// made first stands, and the folder of the last one goes to the top. So nothing changes that nobody moved. A folder that is gone lets what was in it up one level.
fn tree(places: &Places, folders: &[Folder]) -> Tree {
    let mut moves: Vec<(&String, &Place)> = places.iter().collect();
    moves.sort_by(|a, b| a.1.at.cmp(&b.1.at).then(a.0.cmp(b.0)));
    let mut up: HashMap<&str, &str> = HashMap::new();
    let mut over = HashSet::new();
    for (id, place) in moves {
        let Some(parent) = place.parent.as_deref() else { continue };
        let mut at = Some(parent);
        while at.is_some_and(|folder| folder != id.as_str()) {
            at = at.and_then(|folder| up.get(folder).copied());
        }
        if at.is_some() {
            over.insert(id.clone());
        } else {
            up.insert(id.as_str(), parent);
        }
    }
    let here: HashSet<&str> = folders.iter().map(|f| f.id.as_str()).collect();
    let (mut parents, mut tabs) = (HashMap::new(), HashMap::new());
    for id in &here {
        let mut at = up.get(id).copied();
        while at.is_some_and(|folder| !here.contains(folder) && !is_tab(folder)) {
            at = at.and_then(|folder| up.get(folder).copied());
        }
        if let Some(parent) = at {
            let of = if is_tab(parent) { &mut tabs } else { &mut parents };
            of.insert((*id).to_owned(), parent.to_owned());
        }
    }
    Tree { parents, tabs, over }
}

/// Where the records say the folders are.
pub(super) fn read(conn: &Connection, folders: &mut Vec<Folder>) -> Result<()> {
    let mut tree = tree(&places(conn)?, folders);
    for folder in folders.iter_mut() {
        folder.parent_id = tree.parents.remove(&folder.id);
        folder.tab = tree.tabs.remove(&folder.id);
    }
    in_order(folders);
    Ok(())
}

/// The person arranged `folders`: the records say so where they do not yet. Whether the other devices have news.
pub(super) fn record(conn: &Connection, folders: &[Folder]) -> Result<bool> {
    let mut places = places(conn)?;
    let mut news = false;
    // Once is enough: what is written is the tree as it is, which has no loop.
    for _ in 0..=folders.len() {
        let Tree { parents, tabs, over } = tree(&places, folders);
        let wrong = |f: &&Folder| {
            parents.get(&f.id) != f.parent_id.as_ref() || tabs.get(&f.id) != f.tab.as_ref() || over.contains(&f.id)
        };
        let wrong: Vec<&Folder> = folders.iter().filter(wrong).collect();
        if wrong.is_empty() {
            break;
        }
        // Later than everything known here, whatever the clocks say.
        let now =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let at = places.values().map(|p| p.at.saturating_add(1)).fold(now, i64::max);
        for folder in wrong {
            let place = Place { parent: folder.parent_id.clone().or_else(|| folder.tab.clone()), at };
            news |= write(conn, &folder.id, &place)?;
            places.insert(folder.id.clone(), place);
        }
    }
    Ok(news)
}

/// Folder `gone` became `kept`: what is in the one is in the other. Every device writes the same.
pub(super) fn joined(conn: &Connection, gone: &str, kept: &str) -> Result<bool> {
    let places = places(conn)?;
    let mut news = false;
    let before = places.get(gone).filter(|p| p.parent.as_deref() != Some(kept));
    let own = places.get(kept);
    if let Some(place) = before.filter(|p| own.is_none_or(|k| k.at < p.at)) {
        news |= write(conn, kept, place)?;
    } else if let Some(place) = own.filter(|p| p.parent.as_deref() == Some(gone)) {
        let parent = before.and_then(|p| p.parent.clone());
        news |= write(conn, kept, &Place { parent, at: place.at })?;
    }
    for (id, place) in places.iter().filter(|(id, p)| *id != kept && p.parent.as_deref() == Some(gone)) {
        news |= write(conn, id, &Place { parent: Some(kept.to_owned()), at: place.at })?;
    }
    Ok(news)
}

/// Every folder is followed by what is in it; the order among siblings stays. A parent that is not there counts as none.
pub(super) fn in_order(folders: &mut Vec<Folder>) {
    for i in 0..folders.len() {
        let (mut at, mut steps) = (folders[i].parent_id.clone(), 0);
        while let Some(parent) = at.as_ref().and_then(|id| folders.iter().find(|f| f.id == *id)) {
            at = parent.parent_id.clone();
            steps += 1;
            if steps > folders.len() {
                break; // a loop
            }
        }
        let lost = folders[i].parent_id.as_ref().is_some_and(|id| folders.iter().all(|f| f.id != *id));
        if steps > folders.len() || lost {
            folders[i].parent_id = None;
        }
        if folders[i].parent_id.is_some() {
            folders[i].tab = None;
        }
    }
    let mut inside: HashMap<Option<String>, Vec<Folder>> = HashMap::new();
    for folder in folders.drain(..).rev() {
        inside.entry(folder.parent_id.clone()).or_default().push(folder);
    }
    let mut next = inside.remove(&None).unwrap_or_default();
    while let Some(folder) = next.pop() {
        next.extend(inside.remove(&Some(folder.id.clone())).unwrap_or_default());
        folders.push(folder);
    }
}

/// Folder `id` goes to position `index` among those in `parent`, with what is in it. One that is at the top and stays
/// there keeps its tab.
pub(super) fn place(folders: &mut Vec<Folder>, id: &str, parent: Option<&str>, index: Option<usize>) -> Result<()> {
    let missing = |field: &'static str| IntentError::field("not_found", field);
    let from = folders.iter().position(|f| f.id == id).ok_or_else(|| missing("folder_id"))?;
    let mut at = parent;
    while let Some(folder) = at {
        if folder == id {
            return Err(IntentError::new("folder_loop"));
        }
        let folder = folders.iter().find(|f| f.id == folder).ok_or_else(|| missing("parent_id"))?;
        at = folder.parent_id.as_deref();
    }
    let mut folder = folders.remove(from);
    folder.parent_id = parent.map(str::to_owned);
    let mut siblings = (0..folders.len()).filter(|i| folders[*i].parent_id.as_deref() == parent);
    let to = index.and_then(|index| siblings.nth(index)).unwrap_or(folders.len());
    folders.insert(to, folder);
    in_order(folders);
    Ok(())
}

/// The same, and into a tab if one is named.
pub(super) fn put(
    folders: &mut Vec<Folder>,
    id: &str,
    parent: Option<&str>,
    index: Option<usize>,
    tab: &Option<String>,
) -> Result<()> {
    place(folders, id, parent, index)?;
    if let Some(folder) = folders.iter_mut().find(|f| f.id == id && tab.is_some()) {
        folder.tab = tab.clone();
    }
    Ok(())
}

/// `move`, from before folders were in folders: to `index` in the whole list. It stays in its folder, and always gets past
/// at least one of the others there.
pub(super) fn shift(folders: &mut Vec<Folder>, id: &str, index: usize) -> Result<()> {
    let from = position(folders, id)?;
    let parent = folders[from].parent_id.clone();
    let before = |end: usize| {
        let others = folders.iter().filter(|f| f.id != id).take(end);
        others.filter(|f| f.parent_id == parent).count()
    };
    let to = match index.cmp(&from) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Greater => before(index).max(before(from) + 1),
        std::cmp::Ordering::Less => before(index).min(before(from).saturating_sub(1)),
    };
    place(folders, id, parent.as_deref(), Some(to))
}

/// Folder `id` goes; what is in it takes its place.
pub(super) fn take_out(folders: &mut Vec<Folder>, id: &str) {
    let Some(at) = folders.iter().position(|f| f.id == id) else { return };
    let gone = folders.remove(at);
    folders
        .iter_mut()
        .filter(|f| f.parent_id.as_deref() == Some(id))
        .for_each(|f| (f.parent_id, f.tab) = (gone.parent_id.clone(), gone.tab.clone()));
    in_order(folders);
}

/// The chats of each folder and of all below it, each once.
pub(super) fn all_chats(folders: &[Folder]) -> HashMap<String, BTreeSet<String>> {
    let mut all: HashMap<String, BTreeSet<String>> = HashMap::new();
    for folder in folders.iter().rev() {
        let chats = all.entry(folder.id.clone()).or_default();
        chats.extend(folder.chat_ids.iter().cloned());
        if let Some(parent) = &folder.parent_id {
            let chats = chats.clone();
            all.entry(parent.clone()).or_default().extend(chats);
        }
    }
    all
}

/// A folder deleted here, as it was: `restore` brings it back.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Deleted {
    pub(super) folder: Folder,
    index: usize,
    inside: Vec<String>,
    #[serde(default)]
    pub(super) waiting: BTreeSet<String>,
    #[serde(default)]
    pub(super) picture: Option<String>,
}
/// At least; all of one step's, however many it deletes.
const REMEMBERED: usize = 8;

impl Book {
    pub(super) fn remember(&mut self, conn: &Connection, id: &str) -> Result<()> {
        let Some(folder) = self.folders.iter().find(|f| f.id == id).cloned() else { return Ok(()) };
        let siblings = self.folders.iter().filter(|f| f.parent_id == folder.parent_id);
        let index = siblings.take_while(|f| f.id != id).count();
        let inside = self.folders.iter().filter(|f| f.parent_id.as_deref() == Some(id)).map(|f| f.id.clone()).collect();
        let waiting = self.waiting.get(id).cloned().unwrap_or_default();
        let picture = carry::picture(conn, id)?;
        self.deleted.retain(|d| d.folder.id != id);
        self.deleted.push(Deleted { folder, index, inside, waiting, picture });
        Ok(())
    }
    /// After a step that deleted `now` folders.
    pub(super) fn forget_old(&mut self, now: usize) {
        let many = self.deleted.len().saturating_sub(REMEMBERED.max(now));
        self.deleted.drain(..many);
    }
    pub(super) fn restore(&mut self, conn: &Connection, id: &str) -> Result<()> {
        let missing = || IntentError::field("not_found", "folder_id");
        let at = self.deleted.iter().position(|d| d.folder.id == id).ok_or_else(missing)?;
        let Deleted { mut folder, index, inside, waiting, picture } = self.deleted.remove(at);
        if self.folders.iter().any(|f| f.id == id) {
            return Err(missing());
        }
        // Not a chat that was deleted since.
        folder
            .chat_ids
            .retain(|chat| not_for_agents(chat) || check_chats(conn, std::slice::from_ref(chat), false).is_ok());
        let parent = folder.parent_id.take().filter(|p| self.folders.iter().any(|f| f.id == *p));
        for folders in [Some(&mut self.folders), self.manual.as_mut()].into_iter().flatten() {
            if folders.iter().any(|f| f.id == id) {
                continue;
            }
            folders.push(folder.clone());
            let parent = parent.as_deref().filter(|p| folders.iter().any(|f| f.id == **p));
            place(folders, id, parent, Some(index))?;
            for child in &inside {
                // Not one that has been moved since.
                let stayed = |f: &Folder| f.id == *child && f.parent_id.as_deref() == parent && f.tab == folder.tab;
                if folders.iter().any(stayed) {
                    place(folders, child, Some(id), None)?;
                }
            }
        }
        if !waiting.is_empty() {
            self.waiting.insert(id.to_owned(), waiting);
        }
        carry::picture_again(conn, id, picture)
    }
}
