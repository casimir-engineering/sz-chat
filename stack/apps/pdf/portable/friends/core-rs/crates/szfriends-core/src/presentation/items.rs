//! Conversation items (`SZFriendsSnapshotBuilder+Items.m`): messages, events, day separators, and the message_status
//! view. Status words are about what happens to the person's message ("Sends when Priya is nearby"), and "Delivered"
//! means it reached their Mac, never that it was read. Transfers are in `transfers.rs`.

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use super::facts::{ItemFacts, ItemKind, OutboxState, PersonFacts};
use super::previews::with_why;
use super::SnapshotBuilder;

/// A message shows its time only this long after the one before it: a burst reads as one exchange.
const MESSAGE_TIME_GAP: f64 = 5.0 * 60.0;

fn outbox_state_name(state: OutboxState) -> &'static str {
    match state {
        OutboxState::Queued => "queued",
        OutboxState::Connecting => "connecting",
        OutboxState::Sending => "sending",
        OutboxState::Delivered => "delivered",
        OutboxState::Failed => "failed",
    }
}

/// A status inside a spoken template that ends the sentence itself: one period, none after an ellipsis.
pub(crate) fn without_final_period(text: &str) -> String {
    text.strip_suffix('.').or_else(|| text.strip_suffix('…')).unwrap_or(text).to_owned()
}

/// A status said in the middle of a sentence: the ellipsis would be a pause.
fn without_ellipsis(text: &str) -> String {
    text.strip_suffix('…').unwrap_or(text).to_owned()
}

fn ends_sentence(text: &str) -> bool {
    text.chars().last().is_none_or(|c| matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？'))
}

impl SnapshotBuilder {
    /// "Via the assistant" on what this person's assistant sent, "Via Kenji's assistant" on what the friend's did.
    pub(crate) fn assistant_label(&self, item: &ItemFacts, person: &PersonFacts) -> Option<String> {
        if !item.via_assistant {
            return None;
        }
        if item.outgoing {
            return Some(self.strings.text("item.assistant.out"));
        }
        Some(self.strings.text_with("item.assistant.in", &[("first", &self.first_name_for_person(person))]))
    }

    /// An outgoing message's status object ({state, label}), the same in its conversation and in message_status;
    /// None for an incoming message, and for one the store has no delivery record of, where no word would be true.
    pub(crate) fn message_status(&self, item: &ItemFacts, person: &PersonFacts) -> Option<Value> {
        if !item.outgoing || item.kind != ItemKind::Message {
            return None;
        }
        if let Some(you) = self.you_status(item, person) {
            return Some(you); // You: on every computer yet?
        }
        if item.cancelled {
            return Some(json!({"state": "cancelled", "label": self.strings.text("message.status.cancelled")}));
        }
        let outbox = item.outbox_state?;
        // No room for it at the host: like one that only goes to their device, for as long as they aren't connected.
        let pending = !matches!(outbox, OutboxState::Delivered | OutboxState::Failed);
        let full = pending && item.mailbox_label == Some("mailbox.full") && self.awaits_route(person);
        if let Some(label) =
            item.mailbox_label.filter(|_| !matches!(outbox, OutboxState::Delivered | OutboxState::Failed) && !full)
        {
            return Some(json!({"state":outbox_state_name(outbox),"label":self.strings.text_with(label, &[("first", &self.first_name_for_person(person))])}));
        }
        let mut state = outbox_state_name(outbox);
        let us = !person.linked && matches!(outbox, OutboxState::Connecting | OutboxState::Sending) && self.waits_for_us(item, person);
        let mut key = format!("message.status.{}", if item.read && self.audience().has(super::PRESENCE) { "read" } else { state });
        if outbox == OutboxState::Failed {
            key = self.key_for_failure(&key, item.failure_reason.as_deref(), person);
        }
        if outbox == OutboxState::Queued || us || full {
            // Waiting for the friend: online too once reached online, and connecting while the helper tries.
            key = self.waiting_key("message.status", item, person);
            if key.ends_with(".connecting") {
                state = "connecting";
            } else {
                state = "queued";
            }
        }
        if person.linked {
            if matches!(outbox, OutboxState::Delivered | OutboxState::Failed) {
                key = format!("linked.status.{state}");
            } else {
                state = "sending";
                key = "message.status.sending".into();
            }
        }
        let mut label = self.strings.text_with(&key, &[("first", &self.first_name_for_person(person))]);
        if person.linked && outbox == OutboxState::Failed {
            label = with_why(label, item);
        }
        Some(json!({"state": state, "label": label}))
    }

    /// The message_status view: each of `messages` that is an outgoing message with a delivery record, in the given
    /// order. `people`, keyed by conversation id, names the friend.
    pub fn message_status_view(&self, messages: &[ItemFacts], people: &HashMap<String, PersonFacts>) -> Value {
        let rows: Vec<Value> = messages
            .iter()
            .filter_map(|message| {
                let person = people.get(message.conversation_id.as_deref()?)?;
                let status = self.message_status(message, person)?;
                Some(json!({"message_id": message.item_id, "status": status}))
            })
            .collect();
        json!({"messages": rows})
    }

    fn message_item(&self, item: &ItemFacts, person: &PersonFacts, shows_time: bool) -> Map<String, Value> {
        let s = &self.strings;
        // Mentions resolved for this reader; spoken labels read the plain words, "@Mei Lin".
        let resolved = self.resolved_text(item.text.as_deref().unwrap_or(""), self.mention_directory.as_ref(), true);
        let text = &resolved.plain;
        let clock = s.clock_label(item.sent_at);
        let assistant = self.assistant_label(item, person);
        // Every spoken template names the time right after who sent it, so the assistant is said there too.
        let time = match &assistant {
            Some(assistant) => format!("{clock}, {}", s.spoken_fragment(assistant)),
            None => clock.clone(),
        };
        let status = self.message_status(item, person);
        let mut actions = Vec::new();
        let spoken = match &status {
            _ if !item.outgoing => {
                let sender = self.title_for_person(person);
                s.text_with("message.spoken.in", &[("sender", &sender), ("time", &time), ("text", text)])
            }
            // The store has no delivery record for it: say nothing rather than guess.
            None => s.text_with("message.spoken.out_plain", &[("time", &time), ("text", text)]),
            Some(status) => {
                let failed = !item.cancelled && item.outbox_state == Some(OutboxState::Failed);
                // Cancel only while nothing has left this computer, and never once written to a session that dropped.
                let waiting = !item.cancelled
                    && !item.outbox_written
                    && matches!(item.outbox_state, Some(OutboxState::Queued | OutboxState::Connecting));
                let label = status["label"].as_str().unwrap_or_default();
                if failed && self.can_retry(item.failure_reason.as_deref(), person) {
                    actions.push(Value::Object(self.action("retry_item", s.text("action.try_again"), "link")));
                }
                if waiting {
                    actions.push(Value::Object(self.action("cancel_message", s.text("static.cancel"), "link")));
                }
                // A short status reads inline ("delivered"); a sentence about when it will go reads after the message.
                let sentence =
                    item.cancelled || status["state"] == "queued" || item.outbox_state == Some(OutboxState::Failed);
                if sentence {
                    let text = if ends_sentence(text) { text.clone() } else { format!("{text}.") };
                    let status = without_final_period(label);
                    s.text_with("message.spoken.out_sentence", &[("time", &time), ("text", &text), ("status", &status)])
                } else {
                    let status = s.spoken_fragment(&without_ellipsis(label));
                    s.text_with("message.spoken.out", &[("time", &time), ("status", &status), ("text", text)])
                }
            }
        };
        let mut message = Map::new();
        message.insert("kind".into(), json!("message"));
        message.insert("item_id".into(), json!(item.item_id));
        message.insert("direction".into(), json!(if item.outgoing { "out" } else { "in" }));
        message.insert("text".into(), json!(resolved.markdown));
        // People type Markdown; the host renders it, and `segments` stays the plain-text form.
        message.insert("text_format".into(), json!("markdown"));
        message.insert("segments".into(), Value::Array(resolved.segments));
        message.insert("time_label".into(), if shows_time { json!(clock) } else { Value::Null });
        message.insert("status".into(), status.unwrap_or(Value::Null));
        message.insert("assistant_label".into(), json!(assistant));
        message.insert("actions".into(), Value::Array(actions));
        message.insert("accessibility_label".into(), json!(spoken));
        if let Some((id, text, own)) = item.quote.as_ref().filter(|_| self.audience().has("chats.linked")) {
            let sender = if *own { String::new() } else { self.title_for_person(person) };
            message.insert("quote".into(), json!({"item_id": id, "text": text, "sender": sender}));
        }
        // Only where a mention shows as a link: views match a click on one against `url`.
        if let Some(mentions) = resolved.mentions {
            message.insert("mentions".into(), Value::Array(mentions));
        }
        message
    }

    /// Reactions and edits, and what the person can still do about their own message.
    fn add_changes(&self, entry: &mut Map<String, Value>, item: &ItemFacts, person: &PersonFacts) {
        if !self.audience().has("chats.linked") {
            return;
        }
        if item.kind == ItemKind::Event {
            // Named as a day's line names its words, so a client draws both the same way.
            let text = entry.get("text").cloned().unwrap_or_default();
            entry.insert("label".into(), text);
            return;
        }
        if item.edited {
            entry.insert("edited".into(), json!(true));
        }
        if !item.reactions.is_empty() {
            let one = |(emoji, count, mine): &(String, i64, bool)| json!({"emoji": emoji, "count": count, "mine": mine});
            entry.insert("reactions".into(), item.reactions.iter().map(one).collect());
        }
        if !person.changes {
            return;
        }
        if let Some(actions) = entry.get_mut("actions").and_then(Value::as_array_mut) {
            if item.may_recall() {
                actions.push(self.recall_action(item.kind == ItemKind::Transfer));
            }
            if item.may_edit() {
                actions.push(Value::Object(self.action("edit_message", self.linked_edit_label(), "link")));
            }
        }
    }

    /// The conversation's items: day separators, messages, transfers and the events the catalog has words for, in
    /// the sender's timestamp order, then by id (ADR 0001), whatever order they came in.
    pub(crate) fn items_for_person(
        &self,
        person: &PersonFacts,
        items: &[ItemFacts],
        highlight_item_id: Option<&str>,
        now: f64,
    ) -> Vec<Value> {
        let mut ordered: Vec<&ItemFacts> = items.iter().collect();
        szfriends_wire::order::sort_by(&mut ordered, |a, b| a.item_id.cmp(&b.item_id));
        self.items_from(&|_| person, ordered, highlight_item_id, now)
    }

    /// [`Self::items_for_person`] where `from` says whose each item is: a linked group's come from several people.
    /// Of two of the same moment the one given first comes first: in a linked chat its app decides.
    pub(crate) fn items_from<'p>(
        &self,
        from: &dyn Fn(&ItemFacts) -> &'p PersonFacts,
        mut ordered: Vec<&ItemFacts>,
        highlight_item_id: Option<&str>,
        now: f64,
    ) -> Vec<Value> {
        let s = &self.strings;
        szfriends_wire::order::sort_by(&mut ordered, |a, b| {
            a.sent_at.partial_cmp(&b.sent_at).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut result = Vec::new();
        let mut previous: Option<f64> = None;
        let mut previous_message: Option<f64> = None;
        for item in ordered {
            let person = from(item);
            let new_day = previous.is_none_or(|p| !s.is_same_day(item.sent_at, p));
            // The first message under a day separator always shows its time.
            if new_day {
                previous_message = None;
            }
            let mut entry = match item.kind {
                ItemKind::Message => {
                    let shows_time = previous_message.is_none_or(|p| (item.sent_at - p).abs() >= MESSAGE_TIME_GAP);
                    previous_message = Some(item.sent_at);
                    self.message_item(item, person, shows_time)
                }
                ItemKind::Transfer => self.transfer_item(item, person),
                ItemKind::Event => {
                    let Some(text) = self.event_text(item, person) else { continue };
                    let moment = s.moment_accessibility_phrase(item.sent_at, now);
                    let spoken = s.text_with("event.spoken", &[("text", &text), ("moment", &moment)]);
                    let mut event = Map::new();
                    event.insert("kind".into(), json!("event"));
                    event.insert("item_id".into(), json!(item.item_id));
                    event.insert("text".into(), json!(text));
                    event.insert("time_label".into(), json!(s.clock_label(item.sent_at)));
                    event.insert("accessibility_label".into(), json!(spoken));
                    self.add_call(&mut event, item);
                    event
                }
            };
            self.add_sent(&mut entry, item, person);
            self.add_changes(&mut entry, item, person);
            if new_day {
                result.push(json!({
                    "kind": "day",
                    "item_id": s.day_item_id(item.sent_at),
                    "label": s.day_label(item.sent_at, now),
                    "highlighted": false,
                    "accessibility_label": s.day_accessibility_label(item.sent_at, now),
                }));
            }
            previous = Some(item.sent_at);
            entry.insert("highlighted".into(), json!(highlight_item_id == Some(item.item_id.as_str())));
            // For a client that groups by time: `time_label` is null within a burst, and has only minutes.
            if item.outgoing && self.audience().has(super::PRESENCE) {
                entry.insert("read".into(), json!(item.read));
            }
            entry.insert("sent_ms".into(), json!((item.sent_at * 1000.0).round() as i64));
            result.push(Value::Object(entry));
        }
        result
    }
}
