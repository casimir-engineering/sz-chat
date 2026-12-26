//! Which key a friend's "Verified" stands for. A friend whose key never changed needs nothing here: they were verified
//! for the only key they had. From the first change on they have a row, and count as verified only for the key the
//! person compared.

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use super::{unix_now, Result, Store, StoreError};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS friend_keys(
  conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES friends(conversation_id) ON DELETE CASCADE,
  changed_at REAL NOT NULL, verified_static BLOB) WITHOUT ROWID;";
/// `meta`: the changes recorded before this table was are in it.
const SEEDED: &str = "friend_keys_seeded";

fn exists(conn: &Connection) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'friend_keys')";
    Ok(conn.query_row(sql, [], |r| r.get(0))?)
}

/// On open. Once: friends whose key changed under an older version, which left "Verified" on and offered the old
/// code after it, start over as not verified; their history says the key changed. Always: nobody is verified for
/// another key than the one in use.
pub(super) fn prepare(conn: &Connection) -> Result<()> {
    super::sync_log::atomically(conn, |conn| {
        let seeded: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)", [SEEDED], |r| r.get(0))?;
        if !seeded {
            let changed = "SELECT conversation_id FROM friends WHERE key_change_pending = 1 UNION \
                 SELECT m.conversation_id FROM messages m JOIN friends USING (conversation_id) \
                 WHERE m.kind = 2 AND m.event_kind IN ('key_changed', 'key_accepted')";
            let people: Vec<String> =
                conn.prepare(changed)?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for conversation in &people {
                changed_key(conn, conversation)?;
            }
            conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, '1')", [SEEDED])?;
        }
        if exists(conn)? {
            conn.execute(
                "UPDATE friends SET verified = 0, verified_at = NULL WHERE verified = 1 AND EXISTS(\
                 SELECT 1 FROM friend_keys k WHERE k.conversation_id = friends.conversation_id \
                 AND (friends.key_change_pending = 1 OR k.verified_static IS NOT friends.static_pk))",
                [],
            )?;
        }
        Ok(())
    })
}

/// The friend showed another key than the one we know: what the old one earned ends now, not when the person answers.
pub(super) fn changed_key(conn: &Connection, conversation_id: &str) -> Result<()> {
    conn.execute_batch(TABLE)?;
    conn.execute(
        "INSERT INTO friend_keys(conversation_id, changed_at) VALUES(?1, ?2) \
         ON CONFLICT(conversation_id) DO UPDATE SET changed_at = excluded.changed_at, verified_static = NULL",
        params![conversation_id, unix_now()],
    )?;
    conn.execute(
        "UPDATE friends SET verified = 0, verified_at = NULL, auto_accept = 0 WHERE conversation_id = ?1",
        [conversation_id],
    )?;
    Ok(())
}

/// Everyone whose key ever changed, with the key they are verified for, if any.
pub(super) fn changed_people(conn: &Connection) -> Result<HashMap<String, Option<Vec<u8>>>> {
    if !exists(conn)? {
        return Ok(HashMap::new());
    }
    let mut rows = conn.prepare("SELECT conversation_id, verified_static FROM friend_keys")?;
    let people = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(people)
}

/// Another of the person's own devices says they compared this very key.
pub(super) fn verified_elsewhere(conn: &Connection, conversation_id: &str, key: &[u8]) -> Result<()> {
    conn.execute_batch(TABLE)?;
    conn.execute(
        "INSERT INTO friend_keys(conversation_id, changed_at, verified_static) VALUES(?1, ?2, ?3) \
         ON CONFLICT(conversation_id) DO UPDATE SET verified_static = excluded.verified_static",
        params![conversation_id, unix_now(), key],
    )?;
    Ok(())
}

/// The key that waits for the person's answer becomes the one in use.
pub(super) fn take_waiting(conn: &Connection, conversation_id: &str) -> Result<()> {
    changed_key(conn, conversation_id)?;
    conn.execute(
        "UPDATE friends SET static_pk = pending_static_pk, pending_static_pk = NULL, \
         key_change_pending = 0 WHERE conversation_id = ?1",
        [conversation_id],
    )?;
    Ok(())
}

/// Compared, for the key in use.
pub(super) fn mark(conn: &Connection, conversation_id: &str, at: f64) -> Result<()> {
    conn.execute(
        "UPDATE friends SET verified = 1, verified_at = ?1 WHERE conversation_id = ?2",
        params![at, conversation_id],
    )?;
    if exists(conn)? {
        conn.execute(
            "UPDATE friend_keys SET verified_static = \
             (SELECT static_pk FROM friends WHERE conversation_id = ?1) WHERE conversation_id = ?1",
            [conversation_id],
        )?;
    }
    Ok(())
}

impl Store {
    /// Whether this friend ever showed another key than the first one we knew.
    pub fn key_ever_changed(&self, conversation_id: &str) -> Result<bool> {
        if !exists(self.connection())? {
            return Ok(false);
        }
        let sql = "SELECT EXISTS(SELECT 1 FROM friend_keys WHERE conversation_id = ?1)";
        Ok(self.connection().query_row(sql, [conversation_id], |r| r.get(0))?)
    }

    /// The key waiting for the person's answer, when the friend's identity certified it.
    pub fn pending_static_key(&self, conversation_id: &str) -> Result<Option<[u8; 32]>> {
        let sql = "SELECT pending_static_pk FROM friends WHERE conversation_id = ?1 AND key_change_pending = 1";
        let key: Option<Option<Vec<u8>>> =
            self.connection().query_row(sql, [conversation_id], |r| r.get(0)).optional()?;
        Ok(key.flatten().and_then(|k| k.try_into().ok()))
    }

    /// The person compared the code of the key in use, or of the one waiting for their answer, which this then
    /// accepts. The caller checked the code. False when they were verified already.
    pub fn verify_friend_key(&mut self, conversation_id: &str) -> Result<bool> {
        self.write(|conn| {
            let (verified, waiting, pending): (bool, bool, bool) = conn
                .query_row(
                    "SELECT verified, key_change_pending, pending_static_pk IS NOT NULL FROM friends \
                     WHERE conversation_id = ?1",
                    [conversation_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            if waiting {
                if !pending {
                    return Err(StoreError::Stale);
                }
                take_waiting(conn, conversation_id)?;
            } else if verified {
                return Ok(false);
            }
            mark(conn, conversation_id, unix_now())?;
            conn.execute("DELETE FROM compare_failed WHERE conversation_id = ?1", [conversation_id])?;
            Ok(true)
        })
    }
}
