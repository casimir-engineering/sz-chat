//! Calls as lines of a chat (PROTOCOL.md, calls.history).

use rusqlite::{params, Connection};
use serde_json::json;
use std::collections::BTreeMap;

use super::{unix_now, Result, Store};

/// The event's kind. An app or library from before does not know it and shows nothing.
pub const EVENT: &str = "call";
/// What a missed one is once another device answered: no line.
pub const ELSEWHERE: &str = "call.elsewhere";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// For so many seconds.
    Talked(u64),
    NoAnswer,
    Declined,
    Missed,
}

pub struct Ended {
    pub item: String,
    /// The call's own ID, the same on every device it rang on.
    pub call: String,
    pub outgoing: bool,
    pub video: bool,
    pub began: f64,
    pub how: How,
}

impl Store {
    /// Writes the line, once. It counts as no message: nothing is unread by it.
    pub fn record_call(&mut self, conversation_id: &str, call: &Ended) -> Result<()> {
        let (state, seconds) = match call.how {
            How::Talked(seconds) => ("talked", seconds),
            How::NoAnswer => ("no_answer", 0),
            How::Declined => ("declined", 0),
            How::Missed => ("missed", 0),
        };
        let mut arguments =
            json!({"call": call.call, "state": state, "seconds": seconds.to_string()});
        if call.video {
            arguments["video"] = "1".into();
        }
        self.write(|conn| {
            let added = conn.execute(
                "INSERT OR IGNORE INTO messages (conversation_id, item_id, kind, direction, event_kind, event_args, \
                 sent_at, received_at) SELECT conversation_id, ?2, 2, ?3, ?4, ?5, ?6, ?7 FROM friends \
                 WHERE conversation_id = ?1 AND NOT EXISTS (SELECT 1 FROM messages WHERE conversation_id = ?1 AND item_id = ?2)",
                params![conversation_id, call.item, call.outgoing, EVENT, arguments.to_string(), call.began, unix_now()],
            )?;
            if added > 0 {
                let sql = "UPDATE friends SET last_interaction_at = max(last_interaction_at, ?1) WHERE conversation_id = ?2";
                conn.execute(sql, params![call.began, conversation_id])?;
            }
            Ok(())
        })
    }
}

/// A missed call that another of the person's devices answered or declined.
pub fn settled_elsewhere(
    conn: &Connection,
    conversation_id: &str,
    arguments: &BTreeMap<String, String>,
) -> bool {
    let sql = "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND item_id = ?2)";
    arguments
        .get("state")
        .is_some_and(|state| state == "missed")
        && conn
            .query_row(sql, params![conversation_id, arguments.get("call")], |r| {
                r.get(0)
            })
            .unwrap_or(false)
}
