//! The store's behaviour (`SZFriendsStoreTests`, `SZFriendsOutboxTests`, `SZFriendsTransferReceiveTests`,
//! `SZFriendsStoreMigrationTests`, `SZFriendsStoreCrashTests`): the identity it records, refusing a newer schema, a
//! failed migration, the outbox and its offers, people's keys, and a file received through durable progress, a crash,
//! a digest check and publishing; history deleted by chat and in full.

use std::path::{Path, PathBuf};

use szfriends_core::identity::keystore::StoreIdentity;
use szfriends_core::store::{
    file_digest, Direction, Item, ItemKind, Migration, OutboxEntry, OutboxEvent, OutboxKind, OutboxState, Person,
    Relation, Store, StoreError, StoreOptions, TransferState, DURABLE_BATCH_BYTES, SHIPPED,
};
use szfriends_core::store::{sync_files, sync_history};

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let mut bytes = [0u8; 6];
        szfriends_core::crypto::random_bytes(&mut bytes);
        let suffix: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let base = std::env::temp_dir().join(format!("szf-flows-{label}-{}-{suffix}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        Self(base)
    }

    fn state(&self) -> PathBuf {
        self.0.join("state")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn friend(store: &mut Store, name: &str, key: u8) -> Person {
    let mut person = Person::new(Relation::Friend);
    person.name = Some(name.to_owned());
    person.identity_key = Some([key; 32]);
    person.static_key = Some([key ^ 0xff; 32]);
    store.save_person(&person).unwrap();
    person
}

fn message(conversation: &str, id: &str, direction: Direction) -> Item {
    Item {
        item_id: id.to_owned(),
        conversation_id: conversation.to_owned(),
        kind: ItemKind::Message,
        direction,
        text: Some(format!("hello {id}")),
        transfer_id: None,
        sent_at: 1_791_787_668.0,
        received_at: 1_791_787_668.0,
        via_assistant: false,
    }
}

fn entry(conversation: &str, id: &str, kind: OutboxKind, item: Option<&str>) -> OutboxEntry {
    OutboxEntry {
        entry_id: id.to_owned(),
        conversation_id: conversation.to_owned(),
        kind,
        state: OutboxState::Delivered,
        created_at: 1_791_787_668.0,
        queued_at: 0.0,
        attempts: 0,
        item_id: item.map(str::to_owned),
        client_token: Some("token-1".to_owned()),
        failure_reason: None,
        payload: None,
    }
}

#[test]
fn the_store_records_its_identity_and_refuses_another() {
    let scratch = Scratch::new("identity");
    assert_eq!(Store::identity_of(scratch.state()).unwrap(), StoreIdentity::NoStore);
    let mut store = Store::open(scratch.state()).unwrap();
    store.record_identity(&[1; 32]).unwrap();
    store.record_identity(&[1; 32]).unwrap();
    assert_eq!(store.record_identity(&[2; 32]), Err(StoreError::IdentityMismatch));
    drop(store);
    assert_eq!(Store::identity_of(scratch.state()).unwrap(), StoreIdentity::Recorded([1; 32]));
}

#[test]
fn a_newer_schema_is_left_alone_and_a_failed_migration_keeps_the_backup() {
    let scratch = Scratch::new("versions");
    drop(Store::open(scratch.state()).unwrap());
    let newer = SHIPPED.iter().copied().chain([Migration { version: 15, min_reader_version: 15, sql: "SELECT 1" }]);
    let options = StoreOptions { migrations: Some(newer.collect()), ..StoreOptions::default() };
    drop(Store::open_with(scratch.state(), options).unwrap());
    assert!(matches!(Store::open(scratch.state()), Err(StoreError::NewerSchema { needs: 15, reads: 14 })));
    let other = Scratch::new("failing");
    drop(Store::open(other.state()).unwrap());
    let broken = SHIPPED.iter().copied().chain([Migration { version: 15, min_reader_version: 0, sql: "NOT SQL" }]);
    let options = StoreOptions { migrations: Some(broken.collect()), ..StoreOptions::default() };
    assert!(matches!(Store::open_with(other.state(), options), Err(StoreError::MigrationFailed(_))));
    assert!(other.state().join("friends.sqlite.before-v15").exists());
    assert_eq!(Store::open(other.state()).unwrap().schema_version(), 14);
}

#[test]
fn a_person_keeps_their_keys_and_history_deduplicates() {
    let scratch = Scratch::new("people");
    let mut store = Store::open(scratch.state()).unwrap();
    let mei = friend(&mut store, "Mei", 7);
    let mut moved = mei.clone();
    moved.identity_key = Some([8; 32]);
    assert_eq!(store.save_person(&moved), Err(StoreError::KeyChangeRefused));
    assert_eq!(store.person_with_identity_key(&[7; 32]).unwrap().unwrap().conversation_id, mei.conversation_id);
    assert!(store.insert_item(&message(&mei.conversation_id, "m1", Direction::Incoming)).unwrap());
    assert!(!store.insert_item(&message(&mei.conversation_id, "m1", Direction::Incoming)).unwrap());
    assert_eq!(store.person_with_conversation(&mei.conversation_id).unwrap().unwrap().unread_count, 1);
    assert_eq!(store.search("HELLO m1", None, 5).unwrap().len(), 1);
}

#[test]
fn the_outbox_moves_through_its_states_and_only_the_owner_acknowledges() {
    let scratch = Scratch::new("outbox");
    let mut store = Store::open(scratch.state()).unwrap();
    let (mei, priya) = (friend(&mut store, "Mei", 1), friend(&mut store, "Priya", 2));
    let item = message(&mei.conversation_id, "m1", Direction::Outgoing);
    let queued =
        store.enqueue(&entry(&mei.conversation_id, "e1", OutboxKind::Message, Some("m1")), Some(&item)).unwrap();
    assert_eq!(queued.state, OutboxState::Queued);
    let duplicate = entry(&mei.conversation_id, "e1", OutboxKind::Message, Some("m1"));
    assert_eq!(store.enqueue(&duplicate, None), Err(StoreError::Constraint));
    store.apply_outbox_event("e1", OutboxEvent::RouteAvailable).unwrap();
    store.apply_outbox_event("e1", OutboxEvent::Written).unwrap();
    let sending = store.outbox_entry("e1").unwrap().unwrap();
    assert_eq!((sending.state, sending.attempts), (OutboxState::Sending, 1));
    // Cancel is too late once written.
    assert_eq!(store.cancel_message("m1", &mei.conversation_id), Err(StoreError::Stale));
    assert!(matches!(
        store.apply_outbox_event_from("e1", OutboxEvent::Acknowledged, &priya.conversation_id),
        Err(StoreError::Invalid(_))
    ));
    store.apply_outbox_event_from("e1", OutboxEvent::Acknowledged, &mei.conversation_id).unwrap();
    assert_eq!(store.outbox_entry("e1").unwrap().unwrap().state, OutboxState::Delivered);
    // A queued message never written can be withdrawn; an old one expires.
    let item = message(&mei.conversation_id, "m2", Direction::Outgoing);
    store.enqueue(&entry(&mei.conversation_id, "e2", OutboxKind::Message, Some("m2")), Some(&item)).unwrap();
    store.cancel_message("m2", &mei.conversation_id).unwrap();
    assert!(store.outbox_entry("e2").unwrap().is_none());
    store.enqueue(&entry(&priya.conversation_id, "e3", OutboxKind::Message, None), None).unwrap();
    let expired = store.expire_outbox(1_791_787_668.0 + 31.0 * 86_400.0).unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].failure_reason.as_deref(), Some("not_delivered_30_days"));
    assert!(store.pending_outbox(&priya.conversation_id).unwrap().is_empty());
}

fn write_file(path: &Path, size: usize) -> Vec<u8> {
    let data: Vec<u8> = (0..size).map(|i| (i * 7 + i / 251) as u8).collect();
    std::fs::write(path, &data).unwrap();
    data
}

#[test]
fn an_offer_entry_moves_its_transfer_and_an_answer_resumes_at_the_offset() {
    let scratch = Scratch::new("offer");
    let mut store = Store::open(scratch.state()).unwrap();
    let mei = friend(&mut store, "Mei", 3);
    let source = scratch.0.join("Plan.pdf");
    write_file(&source, 100_000);
    let record = store.stage_outgoing_file(&source, None, &mei.conversation_id).unwrap();
    assert_eq!((record.state, record.size, record.file_name.as_str()), (TransferState::Queued, 100_000, "Plan.pdf"));
    assert_eq!(record.digest, file_digest(&source, u64::MAX).unwrap());
    // Where it was sent from and when it last changed, read back from the row (schema v12).
    let modified = std::fs::metadata(&source).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH);
    let stored = store.transfer(&record.transfer_id).unwrap().unwrap();
    assert_eq!(stored.source_path.as_deref(), Some(std::path::absolute(&source).unwrap().as_path()));
    assert_eq!(stored.source_mtime_ns, modified.unwrap().as_nanos() as i64);
    let offer = entry(&mei.conversation_id, "e-offer", OutboxKind::Offer, Some(&record.transfer_id));
    store.enqueue(&offer, None).unwrap();
    store.apply_outbox_event_from("e-offer", OutboxEvent::Acknowledged, &mei.conversation_id).unwrap();
    assert_eq!(store.transfer(&record.transfer_id).unwrap().unwrap().state, TransferState::Offered);
    let answer = store.peer_answered_transfer(&record.transfer_id, true, 4096, &mei.conversation_id).unwrap();
    assert_eq!(answer.state, TransferState::Sending);
    assert_eq!(store.read_outgoing(&answer, 4096, 10).unwrap(), std::fs::read(&source).unwrap()[4096..4106]);
    // A new session resumes the same transfer; an offset past the end is stale.
    store.peer_answered_transfer(&record.transfer_id, true, 8192, &mei.conversation_id).unwrap();
    assert_eq!(
        store.peer_answered_transfer(&record.transfer_id, true, 100_001, &mei.conversation_id).unwrap_err(),
        StoreError::Stale
    );
    store.peer_verified_transfer(&record.transfer_id, &mei.conversation_id).unwrap();
    assert_eq!(store.transfer(&record.transfer_id).unwrap().unwrap().state, TransferState::Delivered);
    assert!(!answer.staged_path.unwrap().exists(), "the snapshot goes once delivered");
}

#[test]
fn a_received_file_survives_a_crash_is_checked_and_never_overwrites() {
    let scratch = Scratch::new("receive");
    let source = scratch.0.join("source.bin");
    let data = write_file(&source, (DURABLE_BATCH_BYTES as usize) + 300_000);
    let digest = file_digest(&source, u64::MAX).unwrap();
    let (conversation, transfer_id) = {
        let mut store = Store::open(scratch.state()).unwrap();
        let mei = friend(&mut store, "Mei", 4);
        let id = "0123456789abcdef0123456789abcdef";
        let size = data.len() as u64;
        store.record_incoming_offer(id, &mei.conversation_id, "../Site photos.pdf", None, size, &digest, 0.0).unwrap();
        // Strangers and wrong conversations never get a byte in.
        assert!(store.append_chunk(id, 0, &data[..10], &mei.conversation_id).is_err(), "not accepted yet");
        store.accept_transfer(id).unwrap();
        assert!(store.append_chunk(id, 0, &data[..10], "someone-else").is_err());
        let mut durable = 0;
        let mut offset = 0;
        while offset < DURABLE_BATCH_BYTES as usize + 100_000 {
            let end = (offset + 61_440).min(data.len());
            durable = store.append_chunk(id, offset as u64, &data[offset..end], &mei.conversation_id).unwrap();
            offset = end;
        }
        assert!(durable >= DURABLE_BATCH_BYTES && durable < offset as u64, "{durable} {offset}");
        assert!(store.append_chunk(id, 5, &data[5..10], &mei.conversation_id).is_err(), "out of place");
        (mei.conversation_id, id.to_owned())
        // Dropped without a flush: the bytes past the durable count were never confirmed.
    };
    let mut store = Store::open(scratch.state()).unwrap();
    let record = store.unfinished_incoming_transfers(&conversation).unwrap().pop().unwrap();
    let resume = record.verified_bytes as usize;
    assert!(resume >= DURABLE_BATCH_BYTES as usize);
    for start in (resume..data.len()).step_by(61_440) {
        let end = (start + 61_440).min(data.len());
        store.append_chunk(&transfer_id, start as u64, &data[start..end], &conversation).unwrap();
    }
    let received = store.finish_transfer(&transfer_id, &digest, &conversation).unwrap();
    assert_eq!(std::fs::read(&received).unwrap(), data);
    assert_eq!(received.file_name().unwrap(), "-Site photos.pdf");
    assert_eq!(store.transfer(&transfer_id).unwrap().unwrap().state, TransferState::Received);
    // A second file of the same name lands beside it; a corrupted one is deleted and fails.
    let digest_other = file_digest(&source, 1000).unwrap();
    let other = "fedcba9876543210fedcba9876543210";
    store.record_incoming_offer(other, &conversation, "-Site photos.pdf", None, 1000, &digest_other, 0.0).unwrap();
    store.accept_transfer(other).unwrap();
    let mut corrupted = data[..1000].to_vec();
    corrupted[999] ^= 1;
    store.append_chunk(other, 0, &corrupted, &conversation).unwrap();
    assert_eq!(store.finish_transfer(other, &digest_other, &conversation), Err(StoreError::DigestMismatch));
    let failed = store.transfer(other).unwrap().unwrap();
    assert_eq!((failed.state, failed.failure_reason.as_deref()), (TransferState::Failed, Some("digest_mismatch")));
    let third = "00112233445566778899aabbccddeeff";
    store.record_incoming_offer(third, &conversation, "-Site photos.pdf", None, 1000, &digest_other, 0.0).unwrap();
    store.accept_transfer(third).unwrap();
    store.append_chunk(third, 0, &data[..1000], &conversation).unwrap();
    let beside = store.finish_transfer(third, &digest_other, &conversation).unwrap();
    assert_eq!(beside.file_name().unwrap(), "-Site photos (2).pdf");
    assert_eq!(std::fs::read(&received).unwrap(), data, "the first file is untouched");
    let partial = scratch.state().join("received").join(".partial");
    assert_eq!(std::fs::read_dir(partial).unwrap().count(), 0, "no staging file is left behind");
}

#[test]
fn a_publish_interrupted_after_claiming_its_name_is_finished_at_the_next_start() {
    let scratch = Scratch::new("claim");
    let source = scratch.0.join("source.bin");
    let data = write_file(&source, 1000);
    let digest = file_digest(&source, u64::MAX).unwrap();
    let id = "abcdefabcdefabcdefabcdefabcdef01";
    let claimed = scratch.state().join("Downloads").join("Plan.pdf");
    {
        let mut store = Store::open(scratch.state()).unwrap();
        let mei = friend(&mut store, "Mei", 5);
        store.record_incoming_offer(id, &mei.conversation_id, "Plan.pdf", None, 1000, &digest, 0.0).unwrap();
        store.accept_transfer(id).unwrap();
        store.append_chunk(id, 0, &data, &mei.conversation_id).unwrap();
        store.flush_progress().unwrap();
        // Where a move without hard links stops between claiming the name and renaming the file over it.
        let conn = rusqlite::Connection::open(store.database_path()).unwrap();
        let text = claimed.to_string_lossy().into_owned();
        let sql = "UPDATE transfers SET publishing = 1, final_path = ?1 WHERE transfer_id = ?2";
        conn.execute(sql, rusqlite::params![text, id]).unwrap();
        std::fs::create_dir_all(claimed.parent().unwrap()).unwrap();
        std::fs::write(&claimed, b"").unwrap();
    }
    let store = Store::open(scratch.state()).unwrap();
    let record = store.transfer(id).unwrap().unwrap();
    assert_eq!(record.state, TransferState::Received);
    assert_eq!(record.received_path.as_deref(), Some(claimed.as_path()), "published under the name it claimed");
    assert_eq!(std::fs::read(&claimed).unwrap(), data);
    let names = std::fs::read_dir(scratch.state().join("Downloads")).unwrap().count();
    assert_eq!(names, 1, "the file, no empty claim beside it");
}

#[test]
fn deleting_history_takes_a_chat_or_every_chat_and_what_was_still_to_send() {
    let scratch = Scratch::new("history");
    let mut store = Store::open(scratch.state()).unwrap();
    let (mei, leo) = (friend(&mut store, "Mei", 3), friend(&mut store, "Leo", 4));
    for (person, id) in [(&mei, "m-1"), (&mei, "m-2"), (&leo, "l-1")] {
        store.insert_item(&message(&person.conversation_id, id, Direction::Incoming)).unwrap();
    }
    let source = scratch.0.join("Plan.pdf");
    write_file(&source, 10_000);
    let record = store.stage_outgoing_file(&source, None, &mei.conversation_id).unwrap();
    let staged = record.staged_path.clone().expect("a snapshot to send");
    store.enqueue(&entry(&mei.conversation_id, "e-offer", OutboxKind::Offer, Some(&record.transfer_id)), None).unwrap();
    // A request carries no item: it is not history, and stays queued.
    store.enqueue(&entry(&mei.conversation_id, "e-request", OutboxKind::Request, None), None).unwrap();
    let count = |store: &Store, sql: &str| -> i64 { store.connection().query_row(sql, [], |r| r.get(0)).unwrap() };

    sync_history::delete_history(store.connection(), store.state_dir(), Some(&mei.conversation_id)).unwrap();
    assert_eq!(count(&store, "SELECT count(*) FROM messages"), 1, "only Leo's message is left");
    assert!(store.transfer(&record.transfer_id).unwrap().is_none(), "the transfer went");
    assert!(!staged.exists() && source.exists(), "its snapshot went; the person's own file stays");
    assert_eq!(count(&store, "SELECT count(*) FROM outbox"), 1, "the offer went, the request stays");

    sync_history::delete_history(store.connection(), store.state_dir(), None).unwrap();
    assert_eq!(count(&store, "SELECT count(*) FROM messages"), 0, "every chat");
    assert_eq!(count(&store, "SELECT count(*) FROM friends WHERE relation = 2"), 2, "friends stay");
    let refused = sync_history::delete_history(store.connection(), store.state_dir(), Some("../x"));
    assert!(refused.is_err());
}

#[test]
fn mailbox_cancellation_is_serialized_with_durable_dispatch_and_survives_restart() {
    let scratch = Scratch::new("mailbox-cancel");
    let mut store = Store::open(scratch.state()).unwrap();
    let person = friend(&mut store, "Bo", 8);
    let conv = person.conversation_id.as_str();
    let file = scratch.0.join("file.bin");
    write_file(&file, 16384);
    let mut offers = Vec::new();
    for id in ["aborted", "final", "live"] {
        let record = store.stage_outgoing_file(&file, None, conv).unwrap();
        store.enqueue(&entry(conv, id, OutboxKind::Offer, Some(&record.transfer_id)), None).unwrap();
        offers.push(record.transfer_id);
    }
    store.mark_mailbox_write("aborted", false).unwrap();
    store.cancel_transfer(&offers[0]).unwrap();
    assert_eq!(store.mark_mailbox_write("aborted", true), Err(StoreError::Stale));
    assert!(store.outbox_entry("aborted").unwrap().is_none());
    store.mark_mailbox_write("final", false).unwrap();
    store.begin_batch().unwrap();
    assert_eq!(store.mark_mailbox_write("final", true), Err(StoreError::Stale));
    store.end_batch().unwrap();
    store.mark_mailbox_write("final", true).unwrap();
    store.apply_outbox_event("final", OutboxEvent::SessionLost).unwrap();
    // Losing the final response does not allow the sender to claim withdrawal.
    drop(store);
    let mut store = Store::open(scratch.state()).unwrap();
    assert_eq!(store.transfer(&offers[0]).unwrap().unwrap().state, TransferState::Cancelled);
    assert!(store.mailbox_may_hold_file(&offers[1]).unwrap());
    assert!(matches!(store.cancel_transfer(&offers[1]), Err(StoreError::Stale)));
    store.apply_outbox_event("final", OutboxEvent::Acknowledged).unwrap();
    assert!(matches!(store.cancel_transfer(&offers[1]), Err(StoreError::Stale)));
    // A regular live offer is still cancellable.
    store.apply_outbox_event("live", OutboxEvent::Written).unwrap();
    store.apply_outbox_event("live", OutboxEvent::Acknowledged).unwrap();
    assert_eq!(store.mark_mailbox_write("live", true), Err(StoreError::Stale));
    assert_eq!(store.cancel_transfer(&offers[2]).unwrap().state, TransferState::Cancelled);
    for id in ["before", "after"] {
        let m = message(conv, id, Direction::Outgoing);
        store.enqueue(&entry(conv, id, OutboxKind::Message, Some(id)), Some(&m)).unwrap();
    }
    let stale = sync_files::syncable_outbox_entries(store.connection())
        .unwrap()
        .into_iter()
        .find(|e| e.entry_id == "before")
        .unwrap();
    store.cancel_message("before", conv).unwrap();
    sync_files::merge_synced_outbox_entry(store.connection(), &stale).unwrap();
    assert_eq!(store.apply_outbox_event("before", OutboxEvent::Retry), Err(StoreError::Stale));
    assert_eq!(store.apply_outbox_event("aborted", OutboxEvent::Retry), Err(StoreError::Stale));
    assert!(sync_files::syncable_outbox_entries(store.connection()).unwrap().iter().all(|e| e.entry_id != "before"));
    assert!(store.pending_outbox(conv).unwrap().iter().all(|e| e.entry_id != "before" && e.entry_id != "aborted"));
    assert_eq!(store.mark_mailbox_write("before", true), Err(StoreError::Stale));
    store.mark_mailbox_write("after", true).unwrap();
    store.apply_outbox_event("after", OutboxEvent::SessionLost).unwrap();
    assert_eq!(store.cancel_message("after", conv), Err(StoreError::Stale));
}

#[test]
fn groups_bind_each_decision_to_authenticated_friend_and_message_to_author() {
    use serde_json::json;
    use szfriends_core::wire::{tag, Frame, FrameType};
    let (a, b, c) = (Scratch::new("ga"), Scratch::new("gb"), Scratch::new("gc"));
    let mut ada = Store::open(a.state()).unwrap();
    let mut bo = Store::open(b.state()).unwrap();
    let mut cheng = Store::open(c.state()).unwrap();
    for (db, key) in [(&mut ada, 1), (&mut bo, 2), (&mut cheng, 3)] {
        db.record_identity(&[key; 32]).unwrap();
    }
    let ab = friend(&mut ada, "Bo", 2).conversation_id;
    let ac = friend(&mut ada, "Cheng", 3).conversation_id;
    let ba = friend(&mut bo, "Ada", 1).conversation_id;
    let bc = friend(&mut bo, "Cheng", 3).conversation_id;
    let bd = friend(&mut bo, "Dee", 4).conversation_id;
    let ca = friend(&mut cheng, "Ada", 1).conversation_id;
    let get = |db: &Store, conv: &str| {
        let e = db.pending_outbox(conv).unwrap().into_iter().filter(|e| e.kind == OutboxKind::Group).last().unwrap();
        db.group_frame(&e).unwrap()
    };
    assert!(ada.create_group("Team", &[ab.clone(), ab.clone()], "group-create-00001").is_err());
    assert!(ada.pending_outbox(&ab).unwrap().is_empty());
    let (gid, _) = ada.create_group("Team", &[ab.clone(), ac.clone()], "group-create-00001").unwrap();
    let invitation = get(&ada, &ab);
    // Authentication is from the transport. An envelope signed by somebody else cannot invite as Ada.
    assert!(bo.receive_group(&bd, &[4; 32], &invitation).is_err());
    assert!(bo.receive_group(&ba, &[4; 32], &invitation).is_err());
    // Cheng does not have Bo in their local roster yet.
    assert!(cheng.receive_group(&ca, &[1; 32], &invitation).is_err());
    assert_eq!(cheng.groups_view().unwrap()["groups"], json!([]));
    let cb = friend(&mut cheng, "Bo", 2).conversation_id;
    cheng.receive_group(&ca, &[1; 32], &invitation).unwrap();
    cheng.answer_group(&gid, true).unwrap();
    let join = get(&cheng, &cb);
    // A legitimate join can overtake the invite but cannot create a group.
    bo.receive_group(&bc, &[3; 32], &join).unwrap();
    assert_eq!(bo.groups_view().unwrap()["groups"], json!([]));
    bo.receive_group(&ba, &[1; 32], &invitation).unwrap();
    bo.receive_group(&ba, &[1; 32], &invitation).unwrap();
    assert_eq!(bo.groups_view().unwrap()["groups"].as_array().unwrap().len(), 1);
    assert!(bo.receive_group(&bd, &[4; 32], &join).is_err());
    let event = |value: serde_json::Value| {
        Frame::new(FrameType::Message)
            .with(tag::ID, [77; 16])
            .with(tag::SENT_AT, 1000u64.to_be_bytes())
            .with(tag::GROUP, serde_json::to_vec(&value).unwrap())
    };
    let text = event(json!([1, "text", gid, "Hello"]));
    assert!(bo.receive_group(&ba, &[1; 32], &text).is_err());
    bo.answer_group(&gid, true).unwrap();
    assert!(bo.receive_group(&bd, &[4; 32], &text).is_err());
    assert!(bo.receive_group(&bc, &[3; 32], &event(json!([1, "decline", gid]))).is_err());
    assert!(bo.receive_group(&bc, &[3; 32], &event(json!([1, "text", gid, "x".repeat(4097)]))).is_err());
    assert!(bo.receive_group(&bc, &[3; 32], &event(json!([1, "text", gid, "impersonate", "Ada"]))).is_err());
    assert!(bo.receive_group(&ba, &[1; 32], &text.clone().with(tag::TEXT, b"mixed".to_vec())).is_err());
    bo.receive_group(&ba, &[1; 32], &text).unwrap();
    assert!(bo.receive_group(&ba, &[1; 32], &event(json!([1, "text", gid, "edited"]))).is_err());
    drop(bo);
    let mut bo = Store::open(b.state()).unwrap();
    bo.receive_group(&ba, &[1; 32], &text).unwrap();
    bo.receive_group(&bc, &[3; 32], &text).unwrap();
    let view = bo.group_view(&gid, 50).unwrap();
    assert_eq!(view["messages"].as_array().unwrap().len(), 2);
    assert_eq!(view["messages"][0]["sender"], "Ada");
    assert_eq!(view["messages"][1]["sender"], "Cheng");
    assert_eq!(bo.group_view(&gid, 1).unwrap()["has_earlier"], true);
    sync_history::delete_history(bo.connection(), bo.state_dir(), None).unwrap();
    bo.receive_group(&ba, &[1; 32], &text).unwrap();
    assert!(bo.group_view(&gid, 50).unwrap()["messages"].as_array().unwrap().is_empty());
    let mut person = bo.person_with_conversation(&ba).unwrap().unwrap();
    person.relation = Relation::Blocked;
    bo.save_person(&person).unwrap();
    assert_eq!(bo.group_view(&gid, 50).unwrap()["state"], "unavailable");
    assert!(bo.receive_group(&bc, &[3; 32], &text).is_err());
    let queued = bo.pending_outbox(&bc).unwrap().pop().unwrap();
    assert!(bo.group_frame(&queued).is_err());
    assert!(bo.mark_mailbox_write(&queued.entry_id, true).is_err());
}

fn owner_contact(db: &mut Store, key: [u8; 32]) -> String {
    let mut p = Person::new(Relation::Friend);
    p.identity_key = Some(key);
    p.name = Some("Peer".into());
    p.static_key = Some(key.map(|n| !n));
    db.save_person(&p).unwrap();
    p.conversation_id
}

#[test]
fn owner_group_paging_and_constant_size_invites() {
    use std::time::Instant;
    use szfriends_core::identity::Identity;
    use szfriends_core::wire::{tag, Frame, FrameType};
    let scratch = Scratch::new("many");
    let id = Identity::generate();
    let mut db = Store::open(scratch.state()).unwrap();
    db.record_identity(&id.public_key()).unwrap();
    let n: usize = std::env::var("SZ_TEST_GROUP_SIZE").ok().and_then(|n| n.parse().ok()).unwrap_or(1000);
    let mut contacts = Vec::new();
    let mut keys = Vec::new();
    db.begin_batch().unwrap();
    for _ in 0..n {
        let k = Identity::generate().public_key();
        contacts.push(owner_contact(&mut db, k));
        keys.push(k);
    }
    db.end_batch().unwrap();
    let start = Instant::now();
    let (gid, targets) = db.create_owner_group("Community", &contacts, "large-creation-token").unwrap();
    let create = start.elapsed();
    assert_eq!(targets.len(), 128);
    drop(db);
    let mut db = Store::open(scratch.state()).unwrap();
    let drain = |db: &mut Store, targets: Vec<String>| {
        let mut all: std::collections::HashSet<_> = targets.into_iter().collect();
        loop {
            let batch = db.pump_group_distribution().unwrap();
            if batch.is_empty() {
                break;
            }
            assert!(batch.len() <= 128);
            for target in batch {
                assert!(all.insert(target));
            }
        }
        all
    };
    assert_eq!(drain(&mut db, targets).len(), n);
    let invitation = db.group_frame(&db.pending_outbox(&contacts[0]).unwrap()[0]).unwrap();
    let bytes = invitation.get(tag::GROUP).unwrap().len();
    assert!(bytes < 100);
    let view = db.group_view(&gid, 20).unwrap();
    assert_eq!(view["member_count"], n + 1);
    assert_eq!(view["state"], "waiting");
    assert_eq!(view["members"].as_array().unwrap().len(), 500);
    assert_eq!(view["has_more_members"], true);
    let tail = db.group_member_page(&gid, n).unwrap();
    assert_eq!(tail["members"].as_array().unwrap().len(), 1);
    assert_eq!(tail["has_more_members"], false);
    let join = Frame::new(FrameType::Message)
        .with(tag::ID, [7; 16])
        .with(tag::SENT_AT, 1234u64.to_be_bytes())
        .with(tag::GROUP, serde_json::to_vec(&serde_json::json!([2, "join", gid])).unwrap());
    db.begin_batch().unwrap();
    for (conv, pk) in contacts.iter().zip(&keys).take(n - 1) {
        db.receive_group(conv, pk, &join).unwrap();
    }
    db.end_batch().unwrap();
    let start = Instant::now();
    let (_, targets) = db.send_signed_group_message(&id, &gid, &"z".repeat(4096), "large-message-token").unwrap();
    let enqueue = start.elapsed();
    assert_eq!(targets.len(), 128);
    assert_eq!(db.group_view(&gid, 10).unwrap()["messages"][0]["state"], "queued");
    db.receive_group(&contacts[n - 1], &keys[n - 1], &join).unwrap();
    drop(db);
    let mut db = Store::open(scratch.state()).unwrap();
    let start = Instant::now();
    let sent = drain(&mut db, targets);
    let rest = start.elapsed();
    assert_eq!(sent.len(), n - 1);
    assert!(!sent.contains(&contacts[n - 1]));
    let entry = db
        .pending_outbox(&contacts[0])
        .unwrap()
        .into_iter()
        .find(|e| e.payload.as_ref().is_some_and(|p| p.starts_with(b"[2,\"post\"")))
        .unwrap();
    let frame = db.group_frame(&entry).unwrap();
    let pointer = entry.payload.as_ref().unwrap().len();
    assert!(pointer < 64);
    assert!(frame.get(tag::GROUP).unwrap().len() > 4096);
    let start = Instant::now();
    let view = db.group_view(&gid, 20).unwrap();
    let snapshot = start.elapsed();
    assert_eq!(view["joined_count"], n + 1);
    assert_eq!(view["messages"][0]["state"], "queued");
    eprintln!("invited={n} drain={rest:?} invite_bytes={bytes} pointer_bytes={pointer} create={create:?} queue={enqueue:?} snapshot={snapshot:?}");
}

#[test]
fn owner_group_signed_forwarding_requires_consent_and_survives_replay() {
    use szfriends_core::identity::Identity;
    use szfriends_core::wire::{tag, Frame, FrameType};
    let make = |name| {
        let dir = Scratch::new(name);
        let mut db = Store::open(dir.state()).unwrap();
        let who = Identity::generate();
        db.record_identity(&who.public_key()).unwrap();
        (dir, db, who)
    };
    let (dir, mut host, h) = make("owner");
    let (_a, mut a, alice) = make("alice");
    let (_b, mut b, bob) = make("bob");
    let (_d, mut d, dave) = make("dave");
    let ha = owner_contact(&mut host, alice.public_key());
    let hb = owner_contact(&mut host, bob.public_key());
    let hd = owner_contact(&mut host, dave.public_key());
    let ah = owner_contact(&mut a, h.public_key());
    let bh = owner_contact(&mut b, h.public_key());
    let dh = owner_contact(&mut d, h.public_key());
    // Recreate the 0.4 schema. A first incoming v2 invitation must migrate it without
    // needing a local v2 creation or discarding the existing direct group.
    let extra = owner_contact(&mut b, Identity::generate().public_key());
    let (legacy, _) = b.create_group("Legacy", &[bh.clone(), extra], "legacy-create-test").unwrap();
    b.connection()
        .execute_batch(
            "DROP TABLE group_dispatch; DROP TABLE group_audience;
        DROP TABLE group_posts; DROP TABLE group_distribution; DROP INDEX group_joined;",
        )
        .unwrap();
    assert!(b.pump_group_distribution().unwrap().is_empty());
    assert_eq!(b.group_view(&legacy, 10).unwrap()["title"], "Legacy");
    for e in b.pending_outbox(&bh).unwrap() {
        b.apply_outbox_event(&e.entry_id, OutboxEvent::Acknowledged).unwrap();
    }
    let (gid, _) =
        host.create_owner_group("Class", &[ha.clone(), hb.clone(), hd.clone()], "create-owner-00001").unwrap();
    let take = |db: &mut Store, conv: &str| {
        let e = db.pending_outbox(conv).unwrap().into_iter().find(|e| e.kind == OutboxKind::Group).unwrap();
        let frame = db.group_frame(&e).unwrap();
        db.apply_outbox_event(&e.entry_id, OutboxEvent::Acknowledged).unwrap();
        frame
    };
    for (target, owner, guest) in [(&ha, &ah, &mut a), (&hb, &bh, &mut b), (&hd, &dh, &mut d)] {
        guest.receive_group(owner, &h.public_key(), &take(&mut host, target)).unwrap();
        assert_eq!(guest.group_view(&gid, 10).unwrap()["state"], "invited");
    }
    assert_eq!(b.group_view(&legacy, 10).unwrap()["title"], "Legacy");
    a.answer_group(&gid, true).unwrap();
    assert!(a.send_signed_group_message(&alice, &gid, "too soon", "cant-send-before-ack").is_err());
    host.receive_group(&ha, &alice.public_key(), &take(&mut a, &ah)).unwrap();
    assert_eq!(host.group_view(&gid, 10).unwrap()["state"], "active");
    let (_, targets) = host.send_signed_group_message(&h, &gid, "early", "owner-first-message").unwrap();
    assert_eq!(targets, vec![ha.clone()]);
    let early = take(&mut host, &ha);
    assert!(b.receive_group(&bh, &h.public_key(), &early).is_err());
    a.receive_group(&ah, &h.public_key(), &early).unwrap();
    b.answer_group(&gid, true).unwrap();
    d.answer_group(&gid, false).unwrap();
    host.receive_group(&hb, &bob.public_key(), &take(&mut b, &bh)).unwrap();
    host.receive_group(&hd, &dave.public_key(), &take(&mut d, &dh)).unwrap();
    assert_eq!(host.group_view(&gid, 10).unwrap()["joined_count"], 3);
    assert!(b.send_signed_group_message(&alice, &gid, "no", "wrong-sender-identity").is_err());
    a.send_signed_group_message(&alice, &gid, "genuine", "guest-post-token01").unwrap();
    let signed = take(&mut a, &ah);
    assert!(host.receive_group(&hb, &bob.public_key(), &signed).is_err());
    let targets = host.receive_group_with_targets(&ha, &alice.public_key(), &signed).unwrap();
    assert_eq!(targets, vec![hb.clone()]);
    assert_eq!(a.group_view(&gid, 10).unwrap()["messages"][1]["state"], "accepted_by_owner");
    drop(host);
    let mut host = Store::open(dir.state()).unwrap();
    assert!(host.receive_group_with_targets(&ha, &alice.public_key(), &signed).unwrap().is_empty());
    let forward = take(&mut host, &hb);
    assert_ne!(forward.get(tag::ID), signed.get(tag::ID));
    assert_eq!(forward.get(tag::GROUP), signed.get(tag::GROUP));
    for index in [3, 5, 6, 7] {
        let mut fields: serde_json::Value = serde_json::from_slice(forward.get(tag::GROUP).unwrap()).unwrap();
        fields[index] = serde_json::json!("0".repeat(32));
        let altered = Frame::new(FrameType::Message)
            .with(tag::ID, [3; 16])
            .with(tag::SENT_AT, 1234u64.to_be_bytes())
            .with(tag::GROUP, serde_json::to_vec(&fields).unwrap());
        assert!(b.receive_group(&bh, &h.public_key(), &altered).is_err());
    }
    assert!(d.receive_group(&dh, &h.public_key(), &forward).is_err());
    b.receive_group(&bh, &h.public_key(), &forward).unwrap();
    let view = b.group_view(&gid, 10).unwrap();
    assert_eq!(view["messages"].as_array().unwrap().len(), 1);
    assert_eq!(view["members"].as_array().unwrap().len(), 2);
    assert_eq!(view["messages"][0]["text"], "genuine");
    assert!(view["messages"][0]["sender_conversation_id"].as_str().unwrap().starts_with("member-"));
    host.clear_group_history().unwrap();
    assert!(host.receive_group_with_targets(&ha, &alice.public_key(), &signed).unwrap().is_empty());
    assert!(host.group_view(&gid, 10).unwrap()["messages"].as_array().unwrap().is_empty());
}
