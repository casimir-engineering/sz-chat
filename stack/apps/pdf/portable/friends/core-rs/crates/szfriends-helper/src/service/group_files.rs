//! Photos, files and voice messages in groups (`szfriends_core::store::groups::files`): sent as ordinary offers between
//! the author, the group's creator and each member, and shown with the message they belong to.
use super::facts::ItemRow;
use super::plugins::{chats, media};
use super::{groups, intents::Answer, State};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};
use szfriends_core::{
    intents::{FileRef, Intent, IntentError},
    presentation::{failure, ItemFacts, SnapshotBuilder, TransferState as Shown},
    store::groups::files::{Coming, Held, Media, What, Without, BY_ITSELF},
    transfer::{tree, Geometry},
    store::{new_identifier, sync_files, unix_now, StoreError, TransferState},
};

/// An offer nobody here asked for on this device is taken up to this size: another of the person's devices may have.
const TAKEN: u64 = 100_000_000;
/// The message an offer belongs to may come after it, but not days after.
const EARLY: f64 = 3.0 * 86400.0;
/// How long a file somebody asked for reads as coming.
const PATIENCE: f64 = 3.0 * 86400.0;
/// How long one that comes by itself does.
const SOON: f64 = 600.0;
const AGAIN: Duration = Duration::from_secs(60);
const ALBUM: usize = 10;
const CAPTION: usize = 4096;
const PREFIX: &str = "group:";

#[derive(Default)]
pub(super) struct Area {
    /// The store as it was looked at last.
    seen: Option<u64>,
    /// When what should be here was last asked for.
    asked: Option<Instant>,
    /// Files that may come from several people at once.
    pub(super) shared: super::group_pulls::Area,
}

impl Area {
    /// Looked at again next, though the store did not change.
    pub(super) fn forget_look(&mut self) {
        self.seen = None;
    }
}

impl State {
    /// Whatever the store gained for a group's files goes on from there.
    pub(super) fn group_files_pass(&mut self) {
        let due = self.group_files.asked.is_none_or(|at| at.elapsed() >= AGAIN);
        if self.group_files.seen == Some(self.store.version()) && !due || self.store.in_batch() || self.removed_computer() {
            return;
        }
        let first = self.group_files.asked.is_none();
        self.group_pulls_pass(first);
        for (fid, moving) in self.store.gone_group_files() {
            self.drop_group_file(&fid, moving);
        }
        for transfer_id in self.store.group_files_for_nobody() {
            let _ = self.act(0, Intent::CancelTransfer { transfer_id });
        }
        for one in self.store.coming_group_files() {
            self.group_file_comes(one);
        }
        if let Err(error) = self.store.record_group_files(first) {
            crate::log!("files of groups are not there for the other devices: {error}");
        }
        self.group_files_of_own_devices();
        self.send_group_files_due();
        if due {
            self.group_files.asked = Some(Instant::now());
            for (gid, fid) in self.store.overdue_group_files(unix_now()) {
                if let Ok(targets) = self.store.fetch_group_file(&gid, &fid) {
                    self.group_changed(targets);
                }
            }
        }
        self.group_files.seen = Some(self.store.version());
    }

    fn drop_group_file(&mut self, fid: &str, moving: Vec<String>) {
        for transfer_id in moving {
            let _ = self.act(0, Intent::CancelTransfer { transfer_id });
        }
        if let Some((_, copy)) = self.store.group_file_copy(fid) {
            self.cancel_fetch_from_device(&copy);
            self.group_pull_stops(&copy);
        }
        let folder = self.store.group_file_folder(fid);
        for file in self.store.forget_group_file(fid).unwrap_or_default() {
            let _ = std::fs::remove_file(self.store.state_dir().join(file));
        }
        let _ = std::fs::remove_dir_all(folder);
        self.changed();
    }

    fn group_file_comes(&mut self, one: Coming) {
        let Ok(Some(record)) = self.store.transfer(&one.transfer) else { return };
        let waits = record.state == TransferState::WaitingForYou;
        match one.what {
            What::Early if waits && unix_now() - one.at > EARLY => self.refuse_group_file(one.transfer),
            What::Early => {}
            What::Useless if waits => self.refuse_group_file(one.transfer),
            What::Useless if record.state == TransferState::Receiving => {
                let _ = self.act(0, Intent::CancelTransfer { transfer_id: one.transfer });
            }
            What::Useless => {}
            What::Awaited { wanted, size } => {
                let folder = self.store.group_file_folder(&one.fid);
                self.store.set_publish_folder(&one.transfer, folder);
                if let Some(path) = record.received_path.filter(|path| record.state == TransferState::Received && path.is_file()) {
                    let _ = self.store.group_file_here(&one.fid, &path);
                    self.changed();
                } else if waits
                    && !self.group_pull_covers(&one.fid, &record.conversation_id)
                    && (wanted > 0.0 || wanted == 0.0 && size <= TAKEN)
                    && self.room_for(size).is_ok()
                    && self.accept_offer(&one.transfer, true)
                {
                    self.changed();
                }
            }
        }
    }
    fn refuse_group_file(&mut self, transfer_id: String) {
        let _ = self.act(0, Intent::DeclineOffer { transfer_id });
    }

    /// What another of the person's devices has: shown from here once it came, and asked for when it should.
    fn group_files_of_own_devices(&mut self) {
        for (fid, copy, now) in self.store.group_files_elsewhere() {
            let path = self.store.transfer(&copy).ok().flatten().and_then(|t| t.received_path);
            if let Some(path) = path.filter(|path| path.is_file()) {
                let _ = self.store.group_file_here(&fid, &path);
                self.changed();
                continue;
            }
            let asked = self.devices.engine.is_file_requested(&self.store, &copy);
            if asked || now {
                let folder = self.store.group_file_folder(&fid);
                self.store.set_publish_folder(&copy, folder);
            }
            if now && !asked && !self.group_file_receiving(&fid) {
                let _ = self.fetch_from_device(&copy);
            }
        }
    }
    fn group_file_receiving(&self, fid: &str) -> bool {
        let transfer = self.store.group_file_transfer(fid).and_then(|(id, _)| self.store.transfer(&id).ok()?);
        transfer.is_some_and(|t| t.state == TransferState::Receiving)
    }

    fn send_group_files_due(&mut self) {
        for due in self.store.due_group_files() {
            match self.store.stage_group_file(&due) {
                Ok(Some(transfer)) => {
                    self.make_thumbnail(&transfer);
                    self.after_send(&due.conversation);
                }
                Ok(None) => self.changed(),
                Err(error) => {
                    crate::log!("a group's file waits: {error}");
                    return;
                }
            }
        }
    }

    /// The calls that name a group with files, or one of its files. `None`: they are about something else.
    pub(super) fn group_file_intent(&mut self, client: u64, kind: &str, req: &Value) -> Option<Answer> {
        let name = match kind {
            "send_files" | "send_message" => req["conversation_id"].as_str(),
            "accept_offer" | "cancel_transfer" => req["transfer_id"].as_str(),
            _ => None,
        };
        let name = name?.strip_prefix(PREFIX)?.to_owned();
        if self.removed_computer() || !self.clients.get(&client).is_some_and(|c| c.is_chat_app()) {
            return Some(Err(IntentError::new("not_allowed")));
        }
        Some(match kind {
            "accept_offer" => self.get_group_file(&name),
            "cancel_transfer" => self.stop_group_file(&name),
            _ => self.send_to_group(name, kind == "send_files", req),
        })
    }

    fn get_group_file(&mut self, fid: &str) -> Answer {
        let (gid, copy) = self.store.group_file_copy(fid).ok_or_else(|| IntentError::new("not_found"))?;
        self.store.want_group_file(fid, true).map_err(groups::error)?;
        let folder = self.store.group_file_folder(fid);
        self.store.set_publish_folder(&copy, folder);
        let coming = self.store.group_file_transfer(fid).and_then(|(id, _)| self.store.transfer(&id).ok()?);
        let comes = coming.is_some_and(|t| matches!(t.state, TransferState::WaitingForYou | TransferState::Receiving));
        let own = !comes && self.fetch_from_device(&copy).is_ok();
        if !comes && self.group_pull_takes(fid) {
            self.changed();
            return Ok(json!({}));
        }
        let near = |s: &super::sessions::Session| {
            s.meta.live && !s.channel.is_closed() && s.channel.remote_identity().is_some_and(|key| self.is_own_device(key))
        };
        if !comes && !(own && self.sessions.map.values().any(near)) {
            match self.store.fetch_group_file(&gid, fid) {
                Ok(targets) => self.group_changed(targets),
                Err(_) if own => {}
                Err(_) => {
                    let _ = self.store.want_group_file(fid, false);
                    self.changed();
                    return Err(IntentError::new("unavailable"));
                }
            }
        }
        self.changed();
        Ok(json!({}))
    }

    fn stop_group_file(&mut self, fid: &str) -> Answer {
        let (_, copy) = self.store.group_file_copy(fid).ok_or_else(|| IntentError::new("not_found"))?;
        self.store.want_group_file(fid, false).map_err(groups::error)?;
        self.cancel_fetch_from_device(&copy);
        self.group_pull_stops(&copy);
        if let Some((transfer_id, _)) = self.store.group_file_transfer(fid).filter(|_| self.group_file_receiving(fid)) {
            let _ = self.act(0, Intent::CancelTransfer { transfer_id });
        }
        self.changed();
        Ok(json!({}))
    }

    fn send_to_group(&mut self, gid: String, files_only: bool, req: &Value) -> Answer {
        let press = req["client_token"].as_str().filter(|t| (16..=64).contains(&t.encode_utf16().count()));
        let press = press.ok_or_else(|| IntentError::field("invalid_field", "client_token"))?.to_owned();
        let key = if files_only { "files" } else { "attachments" };
        let files = match req.get(key) {
            None | Some(Value::Null) if !files_only => vec![],
            files => szfriends_core::intents::content_files(files, key, 100)?,
        };
        let text = if files_only { "" } else { req["text"].as_str().unwrap_or("").trim() };
        let text = self.with_group_quote(&gid, text, req["quote_item_id"].as_str());
        if files.is_empty() {
            if files_only || !szfriends_core::store::groups::valid_text(&text) {
                return Err(IntentError::field("invalid_field", if files_only { "files" } else { "text" }));
            }
            let mut sent = self.send_group_message(gid, text, press, &req["mentions"])?;
            sent["transfer_ids"] = json!([]);
            return Ok(sent);
        }
        if text.len() > CAPTION {
            return Err(IntentError::field("invalid_field", "text"));
        }
        if !self.store.group_takes_files(&gid) {
            return Err(IntentError::new(szfriends_core::store::groups::NEEDS_UPDATE));
        }
        let seen = files.iter().filter(|file| matches!(kind_of(file), "photo" | "video")).count();
        let (mut messages, mut sent, mut place) = (vec![], vec![], 0);
        let mut album = new_identifier();
        for (index, file) in files.iter().enumerate() {
            let token = match index {
                0 => press.clone(),
                _ => hex::encode(&Sha256::digest(format!("{press}\0{index}").as_bytes())[..16]),
            };
            let of = (seen > 1 && matches!(kind_of(file), "photo" | "video")).then(|| {
                if place > 0 && place % ALBUM == 0 {
                    album = new_identifier();
                }
                place += 1;
                (album.clone(), ((place - 1) % ALBUM) as u8)
            });
            if let Some((mid, fid)) = self.store.group_post_sent(&gid, &token) {
                messages.push(mid);
                sent.extend(fid.map(|fid| format!("{PREFIX}{fid}")));
                continue;
            }
            let caption = (index == 0 && !text.is_empty()).then(|| text.clone());
            let (mid, fid) = self.send_group_file(&gid, file, caption, of, &token, &req["mentions"])?;
            messages.push(mid);
            sent.push(format!("{PREFIX}{fid}"));
        }
        self.changed();
        if files_only {
            return Ok(json!({"transfer_ids": sent}));
        }
        Ok(json!({"message_id": messages.first(), "transfer_ids": sent}))
    }

    fn send_group_file(
        &mut self,
        gid: &str,
        file: &FileRef,
        caption: Option<String>,
        album: Option<(String, u8)>,
        token: &str,
        mentions: &Value,
    ) -> Result<(String, String), IntentError> {
        let path = Path::new(&file.path);
        let name = name_of(file).ok_or_else(|| IntentError::field("not_found", "path"))?;
        let fid = new_identifier();
        let (copy, size, digest) = self.store.copy_for_group(path, &name, &fid).map_err(|error| match error {
            StoreError::FileMissing => IntentError::field("not_found", "path"),
            _ => IntentError::new("not_a_file"),
        })?;
        let kind = kind_of(file);
        let root = std::fs::File::open(&copy).ok().zip(Geometry::for_size(size));
        let root = root.and_then(|(file, geometry)| tree::hash_file(&file, &geometry, false).ok()).map(|hash| hash.root);
        let (width, height) = copy.to_str().filter(|_| kind == "photo").and_then(media::sides).unwrap_or((0, 0));
        let media = Media {
            id: fid.clone(),
            kind: kind.to_owned(),
            name: szfriends_core::store::sanitized_file_name(&name),
            size,
            digest,
            root,
            caption,
            duration_ms: None,
            album,
            width,
            height,
        };
        let sent = self.store.send_group_file(&self.identity, gid, &media, &copy, token, mentions);
        match sent {
            Ok((mid, targets)) => {
                self.group_changed(targets);
                Ok((mid, fid))
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(self.store.group_file_folder(&fid));
                Err(groups::error(error))
            }
        }
    }

    /// What the message answers is written in front of it, as the apps do themselves.
    fn with_group_quote(&self, gid: &str, text: &str, item: Option<&str>) -> String {
        let quoted = item.filter(|_| chats::split_quote(text).is_none());
        match quoted.and_then(|item| self.store.group_words(gid, item).ok()?) {
            Some((said, _)) => {
                let said = chats::split_quote(&said).map_or(said.as_str(), |(_, body)| body);
                format!("> {}\n\n{text}", chats::quoted(said)).trim_end().to_owned()
            }
            None => text.to_owned(),
        }
    }

    /// Files in a group as it is shown, after the ordinary parts are.
    pub(super) fn describe_group_files(&self, builder: &SnapshotBuilder, group: &mut Value) {
        let Some(gid) = group["group_id"].as_str().map(str::to_owned) else { return };
        let sends = group["can_send"] == true && builder.audience().has(chats::CAPABILITY);
        if sends {
            if self.store.group_takes_files(&gid) {
                let mut features = group["features"].as_array().cloned().unwrap_or_default();
                features.extend(["photo", "file", "voice"].map(|f| json!(f)));
                group["features"] = Value::Array(features);
            }
            if let Some(note) = files_note(builder, self.store.group_without_files(&gid)) {
                group["files_note"] = json!(note);
            }
        }
        let over = group["state"] == "unavailable";
        for message in group["messages"].as_array_mut().into_iter().flatten() {
            let seq = message["history_id"].as_str().and_then(|id| id.strip_prefix('h')?.parse().ok());
            let Some((seq, held)) = seq.and_then(|seq| Some((seq, self.store.group_file_of(&gid, seq)?))) else { continue };
            let sender = message["sender"].as_str().unwrap_or("").to_owned();
            let facts = self.group_file_facts(&held, message, over);
            let media = &held.media;
            let mut more = json!({
                "transfer_id": format!("{PREFIX}{}", media.id),
                "media": media.kind,
                "duration_ms": media.duration_ms,
                "caption": media.caption,
                "album": media.album.as_ref().map(|(id, index)| json!({"id": id, "index": index, "count": held.album})),
            });
            if let Some((quote, body)) = media.caption.as_deref().and_then(chats::split_quote) {
                let start: String = quote.chars().take(60).collect();
                let fits = |said: &str| {
                    chats::quoted(chats::split_quote(said).map_or(said, |(_, body)| body)).starts_with(&start)
                };
                let found = self.store.group_quoted(&gid, seq, fits);
                let (item, who) = found.map_or((None, None), |(item, who)| (Some(item), Some(who)));
                let who = who.and_then(|key| self.store.group_author(&gid, &key).ok()).unwrap_or_default();
                more["quote"] = json!({"text": quote, "sender": who, "item_id": item});
                more["caption"] = if body.is_empty() { Value::Null } else { json!(body) };
            }
            builder.group_file(message, &facts, &sender, more);
        }
    }

    /// `over`: the person is not in the group any more, so nobody else sends them its files.
    fn group_file_facts(&self, held: &Held, message: &Value, over: bool) -> ItemFacts {
        let media = &held.media;
        let outgoing = message["outgoing"] == true;
        let transfer = self.store.group_file_transfer(&media.id);
        let record = transfer.as_ref().and_then(|(id, _)| self.store.transfer(id).ok()?);
        let mut facts = match &transfer {
            Some((id, conversation)) => self.item_facts(ItemRow {
                item_id: media.id.clone(),
                conversation_id: conversation.clone(),
                kind: 1,
                direction: 0,
                body: None,
                transfer_id: Some(id.clone()),
                sent_at: 0.0,
                via_assistant: false,
                event_kind: None,
                event_args: None,
                cancelled: false,
            }),
            None => ItemFacts::default(),
        };
        let since = |at: f64| unix_now() - at;
        let coming = record.as_ref().map(|r| r.state);
        let copy = self.store.group_file_copy(&media.id).map(|(_, copy)| copy);
        let own = copy.as_ref().is_some_and(|copy| self.devices.engine.is_file_requested(&self.store, copy));
        let elsewhere = || {
            let file = sync_files::sync_file(self.store.connection(), copy.as_ref()?).ok()??;
            Some(file.holders.iter().any(|device| self.is_own_device(device)))
        };
        let by_itself = held.wanted == 0.0 && media.size <= BY_ITSELF && media.by_itself();
        let state = match (&held.path, coming) {
            (Some(_), _) if outgoing => Shown::Delivered,
            (Some(_), _) => Shown::Received,
            (None, Some(TransferState::Receiving)) => Shown::Receiving,
            _ if over && !own && elsewhere() != Some(true) => Shown::Failed,
            (None, Some(TransferState::WaitingForYou)) if held.wanted <= 0.0 && !by_itself => Shown::WaitingForYou,
            _ if own || held.wanted > 0.0 && since(held.wanted) < PATIENCE => Shown::Receiving,
            _ if by_itself && since(held.came) < SOON => Shown::Receiving,
            _ => Shown::WaitingForYou,
        };
        if state != Shown::Receiving || coming != Some(TransferState::Receiving) {
            facts = ItemFacts {
                waiting: state == Shown::Receiving,
                thumbnail_path: facts.thumbnail_path,
                thumbnail_width: facts.thumbnail_width,
                thumbnail_height: facts.thumbnail_height,
                thumbnail_from_sender: facts.thumbnail_from_sender,
                ..ItemFacts::default()
            };
            // It comes in parts from several people.
            let pulled = copy.as_ref().filter(|_| state == Shown::Receiving).and_then(|copy| self.pull_progress(copy));
            if let Some((here, rate)) = pulled {
                (facts.bytes_done, facts.bytes_per_second, facts.waiting) = (here, rate, false);
            } else if state == Shown::Receiving {
                let stood = copy.as_ref().and_then(|copy| self.group_files.stood_at(copy));
                facts.bytes_done = stood.unwrap_or(0).min(media.size);
            }
        }
        facts.kind = szfriends_core::presentation::ItemKind::Transfer;
        facts.item_id = message["message_id"].as_str().unwrap_or("").to_owned();
        facts.outgoing = outgoing;
        facts.sent_at = message["sent_at"].as_f64().unwrap_or(0.0);
        facts.transfer_state = Some(state);
        facts.failure_reason = (state == Shown::Failed).then(|| failure::GONE.to_owned());
        facts.mailbox_label = None;
        facts.mailbox_commit_possible = false;
        facts.accepted_automatically = false;
        facts.saved_in = None;
        facts.sent_from = None;
        facts.file_missing = false;
        facts.file_name = Some(media.name.clone());
        facts.file_extension = Path::new(&media.name).extension().and_then(|e| e.to_str()).map(str::to_lowercase);
        #[cfg(target_os = "macos")]
        {
            facts.file_type_identifier = szfriends_helper_sys::macos::media::type_identifier(&media.name);
        }
        facts.file_size = media.size;
        facts.local_path = held.path.as_ref().map(|path| path.to_string_lossy().into_owned());
        let photo = media.kind == "photo";
        if facts.thumbnail_path.is_none() && (photo || media.kind == "video") {
            // Without a picture here yet, its size alone keeps the place for it.
            facts.thumbnail_path = Some(facts.local_path.clone().filter(|_| photo).unwrap_or_default());
            facts.thumbnail_from_sender = facts.local_path.is_none();
            let sides = if media.width > 0 { (media.width, media.height) } else { (320, 320) };
            (facts.thumbnail_width, facts.thumbnail_height) = sides;
        }
        facts
    }
}

fn name_of(file: &FileRef) -> Option<String> {
    let name = file.display_name.clone().filter(|name| !name.is_empty());
    name.or_else(|| Some(Path::new(&file.path).file_name()?.to_string_lossy().into_owned()))
}
fn kind_of(file: &FileRef) -> &'static str {
    chats::kind_of(&name_of(file).unwrap_or_default()).0
}

/// Shown where one picks a file: who gets a line in its place, or who has to update before anybody can send one.
fn files_note(builder: &SnapshotBuilder, without: Without) -> Option<String> {
    let app = &builder.audience().app_name;
    Some(match without {
        Without::Nobody => return None,
        Without::Own => format!("To send photos and files here, update {app} on your other devices."),
        Without::Creator(name) => {
            format!("You can send photos and files here once {name}, who made this group, has updated {app} on all devices.")
        }
        Without::Members(names) => match names.as_slice() {
            [one] => format!("{one} needs to update {app} on all devices to see photos and files."),
            [one, two] => format!("{one} and {two} need to update {app} on all devices to see photos and files."),
            all => format!("{} people here need to update {app} on all devices to see photos and files.", all.len()),
        },
    })
}
