//! What a friend's device proved about its sealed items: with which static key it signs them, and which mailbox key is
//! its own. A row belongs to one static key: with another one, known only after the person's answer, all starts anew.

use rusqlite::{params, Connection, OptionalExtension};

use super::{Result, Store};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS mailbox_keys(
  device_pk BLOB NOT NULL, static_pk BLOB NOT NULL, mailbox BLOB, signs_since REAL,
  PRIMARY KEY(device_pk, static_pk)) WITHOUT ROWID;";

type Key = [u8; 32];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MailboxKey {
    /// The hash of its mailbox key: the first one seen, or the one it named itself since.
    pub mailbox: Option<Key>,
    /// Since when its items are signed; none for a version that does not sign them.
    pub signs_since: Option<f64>,
}

impl Store {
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
