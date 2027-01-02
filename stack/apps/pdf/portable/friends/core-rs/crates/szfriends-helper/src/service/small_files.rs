//! Stickers, voice messages, photos: files that arrive within the time of a message, on whatever line is left.
//!
//! Each goes as an offer, its answer, and the bytes, all between two devices that are connected. Once the offer was
//! confirmed, nothing else could bring the file: a connection that went silent then left "Waiting for … to accept" on
//! one side and a download that never moved on the other, while messages went through the host (27 December 2026). So a
//! small file that is not over there in the time a working connection takes goes to the host as well, as a message does.
//! Whichever arrives first counts, and the upload stops when a connection brought it.
//!
//! What the host has can no longer be cancelled. So a file goes there only once they took it, or where their device takes
//! such files by itself, as the last ones show. Where the person is asked first, it waits for their answer.

use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use szfriends_core::presentation::kind_of_file;
use szfriends_core::store::{unix_now, OutboxEntry, OutboxEvent, OutboxKind, OutboxState, TransferState};

use super::{unhex, State};

/// Photos as the apps make them, voice messages, stickers. A larger one waits for a connection.
pub(super) const SMALL: u64 = 4_000_000;
/// A connection has this long to bring it ...
const WAITS: f64 = 2.0;
/// ... and once it was taken, as long as its bytes need at this rate besides: they would only go twice.
const GOOD_LINE: f64 = 250_000.0;
/// The host keeps nothing for longer, and an older offer is no news.
const DAYS: f64 = 30.0 * 86_400.0;
const LOOK: Duration = Duration::from_millis(500);
const LOOK_ROWS: usize = 64;

/// Nobody reads a question and answers it in this time, with the file here besides.
const BY_ITSELF: f64 = 3.0;

/// What a device takes by itself if its person did not change that (auto_files.rs).
fn comes_by_itself(name: &str) -> bool {
    matches!(kind_of_file(name), "photo" | "voice")
}

/// Whether the friend's device took the last files of this kind without asking. Slow ones say nothing: the friend may
/// have been away.
fn takes_by_itself(conn: &Connection, conversation: &str) -> rusqlite::Result<bool> {
    let mut last = conn.prepare(
        "SELECT file_name,state,updated_at-created_at,size FROM transfers
         WHERE conversation_id=?1 AND outgoing=1 AND size<=?2 AND state IN (?3,?4) ORDER BY created_at DESC LIMIT 30",
    )?;
    let of = params![conversation, SMALL as i64, TransferState::Delivered as i64, TransferState::Declined as i64];
    let mut rows = last.query(of)?;
    while let Some(row) = rows.next()? {
        if !comes_by_itself(&row.get::<_, String>(0)?) {
            continue;
        }
        if row.get::<_, i64>(1)? == TransferState::Declined as i64 {
            return Ok(false);
        }
        // A sticker over Bluetooth takes a while.
        if row.get::<_, f64>(2)? <= BY_ITSELF + row.get::<_, i64>(3)?.min(200_000) as f64 / 50_000.0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Continue through previously queued offers even if the first batch fails the acceptance gates.
pub(super) struct WaitCursor {
    size: i64,
    queued_at: f64,
    entry: String,
    through: f64,
}

/// Offers they have not got whole yet and that a connection had its time for, the smallest first. `one`: only that entry.
fn waiting(
    conn: &Connection, one: Option<&str>, after: Option<&WaitCursor>,
) -> rusqlite::Result<(Vec<String>, Option<WaitCursor>)> {
    let now = unix_now();
    // A finite pass also lets newly queued, smaller offers take their place on the next pass.
    let through = after.map_or(now, |cursor| cursor.through);
    let mut waiting = conn.prepare(
        "SELECT o.entry_id,t.state,t.file_name,o.conversation_id,t.size,o.queued_at
         FROM transfers t JOIN outbox o ON o.conversation_id=t.conversation_id AND o.item_id=t.transfer_id
         WHERE t.outgoing=1 AND t.size<=?1 AND t.staged_path IS NOT NULL AND o.kind=?2 AND o.state IN (?3,?4)
           AND (t.state IN (?5,?6) AND o.queued_at<=?8-?9 OR t.state=?7 AND o.queued_at<=?8-?9-t.size/?10)
           AND o.queued_at>?8-?11 AND (?12 IS NULL OR o.entry_id=?12) AND o.queued_at<=?16
           AND (?13 IS NULL OR (t.size,o.queued_at,o.entry_id)>(?13,?14,?15))
         ORDER BY t.size, o.queued_at, o.entry_id LIMIT ?17",
    )?;
    let mut rows = waiting.query(
        params![
            SMALL as i64,
            OutboxKind::Offer as i64,
            OutboxState::Sending as i64,
            OutboxState::Delivered as i64,
            TransferState::Queued as i64,
            TransferState::Offered as i64,
            TransferState::Sending as i64,
            now,
            WAITS,
            GOOD_LINE,
            DAYS,
            one,
            after.map(|cursor| cursor.size),
            after.map(|cursor| cursor.queued_at),
            after.map(|cursor| cursor.entry.as_str()),
            through,
            LOOK_ROWS as i64 + 1,
        ],
    )?;
    let mut found = Vec::new();
    let mut friends = std::collections::HashMap::new();
    let mut next = None;
    let mut examined = 0;
    while let Some(row) = rows.next()? {
        if examined == LOOK_ROWS {
            return Ok((found, next));
        }
        examined += 1;
        let entry: String = row.get(0)?;
        if examined == LOOK_ROWS {
            next = Some(WaitCursor { size: row.get(4)?, queued_at: row.get(5)?, entry: entry.clone(), through });
        }
        let conversation: String = row.get(3)?;
        let taken = row.get::<_, i64>(1)? == TransferState::Sending as i64
            || comes_by_itself(&row.get::<_, String>(2)?)
                && *friends
                    .entry(conversation)
                    .or_insert_with_key(|conversation| takes_by_itself(conn, conversation).unwrap_or(false));
        if taken {
            found.push(entry);
        }
    }
    Ok((found, None))
}

/// Whether the host gets this file too, connected or not.
pub(super) fn waits(conn: &Connection, entry: &OutboxEntry) -> bool {
    entry.kind == OutboxKind::Offer
        && waiting(conn, Some(&entry.entry_id), None).is_ok_and(|(all, _)| !all.is_empty())
}

impl State {
    /// Small files a connection did not bring: to the host as well, the smallest first.
    pub(super) fn late_small_files(&mut self) {
        if self.sessions.small_files_looked.is_some_and(|at| at.elapsed() < LOOK) || !self.mailbox.takes_mail() {
            return;
        }
        self.sessions.small_files_looked = Some(Instant::now());
        let (files, after) = waiting(self.store.connection(), None, self.sessions.small_files_after.as_ref())
            .unwrap_or_default();
        self.sessions.small_files_after = after;
        for id in files {
            let Ok(Some(entry)) = self.store.outbox_entry(&id) else { continue };
            // A copy of a shared folder goes over a connection only.
            if entry.item_id.as_deref().is_none_or(|file| self.shares.sent_field(file).is_some()) {
                continue;
            }
            let Ok(Some(person)) = self.store.person_with_conversation(&entry.conversation_id) else { continue };
            self.mailbox.also_send_file(&person, entry);
        }
    }

    /// The host says that they have this file of ours: nothing more of it goes over a connection.
    pub(super) fn file_is_there(&mut self, transfer: &str, conversation: &str) -> bool {
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for &id in &ids {
            self.offer_answered(id, transfer);
        }
        let going = |s: &super::sessions::Session| {
            s.senders.contains_key(transfer) || s.block_senders.contains_key(transfer) || s.expecting.contains_key(transfer)
        };
        let on: Vec<u64> = ids.into_iter().filter(|id| self.sessions.map.get(id).is_some_and(going)).collect();
        if on.is_empty() {
            return self.store.peer_verified_transfer(transfer, conversation).is_ok();
        }
        on.into_iter().for_each(|id| self.transfer_acknowledged(id, transfer, conversation));
        true
    }

    /// The host brought all of a file that a connection is still bringing. A small one is taken from here: that
    /// connection may be silent, and nothing says when it ends. `false`: it is left to the connection.
    pub(super) fn take_from_host(&mut self, transfer: &str, size: u64) -> bool {
        if self.finishing.contains_key(transfer) {
            return false;
        }
        let live = |s: &super::sessions::Session| s.receivers.contains_key(transfer) || s.block_receivers.contains(transfer);
        if !self.sessions.map.values().any(live) {
            return true;
        }
        if size > SMALL {
            return false;
        }
        for session in self.sessions.map.values_mut() {
            session.receivers.remove(transfer);
            session.block_receivers.remove(transfer);
        }
        // The bytes go on from the durable prefix, as for a connection without blocks.
        self.store.drop_blocks(transfer);
        true
    }

    /// A small file of theirs that is here, or was taken from the connection because the host had all of it.
    pub(super) fn comes_by_host(&self, transfer: &str, conversation: &str) -> bool {
        let taken = |s| matches!(s, TransferState::Received | TransferState::Receiving);
        let record = self.store.transfer(transfer).ok().flatten();
        record.is_some_and(|r| !r.outgoing && r.conversation_id == conversation && r.size <= SMALL && taken(r.state))
    }

    /// The file is here, by the host: an answer that did not reach them yet is no use any more, and they hear at once
    /// that they need send nothing.
    pub(super) fn came_by_host(&mut self, transfer: &str, conversation: &str) {
        let answers: Vec<String> = self
            .store
            .pending_outbox(conversation)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| super::sessions::answer_transfer(e).as_deref() == Some(transfer))
            .map(|e| e.entry_id)
            .collect();
        for id in &answers {
            let _ = self.store.apply_outbox_event(id, OutboxEvent::Acknowledged);
        }
        for session in self.sessions.map.values_mut() {
            if session.expecting.get(transfer).is_some_and(|token| answers.contains(token)) {
                session.expecting.remove(transfer);
            }
            session.in_flight.retain(|token| !answers.contains(token));
        }
        if let (Some(id), Some(wire)) = (self.sessions.for_transfer(conversation, transfer), unhex(transfer)) {
            self.send_file_ack(id, &wire);
        }
    }
}
