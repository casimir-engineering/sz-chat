//! Comparing by scan and by three words: the mark for exactly the keys that were compared, the warning after a
//! comparison that failed, and codes scanned of people who are no friends yet.

use rusqlite::{params, Connection, OptionalExtension};

use super::{unix_now, Result, Store, StoreError};

/// `compare_failed`: stays until a comparison succeeds or the friend's key changes. On this device only.
/// `codes_scanned`: what the camera saw, for when the two are friends.
const TABLES: &str = "CREATE TABLE IF NOT EXISTS compare_failed(
  conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES friends(conversation_id) ON DELETE CASCADE,
  static_pk BLOB, scan INTEGER NOT NULL, at REAL NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS codes_scanned(
  friends_id TEXT PRIMARY KEY NOT NULL, digest BLOB NOT NULL, at REAL NOT NULL) WITHOUT ROWID;";
/// How long a scanned code waits for its person, and how many do.
const WAITS: f64 = 30.0 * 86_400.0;
const WAITING_MOST: i64 = 50;

type Key = [u8; 32];

/// What a comparison stands to replace: since when the mark was there, and the warning with its key, kind and time.
#[derive(Clone, Debug, Default)]
pub struct Before {
    marked: Option<f64>,
    failed: Option<(Option<Vec<u8>>, bool, f64)>,
}

pub(super) fn prepare(conn: &Connection) -> Result<()> {
    Ok(conn.execute_batch(TABLES)?)
}

/// The key a comparison is about: the one waiting for the person's answer, else the one in use.
fn key_shown(conn: &Connection, conversation_id: &str) -> Result<Option<Vec<u8>>> {
    let sql = "SELECT CASE WHEN key_change_pending THEN pending_static_pk ELSE static_pk END FROM friends \
         WHERE conversation_id = ?1";
    Ok(conn.query_row(sql, [conversation_id], |r| r.get::<_, Option<Vec<u8>>>(0)).optional()?.flatten())
}

impl Store {
    /// The person compared, `at` a moment, the friend with these two keys. The mark is written only if they are still
    /// this friend's, in the same step; a mark that is there already gets the new time. `waiting`: the comparison may
    /// answer a key that waits for the person (a scan, nothing else). `Stale`: the keys are others by now.
    pub fn mark_compared(&mut self, conversation_id: &str, identity: &Key, key: &Key, waiting: bool, at: f64) -> Result<()> {
        self.write(|conn| {
            let (root, used, pending, waits, friend): (Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>, bool, bool) = conn
                .query_row(
                    "SELECT identity_pk, static_pk, pending_static_pk, key_change_pending, relation = 2 FROM friends \
                     WHERE conversation_id = ?1",
                    [conversation_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            let compared = if waits { pending.filter(|_| waiting) } else { used };
            if !friend || root.as_deref() != Some(&identity[..]) || compared.as_deref() != Some(&key[..]) {
                return Err(StoreError::Stale);
            }
            if waits {
                super::trust::take_waiting(conn, conversation_id)?;
            }
            super::trust::mark(conn, conversation_id, at)?;
            conn.execute("DELETE FROM compare_failed WHERE conversation_id = ?1", [conversation_id])?;
            Ok(())
        })
    }

    /// Since when the friend's mark stands, if they have one.
    pub fn compared_at(&self, conversation_id: &str) -> Result<Option<f64>> {
        let sql = "SELECT coalesce(verified_at, 0) FROM friends WHERE conversation_id = ?1 AND verified = 1";
        Ok(self.connection().query_row(sql, [conversation_id], |r| r.get(0)).optional()?)
    }

    pub fn before_comparing(&self, conversation_id: &str) -> Result<Before> {
        let sql = "SELECT static_pk, scan, at FROM compare_failed WHERE conversation_id = ?1";
        let row = self.connection().query_row(sql, [conversation_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        Ok(Before { marked: self.compared_at(conversation_id)?, failed: row.optional()? })
    }

    /// Takes the mark given at `given` back, for the mark and the warning from before if there were any. Any later
    /// mark stays.
    pub fn take_mark_back(&mut self, conversation_id: &str, given: f64, before: &Before) -> Result<()> {
        self.write(|conn| {
            let taken = conn.execute(
                "UPDATE friends SET verified = ?3 IS NOT NULL, verified_at = nullif(?3, 0) \
                 WHERE conversation_id = ?1 AND verified = 1 AND verified_at = ?2",
                params![conversation_id, given, before.marked],
            )?;
            if taken == 0 {
                return Ok(());
            }
            if let Some((key, scan, at)) = &before.failed {
                conn.execute(
                    "INSERT OR REPLACE INTO compare_failed(conversation_id, static_pk, scan, at) VALUES(?1, ?2, ?3, ?4)",
                    params![conversation_id, key, scan, at],
                )?;
            }
            super::let_in::unmarked(conn, conversation_id, given)
        })
    }

    /// A comparison failed: the mark goes, and a warning stays.
    pub fn compare_failed(&mut self, conversation_id: &str, scan: bool) -> Result<()> {
        self.write(|conn| {
            let key = key_shown(conn, conversation_id)?;
            conn.execute(
                "UPDATE friends SET verified = 0, verified_at = NULL WHERE conversation_id = ?1",
                [conversation_id],
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO compare_failed(conversation_id, static_pk, scan, at) VALUES(?1, ?2, ?3, ?4)",
                params![conversation_id, key, scan, unix_now()],
            )?;
            super::let_in::unmarked(conn, conversation_id, 0.0)
        })
    }

    /// Whether the last comparison with the key in use failed, and whether that was a scan.
    pub fn compare_warning(&self, conversation_id: &str) -> Result<Option<bool>> {
        let conn = self.connection();
        let sql = "SELECT static_pk, scan FROM compare_failed WHERE conversation_id = ?1";
        let row: Option<(Option<Vec<u8>>, bool)> =
            conn.query_row(sql, [conversation_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((key, scan)) = row else { return Ok(None) };
        // A comparison on another of the person's devices settles it here as well.
        let marked = self.compared_at(conversation_id)?.is_some();
        Ok((!marked && key == key_shown(conn, conversation_id)?).then_some(scan))
    }

    /// The camera saw the code of somebody who is no friend yet.
    pub fn code_scanned(&mut self, friends_id: &str, digest: &Key) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO codes_scanned(friends_id, digest, at) VALUES(?1, ?2, ?3)",
                params![friends_id, digest.as_slice(), unix_now()],
            )?;
            conn.execute(
                "DELETE FROM codes_scanned WHERE at < ?1 OR friends_id NOT IN \
                 (SELECT friends_id FROM codes_scanned ORDER BY at DESC LIMIT ?2)",
                params![unix_now() - WAITS, WAITING_MOST],
            )?;
            Ok(())
        })
    }

    pub fn codes_wait(&self) -> Result<bool> {
        Ok(self.connection().query_row("SELECT EXISTS(SELECT 1 FROM codes_scanned)", [], |r| r.get(0))?)
    }

    /// Codes scanned whose person is a friend by now: the chat, the username, the digest and when it was.
    pub fn scanned_friends(&self) -> Result<Vec<(String, String, Key, f64)>> {
        let sql = "SELECT f.conversation_id, c.friends_id, c.digest, c.at FROM codes_scanned c \
             JOIN friends f ON f.friends_id = c.friends_id AND f.relation = 2";
        let mut rows = self.connection().prepare(sql)?;
        let all = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    pub fn scan_settled(&mut self, friends_id: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM codes_scanned WHERE friends_id = ?1", [friends_id])?;
            Ok(())
        })
    }
}
