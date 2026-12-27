//! Events that came without their content: which they are, and what another of the person's devices gives later
//! (`store/apart.rs`). A device that may not have a message gets its event without the body, and passes it on so.

use super::codec::{Event, Fields};
use super::engine::SyncEngine;
use super::{Kind, TAG_CONVERSATION};
use crate::store::apart::{self, Rule};
use crate::store::sync_log;
use crate::store::{sync_history, Store};

const KINDS: [i64; 2] = [Kind::Item as i64, Kind::File as i64];
const MARK: &[u8] = b"\nSZP2 {";

impl SyncEngine {
    pub(super) fn withhold(&self, store: &Store, event: &Event) -> bool {
        self.withheld_ready(store) && apart::withhold(&store.conn, &event.author, event.seq).is_ok()
    }

    /// At every start, before anything arrives: what is missing here from before counts as missing only then, and not what
    /// the person deleted on all devices.
    pub fn begin_apart(&mut self, store: &Store) {
        if !apart::ready(&store.conn, KINDS).unwrap_or(false) {
            return;
        }
        let Ok((missing, _, _)) = apart::missing(&store.conn, &[0; 32], 0, usize::MAX) else { return };
        let _ = sync_log::atomically(&store.conn, |conn| {
            for (author, seq) in missing {
                let event = sync_log::event_with(conn, &author, seq)?.and_then(|log| Event::from_log(&log));
                let Some(event) = event else { continue };
                let found = self.conversation_for_scope(store, &event.scope, None);
                if found.is_some_and(|c| self.tombstone_covers(store, &event, &c)) {
                    apart::settled(conn, &author, seq)?;
                }
            }
            Ok(())
        });
    }

    pub(super) fn withheld_ready(&self, store: &Store) -> bool {
        apart::ready(&store.conn, KINDS).is_ok()
    }

    /// Whether another device may miss this content because it was held back, now or before.
    pub(super) fn held_back(&self, store: &Store, event: &Event) -> bool {
        let conversation = self.conversation_for_scope(store, &event.scope, None);
        matches!(event.kind, Kind::Item | Kind::File) && conversation.is_some_and(|c| apart::spoke(&store.conn, &c))
    }

    /// The condition an event's content comes with.
    pub(super) fn rule_of(&self, store: &Store, event: &Event) -> Rule {
        let Some(body) = event.body.as_ref().filter(|_| KINDS.contains(&(event.kind as i64))) else {
            return Rule::default();
        };
        let item = event.kind == Kind::Item;
        let marked = item && body.windows(MARK.len()).any(|at| at == MARK);
        if !marked && !apart::any_files(&store.conn) {
            return Rule::default();
        }
        let Some(fields) = Fields::decode(body) else { return Rule::default() };
        if marked {
            let Some(text) = fields.string(6) else { return Rule::default() };
            let named = fields.string(TAG_CONVERSATION);
            let conversation = self.conversation_for_scope(store, &event.scope, named.as_deref());
            return apart::of_message(&store.conn, &conversation.unwrap_or_default(), &text);
        }
        if item && fields.string(7).is_none() {
            return Rule::default();
        }
        let named = fields.string(TAG_CONVERSATION);
        let conversation = self.conversation_for_scope(store, &event.scope, named.as_deref());
        conversation.map(|c| apart::of_file(&store.conn, &c)).unwrap_or_default()
    }

    /// What another device gave of the content that is missing here. Each event is verified.
    pub(super) fn fill(&mut self, store: &Store, given: &[Event]) {
        let conn = &store.conn;
        let _ = self.capture_local_changes(store);
        let mut filled = false;
        for event in given {
            let Some(old) = apart::withheld(conn, &event.author, event.seq) else { continue };
            let mut done = false;
            if self.takes_back(store, event, old) {
                done = sync_log::fill_body(conn, &event.log_event(false)).unwrap_or(false);
                filled |= done;
                if done {
                    // Who has the file, and what became of a message sent from here, came before it.
                    let _ = match event.kind {
                        Kind::File => {
                            sync_log::apply_again(conn, Kind::FileHeld as i64, &event.scope, Some(&event.subject))
                        }
                        _ => sync_log::apply_again(conn, Kind::Outbox as i64, &event.scope, None),
                    };
                }
            }
            let _ = if done { apart::came } else { apart::settled }(conn, &event.author, event.seq);
        }
        if filled {
            self.apply_pending_events(store);
        }
    }

    /// Whether the person did not delete it here meanwhile.
    fn takes_back(&mut self, store: &Store, event: &Event, old: bool) -> bool {
        let Some(fields) = event.fields().filter(|_| matches!(event.kind, Kind::Item | Kind::File)) else {
            return false;
        };
        let named = fields.string(TAG_CONVERSATION);
        let Some(conversation) = self.conversation_for_scope(store, &event.scope, named.as_deref()) else {
            return false;
        };
        if self.tombstone_covers(store, event, &conversation) {
            return false;
        }
        let conn = &store.conn;
        if event.kind == Kind::File {
            return !old || apart::of_file(conn, &conversation).no_ai;
        }
        if !sync_history::is_deleted(conn, &event.subject, &conversation).unwrap_or(true) {
            return true;
        }
        // From before, the mark only says that it never came: who gives it knows that it was never given (`had`).
        let never_shown = fields
            .string(6)
            .map_or_else(|| apart::of_file(conn, &conversation), |text| apart::of_message(conn, &conversation, &text))
            .no_ai;
        old && never_shown && sync_history::unmark_deleted(conn, &event.subject, &conversation).is_ok()
    }
}
