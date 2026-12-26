//! Muted folders. A folder is muted under a name of its own beside the chats' ([`linked::MUTE`]), so that every device of
//! the person's has it, also through one with an older helper. What a chat's own switch says comes first, then "always
//! notify", then its folders: it is quiet only when each folder it is in is muted, itself or with one around it.
use super::super::State;
use super::*;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use szfriends_core::store::linked;

fn name_of(kind: &str, of: &str) -> String {
    format!("{}{}", linked::MUTE, hex::encode(&Sha256::digest(format!("{kind}\0{of}").as_bytes())[..20]))
}
fn folder_name(id: &str) -> String {
    name_of("folder", id)
}
/// Beside a chat's own mute: it notifies whatever its folders do.
fn always_name(chat: &str) -> String {
    name_of("always", chat)
}

/// Two mutes at once: quiet until the later end; None is for good.
fn longer(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    a.zip(b).map(|(a, b)| a.max(b))
}

/// Which chat is quiet, and why.
#[derive(Default)]
pub(in crate::service) struct Hush {
    pub(in crate::service) muted: bool,
    /// Until when, in milliseconds, if that ends by itself.
    pub(in crate::service) until: Option<i64>,
    /// The chat's own switch, not only its folders.
    pub(in crate::service) own: bool,
    pub(in crate::service) own_until: Option<i64>,
    /// The muted folder, when its folders would make it quiet.
    pub(in crate::service) folder: Option<String>,
    pub(in crate::service) always: bool,
}

/// A muted folder, or one inside it: the outermost muted one, and until when.
#[derive(Clone)]
struct Quiet {
    by: String,
    until: Option<i64>,
}

/// The folders as they were last looked at.
#[derive(Default)]
pub(super) struct Mutes(RefCell<Known>);
#[derive(Default)]
struct Known {
    /// Which folders these are (`Carry::revision`), and as of which state of the store the rest is.
    folders: Option<(i64, Vec<Folder>)>,
    version: Option<u64>,
    chats: HashMap<String, Quiet>,
    /// Folders muted themselves, and until when: what an app shows of them.
    muted: Vec<(String, Option<i64>)>,
}

/// The quiet ones among `folders`, and those muted themselves.
fn look(conn: &Connection, folders: &[Folder]) -> (HashMap<String, Quiet>, Vec<(String, Option<i64>)>) {
    let mut quiet: HashMap<String, Quiet> = HashMap::new();
    let mut muted = vec![];
    // A folder comes before what is in it.
    for folder in folders {
        let name = folder_name(&folder.id);
        let own = linked::is_muted(conn, &name).then(|| linked::muted_until(conn, &name));
        if let Some(until) = own {
            muted.push((folder.id.clone(), until));
        }
        let around = folder.parent_id.as_ref().and_then(|id| quiet.get(id)).cloned();
        let now = match (around, own) {
            (Some(around), Some(until)) => Quiet { until: longer(around.until, until), by: around.by },
            (Some(around), None) => around,
            (None, Some(until)) => Quiet { by: folder.id.clone(), until },
            (None, None) => continue,
        };
        quiet.insert(folder.id.clone(), now);
    }
    (quiet, muted)
}

impl Known {
    fn refresh(&mut self, conn: &Connection, version: u64, revision: i64) {
        if self.folders.as_ref().is_none_or(|(of, _)| *of != revision) {
            self.folders = carry::read_book(conn).ok().map(|book| (revision, book.folders));
            self.version = None;
        }
        if self.version == Some(version) {
            return;
        }
        self.version = Some(version);
        self.chats.clear();
        let Some((_, folders)) = &self.folders else { return };
        let (quiet, muted) = look(conn, folders);
        self.muted = muted;
        if quiet.is_empty() {
            return;
        }
        let mut heard: HashSet<&String> = HashSet::new();
        for folder in folders {
            let Some(now) = quiet.get(&folder.id) else {
                heard.extend(&folder.chat_ids);
                continue;
            };
            for chat in &folder.chat_ids {
                let held = self.chats.entry(chat.clone()).or_insert_with(|| now.clone());
                // The first of its folders that is heard again lets it be heard.
                held.until = held.until.into_iter().chain(now.until).min();
            }
        }
        self.chats.retain(|chat, _| !heard.contains(chat));
    }
}

impl State {
    fn folder_mutes<T>(&self, read: impl FnOnce(&Known) -> T) -> T {
        let mut known = self.carry.mutes.0.borrow_mut();
        known.refresh(self.store.connection(), self.store.version(), self.carry.revision);
        read(&known)
    }

    /// `chat` as folders and calls name it, `name` as the person's devices call its mute.
    pub(in crate::service) fn hush(&self, chat: &str, name: &str) -> Hush {
        let conn = self.store.connection();
        let now = (szfriends_core::store::unix_now() * 1000.0) as i64;
        let folder = self.folder_mutes(|known| known.chats.get(chat).cloned());
        let folder = folder.filter(|quiet| quiet.until.is_none_or(|until| until > now));
        let own = linked::is_muted(conn, name);
        let always = linked::is_muted(conn, &always_name(name));
        let own_until = own.then(|| linked::muted_until(conn, name)).flatten();
        let until = own.then_some(own_until);
        let with = folder.as_ref().filter(|_| !always).map(|quiet| quiet.until);
        let until = match (until, with) {
            (Some(own), Some(with)) => Some(longer(own, with)),
            (own, with) => own.or(with),
        };
        Hush { muted: until.is_some(), until: until.flatten(), own, own_until, folder: folder.map(|quiet| quiet.by), always }
    }

    /// `set_muted` for any chat. Whoever unmutes one that its folders make quiet wants to hear it all the same, unless
    /// they say that it goes `with_folder`. `always_notify` says so also for one whose folders aren't muted now.
    pub(in crate::service) fn mute_chat(&mut self, chat: &str, name: &str, req: &Value) -> Result<()> {
        let (muted, until) = crate::service::plugins::chats::mute_wish(req)?;
        let with = &req["with_folder"];
        let with = with.is_null().then_some(false).or(with.as_bool());
        let with = with.ok_or_else(|| IntentError::field("invalid_field", "with_folder"))?;
        let asked = &req["always_notify"];
        let asked = asked.is_null().then_some(false).or(asked.as_bool()).filter(|asked| !(*asked && (muted || with)));
        let asked = asked.ok_or_else(|| IntentError::field("invalid_field", "always_notify"))?;
        let was = self.hush(chat, name);
        let always = !muted && !with && (asked || was.folder.is_some());
        let conn = self.store.connection();
        if always != was.always {
            linked::set_switch(conn, &always_name(name), always).map_err(internal)?;
        }
        linked::mute(conn, name, muted, until).map_err(internal)?;
        self.schedule_sync_capture();
        self.changed();
        #[cfg(feature = "online")]
        self.mutes_changed();
        Ok(())
    }

    /// Whether a folder is muted now: then what is in which folder also says which chats are quiet.
    pub(in crate::service) fn folder_is_muted(&self) -> bool {
        self.folder_mutes(|known| !known.muted.is_empty())
    }
}

/// `set_folder_muted`.
pub(in crate::service) fn set(state: &mut State, req: &Value) -> Answer {
    let (muted, until) = crate::service::plugins::chats::mute_wish(req)?;
    let id = req["folder_id"].as_str().unwrap_or_default().to_owned();
    let conn = state.store.connection();
    if !carry::read_book(conn)?.folders.iter().any(|folder| folder.id == id) {
        return Err(IntentError::field("not_found", "folder_id"));
    }
    linked::mute(conn, &folder_name(&id), muted, until).map_err(internal)?;
    news(state);
    state.schedule_sync_capture();
    #[cfg(feature = "online")]
    state.mutes_changed();
    Ok(json!({}))
}

/// Folders muted or heard again since the apps were last told, here or on another device: they ask for the folders again.
pub(super) fn news(state: &mut State) {
    let now = state.folder_mutes(|known| known.muted.clone());
    if state.carry.muted != now {
        state.carry.muted = now;
        state.carry.revision += 1;
        state.changed();
    }
}

/// What the apps are told of each of `folders`, in `rows`.
pub(super) fn describe(conn: &Connection, folders: &[Folder], rows: &mut Value) {
    let (quiet, muted) = look(conn, folders);
    for (row, folder) in rows.as_array_mut().into_iter().flatten().zip(folders) {
        let own = muted.iter().find(|(id, _)| *id == folder.id);
        row["muted"] = json!(own.is_some());
        if let Some(until) = own.and_then(|(_, until)| *until) {
            row["muted_until_ms"] = json!(until);
        }
        if let Some(around) = quiet.get(&folder.id).filter(|quiet| quiet.by != folder.id) {
            row["muted_in"] = json!(around.by);
        }
    }
}

/// Folder `gone` became `kept`: of the two the person's later word counts. Every device writes the same.
pub(super) fn joined(conn: &Connection, gone: &str, kept: &str) -> Result<bool> {
    linked::follow_mute(conn, &folder_name(gone), &folder_name(kept)).map_err(internal)
}
