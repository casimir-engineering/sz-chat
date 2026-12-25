//! What a chat says of a friend: writing, here now, last here; the question before any of it is shared, and the three
//! switches.

use serde_json::{json, Value};
use szfriends_wire::presence::bit;

use super::facts::{PersonFacts, Relation};
use super::SnapshotBuilder;

/// What an app names when it asks the question and draws the rest.
pub const PRESENCE: &str = "chats.presence";
/// The app says which message was on the screen.
pub const SEEN: &str = "chats.seen";

/// What a friend shares right now, as far as the person shares it too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresenceFacts {
    pub writing: bool,
    pub recording: bool,
    pub here: bool,
    /// In milliseconds; 0 is unknown.
    pub last_seen: i64,
}

impl SnapshotBuilder {
    /// `presence` of a chat and of its row.
    pub(crate) fn presence(&self, person: &PersonFacts, now: f64) -> Value {
        let s = &self.strings;
        let Some(facts) = person.presence.filter(|_| person.relation == Relation::Friend) else { return Value::Null };
        let typing = match (facts.recording, facts.writing) {
            (true, _) => Some("voice"),
            (_, true) => Some("text"),
            _ => None,
        };
        let one = |key: &str| (s.text(key), s.text(key));
        let (label, short) = match typing {
            Some("voice") => (s.text("presence.recording"), s.text("presence.recording.short")),
            Some(_) => one("presence.writing"),
            None if facts.here => one("presence.here"),
            None if facts.last_seen > 0 => {
                let at = facts.last_seen as f64 / 1000.0;
                let said = |moment: String| s.text_with("presence.last_seen", &[("moment", &moment)]);
                (said(s.moment_phrase(at, now)), said(s.short_moment(at, now)))
            }
            None => return Value::Null,
        };
        let last_seen = (facts.last_seen > 0).then_some(facts.last_seen);
        json!({"typing": typing, "online": facts.here, "last_seen_ms": last_seen, "label": label, "short": short})
    }

    /// The same for a chat of a linked app: somebody writes there, or records. `name`: in a group, who.
    pub(crate) fn linked_presence(&self, recording: bool, name: Option<&str>) -> Value {
        let s = &self.strings;
        let key = if recording { "presence.recording" } else { "presence.writing" };
        let (label, short) = match name {
            Some(name) => {
                let said = s.text_with(&format!("{key}.who"), &[("name", name)]);
                (said.clone(), said)
            }
            None if recording => (s.text(key), s.text("presence.recording.short")),
            None => (s.text(key), s.text(key)),
        };
        let typing = if recording { "voice" } else { "text" };
        json!({"typing": typing, "online": false, "last_seen_ms": null, "label": label, "short": short})
    }

    /// The list's `privacy_question`: before anything of this is shared, once there is a friend.
    pub fn privacy_question(&self, shared: Option<u8>, people: &[PersonFacts]) -> Value {
        if shared.is_some() || !people.iter().any(|p| p.relation == Relation::Friend) {
            return Value::Null;
        }
        let s = &self.strings;
        json!({
            "text": s.text("privacy.question"),
            "allow": s.text("privacy.question.allow"),
            "choose": s.text("privacy.question.choose"),
            "not_now": s.text("privacy.question.not_now"),
        })
    }

    /// The settings' `privacy`.
    pub fn privacy(&self, shared: Option<u8>) -> Value {
        let s = &self.strings;
        let one = |key: &str, choice: u8| {
            json!({
                "on": shared.is_some_and(|bits| bits & choice != 0),
                "label": s.text(&format!("privacy.{key}")),
                "note": s.text(&format!("privacy.{key}.note")),
            })
        };
        json!({
            "asked": shared.is_some(),
            "label": s.text("privacy.label"),
            "note": s.text("privacy.note"),
            "read": one("read", bit::READ),
            "typing": one("typing", bit::TYPING),
            "last_seen": one("last_seen", bit::LAST_SEEN),
        })
    }
}
