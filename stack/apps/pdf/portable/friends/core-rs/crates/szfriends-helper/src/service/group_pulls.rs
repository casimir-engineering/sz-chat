//! A group's file from several people at once: its creator, and friends in the group who have it whole. Each is asked
//! for other parts (`pulls.rs`), by an ID every member can work out, and every part is checked against the tree the
//! file's author signed. Members who are not friends are never connected with each other for it.
//!
//! Where nobody can give it so (earlier apps, nobody reached in time) it comes from the creator as before
//! (`group_files.rs`).
use super::{pulls::PullArea, State};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
use szfriends_core::store::groups::files::{Asked, Shared};
use szfriends_core::store::unix_now;
use szfriends_core::sync::{AgainMessage, ServeBlocks};
use szfriends_core::wire::{consts::CAPABILITY_GROUP_FILES, tag, Frame, FrameType};

const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));
/// So long whoever may have a file has to be reached before the creator is asked for all of it.
const REACHED_IN: Duration = Duration::from_secs(3);
/// So long friends are dialed for a file nobody gives yet, and so many of them.
const REACH_FOR: Duration = Duration::from_secs(60);
const REACH: usize = 8;
/// A file is asked for by itself, after a restart too, for so long.
const PATIENCE: f64 = 3.0 * 86400.0;
/// Who does not have it is asked again after this long. Who cannot give it now (two others get it, mostly) is asked
/// every few seconds for a minute, then after twice as long each time.
const NOT_THERE: Duration = Duration::from_secs(600);
const NOT_NOW: Duration = Duration::from_secs(5);
const OFTEN: u32 = 12;
/// To so many people somebody who did not make the group gives its files at once.
const GIVES_TO: usize = 2;
/// A device on its battery gives only above this.
const BATTERY: u8 = 40;
/// An offer of the whole file is left when this much is here, and more came lately.
const NEARLY: f64 = 0.7;
const LATELY: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Area {
    /// Files somebody here asked for that no pull brings yet, and since when.
    waits: BTreeMap<String, (Shared, Instant)>,
    /// The conversations with whoever may have them, and until when they are dialed.
    reach: BTreeSet<String>,
    reach_until: Option<Instant>,
    /// Which sessions did not give which file, how often, and until when they are not asked again.
    refused: BTreeMap<(u64, String), (u32, Instant)>,
    /// The pull that ran at the last look, when it was of a group's file.
    ran: Option<String>,
    /// How much of a file is here whose pull stands still.
    here: BTreeMap<String, u64>,
    /// What could be pulled, as the store was then.
    files: Option<(u64, Vec<Shared>)>,
    /// The store as it was when who gets what was looked at last, and whether this device gave then.
    rights: Option<(u64, bool)>,
}

impl Area {
    pub(super) fn has_reach(&self) -> bool {
        !self.reach.is_empty()
    }
}

impl super::group_files::Area {
    pub(super) fn refused(&mut self, session: u64, copy: &str, gone: bool) {
        let (times, until) =
            self.shared.refused.entry((session, copy.to_owned())).or_insert_with(|| (0, Instant::now()));
        let rare = times.saturating_sub(OFTEN).min(7);
        let wait = if gone { NOT_THERE } else { (NOT_NOW * 2u32.pow(rare)).min(NOT_THERE) };
        (*times, *until) = (*times + 1, Instant::now() + wait);
    }
    pub(super) fn stands_still(&mut self, copy: &str, here: u64) {
        self.shared.here.insert(copy.to_owned(), here);
    }
    pub(super) fn stood_at(&self, copy: &str) -> Option<u64> {
        self.shared.here.get(copy).copied()
    }
    /// A session ended.
    pub(super) fn forget_session(&mut self, session: u64) {
        self.shared.refused.retain(|(id, _), _| *id != session);
    }
}

impl State {
    fn group_pulls_on(&self) -> bool {
        self.copies_by_blocks && self.session_capabilities & CAPABILITY_GROUP_FILES != 0
    }

    // ---- the one who wants it ----

    /// The person asked for `fid`: whether it is tried from several people. Whoever may have it is dialed.
    pub(super) fn group_pull_takes(&mut self, fid: &str) -> bool {
        let Some(file) = self.store.shared_group_file(fid).filter(|_| self.group_pulls_on()) else { return false };
        // Behind a file that is no group's it would wait, while its creator could send it now.
        let busy = self.pulls.current.is_some() && !self.group_pull_runs();
        if busy || self.store.group_file_givers(&file.gid).is_empty() || self.room_for(file.size).is_err() {
            return false;
        }
        self.group_pull_waits(file);
        true
    }
    fn group_pull_waits(&mut self, file: Shared) {
        let area = &mut self.group_files.shared;
        area.reach.extend(self.store.group_file_givers(&file.gid).into_iter().take(REACH).map(|(conv, _)| conv));
        area.reach_until = Some(Instant::now() + REACH_FOR);
        area.waits.insert(file.fid.clone(), (file, Instant::now()));
        self.schedule_reconsider();
        self.reconsider_pulls();
    }
    /// A pull of a group's file runs.
    fn group_pull_runs(&self) -> bool {
        self.pulls.group_file().is_some()
    }

    /// After a change of the store. `first`: once per start, where the files asked for before go on.
    pub(super) fn group_pulls_pass(&mut self, first: bool) {
        if !self.group_pulls_on() {
            return;
        }
        let running = self.pulls.group_file().map(|file| file.copy.clone());
        let begun = running.into_iter().chain(self.group_files.shared.here.keys().cloned());
        let over: Vec<String> = begun.filter(|copy| !self.store.group_file_awaited(copy)).collect();
        for copy in over {
            self.group_pull_stops(&copy);
        }
        if first {
            for file in self.store.shared_group_files(unix_now() - PATIENCE) {
                self.group_pull_waits(file);
            }
        }
    }

    pub(super) fn group_pulls_tick(&mut self) {
        let running = self.pulls.group_file().map(|file| file.copy.clone());
        if self.group_files.shared.ran != running {
            // An offer of the same file may have waited for it.
            self.group_files.forget_look();
            self.group_files.shared.ran = running.clone();
        }
        let now = Instant::now();
        let area = &mut self.group_files.shared;
        if running.is_none() && area.waits.is_empty() && area.reach_until.is_some_and(|until| until <= now) {
            area.reach.clear();
            area.reach_until = None;
        }
        let waits = area.waits.clone();
        for (fid, (file, since)) in waits {
            if !self.store.group_file_awaited(&fid) {
                self.group_files.shared.waits.remove(&fid);
                continue;
            }
            match &running {
                Some(copy) if *copy == file.copy => continue,
                // They come one after the other, each from everybody.
                Some(_) => {
                    self.group_files.shared.waits.insert(fid, (file, now));
                    continue;
                }
                None => {}
            }
            if since.elapsed() < REACHED_IN && !self.group_creator_sends(&file) {
                continue;
            }
            self.group_files.shared.waits.remove(&fid);
            match self.store.fetch_group_file(&file.gid, &fid) {
                Ok(targets) => self.group_changed(targets),
                Err(_) if self.devices.engine.is_file_requested(&self.store, &file.copy) => {}
                // Friends who have it may still be on their way.
                Err(_) if self.group_files.shared.reach_until.is_some_and(|until| until > now) => {
                    self.group_files.shared.waits.insert(fid, (file, now));
                    continue;
                }
                Err(_) => {
                    let _ = self.store.want_group_file(&fid, false);
                }
            }
            self.changed();
        }
    }

    /// The creator is connected with an app that only sends the whole file: so it comes as before.
    fn group_creator_sends(&self, file: &Shared) -> bool {
        let givers = self.store.group_file_givers(&file.gid);
        let Some((creator, _)) = givers.into_iter().find(|(_, creator)| *creator) else { return false };
        let id = self.sessions.live_for(&creator);
        id.and_then(|id| self.sessions.map.get(&id)).is_some_and(|s| !s.channel.group_files())
    }

    /// The creator does not have it: they get it from its author, as before, while others give what they can.
    pub(super) fn group_creator_gets(&mut self, session: u64, file: &Shared) {
        let Some(from) = self.again_session_conversation(session) else { return };
        if !self.store.group_file_givers(&file.gid).contains(&(from, true)) {
            return;
        }
        if let Ok(targets) = self.store.fetch_group_file(&file.gid, &file.fid) {
            self.group_changed(targets);
        }
    }

    /// Dialed, as somebody with something to deliver is.
    pub(crate) fn group_pull_reaches(&self, conversation: &str) -> bool {
        self.group_files.shared.reach.contains(conversation)
    }

    /// The file to pull next: one that somebody connected may have.
    pub(super) fn next_group_pull(&mut self) -> Option<Shared> {
        if !self.group_pulls_on() || !self.sessions.map.values().any(|s| s.channel.group_files()) {
            return None;
        }
        let version = self.store.version();
        if self.group_files.shared.files.as_ref().is_none_or(|(seen, _)| *seen != version) {
            let files = self.store.shared_group_files(unix_now() - PATIENCE);
            self.group_files.shared.files = Some((version, files));
        }
        let (_, files) = self.group_files.shared.files.as_ref()?;
        let ready = |file: &&Shared| {
            !self.pulls.waits(&file.copy) && !self.group_givers(file).is_empty() && !self.group_creator_sends(file)
        };
        files.iter().find(ready).cloned()
    }

    /// The sessions with friends who may give parts of `file` now.
    pub(super) fn group_givers(&self, file: &Shared) -> Vec<u64> {
        let now = Instant::now();
        let refused = &self.group_files.shared.refused;
        let asked = |id: u64| refused.get(&(id, file.copy.clone())).is_none_or(|(_, until)| *until <= now);
        let able =
            |id: u64, s: &super::sessions::Session| s.channel.group_files() && self.pulls_copies(id) && asked(id);
        let able = self.sessions.map.iter().filter(|(id, s)| able(**id, s));
        let able: Vec<(u64, String)> =
            able.filter_map(|(id, _)| Some((*id, self.again_session_conversation(*id)?))).collect();
        if able.is_empty() {
            return vec![];
        }
        let givers = self.store.group_file_givers(&file.gid).into_iter();
        let givers: BTreeSet<String> = givers.map(|(conv, _)| conv).collect();
        able.into_iter().filter(|(_, conv)| givers.contains(conv)).map(|(id, _)| id).collect()
    }

    /// Whether an offer of the whole file from `conversation` may wait: they give their part of it already, or it is
    /// nearly here.
    pub(super) fn group_pull_covers(&self, fid: &str, conversation: &str) -> bool {
        let Some(file) = self.pulls.group_file().filter(|file| file.fid == fid) else { return false };
        let sessions = &self.sessions.map;
        let gives = |id: u64| sessions.get(&id).is_some_and(|s| s.conversation.as_deref() == Some(conversation));
        self.pulls.serving(&file.copy).into_iter().any(gives)
            || self.pull_fraction(&file.copy).is_some_and(|here| here >= NEARLY) && self.pulls.heard_within(LATELY)
    }

    /// It is not wanted any more, or not there: what arrived of it goes too.
    pub(super) fn group_pull_stops(&mut self, copy: &str) {
        self.group_files.shared.waits.retain(|_, (file, _)| file.copy != copy);
        if self.pulls.group_file().is_some_and(|file| file.copy == copy) {
            self.stop_pull();
        }
        self.group_files.shared.here.remove(copy);
        if let Some(path) = self.pull_path(copy) {
            let _ = std::fs::remove_file(szfriends_core::transfer::block_copy::map_of(&path));
            let _ = std::fs::remove_file(path);
        }
    }

    /// Every block is here and the whole file checked: it is kept.
    pub(super) fn group_file_pulled(&mut self, file: &Shared, path: &std::path::Path) -> bool {
        if !self.store.group_file_awaited(&file.fid) {
            let _ = std::fs::remove_file(path);
            return true;
        }
        if let Err(error) = self.store.keep_shared_group_file(file, path) {
            crate::log!("a group's file could not be kept: {error}");
            return false;
        }
        let _ = self.devices.engine.cancel_file_request(&self.store, &file.copy);
        self.group_files.shared.waits.remove(&file.fid);
        self.group_files.shared.here.remove(&file.copy);
        true
    }

    // ---- the one who has it ----

    /// Whether this device gives other people's files now: never during a call, on mobile data or with a battery
    /// that is low.
    fn gives_group_files(&self) -> bool {
        let status = &self.routes.platform;
        let yes = |said: Option<bool>| said == Some(true);
        let fed = yes(status.charging) || status.battery.is_some_and(|level| level > BATTERY) && !yes(status.low_power);
        let costs = yes(status.metered) || yes(status.limited) || yes(status.default_cellular);
        // What a phone does not say counts against it; a computer without a battery says nothing of one.
        let may = if PHONE { yes(status.wifi) && fed } else { status.battery.is_none() || fed };
        may && !costs && !self.calls.busy()
    }

    /// A WANT BLOCKS for a group's file. None: it is about something else.
    pub(super) fn group_file_asked(
        &mut self,
        conversation: &str,
        message: &AgainMessage,
    ) -> Option<Result<ServeBlocks, Vec<AgainMessage>>> {
        let AgainMessage::WantBlocks { id, shift, ranges } = message else { return None };
        if !self.group_pulls_on() {
            return None;
        }
        let none = |reason| Some(Err(vec![AgainMessage::None { id: id.clone(), reason }]));
        let (file, path, creator) = match self.store.group_file_asked(id, conversation) {
            Asked::Other => return None,
            Asked::No => return none(0),
            Asked::Yes { file, path, creator } => (file, path, creator),
        };
        let others: BTreeSet<&String> =
            self.again.serving.values().filter_map(|s| s.group.as_ref()).filter(|to| *to != conversation).collect();
        if !creator && (others.len() >= GIVES_TO || !self.gives_group_files()) {
            return none(1);
        }
        match self.again.server.give_blocks(id, path, file.size, &file.root, *shift, ranges) {
            Some(blocks) => Some(Ok(blocks)),
            None => none(0),
        }
    }

    /// What is given stops when it was taken back, whoever gets it left or is no friend any more, or this device
    /// should not give now.
    pub(super) fn group_serves_tick(&mut self) {
        let given = self.again.serving.iter().filter_map(|((id, copy), s)| Some((*id, copy.clone(), s.group.clone()?)));
        let given: Vec<(u64, String, String)> = given.collect();
        if given.is_empty() {
            return;
        }
        let gives = self.gives_group_files();
        let now = Some((self.store.version(), gives));
        if std::mem::replace(&mut self.group_files.shared.rights, now) == now {
            return;
        }
        for (id, copy, to) in given {
            let reason = match self.store.group_file_asked(&copy, &to) {
                Asked::Yes { creator, .. } if creator || gives => continue,
                Asked::Yes { .. } => 1,
                Asked::Other | Asked::No => 0,
            };
            self.again.serving.remove(&(id, copy.clone()));
            if let Some(bytes) = (AgainMessage::None { id: copy, reason }).encode() {
                self.send_on(id, &Frame::new(FrameType::Again).with(tag::AGAIN, bytes));
            }
        }
    }
}

impl PullArea {
    /// The group's file being pulled now, from others than the person's own devices alone.
    fn group_file(&self) -> Option<&Shared> {
        self.current.as_ref().and_then(|current| current.of_group())
    }
}
