//! Resume exactly the same encrypted bytes after a process restart. The only
//! persistent extra copy at the sender is ciphertext, removed after upload.
use super::*;
use crate::service::small_files;
use szfriends_core::store::{apart, calls, changes, linked, OutboxState};
use szfriends_identity::Identity;

/// Beside a sealed item on disk: its frame carries our connection key's signature.
const SIGNED: &str = "signed";

pub(super) struct Upload {
    root: Key,
    /// Whose mailbox takes it (address.rs); `root` for nearly everyone.
    to: Key,
    pub(super) entry: OutboxEntry,
    pub(super) path: PathBuf,
    pub(super) begin: Value,
}

impl Upload {
    pub(super) fn save(&mut self, begin: &Value) -> Option<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(self.path.parent()?).ok()?;
        serde_json::to_writer(&mut tmp, begin).ok()?;
        tmp.as_file().sync_all().ok()?;
        tmp.persist(self.path.with_extension("json")).ok()?;
        self.begin = begin.clone();
        Some(())
    }

    pub(super) fn active(&self, state: &State) -> Option<()> {
        let current = state.store.outbox_entry(&self.entry.entry_id).ok()??;
        // Their device confirmed the offer of a small file, and not the file.
        let small = small_files::waits(state.store.connection(), &current);
        if matches!(current.state, OutboxState::Delivered | OutboxState::Failed) && !small {
            return None;
        }
        let p = state.store.person_with_conversation(&current.conversation_id).ok()??;
        if !trusted(&p) || p.identity_key != Some(self.root) || address::of(&state.store, &p) != Some(self.to) {
            return None;
        }
        // Re-check local revocations after background encryption and on resume.
        if !self.begin.is_null() && self.path.exists() {
            let expected = roster(&state.store, &self.root)?;
            let targets: HashSet<Key> = self.begin["devices"].as_array()?.iter().map(key).collect::<Option<_>>()?;
            let partial = self.begin["partial"] == true;
            if expected != targets && !(partial && !targets.is_empty() && targets.is_subset(&expected)) {
                return None;
            }
        }
        // Sealed once for all their devices: each of them has to know what it is.
        if current.kind == OutboxKind::Change && !change_goes(&state.store, &current, &self.root) {
            return None;
        }
        if !somebody_may(&state.store, &current, &self.root) {
            return None;
        }
        if current.kind == OutboxKind::Group {
            if !takes_group_event(&state.store, &current, &self.root) {
                return None;
            }
            state.store.group_frame(&current).ok()?;
        }
        if current.kind == OutboxKind::Offer {
            let record = state.store.transfer(current.item_id.as_deref()?).ok()??;
            if !small && !matches!(record.state, TransferState::Queued | TransferState::Offered) {
                return None;
            }
        }
        Some(())
    }

    pub(super) fn clear(&self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.path.with_extension("json"));
    }
}

/// A change is sealed once for all their devices, and each has to know it. A missed call is only for those that do.
pub(super) fn change_goes(store: &szfriends_core::store::Store, entry: &OutboxEntry, root: &Key) -> bool {
    let conn = store.connection();
    match calls::Unanswered::queued(entry) {
        Some(_) => changes::taken_by_one(conn, root),
        None => changes::taken_by(conn, root),
    }
}

/// An app's message that comes with a condition goes to those of the person's devices that keep it, if there is one.
fn somebody_may(store: &szfriends_core::store::Store, entry: &OutboxEntry, root: &Key) -> bool {
    let conn = store.connection();
    let Some(rule) = apart::of_entry(conn, entry) else { return true };
    roster(store, root).is_some_and(|all| all.iter().any(|d| apart::friend_may(conn, &entry.conversation_id, rule, d)))
}

/// A member's device that would not know a change never gets one.
pub(super) fn takes_group_event(store: &szfriends_core::store::Store, entry: &OutboxEntry, root: &Key) -> bool {
    !szfriends_core::store::groups::changes::is_change(entry.payload.as_deref())
        || store.takes_group_changes(root)
}

impl Mailbox {
    /// The host has it, or it is a change that no mailbox takes to them: looking for them on its account is no use.
    pub(in crate::service) fn left(&self, store: &szfriends_core::store::Store, entry: &OutboxEntry, root: Option<&Key>) -> bool {
        entry.item_id.as_ref().is_some_and(|id| self.stored.contains(id))
            || self.rechecks.contains_key(&entry.entry_id)
            || (entry.kind == OutboxKind::Change && !root.is_some_and(|root| change_goes(store, entry, root)))
            || root.is_some_and(|root| !somebody_may(store, entry, root))
    }

    pub(super) fn start_upload(&mut self, state: &State, root: Key, entry: OutboxEntry) -> Option<Value> {
        if state.goes_directly(&entry) {
            // Not given to the host: the next look at it need not wait.
            self.tries.remove(&entry.entry_id);
            return None;
        }
        let token = hex::encode(hex::decode(&entry.entry_id).ok()?);
        let path = self.dir.join(format!("out-{token}.bin"));
        let person = state.store.person_with_conversation(&entry.conversation_id).ok()??;
        let to = address::of(&state.store, &person)?;
        let mut upload = Upload { root, to, entry, path, begin: Value::Null };
        upload.active(state)?;
        let req = if let Ok(bytes) = fs::read(upload.path.with_extension("json")) {
            let begin: Value = serde_json::from_slice(&bytes).ok()?;
            let recipient = key(&begin["recipient"])?;
            if begin["type"] != "mailbox_begin" {
                return None;
            }
            // Begun for an address that is no longer theirs: `active` says so, and it is sealed again.
            upload.to = recipient;
            upload.begin = begin.clone();
            // Sealed by a version that did not sign it, and not with the host yet: sealed again.
            let unsigned = begin[SIGNED] != true && upload.path.exists();
            if unsigned || upload.active(state).is_none() {
                upload.clear();
                return Some(json!({"type":"mailbox_cancel","id":begin["id"],"recipient":begin["recipient"]}));
            }
            begin
        } else {
            // `partial`: a device that never gave a key does not keep the others from getting it (it syncs later).
            json!({"type":"mailbox_keys","recipient":hex::encode(to),"partial":true})
        };
        self.outgoing = Some(upload);
        Some(req)
    }

    pub(super) fn prepare(&mut self, state: &mut State, reply: &Value) -> Option<()> {
        let up = self.outgoing.as_ref()?;
        up.active(state)?;
        let (root, to) = (up.root, up.to);
        let mut expected = roster(&state.store, &root)?;
        let expected_all = expected.len();
        // Only a newer host lets some of the devices be left out: those without a key, or that we do not know yet.
        let some = reply["partial"] == true;
        let person = state.store.person_with_identity_key(&root).ok()??;
        let mut keys = Vec::new();
        for pair in reply["keys"].as_array()? {
            let device = key(&pair["device"])?;
            let cert = STANDARD.decode(pair["key"].as_str()?).ok()?;
            if expected.contains(&device) && keys::is_theirs(&mut state.store, &person, &device, &cert) {
                expected.remove(&device);
                keys.push((device, cert));
            } else if !some {
                return None;
            }
        }
        if !some && !expected.is_empty() || keys.is_empty() {
            return None;
        }
        let entry = &up.entry;
        if calls::Unanswered::queued(entry).is_some() {
            // Its devices from before would keep it as nothing they know. `partial` says that some are left out.
            keys.retain(|(device, _)| linked::takes_changes(state.store.connection(), device));
            if keys.is_empty() || !some && keys.len() < expected_all {
                return None;
            }
        }
        if let Some(rule) = apart::of_entry(state.store.connection(), entry) {
            keys.retain(|(device, _)| apart::friend_may(state.store.connection(), &entry.conversation_id, rule, device));
            if keys.is_empty() || !some && keys.len() < expected_all {
                return None;
            }
        }
        // Session zero is a real live session. The sealed route has no live handshake,
        // so it builds its group frame without consulting an unrelated session's capabilities.
        let frame = if entry.kind == OutboxKind::Group {
            state.store.group_frame(entry).ok()?
        } else if small_files::waits(state.store.connection(), entry) {
            let record = state.store.transfer(entry.item_id.as_deref()?).ok()??;
            state.offer_of(&record)?.1
        } else {
            state.frame_for_entry(0, entry, &person)?.1
        };
        let file = if entry.kind == OutboxKind::Offer {
            let record = state.store.transfer(entry.item_id.as_deref()?).ok()??;
            if record.size > MAX_ITEM || state.shares.sent_field(&record.transfer_id).is_some() {
                return None;
            }
            let file = File::open(record.staged_path?).ok()?;
            if file.metadata().ok()?.len() != record.size {
                return None;
            }
            Some((file, record.size))
        } else {
            None
        };
        let frame = keys::sign(&state.identity, &to, frame)?;
        let sender = Identity::from_secret_item(&state.identity.secret_item()).ok()?;
        // A previous connection's worker can outlive its mailbox generation. Isolate its output until
        // the service thread receives that worker's result and rechecks the current outbox entry.
        let temp = tempfile::tempdir_in(&self.dir).ok()?;
        let path = temp.path().join("sealed");
        let source = content::Source { frame, file };
        let (done, sealed) = std::sync::mpsc::channel();
        let input = state.input.clone();
        std::thread::Builder::new()
            .name("friends-seal".into())
            .spawn(move || {
                let result = source.seal(&sender, &to, keys, &path).map(|mut begin| {
                    if some {
                        begin["partial"] = true.into();
                    }
                    begin[SIGNED] = true.into();
                    (begin, temp)
                });
                if done.send(result).is_ok() {
                    // One tick of latency per recipient would dominate large fan-outs.
                    let _ = input.send(crate::service::Input::Deferred(Box::new(|s| s.mailbox_step(None))));
                }
            })
            .ok()?;
        self.preparing = Some(sealed);
        Some(())
    }

    pub(super) fn failed_upload(&mut self, state: &mut State, error: &str) {
        let Some(up) = self.outgoing.as_ref() else {
            return;
        };
        if let Some(id) = &up.entry.item_id {
            if matches!(error, "quota" | "capacity") && self.full.insert(id.clone()) {
                state.changed();
            }
        }
        match error {
            "declined" => {
                // The offer itself was confirmed before: they declined the file, or deleted it.
                let offered = state.store.outbox_entry(&up.entry.entry_id).ok().flatten();
                if let Some(e) = offered.filter(|e| e.kind == OutboxKind::Offer && e.state == OutboxState::Delivered) {
                    let file = e.item_id.as_deref().unwrap_or_default();
                    if state.store.peer_answered_transfer(file, false, 0, &e.conversation_id).is_err() {
                        // They had accepted it and stopped it since.
                        state.cancelled(&e.conversation_id, file, Some(crate::service::transfers::CANCELLED));
                    }
                } else if !state.group_refused(&up.entry.entry_id) {
                    let _ = state.store.apply_outbox_event(&up.entry.entry_id, OutboxEvent::Refused);
                }
                up.clear();
                state.changed();
            }
            "devices" | "revoked" | "not_found" => up.clear(),
            _ => {} // No capacity or no grant: the direct outbox still retries.
        }
    }

    pub(super) fn progress(&mut self, state: &mut State, reply: &Value) -> Option<()> {
        let up = self.outgoing.as_ref()?;
        let entry = &up.entry;
        let begin = &up.begin;
        let size = begin["size"].as_u64()?;
        let offset = reply["offset"].as_u64()?;
        if reply["complete"] == true {
            if offset != size {
                return None;
            }
            let _ = fs::remove_file(&up.path);
            if let Some(id) = &entry.item_id {
                self.full.remove(id);
                if self.stored.insert(id.clone()) {
                    state.changed();
                }
            }
            let wait = self.rechecks.get(&entry.entry_id).map_or(POLL, |(_, wait)| (wait * 2.0).min(RECHECK_MAX));
            self.rechecks.insert(entry.entry_id.clone(), (unix_now() + wait - 1.0, wait));
            if reply["delivered"] == true && reply["recipient"] == begin["recipient"] && reply["id"] == begin["id"] {
                state
                    .store
                    .apply_outbox_event_from(&entry.entry_id, OutboxEvent::Acknowledged, &entry.conversation_id)
                    .ok()?;
                if entry.kind == OutboxKind::Offer {
                    state.file_is_there(entry.item_id.as_deref()?, &entry.conversation_id).then_some(())?;
                }
                self.rechecks.remove(&entry.entry_id);
                if let Some(id) = &entry.item_id {
                    self.stored.remove(id);
                    state.record_sent_path(entry, self.route());
                }
                up.clear();
                state.changed();
            }
            return Some(());
        }
        if !self.window.pending.is_empty() {
            return Some(());
        }
        if offset >= size || offset % CHUNK as u64 != 0 {
            return None;
        }
        if self.message_waits() {
            let up = self.outgoing.take()?;
            self.queue.push_back(Job::Send(up.root, up.entry));
            return Some(());
        }
        let Some(()) = up.active(state) else {
            let cancel = json!({"type":"mailbox_cancel","recipient":begin["recipient"],"id":begin["id"]});
            up.clear();
            self.front(cancel);
            return None;
        };
        let Ok(mut file) = File::open(&up.path) else {
            // A pending receipt aged out. Release a new reservation before resealing.
            let cancel = json!({"type":"mailbox_cancel","recipient":begin["recipient"],"id":begin["id"]});
            up.clear();
            self.front(cancel);
            return None;
        };
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = vec![0; (size - offset).min(CHUNK as u64) as usize];
        file.read_exact(&mut bytes).ok()?;
        let mut put = json!({"type":"mailbox_put","recipient":begin["recipient"],"id":begin["id"],"offset":offset,"data":STANDARD.encode(bytes)});
        // An older host leaves the mark alone.
        if let Some(mark) = state.news_mark(entry, &up.to, &begin["id"]) {
            put["alert"] = mark.into();
        }
        self.front(put);
        Some(())
    }
}
