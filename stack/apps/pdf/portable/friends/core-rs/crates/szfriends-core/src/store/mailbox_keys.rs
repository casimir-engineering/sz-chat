//! What a friend's device proved about its sealed items: with which static key it signs them, and which mailbox key is
//! its own. A row belongs to one static key: with another one, known only after the person's answer, all starts anew.

use rusqlite::{params, Connection, OptionalExtension};

use super::{Result, Store};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS mailbox_keys(
  device_pk BLOB NOT NULL, static_pk BLOB NOT NULL, mailbox BLOB, signs_since REAL,
  PRIMARY KEY(device_pk, static_pk)) WITHOUT ROWID;";

/// When each key was last known to be in use: now on a connection, the item's own date for what it signed. It orders the
/// keys a friend had one after the other.
const USED: &str = "CREATE TABLE IF NOT EXISTS keys_used(
  device_pk BLOB NOT NULL, static_pk BLOB NOT NULL, at REAL NOT NULL, PRIMARY KEY(device_pk, static_pk)) WITHOUT ROWID;";

type Key = [u8; 32];

/// On open. Once: an older version asked about a key the friend had before the one in use, when something it had signed
/// came late. That question goes; the friend stays unverified, with the code of the key in use to compare.
pub(super) fn prepare(conn: &Connection) -> Result<()> {
    let exists = |name: &str| -> Result<bool> {
        let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)";
        Ok(conn.query_row(sql, [name], |r| r.get(0))?)
    };
    if exists("keys_used")? {
        return Ok(());
    }
    super::sync_log::atomically(conn, |conn| {
        conn.execute_batch(USED)?;
        if exists("mailbox_keys")? {
            conn.execute(
                "UPDATE friends SET key_change_pending = 0, pending_static_pk = NULL WHERE key_change_pending = 1 \
                 AND EXISTS(SELECT 1 FROM mailbox_keys asked JOIN mailbox_keys used USING (device_pk) \
                 WHERE device_pk = friends.identity_pk AND asked.static_pk = friends.pending_static_pk \
                 AND used.static_pk = friends.static_pk AND asked.signs_since < used.signs_since)",
                [],
            )?;
            // The least that is known of each: it was in use when it first signed.
            conn.execute(
                "INSERT INTO keys_used(device_pk, static_pk, at) \
                 SELECT device_pk, static_pk, signs_since FROM mailbox_keys WHERE signs_since IS NOT NULL",
                [],
            )?;
        }
        Ok(())
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MailboxKey {
    /// The hash of its mailbox key: the first one seen, or the one it named itself since.
    pub mailbox: Option<Key>,
    /// Since when its items are signed; none for a version that does not sign them.
    pub signs_since: Option<f64>,
}

impl Store {
    pub fn key_used_at(&self, device: &Key, static_key: &Key) -> Result<Option<f64>> {
        let sql = "SELECT at FROM keys_used WHERE device_pk = ?1 AND static_pk = ?2";
        Ok(self
            .connection()
            .query_row(sql, params![device.as_slice(), static_key.as_slice()], |r| r.get(0))
            .optional()?)
    }

    /// Never a time to come, and never back.
    pub fn key_used(&mut self, device: &Key, static_key: &Key, at: f64) -> Result<()> {
        let at = at.min(super::unix_now());
        if self.key_used_at(device, static_key)?.is_some_and(|known| known >= at) {
            return Ok(());
        }
        self.write(|conn| {
            let sql = "INSERT OR REPLACE INTO keys_used(device_pk, static_pk, at) VALUES(?1, ?2, ?3)";
            conn.execute(sql, params![device.as_slice(), static_key.as_slice(), at])?;
            Ok(())
        })
    }

    pub fn mailbox_key(&self, device: &Key, static_key: &Key) -> Result<MailboxKey> {
        let conn = self.connection();
        let there = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'mailbox_keys')";
        if !conn.query_row(there, [], |r| r.get(0))? {
            return Ok(MailboxKey::default());
        }
        let sql = "SELECT mailbox, signs_since FROM mailbox_keys WHERE device_pk = ?1 AND static_pk = ?2";
        let row = conn.query_row(sql, params![device.as_slice(), static_key.as_slice()], |r| {
            let mailbox: Option<Vec<u8>> = r.get(0)?;
            Ok(MailboxKey { mailbox: mailbox.and_then(|k| k.try_into().ok()), signs_since: r.get(1)? })
        });
        Ok(row.optional()?.unwrap_or_default())
    }

    /// Writes nothing when all of it is known already.
    pub fn set_mailbox_key(&mut self, device: &Key, static_key: &Key, now: MailboxKey) -> Result<()> {
        if self.mailbox_key(device, static_key)? == now {
            return Ok(());
        }
        self.write(|conn| {
            conn.execute_batch(TABLE)?;
            conn.execute(
                "INSERT OR REPLACE INTO mailbox_keys(device_pk, static_pk, mailbox, signs_since) VALUES(?1, ?2, ?3, ?4)",
                params![device.as_slice(), static_key.as_slice(), now.mailbox.map(Vec::from), now.signs_since],
            )?;
            Ok(())
        })
    }

    /// Something came in a friend's name that their key did not sign: held for the person's answer like a changed key,
    /// without another key to show.
    pub fn hold_for_review(&mut self, conversation_id: &str) -> Result<()> {
        self.write(|conn| mark(conn, conversation_id))
    }
}

fn mark(conn: &Connection, conversation_id: &str) -> Result<()> {
    let sql = "UPDATE friends SET key_change_pending = 1 WHERE conversation_id = ?1 AND key_change_pending = 0";
    if conn.execute(sql, [conversation_id])? > 0 {
        super::trust::changed_key(conn, conversation_id)?;
    }
    Ok(())
}
