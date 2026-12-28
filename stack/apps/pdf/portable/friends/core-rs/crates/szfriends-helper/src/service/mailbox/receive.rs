//! An inbox is a source of authenticated Friends frames, never a second conversation database.
//! Keep only ciphertext while disconnected or waiting for the person to accept a file.
use super::*;
use crate::service::captions;
use std::fs::OpenOptions;
use szfriends_core::store::{Direction, Item, ItemKind};
use szfriends_core::wire::{tag, Frame, FrameType};

struct Delivery {
    sender: Key,
    device: Key,
    id: Key,
    size: u64,
}

/// How often a group's message is looked at that needs something from another of the person's devices first.
const LATER_MOST: usize = 72;

impl Delivery {
    fn parse(item: &Value) -> Option<Self> {
        let size = item["size"].as_u64()?;
        if !(1..=MAX_ITEM).contains(&size) {
            return None;
        }
        Some(Self { sender: key(&item["sender"])?, device: key(&item["device"])?, id: key(&item["id"])?, size })
    }

    fn allowed(&self, store: &Store) -> Option<Person> {
        if !roster(store, &self.sender)?.contains(&self.device) {
            return None;
        }
        store.person_with_identity_key(&self.sender).ok()?
    }

    fn path(&self, dir: &Path) -> PathBuf {
        // Never interpret a path or name supplied by the relay. Two senders can independently choose the same id.
        dir.join(format!("in-{}-{}.part", hex::encode(self.sender), hex::encode(self.id)))
    }

    fn get(&self, offset: u64) -> Value {
        json!({"type":"mailbox_get","sender":hex::encode(self.sender),"id":hex::encode(self.id),"offset":offset})
    }

    fn receipt(&self, saved: bool) -> Value {
        let kind = if saved { "mailbox_ack" } else { "mailbox_decline" };
        json!({"type":kind,"sender":hex::encode(self.sender),"id":hex::encode(self.id)})
    }
}

impl Mailbox {
    pub(super) fn download(&mut self, state: &mut State, item: Value) -> Option<Value> {
        let delivery = Delivery::parse(&item)?;
        let id = hex::encode(delivery.id);
        let path = delivery.path(&self.dir);
        let Some(person) = delivery.allowed(&state.store) else {
            // Someone this person removed or blocked: their item would hold this mailbox's space forever.
            let sender = state.store.person_with_identity_key(&delivery.sender).ok()??;
            if !matches!(sender.relation, Relation::Removed | Relation::Blocked) {
                return None;
            }
            let _ = fs::remove_file(&path);
            return Some(delivery.receipt(false));
        };
        if self.paused.get(&id).is_some_and(|(until, _)| *until > unix_now()) {
            return None;
        }
        // Opening and saving a big file takes this thread for seconds. A call in progress would not survive that.
        if delivery.size > LARGE && state.calls.using_media() {
            return None;
        }
        let offset = match fs::symlink_metadata(&path) {
            Ok(m) if !m.is_file() => return None,
            Ok(m) if m.len() == delivery.size => {
                if state.store.in_batch() {
                    return None;
                }
                if let Some(transfer) = self.waiting.get(&id) {
                    if (!person.auto_accept || state.store.is_group_transfer(transfer))
                        && state.store.transfer(transfer).ok()?.is_some_and(|r| {
                            r.conversation_id == person.conversation_id && r.state == TransferState::WaitingForYou
                        })
                    {
                        return None;
                    }
                }
                let me = state.identity.public_key();
                if devices::is_revoked_device(state.store.connection(), &me).ok()? {
                    return None;
                }
                let root = devices::root_for_device(state.store.connection(), &me).ok()?.unwrap_or(me);
                let file = File::open(&path).ok()?;
                let opened = content::Content::open_checked(
                    &state.identity,
                    &root,
                    &delivery.device,
                    &delivery.id,
                    file,
                    &self.dir,
                );
                let mut content = match opened {
                    Ok(content) => content,
                    Err(why) => {
                        // Never acknowledged. Out of room keeps the download for later. A torn one is fetched again
                        // once; what still fails (a signature, a newer suite) waits longer each time.
                        let failures = self.paused.get(&id).map_or(0, |(_, n)| *n);
                        let wait = if why == content::Unopened::Storage {
                            300.0
                        } else {
                            let _ = fs::remove_file(path);
                            [0.0, 3600.0, 21600.0, 86400.0][failures.min(3)]
                        };
                        let failures = failures + usize::from(why == content::Unopened::Invalid);
                        self.paused.insert(id, (unix_now() + wait, failures));
                        return None;
                    }
                };
                let wire = hex::encode(content.frame.get(tag::ID)?);
                let from =
                    keys::sender(&mut state.store, &person, &delivery.device, &root, &content.raw, &mut content.frame);
                match from {
                    keys::Sender::Known => {}
                    keys::Sender::Changed(key) => {
                        // Another of their computers has its key in their list: the item waits, and nobody is warned.
                        if person.identity_key == Some(delivery.device) {
                            state.online_key_changed(&delivery.device, &key);
                        }
                        self.wait(id);
                        return None;
                    }
                    keys::Sender::Held { warn } => {
                        if already_here(&state.store, &person, &content.frame, &wire) {
                            if content.frame.frame_type == FrameType::Message {
                                self.paused.remove(&id);
                                let _ = fs::remove_file(path);
                                return Some(delivery.receipt(true));
                            }
                        } else {
                            // A second look: a live session may bring the same message meanwhile.
                            let looks = self.wait(id.clone());
                            // Nobody signs it any more: it does not fill the mailbox for ever.
                            if looks > LATER_MOST {
                                self.paused.remove(&id);
                                let _ = fs::remove_file(path);
                                return Some(delivery.receipt(false));
                            }
                            let first = person.identity_key == Some(delivery.device);
                            let live = state.sessions.live_for(&person.conversation_id).is_some();
                            if warn && first && looks > 1 && !live {
                                state.hold_unsigned(&person);
                            }
                            return None;
                        }
                    }
                }
                let saved = match content.frame.frame_type {
                    FrameType::Message if content.frame.get(tag::GROUP).is_some() => {
                        if !content.eof() {
                            return None;
                        }
                        let before=state.history_cursor();
                        match state.store.receive_group_with_targets(
                            &person.conversation_id,
                            &delivery.device,
                            &content.frame,
                        ) {
                            Ok(targets) => {
                                // State temporarily lends us its mailbox while processing a reply.
                                if !targets.is_empty() {
                                    self.prompt(2.1);
                                }
                                state.record_group_path(before, Some(self.route()), &delivery.device);
                                state.group_changed(targets.clone());
                                state.withdraw_group_notice(&content.frame);
                                state.group_event_taken(&content.frame, &targets);
                                state.notify_new_group_post(before);
                                true
                            }
                            // On its way from another of the person's devices.
                            Err(szfriends_core::store::StoreError::Invalid(szfriends_core::store::groups::LATER)) => {
                                let times = self.paused.get(&id).map_or(0, |(_, n)| *n);
                                // Three days are enough for it: what nobody here knows does not stay for ever.
                                if times < LATER_MOST {
                                    let wait = [20.0, 120.0, 900.0, 3600.0][times.min(3)];
                                    self.paused.insert(id, (unix_now() + wait, times + 1));
                                    return None;
                                }
                                false
                            }
                            Err(szfriends_core::store::StoreError::Invalid(_)) => false,
                            Err(_) => return None,
                        }
                    }
                    FrameType::Message if content.frame.get(tag::CHANGE).is_some() => {
                        if !content.eof() || !state.receive_change(&person.conversation_id, &content.frame) {
                            return None;
                        }
                        true
                    }
                    FrameType::Message => {
                        if !content.eof() {
                            return None;
                        }
                        if message(&mut state.store, &person, &content.frame, wire.clone())? {
                            state.record_path(&person.conversation_id,&wire,self.route());
                            state.changed();
                        }
                        state.heard_read(&person.conversation_id, &content.frame);
                        true
                    }
                    // The person deleted the chat with it.
                    FrameType::Offer if deleted(&state.store, &person, &wire) => false,
                    FrameType::Offer => {
                        let transfer = offer(state, &person, &content.frame, &wire, &delivery.device)?;
                        state.record_path(&person.conversation_id,&wire,self.route());
                        if transfer.state == TransferState::WaitingForYou {
                            self.waiting.insert(id, wire);
                            state.tell_first();
                            return None;
                        }
                        finish(state, &mut content, transfer)?
                    }
                    _ => return None,
                };
                self.waiting.remove(&id);
                self.paused.remove(&id);
                let _ = fs::remove_file(path);
                // As over a line: the host sends no push any more once it has this.
                state.tell_first();
                if !state.told() {
                    return None;
                }
                return Some(delivery.receipt(saved));
            }
            // Only whole chunks can be resumed. A partial final write is discarded and overwritten.
            Ok(m) if m.len() < delivery.size => m.len() / CHUNK as u64 * CHUNK as u64,
            Ok(_) => {
                fs::remove_file(&path).ok()?;
                0
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(_) => return None,
        };
        self.incoming = Some(item);
        Some(delivery.get(offset))
    }

    /// Another look later, each time after longer; the number of looks so far.
    fn wait(&mut self, id: String) -> usize {
        let looks = self.paused.get(&id).map_or(0, |(_, n)| *n);
        self.paused.insert(id, (unix_now() + [45.0, 300.0, 3600.0][looks.min(2)], looks + 1));
        looks + 1
    }

    pub(super) fn chunk(&mut self, state: &mut State, r: &Value, req: &Value) -> Option<()> {
        let item = self.incoming.take()?;
        // Interrupt the download promptly if the sender is blocked or the signing device was revoked.
        let delivery = Delivery::parse(&item)?;
        let person = state.store.person_with_identity_key(&delivery.sender).ok()??;
        if !trusted(&person) || devices::is_revoked_device(state.store.connection(), &delivery.device).ok()? {
            return None;
        }
        self.append(item, delivery, r, req)
    }

    fn append(&mut self, item: Value, delivery: Delivery, r: &Value, req: &Value) -> Option<()> {
        let offset = req["offset"].as_u64()?;
        if offset >= delivery.size
            || r["offset"] != req["offset"]
            || key(&req["id"])? != delivery.id
            || key(&req["sender"])? != delivery.sender
        {
            return None;
        }
        let bytes = STANDARD.decode(r["data"].as_str()?).ok()?;
        if bytes.len() as u64 != (delivery.size - offset).min(CHUNK as u64) {
            return None;
        }
        let path = delivery.path(&self.dir);
        let mut file = OpenOptions::new().create(true).write(true).truncate(false).open(&path).ok()?;
        if file.metadata().ok()?.len() < offset {
            return None;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.write_all(&bytes).ok()?;
        let next = offset + bytes.len() as u64;
        if next < delivery.size {
            self.incoming = Some(item);
            self.front(delivery.get(next));
        } else {
            // Recheck the friend's current authorization and process outside any live session's store batch.
            self.queue.push_front(Job::Receive(item));
        }
        Some(())
    }
}

/// Whether the same message or file came another way: the item adds nothing, whoever sealed it.
fn already_here(store: &Store, person: &Person, frame: &Frame, wire: &str) -> bool {
    match frame.frame_type {
        FrameType::Offer => store.transfer(wire).ok().flatten().is_some_and(|r| {
            !r.outgoing
                && r.conversation_id == person.conversation_id
                && frame.get(tag::DIGEST) == Some(r.digest.as_slice())
        }),
        _ if frame.get(tag::GROUP).is_some() || frame.get(tag::CHANGE).is_some() => false,
        _ => {
            let sql = "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND item_id = ?2)";
            store.connection().query_row(sql, [&person.conversation_id, wire], |r| r.get(0)).unwrap_or(false)
        }
    }
}

/// A file that was here and went with the chat's history.
pub(in crate::service) fn deleted(store: &Store, person: &Person, wire: &str) -> bool {
    szfriends_core::store::sync_history::is_deleted(store.connection(), wire, &person.conversation_id).unwrap_or(false)
}

pub(super) fn message(store: &mut Store, person: &Person, frame: &Frame, wire: String) -> Option<bool> {
    let item = Item {
        item_id: wire,
        conversation_id: person.conversation_id.clone(),
        kind: ItemKind::Message,
        direction: Direction::Incoming,
        text: Some(frame.text(tag::TEXT)?.to_owned()),
        transfer_id: None,
        sent_at: frame.integer(tag::SENT_AT).map_or_else(unix_now, |ms| ms as f64 / 1000.0),
        received_at: unix_now(),
        via_assistant: frame.integer(tag::VIA_ASSISTANT) == Some(1),
    };
    if let Some(quoted) = frame.get(tag::QUOTE) {
        let _ = szfriends_core::store::quotes::set(store.connection(), &item.item_id, &hex::encode(quoted));
    }
    // Store::insert_item also recognizes an earlier live delivery or a synchronized deletion.
    store.insert_item(&item).ok()
}

pub(super) fn offer(
    state: &mut State,
    person: &Person,
    frame: &Frame,
    wire: &str,
    device: &Key,
) -> Option<szfriends_core::store::TransferRecord> {
    let digest = frame.get(tag::DIGEST)?.try_into().ok()?;
    let size = frame.integer(tag::SIZE)?;
    let (conversation, name, file_type) =
        (&person.conversation_id, frame.text(tag::NAME)?, frame.text(tag::FILE_TYPE));
    let group = frame.get(tag::GROUP_FILE);
    let new = state.store.transfer(wire).ok()?.is_none();
    let mut record = match group {
        Some(group) => state.store.record_group_offer(wire, conversation, name, file_type, size, &digest, group),
        None => {
            let sent_at = captions::offered_at(frame).unwrap_or_else(unix_now);
            state.store.record_incoming_offer(wire, conversation, name, file_type, size, &digest, sent_at)
        }
    }
    .ok()?;
    // A duplicate id cannot replace a previously accepted file with unrelated bytes.
    if record.digest != digest || record.size != size {
        return None;
    }
    if group.is_none() && !captions::keep(&mut state.store, &person.conversation_id, wire, frame) {
        return None;
    }
    if record.state == TransferState::WaitingForYou {
        state.sessions.offer_devices.insert(wire.to_owned(), *device);
        state.changed();
        if group.is_some() {
            state.group_files_pass();
            record = state.store.transfer(wire).ok()??;
        } else if person.auto_accept {
            state.accept_offer(wire, true);
            record = state.store.transfer(wire).ok()??;
        } else if new && state.come_by_itself(&record) {
            record = state.store.transfer(wire).ok()??;
        }
    }
    Some(record)
}

pub(super) fn finish(
    state: &mut State,
    content: &mut content::Content,
    transfer: szfriends_core::store::TransferRecord,
) -> Option<bool> {
    match transfer.state {
        TransferState::Received => return Some(true),
        TransferState::Declined | TransferState::Cancelled => return Some(false),
        TransferState::Receiving => {}
        _ => return None,
    }
    let wire = &transfer.transfer_id;
    let conv = &transfer.conversation_id;
    // The live path may already be writing this same offer. Let it finish, or resume its durable prefix later.
    state.store.flush_progress().ok()?;
    if !state.take_from_host(wire, transfer.size) {
        return None;
    }
    let resume = state.store.transfer(wire).ok()??.verified_bytes;
    content.copy(&mut state.store, wire, conv, transfer.size, resume)?;
    let published = state.store.finish_transfer(wire, &transfer.digest, conv);
    state.changed();
    let here = !published.ok()?.as_os_str().is_empty();
    if here {
        state.came_by_host(wire, conv);
    }
    here.then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use szfriends_identity::Identity;

    #[test]
    fn cached_message_is_bound_to_a_trusted_device_and_inserted_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let sender = Identity::generate();
        let receiver = Identity::generate();
        let mut person = Person::new(Relation::Friend);
        person.identity_key = Some(sender.public_key());
        store.save_person(&person).unwrap();

        let me = receiver.public_key();
        let sender_hex = hex::encode(sender.public_key());
        let frame = Frame::new(FrameType::Message)
            .with(tag::ID, [7; 16])
            .with(tag::SENT_AT, 123456u64.to_be_bytes())
            .with(tag::TEXT, b"offline".to_vec());
        let file = dir.path().join("sealed");
        let source = content::Source { frame, file: None };
        let meta = source.seal(&sender, &me, vec![(me, crypto::certificate(&receiver))], &file).unwrap();
        let item = json!({"sender":sender_hex,"device":sender_hex,"id":meta["id"],"size":meta["size"]});
        let delivery = Delivery::parse(&item).unwrap();
        assert!(delivery.allowed(&store).is_some());
        let mut wrong = item.clone();
        wrong["device"] = json!(hex::encode(me));
        assert!(Delivery::parse(&wrong).unwrap().allowed(&store).is_none());

        let mut inbox = Mailbox { dir: dir.path().to_owned(), ..Default::default() };
        let bytes = fs::read(file).unwrap();
        let received = json!({"offset":0,"data":STANDARD.encode(bytes)});
        let req = delivery.get(0);
        let path = delivery.path(dir.path());
        let id = delivery.id;
        inbox.append(item, delivery, &received, &req).unwrap();
        assert!(matches!(inbox.queue.pop_front(), Some(Job::Receive(_))));
        let mut content =
            content::Content::open(&receiver, &me, &sender.public_key(), &id, File::open(path).unwrap(), dir.path())
                .unwrap();
        assert!(content.eof());
        let wire = hex::encode(content.frame.get(tag::ID).unwrap());
        assert_eq!(message(&mut store, &person, &content.frame, wire.clone()), Some(true));
        assert_eq!(message(&mut store, &person, &content.frame, wire), Some(false));
        person.relation = Relation::Blocked;
        store.save_person(&person).unwrap();
        let blocked = Delivery {
            sender: sender.public_key(),
            device: sender.public_key(),
            id,
            size: meta["size"].as_u64().unwrap(),
        };
        assert!(blocked.allowed(&store).is_none());
    }

    #[test]
    fn chunks_reject_malformed_offsets_and_lengths_before_touching_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = Mailbox { dir: dir.path().to_owned(), ..Default::default() };
        let item = json!({"sender":"11".repeat(32),"device":"22".repeat(32),"id":"33".repeat(32),"size":CHUNK+1});
        let delivery = || Delivery::parse(&item).unwrap();
        let req = delivery().get(0);
        let path = delivery().path(dir.path());
        let mut r = json!({"offset":1,"data":STANDARD.encode(vec![5;CHUNK])});
        assert!(inbox.append(item.clone(), delivery(), &r, &req).is_none());
        assert!(inbox.append(item.clone(), delivery(), &json!({"offset":0,"data":"YQ=="}), &req).is_none());
        assert!(!path.exists());
        r["offset"] = json!(0);
        inbox.append(item.clone(), delivery(), &r, &req).unwrap();
        let Some(Job::Request(next)) = inbox.queue.pop_front() else {
            panic!("missing next chunk request");
        };
        assert_eq!(next["offset"], CHUNK);
        inbox.append(item.clone(), delivery(), &json!({"offset":CHUNK,"data":"YQ=="}), &next).unwrap();
        let bytes = fs::read(path).unwrap();
        assert_eq!(bytes.len(), CHUNK + 1);
        assert_eq!(bytes[CHUNK], b'a');
    }

    #[test]
    fn file_stays_private_until_acceptance_and_resumes_the_durable_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let sender = Identity::generate();
        let receiver = Identity::generate();
        let mut person = Person::new(Relation::Friend);
        person.identity_key = Some(sender.public_key());
        store.save_person(&person).unwrap();
        let conv = &person.conversation_id;
        let me = receiver.public_key();
        let id = [11; 16];
        let wire = hex::encode(id);
        let bytes = vec![42; CHUNK * 5 + 137];
        let size = bytes.len() as u64;
        let plain = dir.path().join("source");
        let encrypted = dir.path().join("envelope");
        let destination = dir.path().join("destination");
        fs::create_dir(&destination).unwrap();
        store.set_publish_folder(&wire, destination.clone());
        fs::write(&plain, &bytes).unwrap();
        let digest = szfriends_core::store::file_digest(&plain, size).unwrap();
        let frame = Frame::new(FrameType::Offer)
            .with(tag::ID, id)
            .with(tag::SIZE, size.to_be_bytes())
            .with(tag::NAME, b"sample.dat".to_vec())
            .with(tag::DIGEST, digest);
        let source = content::Source { frame, file: Some((File::open(&plain).unwrap(), size)) };
        let meta = source.seal(&sender, &me, vec![(me, crypto::certificate(&receiver))], &encrypted).unwrap();
        let mut content = content::Content::open(
            &receiver,
            &me,
            &sender.public_key(),
            &key(&meta["id"]).unwrap(),
            File::open(encrypted).unwrap(),
            dir.path(),
        )
        .unwrap();
        let frame = &content.frame;
        let record = store
            .record_incoming_offer(
                &wire,
                conv,
                frame.text(tag::NAME).unwrap(),
                None,
                frame.integer(tag::SIZE).unwrap(),
                &digest,
                unix_now(),
            )
            .unwrap();
        assert_eq!(record.state, TransferState::WaitingForYou);
        let output = destination.join("sample.dat");
        assert!(!output.exists());
        store.accept_transfer(&wire).unwrap();
        let offset = CHUNK + 31;
        store.append_chunk(&wire, 0, &bytes[..offset], conv).unwrap();
        store.flush_progress().unwrap();
        let resume = store.transfer(&wire).unwrap().unwrap().verified_bytes;
        assert_eq!(resume, offset as u64);
        content.copy(&mut store, &wire, conv, size, resume).unwrap();
        assert!(!output.exists());
        assert_eq!(store.finish_transfer(&wire, &digest, conv).unwrap(), output);
        assert_eq!(store.transfer(&wire).unwrap().unwrap().state, TransferState::Received);
        assert_eq!(fs::read(output).unwrap(), bytes);
    }
}
