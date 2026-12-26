//! Search, Try again, a friend's new key and the new-ID notice (`SZFriendsIntentRouter+History.m`, `+Content.m`,
//! `+People.m`, `+Profile.m`): the intents that only read the store or put one thing in it right.

use std::cell::RefCell;
use std::collections::HashMap;

use rusqlite::OptionalExtension;
use serde_json::json;
use szfriends_core::intents::IntentError;
use szfriends_core::presentation::{AnimalSet, MentionDirectory, PersonFacts, SnapshotBuilder};
use szfriends_core::store::HistoryScope;
use szfriends_core::store::{devices, OutboxEvent, OutboxState, Person, Relation, StoreError, TransferState};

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
    pub(crate) fn search(&mut self, client: u64, query: &str, scope: HistoryScope<'_>, limit: usize) -> Answer {
        let audience = self.clients.get(&client).map(|c| c.audience.clone()).unwrap_or_default();
        #[cfg(feature = "translate")]
        let translated = self.translated_history(client, query, &scope);
        #[cfg(feature = "translate")]
        let scope = HistoryScope { translated: &translated, ..scope };
        let world = self.world();
        let mut builder = SnapshotBuilder::new(audience, AnimalSet::bundled().cloned());
        let everyone: Vec<PersonFacts> = world.people.iter().chain(&world.you).cloned().collect();
        builder.mention_directory = Some(MentionDirectory::new(&everyone, &world.profile));
        let people: HashMap<String, PersonFacts> =
            everyone.into_iter().map(|person| (person.conversation_id.clone(), person)).collect();
        builder
            .history_results(&self.store, query, scope, limit, &people, world.now)
            .map_err(|error| IntentError::new(protocol_code(&error)))
    }

    /// Without this feature nothing here is translated.
    #[cfg(not(feature = "translate"))]
    pub(in crate::service) fn translated_items(
        &self, _: u64, _: Option<&str>, _: &[&str],
    ) -> HashMap<String, szfriends_core::store::SaidAgain> {
        HashMap::new()
    }

    /// The 40 digits this person and `person` both work out from the keys each is reached with (ADR 0001 § Comparison
    /// number). While a new key waits for an answer they are the new key's. None when a key is missing, or when the
    /// friend would work out others, or while the chat takes what the key in use did not sign (`store/let_in.rs`).
    pub(crate) fn comparison_number(&self, person: &Person) -> Option<String> {
        let keys = self.comparison_keys(person)?;
        // Working it out takes a few milliseconds, and an open page is written again with every change.
        type Keys = [[u8; 32]; 4];
        thread_local!(static LAST: RefCell<Vec<(Keys, Option<String>)>> = const { RefCell::new(Vec::new()) });
        LAST.with_borrow_mut(|last| {
            if let Some((_, number)) = last.iter().find(|(k, _)| *k == keys) {
                return number.clone();
            }
            let [mine, own, theirs, connection] = &keys;
            let number = szfriends_crypto::code::comparison_number((mine, own), (theirs, connection));
            last.truncate(7);
            last.insert(0, (keys, number.clone()));
            number
        })
    }

    /// What every way of comparing stands for: this person's identity and connection key, then `person`'s.
    pub(super) fn comparison_keys(&self, person: &Person) -> Option<[[u8; 32]; 4]> {
        if person.relation != Relation::Friend {
            return None;
        }
        let theirs = person.identity_key?;
        let connection = if person.key_change_pending {
            self.store.pending_static_key(&person.conversation_id).ok()??
        } else {
            person.static_key?
        };
        if self.store.key_unproven(&person.conversation_id, &connection).unwrap_or(true) {
            return None;
        }
        #[cfg(feature = "online")]
        if super::mailbox::address::other_key(&self.store, &person.conversation_id) {
            return None;
        }
        let (mine, own) = self.own_comparison_keys()?;
        Some([mine, own, theirs, connection])
    }

    pub(super) fn own_comparison_keys(&self) -> Option<([u8; 32], [u8; 32])> {
        // Friends know a profile by its first device's keys.
        let me = self.identity.public_key();
        match self.own_root().filter(|root| *root != me) {
            None => Some((me, self.identity.static_public_key())),
            Some(root) => {
                let known = devices::devices_of_root(self.store.connection(), &root).ok()?;
                Some((root, known.into_iter().find(|d| d.is_root)?.static_key))
            }
        }
    }

    pub(super) fn comparison_number_of(&self, conversation_id: &str) -> Option<String> {
        self.comparison_number(&self.store.person_with_conversation(conversation_id).ok()??)
    }

    /// The code on the person's screen is not this friend's any more: nothing is kept, and the page gets the new one.
    fn code_changed(&mut self) -> Answer {
        self.changed();
        Err(IntentError::field("stale", "comparison_code"))
    }

    /// mark_verified: the person compared `shown`. It counts for exactly the key it was worked out from, and accepts
    /// that key when it waits for an answer. An app that does not say what it showed is believed only while the
    /// friend's key never changed: there was no other code to show.
    pub(crate) fn mark_verified(&mut self, conversation_id: &str, shown: Option<&str>) -> Answer {
        let person = self.store.person_with_conversation(conversation_id).ok().flatten();
        let person = person.ok_or_else(|| IntentError::field("not_found", "conversation_id"))?;
        if person.relation != Relation::Friend {
            return Err(IntentError::new("not_friends"));
        }
        let Some(number) = self.comparison_number(&person) else { return self.code_changed() };
        let fits = match shown {
            Some(shown) => shown == number,
            None => !person.key_change_pending && !self.store.key_ever_changed(conversation_id).unwrap_or(true),
        };
        if !fits {
            return self.code_changed();
        }
        match self.store.verify_friend_key(conversation_id) {
            Ok(true) => {}
            Ok(false) => return Ok(json!({})),
            Err(StoreError::Stale) => return self.code_changed(),
            Err(error) => return Err(IntentError::new(protocol_code(&error))),
        }
        self.after_comparing(conversation_id, person.key_change_pending);
        Ok(json!({}))
    }

    /// The history says it, and a key that waited for the person's answer is in use from now on.
    pub(super) fn after_comparing(&mut self, conversation_id: &str, waited: bool) {
        let _ = self.store.compared(conversation_id);
        if waited {
            // The store made the compared key the one IK dials: dial with it now, and what waited goes.
            self.schedule_reconsider();
            self.deliver_to(conversation_id);
            #[cfg(feature = "online")]
            self.mailbox.look_again();
        }
        self.changed();
    }

    /// accept_key_change: the reviewed key becomes the one dialled and nothing the old key earned carries over; with
    /// no reviewed key kept, continuing keeps the key we know, unverified. `shown` is the new key's code if the page
    /// had one: another key that came meanwhile is not accepted unseen.
    pub(crate) fn accept_key_change(&mut self, conversation_id: &str, shown: Option<&str>) -> Answer {
        let person = self.store.person_with_conversation(conversation_id).ok().flatten();
        let person = person.ok_or(IntentError::new("not_found"))?;
        if !person.key_change_pending {
            return Err(IntentError::new("stale"));
        }
        if shown.is_some_and(|shown| self.comparison_number(&person).as_deref() != Some(shown)) {
            return self.code_changed();
        }
        #[cfg_attr(not(feature = "online"), allow(unused_mut))]
        let mut unsigned = false;
        match self.store.accept_pending_static_key(conversation_id) {
            Ok(()) => {}
            Err(StoreError::Stale) => {
                self.store.clear_key_review(conversation_id).map_err(|e| IntentError::new(protocol_code(&e)))?;
                #[cfg(feature = "online")]
                {
                    unsigned = self.take_unsigned(&person);
                }
            }
            Err(error) => return Err(IntentError::new(protocol_code(&error))),
        }
        let _ = self.store.continued(conversation_id, unsigned);
        // The store made the reviewed key the one IK dials: dial with it now, and what waited goes.
        self.schedule_reconsider();
        self.deliver_to(conversation_id);
        #[cfg(feature = "online")]
        self.mailbox.look_again();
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
