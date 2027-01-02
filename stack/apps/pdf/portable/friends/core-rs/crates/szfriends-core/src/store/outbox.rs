//! The outbox (`SZFriendsOutbox`, brief § Outbox and delivery): everything waiting to reach a friend, and the state
//! machine it moves through. Delivered means the recipient's helper acknowledged after its own commit. Retries are
//! idempotent: each entry keeps its random id and the recipient deduplicates. Nothing waits forever without saying so:
//! an entry unsent 30 days after it was queued (or last retried) fails as "not_delivered_30_days".

use crate::store::often::Often;
use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::people::{insert_item, Direction, Item, ItemKind};
use super::transfers::{apply_event as move_transfer, load, TransferEvent, TransferState};
use super::{is_valid_identifier, unix_now, Result, Store, StoreError};

pub const OUTBOX_EXPIRY_SECONDS: f64 = 30.0 * 24.0 * 60.0 * 60.0;
pub const FAILURE_NOT_DELIVERED_30_DAYS: &str = "not_delivered_30_days";
pub const FAILURE_REFUSED: &str = "refused";
pub const FAILURE_SOURCE_MISSING: &str = "source_missing";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxState {
    Queued = 0,
    Connecting = 1,
    Sending = 2,
    Delivered = 3,
    Failed = 4,
}

impl OutboxState {
    pub fn from_i64(value: i64) -> Option<Self> {
        [Self::Queued, Self::Connecting, Self::Sending, Self::Delivered, Self::Failed]
            .into_iter()
            .find(|s| *s as i64 == value)
    }

    fn live(self) -> bool {
        matches!(self, Self::Queued | Self::Connecting | Self::Sending)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxKind {
    Request = 0,
    Message = 1,
    /// The item id is the transfer id; the entry moves its transfer.
    Offer = 2,
    Answer = 3,
    PresenceSecret = 4,
    Group = 5,
    /// A reaction, an edit or taking back (`changes.rs`). No item: the payload names what it changes.
    Change = 6,
}

impl OutboxKind {
    fn from_i64(value: i64) -> Self {
        match value {
            0 => Self::Request,
            1 => Self::Message,
            2 => Self::Offer,
            3 => Self::Answer,
            5 => Self::Group,
            6 => Self::Change,
            _ => Self::PresenceSecret,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxEvent {
    RouteAvailable = 0,
    SessionEstablished = 1,
    Written = 2,
    Acknowledged = 3,
    SessionLost = 4,
    Refused = 5,
    SourceMissing = 6,
    Retry = 7,
    Expired = 8,
}

impl OutboxEvent {
    pub const ALL: [Self; 9] = [
        Self::RouteAvailable,
        Self::SessionEstablished,
        Self::Written,
        Self::Acknowledged,
        Self::SessionLost,
        Self::Refused,
        Self::SourceMissing,
        Self::Retry,
        Self::Expired,
    ];

    /// The whole policy in one place (`SZFriendsOutboxNextState`): `state` unchanged when the event does not apply.
    /// An acknowledgement makes any state Delivered: the recipient committed it, whatever we believed meanwhile.
    pub fn next_state(self, state: OutboxState) -> OutboxState {
        use OutboxState::*;
        let waiting = matches!(state, Queued | Connecting);
        match self {
            Self::RouteAvailable if state == Queued => Connecting,
            Self::SessionEstablished | Self::Written if waiting => Sending,
            Self::Acknowledged => Delivered,
            Self::SessionLost if matches!(state, Connecting | Sending) => Queued,
            Self::Refused | Self::SourceMissing | Self::Expired if state.live() => Failed,
            Self::Retry if state == Failed => Queued,
            _ => state,
        }
    }

    fn failure_reason(self) -> Option<&'static str> {
        match self {
            Self::Refused => Some(FAILURE_REFUSED),
            Self::SourceMissing => Some(FAILURE_SOURCE_MISSING),
            Self::Expired => Some(FAILURE_NOT_DELIVERED_30_DAYS),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutboxEntry {
    pub entry_id: String,
    pub conversation_id: String,
    pub kind: OutboxKind,
    pub state: OutboxState,
    pub created_at: f64,
    pub queued_at: f64,
    pub attempts: i64,
    pub item_id: Option<String>,
    pub client_token: Option<String>,
    pub failure_reason: Option<String>,
    /// Opaque service bytes, or a local final-upload marker on an offer.
    pub payload: Option<Vec<u8>>,
}

const COLUMNS: &str =
    "entry_id, conversation_id, kind, state, created_at, queued_at, attempts, item_id, client_token, failure_reason, \
     payload";

fn entry_from_row(row: &Row) -> rusqlite::Result<OutboxEntry> {
    Ok(OutboxEntry {
        entry_id: row.get(0)?,
        conversation_id: row.get(1)?,
        kind: OutboxKind::from_i64(row.get(2)?),
        state: OutboxState::from_i64(row.get(3)?).unwrap_or(OutboxState::Failed),
        created_at: row.get(4)?,
        queued_at: row.get(5)?,
        attempts: row.get(6)?,
        item_id: row.get(7)?,
        client_token: row.get(8)?,
        failure_reason: row.get(9)?,
        payload: row.get(10)?,
    })
}

fn entries(conn: &Connection, tail: &str, binds: &[&dyn rusqlite::ToSql]) -> Result<Vec<OutboxEntry>> {
    let mut statement = conn.prepare_cached(&format!("SELECT {COLUMNS} FROM outbox {tail}"))?;
    let rows = statement.query_map(binds, entry_from_row)?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// `sender`: `None` for this device's own events; otherwise the conversation a peer's frame arrived on, which must
/// own the entry, so one friend's ACK never marks another friend's message delivered.
fn apply(conn: &Connection, entry_id: &str, event: OutboxEvent, sender: Option<&str>, now: f64) -> Result<()> {
    let Some(entry) = entries(conn, "WHERE entry_id = ?1", &[&entry_id])?.pop() else {
        return Err(StoreError::NotFound);
    };
    if entry.failure_reason.as_deref() == Some(WITHDRAWN) {
        return Err(StoreError::Stale);
    }
    if sender.is_some_and(|sender| sender.is_empty() || sender != entry.conversation_id) {
        return Err(StoreError::Invalid("not this friend's entry"));
    }
    let next = event.next_state(entry.state);
    let counts = event == OutboxEvent::Written && entry.state.live();
    if next == entry.state && !counts {
        return Ok(());
    }
    let reason = if next == OutboxState::Failed { event.failure_reason() } else { None };
    let restart = event == OutboxEvent::Retry && next == OutboxState::Queued;
    conn.execute(
        "UPDATE outbox SET state = ?1, attempts = attempts + ?2, failure_reason = ?3, \
         queued_at = CASE WHEN ?4 THEN ?5 ELSE queued_at END, updated_at = ?5 WHERE entry_id = ?6",
        params![next as i64, i64::from(counts), reason, restart, now, entry_id],
    )?;
    let (Some(transfer), true) = (entry.item_id.as_deref(), entry.kind == OutboxKind::Offer && next != entry.state)
    else {
        return Ok(());
    };
    let follow = match next {
        OutboxState::Delivered => Some((TransferEvent::OfferDelivered, None)),
        OutboxState::Failed => Some((TransferEvent::Failed, reason)),
        _ if restart => Some((TransferEvent::Retry, None)),
        _ => None,
    };
    if let Some((transfer_event, reason)) = follow {
        // A transfer that has moved on (accepted before the offer's ACK, cancelled meanwhile) simply does not follow.
        match move_transfer(conn, transfer, transfer_event, reason) {
            Ok(_) | Err(StoreError::Stale) | Err(StoreError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

// Retain the client token and original ids for idempotent replay of a send intent. A receipt is
// terminal, never a retry candidate or a syncable job, and goes away with the corresponding history.
pub(super) const WITHDRAWN: &str = "withdrawn_here";

pub(super) fn withdraw(conn: &Connection, item: &str, conversation: &str, kind: OutboxKind) -> Result<()> {
    conn.execute(
        "UPDATE outbox SET state = ?1, failure_reason = ?2, payload = NULL, updated_at = ?3
         WHERE item_id = ?4 AND conversation_id = ?5 AND kind = ?6 AND state IN (0,1,2)",
        params![OutboxState::Failed as i64, WITHDRAWN, unix_now(), item, conversation, kind as i64],
    )?;
    Ok(())
}

// Offers use their transfer row for live delivery, so their opaque, device-local outbox payload is free to
// record that a relay may hold the entire file. This must outlive a disconnect or process restart, including
// the interval between dispatching the last chunk and receiving the relay's response.
const MAILBOX_FINAL: &[u8] = b"SZFriends mailbox final v1";

pub(super) fn mailbox_final(conn: &Connection, transfer_id: &str) -> Result<bool> {
    Ok(conn.often(
        "SELECT EXISTS(SELECT 1 FROM outbox WHERE item_id = ?1 AND kind = ?2 AND payload = ?3)",
        params![transfer_id, OutboxKind::Offer as i64, MAILBOX_FINAL],
        |row| row.get(0),
    )?)
}

impl Store {
    /// Whether a queued offer's last mailbox window may already have left this device.
    pub fn mailbox_may_hold_file(&self, transfer_id: &str) -> Result<bool> {
        mailbox_final(&self.conn, transfer_id)
    }

    /// The dispatch fence for the first and final upload windows. Serialize with cancellation. Re-read the
    /// entry rather than trusting a request staged before an asynchronous seal or rate-limit delay.
    pub fn mark_mailbox_write(&mut self, entry_id: &str, final_window: bool) -> Result<()> {
        if self.in_batch() {
            return Err(StoreError::Stale); // a savepoint alone is not durable
        }
        self.write(|conn| {
            let entry = entries(conn, "WHERE entry_id = ?1", &[&entry_id])?.pop().ok_or(StoreError::Stale)?;
            // A small file goes to the host as well after its offer was confirmed, until they have the file.
            let offered = entry.kind == OutboxKind::Offer && entry.state == OutboxState::Delivered;
            if !entry.state.live() && !offered {
                return Err(StoreError::Stale);
            }
            if entry.kind == OutboxKind::Change {
                return apply(conn, entry_id, OutboxEvent::Written, None, unix_now());
            }
            let id = entry.item_id.as_deref().ok_or(StoreError::Stale)?;
            match entry.kind {
                OutboxKind::Offer => {
                    let record = load(conn, id)?.ok_or(StoreError::Stale)?;
                    if !record.outgoing
                        || record.conversation_id != entry.conversation_id
                        || !matches!(record.state, TransferState::Queued | TransferState::Offered | TransferState::Sending)
                    {
                        return Err(StoreError::Stale);
                    }
                    if final_window {
                        if entry.payload.as_deref().is_some_and(|p| p != MAILBOX_FINAL) {
                            return Err(StoreError::Stale);
                        }
                        conn.execute(
                            "UPDATE outbox SET payload = ?1 WHERE entry_id = ?2",
                            params![MAILBOX_FINAL, entry_id],
                        )?;
                    }
                }
                OutboxKind::Group => super::groups::authorize(conn, &entry)?,
                OutboxKind::Message => {
                    let live: bool = conn.often(
                        "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND item_id = ?2
                         AND direction = ?3 AND kind = ?4 AND cancelled = 0)",
                        params![entry.conversation_id, id, Direction::Outgoing as i64, ItemKind::Message as i64],
                        |row| row.get(0),
                    )?;
                    if !live {
                        return Err(StoreError::Stale);
                    }
                }
                _ => return Err(StoreError::Stale),
            }
            if entry.attempts == 0 || entry.state != OutboxState::Sending {
                apply(conn, entry_id, OutboxEvent::Written, None, unix_now())?;
            }
            Ok(())
        })
    }

    /// The entry and the history item it delivers, in one transaction. New entries start Queued; an existing id is
    /// refused (Constraint).
    pub fn enqueue(&mut self, entry: &OutboxEntry, item: Option<&Item>) -> Result<OutboxEntry> {
        self.enqueue_with(entry, item, |_| Ok(()))
    }

    /// Commit the requested withdrawal and stop retrying the original in one write.
    /// Keep the original history row for the connector's actual outcome.
    pub fn enqueue_linked_withdrawal(&mut self, entry: &OutboxEntry, item: &Item, original: &str) -> Result<OutboxEntry> {
        if self.in_batch() || entry.kind != OutboxKind::Message {
            return Err(StoreError::Stale);
        }
        let peer = &entry.conversation_id;
        self.enqueue_with(entry, Some(item), |conn| {
            let known: bool = conn.often(
                "SELECT EXISTS(SELECT 1 FROM outbox WHERE conversation_id=?1 AND item_id=?2 AND kind=?3)",
                params![peer, original, OutboxKind::Message as i64], |row| row.get(0),
            )?;
            if !known {
                return Err(StoreError::Stale);
            }
            withdraw(conn, original, peer, OutboxKind::Message)
        })
    }

    fn enqueue_with(
        &mut self, entry: &OutboxEntry, item: Option<&Item>, finish: impl FnOnce(&Connection) -> Result<()>,
    ) -> Result<OutboxEntry> {
        let valid = is_valid_identifier(&entry.entry_id)
            && is_valid_identifier(&entry.conversation_id)
            && entry.item_id.as_deref().is_none_or(is_valid_identifier)
            && entry.client_token.as_ref().is_none_or(|t| !t.is_empty() && t.len() <= 64);
        if !valid {
            return Err(StoreError::Invalid("bad outbox entry"));
        }
        self.write(|conn| {
            if let Some(item) = item {
                insert_item(conn, item)?;
            }
            let known: i64 = conn.often(
                "SELECT count(*) FROM friends WHERE conversation_id = ?1",
                [&entry.conversation_id],
                |r| r.get(0),
            )?;
            if known == 0 {
                return Err(StoreError::NotFound);
            }
            conn.execute(
                &format!("INSERT INTO outbox ({COLUMNS}, updated_at) VALUES (?1,?2,?3,?4,?5,?5,0,?6,?7,NULL,?8,?9)"),
                params![
                    entry.entry_id,
                    entry.conversation_id,
                    entry.kind as i64,
                    OutboxState::Queued as i64,
                    entry.created_at,
                    entry.item_id,
                    entry.client_token,
                    entry.payload,
                    unix_now()
                ],
            )?;
            finish(conn)?;
            Ok(OutboxEntry {
                state: OutboxState::Queued,
                queued_at: entry.created_at,
                attempts: 0,
                failure_reason: None,
                ..entry.clone()
            })
        })
    }

    pub fn outbox_entry(&self, entry_id: &str) -> Result<Option<OutboxEntry>> {
        Ok(entries(&self.conn, "WHERE entry_id = ?1 AND failure_reason IS NOT ?2", &[&entry_id, &WITHDRAWN])?.pop())
    }

    /// Every entry one intent created, oldest first.
    pub fn outbox_entries_with_client_token(&self, token: &str) -> Result<Vec<OutboxEntry>> {
        entries(&self.conn, "WHERE client_token = ?1 ORDER BY created_at, entry_id", &[&token])
    }

    /// Whether the token belongs to this conversation. Refuse reuse across chats so older readers
    /// that look up only the token still see at most one conversation.
    pub fn has_direct_send(&self, conversation: &str, token: &str) -> Result<bool> {
        let (first, last): (Option<String>, Option<String>) = self.conn.often(
            "SELECT min(conversation_id),max(conversation_id) FROM outbox WHERE client_token=?1 AND kind IN (?2,?3)",
            params![token, OutboxKind::Message as i64, OutboxKind::Offer as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        match (first.as_deref(), last.as_deref()) {
            (None, None) => Ok(false),
            (Some(first), Some(last)) if first == conversation && last == conversation => Ok(true),
            _ => Err(StoreError::Stale),
        }
    }

    /// The history of older sends for which only their token-bearing entries are available.
    pub fn direct_send_entries(&self, conversation: &str, token: &str) -> Result<Vec<OutboxEntry>> {
        entries(
            &self.conn,
            "WHERE conversation_id=?1 AND client_token=?2 AND kind IN (?3,?4) ORDER BY created_at, entry_id",
            &[&conversation, &token, &(OutboxKind::Message as i64), &(OutboxKind::Offer as i64)],
        )
    }

    /// Store the exact reply as part of the send's savepoint. Its outbox anchor owns the lifetime.
    pub fn keep_direct_send_reply(&mut self, conversation: &str, token: &str, reply: &str) -> Result<()> {
        self.write(|conn| {
            // Rust-only local metadata. Older readers ignore the extra table and still delete its anchors.
            conn.execute_batch("CREATE TABLE IF NOT EXISTS local_send_replies(
                entry_id TEXT PRIMARY KEY NOT NULL REFERENCES outbox(entry_id) ON DELETE CASCADE,
                reply TEXT NOT NULL) WITHOUT ROWID;")?;
            let inserted = conn.execute(
                "INSERT INTO local_send_replies(entry_id,reply)
                 SELECT entry_id,?1 FROM outbox WHERE conversation_id=?2 AND client_token=?3 AND kind IN (?4,?5)",
                params![reply, conversation, token, OutboxKind::Message as i64, OutboxKind::Offer as i64],
            )?;
            if inserted != 1 {
                return Err(StoreError::Invalid("send reply needs one outbox anchor"));
            }
            Ok(())
        })
    }

    /// No table or no row means a legacy press. Report read errors separately from missing data.
    pub fn direct_send_reply(&self, conversation: &str, token: &str) -> Result<Option<String>> {
        let exists: bool = self.conn.often(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='local_send_replies')",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        Ok(self.conn.query_row(
            "SELECT r.reply FROM local_send_replies r JOIN outbox o ON o.entry_id=r.entry_id
             WHERE o.conversation_id=?1 AND o.client_token=?2 AND o.kind IN (?3,?4)",
            params![conversation, token, OutboxKind::Message as i64, OutboxKind::Offer as i64],
            |row| row.get(0),
        ).optional()?)
    }

    /// Queued, Connecting and Sending entries for one friend, oldest first: what to send when a session goes live.
    pub fn pending_outbox(&self, conversation_id: &str) -> Result<Vec<OutboxEntry>> {
        entries(
            &self.conn,
            "WHERE conversation_id = ?1 AND state IN (0, 1, 2) ORDER BY created_at, entry_id",
            &[&conversation_id],
        )
    }

    /// This device's own event (route found, written, session lost, Try again...).
    pub fn apply_outbox_event(&mut self, entry_id: &str, event: OutboxEvent) -> Result<()> {
        let now = unix_now();
        self.write(|conn| apply(conn, entry_id, event, None, now))
    }

    /// The same event for many entries, in one transaction: a backlog costs one flush of the disk, not one for each.
    /// An entry that cannot take it (withdrawn or gone meanwhile) stays as it is.
    pub fn apply_outbox_events<'a>(
        &mut self,
        entry_ids: impl IntoIterator<Item = &'a String>,
        event: OutboxEvent,
    ) -> Result<()> {
        let now = unix_now();
        self.write(|conn| {
            for entry_id in entry_ids {
                match apply(conn, entry_id, event, None, now) {
                    Ok(()) | Err(StoreError::NotFound | StoreError::Stale) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        })
    }

    /// The entries waiting for one friend that import an older message of a linked app (plugins/PROTOCOL.md,
    /// `history`): anything new goes ahead of them. Their order among themselves says nothing to the receiver.
    pub fn history_waiting(&self, conversation_id: &str) -> Result<HashSet<String>> {
        let sql = format!("SELECT o.entry_id FROM outbox o JOIN messages m ON m.conversation_id = o.conversation_id \
                   AND m.item_id = o.item_id WHERE o.conversation_id = ?1 AND o.state IN (0, 1, 2) AND o.kind = ?2 \
                   AND {}", super::linked::says_sql(&["\"history\":true"]));
        let mut query = self.conn.prepare_cached(&sql)?;
        let rows = query.query_map(params![conversation_id, OutboxKind::Message as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// An event a peer caused (an ACK, a refusal), from the conversation the frame arrived on.
    pub fn apply_outbox_event_from(&mut self, entry_id: &str, event: OutboxEvent, conversation_id: &str) -> Result<()> {
        let now = unix_now();
        self.write(|conn| apply(conn, entry_id, event, Some(conversation_id), now))
    }

    /// Withdraws an outgoing message still Queued or Connecting and never written, retiring its entry and marking the
    /// history item cancelled in one transaction. Once written it may already be on the friend's device: Stale.
    pub fn cancel_message(&mut self, item_id: &str, conversation_id: &str) -> Result<()> {
        self.write(|conn| {
            let cancelled: Option<i64> = conn
                .often(
                    "SELECT cancelled FROM messages WHERE conversation_id = ?1 AND item_id = ?2 AND direction = ?3 \
                     AND kind = ?4",
                    params![conversation_id, item_id, Direction::Outgoing as i64, ItemKind::Message as i64],
                    |r| r.get(0),
                )
                .optional()?;
            match cancelled {
                None => return Err(StoreError::NotFound),
                Some(1) => return Ok(()),
                Some(_) => {}
            }
            let tail = "WHERE conversation_id = ?1 AND item_id = ?2 AND kind = ?3";
            let entry = entries(conn, tail, &[&conversation_id, &item_id, &(OutboxKind::Message as i64)])?.pop();
            let Some(entry) = entry.filter(|e| matches!(e.state, OutboxState::Queued | OutboxState::Connecting)) else {
                return Err(StoreError::Stale);
            };
            if entry.attempts > 0 {
                return Err(StoreError::Stale);
            }
            withdraw(conn, item_id, conversation_id, OutboxKind::Message)?;
            conn.execute(
                "UPDATE messages SET cancelled = 1 WHERE conversation_id = ?1 AND item_id = ?2",
                [conversation_id, item_id],
            )?;
            Ok(())
        })
    }

    /// Fails every entry still unsent 30 days after it was queued, and returns them.
    pub fn expire_outbox(&mut self, now: f64) -> Result<Vec<OutboxEntry>> {
        let cutoff = now - OUTBOX_EXPIRY_SECONDS;
        // An empty sweep needs no writer lock or store-generation change.
        if !self.in_batch()
            && matches!(
                self.conn.often(
                    "SELECT EXISTS(SELECT 1 FROM outbox WHERE state IN (0, 1, 2) AND queued_at <= ?1)",
                    [cutoff],
                    |row| row.get::<_, bool>(0),
                ),
                Ok(false)
            )
        {
            return Ok(Vec::new());
        }
        self.write(|conn| {
            let due = entries(
                conn,
                "WHERE state IN (0, 1, 2) AND queued_at <= ?1 ORDER BY created_at, entry_id",
                &[&cutoff],
            )?;
            let mut expired = Vec::new();
            for entry in due {
                apply(conn, &entry.entry_id, OutboxEvent::Expired, None, now)?;
                expired.extend(entries(conn, "WHERE entry_id = ?1", &[&entry.entry_id])?);
            }
            Ok(expired)
        })
    }
}
