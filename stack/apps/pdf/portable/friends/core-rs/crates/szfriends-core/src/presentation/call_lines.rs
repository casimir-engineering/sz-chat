//! A call as a line of the chat, for apps that know calls.history.

use serde_json::{json, Map, Value};

use super::facts::ItemFacts;
use super::SnapshotBuilder;
use crate::store::calls::EVENT;

const CAPABILITY: &str = "calls.history";

fn seconds(item: &ItemFacts) -> u64 {
    item.event_arguments
        .get("seconds")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

fn length(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => format!("{seconds} s"),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

impl SnapshotBuilder {
    /// `None` for an app that doesn't know these lines, and for a call that ended in a way this version doesn't know.
    pub(crate) fn call_text(&self, item: &ItemFacts) -> Option<String> {
        if !self.audience().has(CAPABILITY) {
            return None;
        }
        let state = item.event_arguments.get("state")?;
        let with = if item.event_arguments.contains_key("video") {
            "video"
        } else {
            "voice"
        };
        let key = format!("event.call.{state}.{with}");
        let length = length(seconds(item));
        self.strings
            .has(&key)
            .then(|| self.strings.text_with(&key, &[("length", &length)]))
    }

    pub(crate) fn add_call(&self, event: &mut Map<String, Value>, item: &ItemFacts) {
        if item.event_kind.as_deref() != Some(EVENT) {
            return;
        }
        let state = item.event_arguments.get("state").map_or("", String::as_str);
        event.insert("event".into(), json!("call"));
        event.insert(
            "timestamp_ms".into(),
            json!((item.sent_at * 1000.0).round() as i64),
        );
        event.insert(
            "call".into(),
            json!({"outgoing": item.outgoing, "state": state, "missed": state == "missed", "seconds": seconds(item),
                "video": item.event_arguments.contains_key("video")}),
        );
    }
}
