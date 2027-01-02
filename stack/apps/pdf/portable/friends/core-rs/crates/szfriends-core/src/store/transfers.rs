//! Transfers (`SZFriendsTransfers.h`): the state machine, the rows, outgoing snapshots, offers and the other side's
//! answers. Everything a peer names is checked against the conversation it came from, which must own the transfer.
//! Resume restarts from the recipient's verified byte count, bound to offer id, sender, recipient and digest; the same
//! mechanism moves a transfer between routes. The receiving side's files are `receive.rs`.

use std::collections::HashSet;
use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::people::{insert_item, person_where, Direction, Item, ItemKind, Relation};
use super::transfer_files::{create_staging_file, file_digest, sanitized_file_name, snapshot};
pub use super::transfer_states::{TransferEvent, TransferState};
use super::{is_valid_identifier, new_identifier, unix_now, Result, Store, StoreError};

/// PROTOCOL.md sizes are JSON integers: 2^53 - 1.
pub const MAX_FILE_SIZE: u64 = (1 << 53) - 1;
pub const MAX_NAME_BYTES: usize = 1024;
pub const MAX_PENDING_OFFERS: i64 = 200;
pub const FAILURE_DIGEST_MISMATCH: &str = "digest_mismatch";

#[derive(Clone, Debug, PartialEq)]
pub struct TransferRecord {
    /// The offer id, 128 random bits as hex.
    pub transfer_id: String,
    pub conversation_id: String,
    pub outgoing: bool,
    pub state: TransferState,
    pub file_name: String,
    pub uniform_type: Option<String>,
    pub size: u64,
    /// BLAKE2b-256 of the whole file, carried in OFFER and checked after DONE.
    pub digest: [u8; 32],
    /// Resume point: bytes written, fsynced and committed.
    pub verified_bytes: u64,
    pub staged_path: Option<PathBuf>,
    pub received_path: Option<PathBuf>,
    pub failure_reason: Option<String>,
    /// Outgoing: the file the person chose, and its modification time (nanoseconds since 1970) when it was
    /// snapshotted. While it is unchanged this device still holds the file's bytes after the snapshot is gone
    /// (ADR 0016). Never synced.
    pub source_path: Option<PathBuf>,
    pub source_mtime_ns: i64,
}

const COLUMNS: &str = "transfer_id, conversation_id, outgoing, state, file_name, uniform_type, size, digest, \
                       verified_bytes, staged_path, received_path, failure_reason, source_path, source_mtime_ns";

fn record_from_row(row: &Row) -> rusqlite::Result<TransferRecord> {
    let digest: Vec<u8> = row.get(7)?;
    Ok(TransferRecord {
        transfer_id: row.get(0)?,
        conversation_id: row.get(1)?,
        outgoing: row.get::<_, i64>(2)? != 0,
        state: TransferState::from_i64(row.get(3)?).unwrap_or(TransferState::Failed),
        file_name: row.get(4)?,
        uniform_type: row.get(5)?,
        size: row.get::<_, i64>(6)?.max(0) as u64,
        digest: digest.try_into().unwrap_or([0; 32]),
        verified_bytes: row.get::<_, i64>(8)?.max(0) as u64,
        staged_path: row.get::<_, Option<String>>(9)?.map(PathBuf::from),
        received_path: row.get::<_, Option<String>>(10)?.map(PathBuf::from),
        failure_reason: row.get(11)?,
        source_path: row.get::<_, Option<String>>(12)?.map(PathBuf::from),
        source_mtime_ns: row.get::<_, Option<i64>>(13)?.unwrap_or(0),
    })
}

pub(super) fn rows(conn: &Connection, tail: &str, binds: &[&dyn rusqlite::ToSql]) -> Result<Vec<TransferRecord>> {
    let mut statement = conn.prepare_cached(&format!("SELECT {COLUMNS} FROM transfers {tail}"))?;
    let records = statement.query_map(binds, record_from_row)?;
    Ok(records.collect::<std::result::Result<_, _>>()?)
}

pub(super) fn load(conn: &Connection, transfer_id: &str) -> Result<Option<TransferRecord>> {
    Ok(rows(conn, "WHERE transfer_id = ?1", &[&transfer_id])?.pop())
}

pub(super) fn insert(conn: &Connection, record: &TransferRecord, partial: Option<&str>) -> Result<()> {
    if !is_valid_identifier(&record.transfer_id)
        || !is_valid_identifier(&record.conversation_id)
        || record.size > MAX_FILE_SIZE
    {
        return Err(StoreError::Invalid("bad transfer record"));
    }
    let now = unix_now();
    conn.execute(
        &format!(
            "INSERT INTO transfers ({COLUMNS}, partial_path, created_at, updated_at) \
                  VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?16)"
        ),
        params![
            record.transfer_id,
            record.conversation_id,
            record.outgoing,
            record.state as i64,
            record.file_name,
            record.uniform_type,
            record.size as i64,
            record.digest.to_vec(),
            record.verified_bytes as i64,
            record.staged_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            record.received_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            record.failure_reason,
            record.source_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            record.source_path.as_ref().map(|_| record.source_mtime_ns),
            partial,
            now
        ],
    )?;
    Ok(())
}

/// One state-machine event; Stale when it does not apply, so a late or replayed answer changes nothing.
pub(super) fn apply_event(
    conn: &Connection,
    transfer_id: &str,
    event: TransferEvent,
    reason: Option<&str>,
) -> Result<TransferState> {
    let record = load(conn, transfer_id)?.ok_or(StoreError::NotFound)?;
    let next = event.next_state(record.outgoing, record.state);
    if next == record.state {
        return Err(StoreError::Stale);
    }
    let reason = if next == TransferState::Failed { reason } else { None };
    conn.execute(
        "UPDATE transfers SET state = ?1, failure_reason = ?2, updated_at = ?3 WHERE transfer_id = ?4",
        params![next as i64, reason, unix_now(), transfer_id],
    )?;
    // Every state change passes here: an offer that ended without its file loses its preview with it.
    if matches!(next, TransferState::Declined | TransferState::Cancelled | TransferState::Failed)
        && matches!(record.state, TransferState::Queued | TransferState::Offered | TransferState::WaitingForYou)
    {
        let name: Option<String> = conn
            .query_row("SELECT png_name FROM transfer_thumbnails WHERE transfer_id = ?1", [transfer_id], |r| r.get(0))
            .optional()?;
        conn.execute("DELETE FROM transfer_thumbnails WHERE transfer_id = ?1", [transfer_id])?;
        // Unlinked at once rather than after the commit (`SZFriendsThumbnailRowsAfterTransferEvent`): a rolled-back
        // row names a missing file, shown as no picture; a picture of a declined document never outlives the decline.
        let directory = conn.path().and_then(|db| std::path::Path::new(db).parent().map(|d| d.join("thumbnails")));
        if let (Some(directory), Some(name)) = (directory, name.filter(|n| super::media::is_thumbnail_name(n))) {
            let _ = std::fs::remove_file(directory.join(name));
        }
    }
    Ok(next)
}

pub(super) fn set_column(
    conn: &Connection,
    transfer_id: &str,
    column: &str,
    value: &dyn rusqlite::ToSql,
) -> Result<()> {
    const ALLOWED: [&str; 9] = [
        "received_at",
        "received_via",
        "verified_bytes",
        "staged_path",
        "partial_path",
        "final_path",
        "publishing",
        "received_path",
        "failure_reason",
    ];
    if !ALLOWED.contains(&column) {
        return Err(StoreError::Invalid("unknown column"));
    }
    let sql = format!("UPDATE transfers SET {column} = ?1, updated_at = ?2 WHERE transfer_id = ?3");
    conn.execute(&sql, params![value, unix_now(), transfer_id])?;
    Ok(())
}

/// The transfer only when `conversation_id` owns it: the lookup for an id a peer named.
pub(super) fn owned(
    conn: &Connection,
    transfer_id: &str,
    conversation_id: &str,
    outgoing: bool,
) -> Result<TransferRecord> {
    match load(conn, transfer_id)? {
        Some(record)
            if !conversation_id.is_empty()
                && record.conversation_id == conversation_id
                && record.outgoing == outgoing =>
        {
            Ok(record)
        }
        _ => Err(StoreError::Invalid("not this friend's transfer")),
    }
}

/// The routes transfers.route_bytes names, in the routes' fixed order (same Wi-Fi, direct Wi-Fi, Internet, Bluetooth,
/// relay), as the helper's `SZFriendsRouteBytesJSON`.
const ROUTE_NAMES: [&str; 5] = ["lan", "p2p_wifi", "internet", "bluetooth", "relay"];

fn route_bytes_clean(route_bytes: impl IntoIterator<Item = (String, u64)>) -> Vec<(String, u64)> {
    let mut clean: Vec<(String, u64)> = Vec::new();
    for (name, bytes) in route_bytes {
        if bytes == 0 || !ROUTE_NAMES.contains(&name.as_str()) {
            continue;
        }
        match clean.iter_mut().find(|(n, _)| *n == name) {
            Some((_, total)) => *total = total.saturating_add(bytes),
            None => clean.push((name, bytes)),
        }
    }
    clean.sort_by_key(|(name, _)| ROUTE_NAMES.iter().position(|n| n == name));
    clean
}

/// `{"bluetooth":212992,"lan":17825792}`, keys sorted as the helper writes them; None when nothing is left.
fn route_bytes_json(route_bytes: &[(String, u64)]) -> Option<String> {
    let clean = route_bytes_clean(route_bytes.iter().cloned());
    if clean.is_empty() {
        return None;
    }
    let map: std::collections::BTreeMap<String, u64> = clean.into_iter().collect();
    serde_json::to_string(&map).ok()
}

fn route_bytes_from_json(json: &str) -> Vec<(String, u64)> {
    if json.len() >= 1024 {
        return Vec::new();
    }
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    route_bytes_clean(map.into_iter().filter_map(|(name, value)| {
        let bytes = value.as_u64().or_else(|| value.as_f64().filter(|b| *b >= 1.0).map(|b| b as u64))?;
        Some((name, bytes))
    }))
}

impl Store {
    pub fn transfer(&self, transfer_id: &str) -> Result<Option<TransferRecord>> {
        load(&self.conn, transfer_id)
    }

    /// Inbound transfers still Receiving: on every new session the recipient sends PROGRESS for each.
    pub fn unfinished_incoming_transfers(&self, conversation_id: &str) -> Result<Vec<TransferRecord>> {
        rows(
            &self.conn,
            "WHERE conversation_id = ?1 AND outgoing = 0 AND state = ?2 ORDER BY created_at",
            &[&conversation_id, &(TransferState::Receiving as i64)],
        )
    }

    /// Whether a file this friend offered since `since`, Unix seconds, still waits for the person here.
    pub fn file_offered_since(&self, conversation_id: &str, since: f64) -> Result<bool> {
        let sql = format!(
            "SELECT EXISTS(SELECT 1 FROM transfers WHERE conversation_id=?1 AND outgoing=0 AND state=?2 AND created_at>=?3 AND {})",
            super::groups::files::hidden(&self.conn)
        );
        let waiting = TransferState::WaitingForYou as i64;
        Ok(self.conn.query_row(&sql, params![conversation_id, waiting, since], |r| r.get(0))?)
    }

    /// The files this friend sent that arrived here (Received) since `since`, Unix seconds, newest first, at most
    /// `limit`: what a new session with them confirms again (ADR 0001, Corrections, Received files confirmed again).
    pub fn recently_received_incoming(
        &self,
        conversation_id: &str,
        since: f64,
        limit: i64,
    ) -> Result<Vec<TransferRecord>> {
        rows(
            &self.conn,
            "WHERE conversation_id = ?1 AND outgoing = 0 AND state = ?2 AND updated_at >= ?3 \
             ORDER BY updated_at DESC LIMIT ?4",
            &[&conversation_id, &(TransferState::Received as i64), &since, &limit],
        )
    }

    /// Binds a file to an immutable snapshot in `outgoing/` before offering it, and records the transfer as Queued.
    pub fn stage_outgoing_file(
        &mut self,
        source: &std::path::Path,
        display_name: Option<&str>,
        conversation_id: &str,
    ) -> Result<TransferRecord> {
        let directory = self.state_dir().join("outgoing");
        super::transfer_files::ensure_private_directory(&directory)?;
        let transfer_id = new_identifier();
        let staged = directory.join(&transfer_id);
        // Before the copy, so a change during it shows later.
        let source_mtime_ns = super::transfer_files::modified_ns(source);
        let (size, digest, tree) = snapshot(source, &staged).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => StoreError::FileMissing,
            _ => StoreError::from(e),
        })?;
        let name =
            display_name.map(str::to_owned).or_else(|| source.file_name().map(|n| n.to_string_lossy().into_owned()));
        let record = TransferRecord {
            transfer_id,
            conversation_id: conversation_id.to_owned(),
            outgoing: true,
            state: TransferState::Queued,
            file_name: sanitized_file_name(name.as_deref().unwrap_or_default()),
            uniform_type: None,
            size,
            digest,
            verified_bytes: 0,
            staged_path: Some(staged.clone()),
            received_path: None,
            failure_reason: None,
            source_path: std::path::absolute(source).ok(),
            source_mtime_ns,
        };
        let result = self.write(|conn| {
            insert(conn, &record, None)?;
            let now = unix_now();
            let item = Item {
                item_id: record.transfer_id.clone(),
                conversation_id: record.conversation_id.clone(),
                kind: ItemKind::Transfer,
                direction: Direction::Outgoing,
                text: None,
                transfer_id: Some(record.transfer_id.clone()),
                sent_at: now,
                received_at: now,
                via_assistant: false,
            };
            insert_item(conn, &item).map(|_| ())
        });
        if let (Ok(()), Some(hashed)) = (&result, tree) {
            let geometry = crate::transfer::Geometry::for_size(size).expect("hashed by blocks");
            let header = crate::transfer::sidecar::Header { geometry, root: hashed.root, digest };
            let tree = crate::transfer::sidecar::SenderTree { header, leaves: hashed.leaves };
            super::blocks::write_tree_cache(&self.sender_tree_path(&record.transfer_id), &tree);
        }
        if result.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        result.map(|()| record)
    }

    /// An OFFER from a friend, with its history item, in one transaction; refused for anyone who is not an unblocked
    /// friend or an offer out of limits. Idempotent by offer id within the conversation; an id that matches, ignoring
    /// case, another transfer is refused.
    #[allow(clippy::too_many_arguments)]
    pub fn record_incoming_offer(
        &mut self,
        transfer_id: &str,
        conversation_id: &str,
        name: &str,
        uniform_type: Option<&str>,
        size: u64,
        digest: &[u8; 32],
        sent_at: f64,
    ) -> Result<TransferRecord> {
        if name.is_empty() || name.len() > MAX_NAME_BYTES || size > MAX_FILE_SIZE {
            return Err(StoreError::Invalid("offer out of limits"));
        }
        self.write(|conn| {
            let person = person_where(conn, "conversation_id = ?1", &conversation_id)?;
            if person.is_none_or(|p| p.relation != Relation::Friend) {
                return Err(StoreError::Invalid("offers come only from friends"));
            }
            let same = rows(conn, "WHERE transfer_id = ?1 COLLATE NOCASE", &[&transfer_id])?;
            if let Some(existing) = same.first() {
                if existing.transfer_id == transfer_id
                    && existing.conversation_id == conversation_id
                    && !existing.outgoing
                {
                    return Ok(existing.clone());
                }
                return Err(StoreError::Invalid("offer id taken"));
            }
            let pending: i64 = conn.query_row(
                "SELECT count(*) FROM transfers WHERE conversation_id = ?1 AND outgoing = 0 AND state = ?2",
                params![conversation_id, TransferState::WaitingForYou as i64],
                |r| r.get(0),
            )?;
            if pending >= MAX_PENDING_OFFERS {
                return Err(StoreError::Invalid("too many unanswered offers"));
            }
            let record = TransferRecord {
                transfer_id: transfer_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                outgoing: false,
                state: TransferState::WaitingForYou,
                file_name: sanitized_file_name(name),
                uniform_type: uniform_type.map(str::to_owned),
                size,
                digest: *digest,
                verified_bytes: 0,
                staged_path: None,
                received_path: None,
                failure_reason: None,
                source_path: None,
                source_mtime_ns: 0,
            };
            insert(conn, &record, None)?;
            let item = Item {
                item_id: transfer_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                kind: ItemKind::Transfer,
                direction: Direction::Incoming,
                text: None,
                transfer_id: Some(transfer_id.to_owned()),
                sent_at,
                received_at: unix_now(),
                via_assistant: false,
            };
            insert_item(conn, &item)?;
            Ok(record)
        })
    }

    /// A friend's offer that reached another of our computers, known here only through sync and still waiting for
    /// an answer: recorded here as this computer's own offer (Waiting for you), so accepting it here asks the friend
    /// for the file on a session with this computer. The history item came with sync; it is added only if absent.
    pub fn adopt_synced_offer(&mut self, transfer_id: &str) -> Result<TransferRecord> {
        self.write(|conn| {
            if let Some(existing) = load(conn, transfer_id)? {
                return Ok(existing);
            }
            let file = super::sync_files::sync_file(conn, transfer_id)?.ok_or(StoreError::NotFound)?;
            if file.outgoing || file.state != TransferState::WaitingForYou as i64 {
                return Err(StoreError::Stale);
            }
            let digest = <[u8; 32]>::try_from(file.digest.as_slice()).map_err(|_| StoreError::Invalid("bad digest"))?;
            let person = person_where(conn, "conversation_id = ?1", &file.conversation_id)?;
            if person.is_none_or(|p| p.relation != Relation::Friend) {
                return Err(StoreError::Invalid("offers come only from friends"));
            }
            let record = TransferRecord {
                transfer_id: file.transfer_id.clone(),
                conversation_id: file.conversation_id.clone(),
                outgoing: false,
                state: TransferState::WaitingForYou,
                file_name: sanitized_file_name(&file.file_name),
                uniform_type: file.uniform_type.clone(),
                size: file.size,
                digest,
                verified_bytes: 0,
                staged_path: None,
                received_path: None,
                failure_reason: None,
                source_path: None,
                source_mtime_ns: 0,
            };
            insert(conn, &record, None)?;
            let item = Item {
                item_id: file.item_id.clone().unwrap_or_else(|| file.transfer_id.clone()),
                conversation_id: file.conversation_id.clone(),
                kind: ItemKind::Transfer,
                direction: Direction::Incoming,
                text: None,
                transfer_id: Some(file.transfer_id.clone()),
                sent_at: file.created_at,
                received_at: unix_now(),
                via_assistant: false,
            };
            insert_item(conn, &item)?;
            Ok(record)
        })
    }

    /// This person accepts an offer: Receiving, with a fresh private staging file. The same file from the same friend,
    /// still here, is taken locally (ADR 0018 § 9.5); the sender is answered with the whole file durable and sends
    /// only DONE.
    pub fn accept_transfer(&mut self, transfer_id: &str) -> Result<()> {
        let held = self.held_file(transfer_id).and_then(|held| held.run());
        self.accept_transfer_with(transfer_id, held)
    }

    /// The same, with the copy that was made of a file already here, if there was one.
    pub fn accept_transfer_with(&mut self, transfer_id: &str, held: Option<super::HeldCopy>) -> Result<()> {
        let partial_directory = self.state_dir().join("received").join(".partial");
        let accepted = self.write(|conn| {
            let record = load(conn, transfer_id)?.ok_or(StoreError::NotFound)?;
            if record.outgoing || record.state != TransferState::WaitingForYou {
                return Err(StoreError::Stale);
            }
            let staging = match held.as_ref().and_then(|held| held.path()) {
                Some(copy) => copy.to_owned(),
                None => create_staging_file(&partial_directory)?,
            };
            set_column(conn, transfer_id, "partial_path", &staging.to_string_lossy().into_owned())?;
            if held.is_some() {
                set_column(conn, transfer_id, "verified_bytes", &(record.size as i64))?;
            }
            apply_event(conn, transfer_id, TransferEvent::Accepted, None).map(|_| ())
        });
        if let Some(held) = held.filter(|_| accepted.is_ok()) {
            self.receiving.take_held(transfer_id, held);
        }
        accepted
    }

    /// Their device acknowledged our OFFER.
    pub fn mark_offer_delivered(&mut self, transfer_id: &str, conversation_id: &str) -> Result<()> {
        self.write(|conn| {
            owned(conn, transfer_id, conversation_id, true)?;
            apply_event(conn, transfer_id, TransferEvent::OfferDelivered, None).map(|_| ())
        })
    }

    /// They answered our offer. Accepting continues from `offset` only for our own offer to this friend, with the
    /// offset within the file and the snapshot still hashing to the offered digest; a resend of the same acceptance
    /// (a new session resuming) is allowed while Sending.
    pub fn peer_answered_transfer(
        &mut self,
        transfer_id: &str,
        accepted: bool,
        offset: u64,
        conversation_id: &str,
    ) -> Result<TransferRecord> {
        let mut verified = std::mem::take(&mut self.receiving.verified_snapshots);
        let result = self.write(|conn| {
            let record = owned(conn, transfer_id, conversation_id, true)?;
            if !accepted {
                apply_event(conn, transfer_id, TransferEvent::Declined, None)?;
                return load(conn, transfer_id)?.ok_or(StoreError::NotFound);
            }
            let resuming = record.state == TransferState::Sending;
            if offset > record.size
                || (!resuming && TransferEvent::Accepted.next_state(true, record.state) == record.state)
            {
                return Err(StoreError::Stale);
            }
            if !snapshot_matches(&record, &mut verified) {
                return Err(StoreError::FileMissing);
            }
            if !resuming {
                apply_event(conn, transfer_id, TransferEvent::Accepted, None)?;
            }
            load(conn, transfer_id)?.ok_or(StoreError::NotFound)
        });
        self.receiving.verified_snapshots = verified;
        if matches!(result, Err(StoreError::FileMissing)) {
            self.copy_gone(transfer_id)?;
        }
        result
    }

    /// Their device verified our file: Delivered, and the outgoing snapshot goes.
    pub fn peer_verified_transfer(&mut self, transfer_id: &str, conversation_id: &str) -> Result<()> {
        let staged = self.write(|conn| {
            let record = owned(conn, transfer_id, conversation_id, true)?;
            // Their device confirms a file it holds on a later session, and their answer was lost as well: it was
            // accepted, then delivered.
            if record.state == TransferState::Offered {
                apply_event(conn, transfer_id, TransferEvent::Accepted, None)?;
            }
            apply_event(conn, transfer_id, TransferEvent::Verified, None)?;
            // The preview was kept only to be sent before the file.
            conn.execute(
                "UPDATE transfer_thumbnails SET delivered = 1, qoi = NULL WHERE transfer_id = ?1 AND qoi IS NOT NULL",
                [transfer_id],
            )?;
            Ok(record.staged_path)
        })?;
        if let Some(path) = staged {
            let _ = std::fs::remove_file(path);
        }
        Ok(())
    }

    /// `failure`: nobody cancelled it, or nothing says that somebody did. A file on its way here counts as failed then.
    pub fn peer_cancelled_transfer(
        &mut self,
        transfer_id: &str,
        conversation_id: &str,
        failure: Option<&str>,
    ) -> Result<()> {
        self.write(|conn| {
            let record = load(conn, transfer_id)?.ok_or(StoreError::NotFound)?;
            if conversation_id.is_empty() || record.conversation_id != conversation_id {
                return Err(StoreError::Invalid("not this friend's transfer"));
            }
            let failure = failure.filter(|_| !record.outgoing && record.state == TransferState::Receiving);
            let event = if failure.is_some() { TransferEvent::Failed } else { TransferEvent::Cancelled };
            apply_event(conn, transfer_id, event, failure).map(|_| ())
        })?;
        self.receiving.forget(transfer_id);
        Ok(())
    }

    /// How the file went through (transfers.route_bytes, PROTOCOL.md § Fast transfers, Progress by route): the bytes
    /// each route carried for it, by the protocol's route names in the routes' fixed order; empty when none was kept
    /// (transfers that ended before schema v14).
    pub fn transfer_route_bytes(&self, transfer_id: &str) -> Result<Vec<(String, u64)>> {
        let json: Option<String> = self
            .conn
            .query_row("SELECT route_bytes FROM transfers WHERE transfer_id = ?1", [transfer_id], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(json.map(|j| route_bytes_from_json(&j)).unwrap_or_default())
    }

    /// Replaces what each route carried for the transfer; unknown routes and empty counts are left out.
    pub fn set_transfer_route_bytes(&mut self, transfer_id: &str, route_bytes: &[(String, u64)]) -> Result<()> {
        let json = route_bytes_json(route_bytes);
        self.write(|conn| {
            conn.execute(
                "UPDATE transfers SET route_bytes = ?1, updated_at = ?2 WHERE transfer_id = ?3",
                params![json, unix_now(), transfer_id],
            )?;
            Ok(())
        })
    }

    /// An outgoing transfer's snapshot, opened once for all its chunks.
    pub fn open_outgoing(&self, record: &TransferRecord) -> Result<super::disk::OutgoingFile> {
        let path = record.staged_path.as_ref().ok_or(StoreError::FileMissing)?;
        super::disk::OutgoingFile::open(path, record.size).map_err(|_| StoreError::FileMissing)
    }

    /// Reads `length` bytes at `offset` from an outgoing transfer's snapshot, for its next CHUNK.
    pub fn read_outgoing(&self, record: &TransferRecord, offset: u64, length: usize) -> Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let path = record.staged_path.as_ref().ok_or(StoreError::FileMissing)?;
        let mut file = std::fs::File::open(path).map_err(|_| StoreError::FileMissing)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut buffer = vec![0u8; length];
        file.read_exact(&mut buffer)?;
        Ok(buffer)
    }
}

/// The snapshot still hashes to the offered digest; checked once per run for each transfer.
fn snapshot_matches(record: &TransferRecord, verified: &mut HashSet<String>) -> bool {
    if verified.contains(&record.transfer_id) {
        return true;
    }
    let matches = record.staged_path.as_ref().and_then(|path| file_digest(path, u64::MAX).ok()) == Some(record.digest);
    if matches {
        verified.insert(record.transfer_id.clone());
    }
    matches
}
