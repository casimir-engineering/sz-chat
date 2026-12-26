//! What the person let into a friend's chat without comparing codes: with another key accepted, or with none when an item
//! came unsigned. A code compared later says nothing about it. While unsigned items are let in there is no code at all:
//! the friend's own device would show the same one, and whoever wrote the items would pass as verified.

use rusqlite::{params, Connection, OptionalExtension};

use super::requests::event;
use super::sync_records::SyncItem;
use super::{new_identifier, unix_now, Result, Store};

/// `static_pk`: the key in use from then on. `open`: that key proved itself on no live session since.
const TABLE: &str = "CREATE TABLE IF NOT EXISTS let_in(
  conversation_id TEXT NOT NULL REFERENCES friends(conversation_id) ON DELETE CASCADE, static_pk BLOB NOT NULL,
  unsigned INTEGER NOT NULL, since REAL NOT NULL, open INTEGER NOT NULL,
  PRIMARY KEY(conversation_id, static_pk, unsigned)) WITHOUT ROWID;";

/// The arguments of the events in the history, which the person's other devices read too.
const KEY: &str = "key";
const UNSIGNED: &str = "unsigned";
/// On `verified`: the chat holds what the compared key does not stand for.
pub const BEFORE: &str = "before";

type Key = [u8; 32];

/// On open. Once: whoever continued without a code under the first version that asked, and was not compared since.
pub(super) fn prepare(conn: &Connection) -> Result<()> {
    let exists = |name: &str| -> Result<bool> {
        let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)";
        Ok(conn.query_row(sql, [name], |r| r.get(0))?)
    };
    if exists("let_in")? {
        return Ok(());
    }
    super::sync_log::atomically(conn, |conn| {
        conn.execute_batch(TABLE)?;
        if exists("mailbox_keys")? {
            conn.execute(
                "INSERT INTO let_in(conversation_id, static_pk, unsigned, since, open) \
                 SELECT f.conversation_id, f.static_pk, 1, 0, 1 FROM friends f JOIN mailbox_keys k \
                 ON k.device_pk = f.identity_pk AND k.static_pk = f.static_pk \
                 WHERE k.signs_since IS NULL AND f.verified = 0 AND f.key_change_pending = 0 AND 'key_accepted' = \
                 (SELECT m.event_kind FROM messages m WHERE m.conversation_id = f.conversation_id AND m.kind = 2 \
                 AND m.event_kind IN ('key_accepted', 'key_changed', 'verified') ORDER BY m.seq DESC LIMIT 1)",
                [],
            )?;
        }
        Ok(())
    })
}

/// Whether unsigned items were let in under `key`, which proved itself on no live session since.
pub(super) fn unproven(conn: &Connection, conversation_id: &str, key: &[u8]) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM let_in WHERE conversation_id = ?1 AND static_pk = ?2 AND unsigned AND open)";
    Ok(conn.query_row(sql, params![conversation_id, key], |r| r.get(0))?)
}

fn keep(conn: &Connection, conversation_id: &str, key: &[u8], unsigned: bool, since: f64) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO let_in(conversation_id, static_pk, unsigned, since, open) VALUES(?1, ?2, ?3, ?4, ?3)",
        params![conversation_id, key, unsigned, since],
    )?;
    Ok(())
}

fn key_in_use(conn: &Connection, conversation_id: &str) -> Result<Option<Vec<u8>>> {
    let sql = "SELECT static_pk FROM friends WHERE conversation_id = ?1";
    Ok(conn.query_row(sql, [conversation_id], |r| r.get::<_, Option<Vec<u8>>>(0)).optional()?.flatten())
}

fn record(conn: &Connection, conversation_id: &str, kind: &str, arguments: &serde_json::Value) -> Result<()> {
    let now = unix_now();
    conn.execute(
        "INSERT INTO messages (conversation_id, item_id, kind, direction, event_kind, event_args, sent_at, received_at) \
         VALUES (?1, ?2, 2, 1, ?3, ?4, ?5, ?5)",
        params![conversation_id, new_identifier(), kind, arguments.to_string(), now],
    )?;
    let sql = "UPDATE friends SET last_interaction_at = max(last_interaction_at, ?1) WHERE conversation_id = ?2";
    conn.execute(sql, params![now, conversation_id])?;
    Ok(())
}

/// One of the person's other devices says so in the history. A code compared there with the key in use counts here as
/// well: that device let nobody compare before the key had proved itself. Not when this device already heard something
/// newer about the mark (`newest` false): a mark can be taken back with its key still in use. True when it marked them.
pub(super) fn synced(conn: &Connection, item: &SyncItem, newest: bool) -> Result<bool> {
    let argument = |name: &str| item.event_arguments.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let Some(key) = argument(KEY).and_then(|k| hex::decode(k).ok()).filter(|k| k.len() == 32) else { return Ok(false) };
    match item.event_kind.as_deref() {
        Some(event::KEY_ACCEPTED) => {
            let sql = "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND kind = 2 AND \
                 event_kind = 'verified' AND event_args IS NOT NULL AND sent_at >= ?2)";
            if !conn.query_row(sql, params![item.conversation_id, item.sent_at], |r| r.get::<_, bool>(0))? {
                keep(conn, &item.conversation_id, &key, argument(UNSIGNED).is_some(), item.sent_at)?;
            }
        }
        Some(event::VERIFIED) => {
            let sql = "DELETE FROM let_in WHERE conversation_id = ?1 AND since <= ?2";
            if newest && conn.execute(sql, params![item.conversation_id, item.sent_at])? > 0 {
                let sql = "UPDATE friends SET verified = 1, verified_at = ?1 WHERE conversation_id = ?2 \
                     AND static_pk = ?3 AND key_change_pending = 0";
                if conn.execute(sql, params![item.sent_at, item.conversation_id, key])? > 0 {
                    super::trust::verified_elsewhere(conn, &item.conversation_id, &key)?;
                    return Ok(true);
                }
            }
        }
        _ => {}
    }
    Ok(false)
}

/// Marks given since `since` were taken back. The history keeps that the person compared; without the key it marks the
/// friend on none of the person's devices that did not hear it yet.
pub(super) fn unmarked(conn: &Connection, conversation_id: &str, since: f64) -> Result<()> {
    let sql = "SELECT item_id, event_args FROM messages WHERE conversation_id = ?1 AND kind = 2 \
         AND event_kind = 'verified' AND event_args IS NOT NULL AND sent_at >= ?2";
    let rows: Vec<(String, String)> = conn
        .prepare(sql)?
        .query_map(params![conversation_id, since], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (item, arguments) in rows {
        let Ok(mut arguments) = serde_json::from_str::<serde_json::Value>(&arguments) else { continue };
        if arguments.as_object_mut().is_some_and(|a| a.remove(KEY).is_some()) {
            let sql = "UPDATE messages SET event_args = ?3 WHERE conversation_id = ?1 AND item_id = ?2";
            conn.execute(sql, params![conversation_id, item, arguments.to_string()])?;
        }
    }
    Ok(())
}

impl Store {
    pub fn key_unproven(&self, conversation_id: &str, key: &Key) -> Result<bool> {
        unproven(self.connection(), conversation_id, key)
    }

    /// The person went on without comparing codes. `unsigned`: no other key came, and what the key in use did not sign
    /// is let in.
    pub fn continued(&mut self, conversation_id: &str, unsigned: bool) -> Result<()> {
        self.write(|conn| {
            let Some(key) = key_in_use(conn, conversation_id)? else { return Ok(()) };
            keep(conn, conversation_id, &key, unsigned, unix_now())?;
            let mut arguments = serde_json::json!({KEY: hex::encode(&key)});
            if unsigned {
                arguments[UNSIGNED] = "1".into();
            }
            record(conn, conversation_id, event::KEY_ACCEPTED, &arguments)
        })
    }

    /// The person compared the code of the key in use: what other keys or none stood for is told apart in the history.
    pub fn compared(&mut self, conversation_id: &str) -> Result<()> {
        self.write(|conn| {
            let Some(key) = key_in_use(conn, conversation_id)? else { return Ok(()) };
            let sql =
                "SELECT EXISTS(SELECT 1 FROM let_in WHERE conversation_id = ?1 AND (unsigned OR static_pk != ?2)) \
                 AND EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND kind IN (0, 1) AND direction = 0)";
            let before: bool = conn.query_row(sql, params![conversation_id, key], |r| r.get(0))?;
            conn.execute("DELETE FROM let_in WHERE conversation_id = ?1", [conversation_id])?;
            let mut arguments = serde_json::json!({KEY: hex::encode(&key)});
            if before {
                arguments[BEFORE] = "1".into();
            }
            record(conn, conversation_id, event::VERIFIED, &arguments)
        })
    }

    /// The device proved its key on a live session. True when a code can be compared again because of it.
    pub fn key_proved(&mut self, device: &Key, key: &Key) -> Result<bool> {
        let sql = "SELECT conversation_id FROM friends JOIN let_in USING (conversation_id) \
             WHERE identity_pk = ?1 AND let_in.static_pk = ?2 AND open";
        let row = self.connection().query_row(sql, params![device.as_slice(), key.as_slice()], |r| r.get(0));
        let Some(conversation) = row.optional()? else { return Ok(false) };
        let conversation: String = conversation;
        self.write(|conn| {
            let sql = "UPDATE let_in SET open = 0 WHERE conversation_id = ?1 AND static_pk = ?2";
            conn.execute(sql, params![conversation, key.as_slice()])?;
            Ok(true)
        })
    }
}
