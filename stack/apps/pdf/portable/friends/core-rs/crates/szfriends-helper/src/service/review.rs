//! Search, Try again, a friend's new key and the new-ID notice (`SZFriendsIntentRouter+History.m`, `+Content.m`,
//! `+People.m`, `+Profile.m`): the intents that only read the store or put one thing in it right.

use std::collections::HashMap;

use rusqlite::OptionalExtension;
use serde_json::json;
use szfriends_core::intents::IntentError;
use szfriends_core::presentation::search::search_result_from_store;
use szfriends_core::presentation::{AnimalSet, MentionDirectory, PersonFacts, SnapshotBuilder};
use szfriends_core::store::{OutboxEvent, OutboxState, StoreError, TransferState};

use super::intents::Answer;
use super::State;

/// A store error as PROTOCOL.md names it (`SZFriendsStoreProtocolErrorCode`).
fn protocol_code(error: &StoreError) -> &'static str {
    match error {
        StoreError::FileMissing => "file_missing",
        StoreError::Stale => "stale",
        StoreError::NotFound => "not_found",
        StoreError::Invalid(_) => "invalid_field",
        StoreError::DiskFull => "disk_full",
        _ => "internal",
    }
}

impl State {
    /// search_messages: this computer's history only, never the network; excerpts show each mention as "@Name".
    pub(crate) fn search(&mut self, client: u64, query: &str, conversation_id: Option<&str>, limit: usize) -> Answer {
        let audience = self.clients.get(&client).map(|c| c.audience.clone()).unwrap_or_default();
        let world = self.world();
        let mut builder = SnapshotBuilder::new(audience, AnimalSet::bundled().cloned());
        let everyone: Vec<PersonFacts> = world.people.iter().chain(&world.you).cloned().collect();
        builder.mention_directory = Some(MentionDirectory::new(&everyone, &world.profile));
        let people: HashMap<String, PersonFacts> =
            everyone.into_iter().map(|person| (person.conversation_id.clone(), person)).collect();
        search_result_from_store(&builder, &self.store, query, conversation_id, limit, &people, world.now)
            .map_err(|error| IntentError::new(protocol_code(&error)))
    }

    /// accept_key_change: the reviewed key becomes the one dialled and nothing the old key earned carries over; with
    /// no reviewed key kept, continuing keeps the key we know, unverified.
    pub(crate) fn accept_key_change(&mut self, conversation_id: &str) -> Answer {
        let person = self.store.person_with_conversation(conversation_id).ok().flatten();
        let person = person.ok_or(IntentError::new("not_found"))?;
        if !person.key_change_pending {
            return Err(IntentError::new("stale"));
        }
        match self.store.accept_pending_static_key(conversation_id) {
            Ok(()) => {}
            Err(StoreError::Stale) => {
                self.store.clear_key_review(conversation_id).map_err(|e| IntentError::new(protocol_code(&e)))?;
            }
            Err(error) => return Err(IntentError::new(protocol_code(&error))),
        }
        let _ = self.store.record_event(conversation_id, szfriends_core::store::requests::event::KEY_ACCEPTED);
        // The store made the reviewed key the one IK dials: dial with it now.
        self.schedule_reconsider();
        self.changed();
        Ok(json!({}))
    }

    /// retry_item: a message or offer never delivered is queued again; a file that failed after acceptance resumes.
    pub(crate) fn retry_item(&mut self, item_id: &str) -> Answer {
        let entry_id: Option<String> = self
            .store
            .connection()
            .query_row("SELECT entry_id FROM outbox WHERE item_id = ?1 LIMIT 1", [item_id], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        let entry = entry_id.and_then(|id| self.store.outbox_entry(&id).ok().flatten());
        if let Some(entry) = entry.as_ref().filter(|e| e.state == OutboxState::Failed) {
            // Never delivered: Try again requeues the entry, and an offer's transfer moves with it.
            self.store
                .apply_outbox_event(&entry.entry_id, OutboxEvent::Retry)
                .map_err(|e| IntentError::new(protocol_code(&e)))?;
            let conversation = entry.conversation_id.clone();
            self.deliver_to(&conversation);
            self.changed();
            return Ok(json!({}));
        }
        let transfer = self.store.transfer(item_id).ok().flatten();
        if let Some(transfer) = transfer.as_ref().filter(|t| t.state == TransferState::Failed) {
            // A transfer that failed after acceptance (digest mismatch, source gone) resumes through the transfer area.
            self.store.retry_transfer(item_id).map_err(|e| IntentError::new(protocol_code(&e)))?;
            let conversation = transfer.conversation_id.clone();
            self.deliver_to(&conversation);
            // A download retried announces where it stands, so the sender starts at once.
            if !transfer.outgoing {
                if let Some(id) = self.sessions.for_transfer(&conversation, item_id) {
                    self.resume_incoming(id, &conversation);
                }
            }
            self.changed();
            return Ok(json!({}));
        }
        let code = if entry.is_some() || transfer.is_some() { "stale" } else { "not_found" };
        Err(IntentError::field(code, "item_id"))
    }

    /// dismiss_banner `id_changed`: told once; the new ID reads as simply reserved from now on (ADR 0006).
    pub(crate) fn dismiss_id_changed(&mut self) -> Answer {
        let _ = self.store.connection().execute(
            "UPDATE profile SET friends_id_state = 1, previous_friends_id = NULL WHERE id = 1 AND friends_id_state = 2",
            [],
        );
        self.changed();
        Ok(json!({}))
    }
}
