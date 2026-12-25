//! Calls as lines of a chat (PROTOCOL.md, calls.history).

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;
use std::collections::BTreeMap;

use super::outbox::{OutboxEntry, OutboxKind, OutboxState};
use super::{new_identifier, unix_now, Result, Store};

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
    /// It rang on none of the person's devices, so nothing has told them of it yet.
    pub unheard: bool,
}

/// What a caller tells the other side about a call nobody took, for devices it never reached. It goes the way of a
/// change to a message, under a kind of its own: an app from before cannot read it, confirms it and shows nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unanswered {
    /// The call's own ID, 32 hex digits.
    pub call: String,
    /// When it began, in milliseconds.
    pub at: i64,
    pub video: bool,
    /// It rang on one of their devices.
    pub rang: bool,
}

/// Beside the kinds of `changes::What`.
const KIND: u8 = 4;
/// Begins the payload in the outbox, where a change has the message's ID.
const QUEUED: &str = "call ";

impl Unanswered {
    pub fn head(&self) -> Option<Vec<u8>> {
        let call = hex::decode(&self.call).ok().filter(|id| id.len() == 16)?;
        Some([&[KIND][..], &call, &self.at.to_be_bytes()].concat())
    }

    /// What more there is to say, as words. One that a later version adds is passed over.
    pub fn words(&self) -> String {
        let words = [("video", self.video), ("rang", self.rang)];
        words.into_iter().filter(|(_, is)| *is).map(|(word, _)| word).collect::<Vec<_>>().join(" ")
    }

    /// `None` when it is something else.
    pub fn read(head: &[u8], words: &str) -> Option<Self> {
        let at = i64::from_be_bytes(head.get(17..)?.try_into().ok()?);
        let has = |word| words.split(' ').any(|w| w == word);
        (head[0] == KIND && at >= 0).then(|| Self {
            call: hex::encode(&head[1..17]),
            at,
            video: has("video"),
            rang: has("rang"),
        })
    }

    /// The one a queued entry carries.
    pub fn queued(entry: &OutboxEntry) -> Option<Self> {
        let rest = std::str::from_utf8(entry.payload.as_deref()?).ok()?.strip_prefix(QUEUED)?;
        let mut parts = rest.splitn(3, ' ');
        let (call, at) = (parts.next()?, parts.next()?.parse::<i64>().ok()?);
        let head = [&[KIND][..], &hex::decode(call).ok()?, &at.to_be_bytes()].concat();
        Self::read(&head, parts.next().unwrap_or_default())
    }
}

/// The line of a missed call stands under another ID than the call's own, which says that it was answered or declined.
pub fn missed_item(call: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(format!("missed\0{call}"))[..16])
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
        if call.unheard {
            arguments["unheard"] = "1".into();
        }
        self.write(|conn| {
            let added = conn.execute(
                "INSERT OR IGNORE INTO messages (conversation_id, item_id, kind, direction, event_kind, event_args, \
                 sent_at, received_at) SELECT conversation_id, ?2, 2, ?3, ?4, ?5, ?6, ?7 FROM friends \
                 WHERE conversation_id = ?1 AND NOT EXISTS (SELECT 1 FROM messages WHERE conversation_id = ?1 AND item_id = ?2) \
                 AND NOT EXISTS (SELECT 1 FROM sync_deleted WHERE conversation_id = ?1 AND item_id = ?2)",
                params![conversation_id, call.item, call.outgoing, EVENT, arguments.to_string(), call.began, unix_now()],
            )?;
            if added > 0 {
                let sql = "UPDATE friends SET last_interaction_at = max(last_interaction_at, ?1) WHERE conversation_id = ?2";
                conn.execute(sql, params![call.began, conversation_id])?;
            }
            Ok(())
        })
    }

    /// Tells the friend of a call of ours that nobody took.
    pub fn tell_unanswered(&mut self, conversation_id: &str, call: &Unanswered) -> Result<()> {
        let payload = format!("{QUEUED}{} {} {}", call.call, call.at, call.words()).into_bytes();
        self.write(|conn| {
            conn.execute(
                "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,payload)
                 VALUES(?1,?2,?3,?4,?5,?5,?5,?6)",
                params![new_identifier(), conversation_id, OutboxKind::Change as i64, OutboxState::Queued as i64, unix_now(), payload],
            )?;
            Ok(())
        })
    }

    /// A friend called and nobody took it: a line, unless this device or another one already has one of that call.
    pub fn missed_from_friend(&mut self, conversation_id: &str, call: &Unanswered) -> Result<()> {
        if known(&self.conn, conversation_id, &call.call)? {
            return Ok(());
        }
        self.record_call(
            conversation_id,
            &Ended {
                item: missed_item(&call.call),
                call: call.call.clone(),
                outgoing: false,
                video: call.video,
                // Their clock may be ahead.
                began: (call.at as f64 / 1000.0).min(unix_now()),
                how: How::Missed,
                unheard: !call.rang,
            },
        )
    }

    /// The line another of the person's devices wrote about a call that rang there too: whether it was declined there,
    /// or answered and is over.
    pub fn declined_elsewhere(&self, conversation_id: &str, call: &str) -> Option<bool> {
        let sql = "SELECT event_args FROM messages WHERE conversation_id=?1 AND item_id=?2 AND event_kind=?3";
        let arguments: String =
            self.conn.query_row(sql, params![conversation_id, call, EVENT], |r| r.get(0)).optional().ok()??;
        let arguments: BTreeMap<String, String> = serde_json::from_str(&arguments).ok()?;
        arguments.get("state").map(|state| state == "declined")
    }

    /// The words for a missed call nothing has told the person of: whether it was a video call.
    pub fn unheard_call(&self, conversation_id: &str, item: &str) -> Option<bool> {
        let sql = "SELECT event_args FROM messages WHERE conversation_id=?1 AND item_id=?2 AND event_kind=?3";
        let arguments: String =
            self.conn.query_row(sql, params![conversation_id, item, EVENT], |r| r.get(0)).optional().ok()??;
        let arguments: BTreeMap<String, String> = serde_json::from_str(&arguments).ok()?;
        let new = arguments.contains_key("unheard") && !settled_elsewhere(&self.conn, conversation_id, &arguments);
        new.then(|| arguments.contains_key("video"))
    }
}

/// Whether a line says that the call was answered or declined, or did until the person deleted it.
fn known(conn: &Connection, conversation_id: &str, call: &str) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND item_id = ?2) \
         OR EXISTS(SELECT 1 FROM sync_deleted WHERE conversation_id = ?1 AND item_id = ?2)";
    Ok(conn.query_row(sql, params![conversation_id, call], |r| r.get(0))?)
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
