//! Small things a person arranged for themselves that every device of theirs has: folders and feedback channels. Each
//! is a name and a value; the newest value wins, and an empty one says it is gone. What the values mean is known to
//! those who use them.

use rusqlite::{params, Connection, OptionalExtension};

use super::Result;

/// One folder each, and their order.
pub const FOLDERS: &str = "fo/";
/// One feedback channel each.
pub const CHANNELS: &str = "fc/";
/// The person's stickers (`stickers.rs`).
pub const STICKERS: &str = "sk/";

pub(crate) fn is_name(name: &str) -> bool {
    [FOLDERS, CHANNELS, STICKERS].iter().any(|prefix| name.starts_with(prefix))
}

/// Once per start. A device that was too old for these takes what its siblings told it before.
pub fn prepare(conn: &Connection) -> Result<()> {
    if exists(conn) {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE carried(name TEXT PRIMARY KEY NOT NULL,value BLOB NOT NULL,news INTEGER NOT NULL DEFAULT 0)
         WITHOUT ROWID;",
    )?;
    tx.execute(
        "UPDATE sync_events SET applied=0 WHERE kind=?1 AND (subject LIKE 'fo/%' OR subject LIKE 'fc/%')",
        [crate::sync::Kind::Setting as i64],
    )?;
    tx.commit()?;
    Ok(())
}

fn exists(conn: &Connection) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='carried'";
    conn.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some()
}

/// What is kept under a prefix; `news`: only what another device changed since it was last taken.
pub fn all(conn: &Connection, prefix: &str, news: bool) -> Result<Vec<(String, Vec<u8>)>> {
    if !exists(conn) {
        return Ok(vec![]);
    }
    let mut read = conn.prepare("SELECT name,value FROM carried WHERE substr(name,1,3)=?1 AND news>=?2 ORDER BY name")?;
    let rows = read.query_map(params![prefix, news], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// This device has taken what the others changed.
pub fn taken(conn: &Connection, prefix: &str) -> Result<()> {
    conn.execute("UPDATE carried SET news=0 WHERE substr(name,1,3)=?1 AND news=1", [prefix])?;
    Ok(())
}

/// Whether that was news to the other devices.
pub fn put(conn: &Connection, name: &str, value: &[u8]) -> Result<bool> {
    let changed = conn.execute(
        "INSERT INTO carried(name,value) VALUES(?1,?2) ON CONFLICT DO UPDATE SET value=excluded.value,news=0
         WHERE value<>excluded.value",
        params![name, value],
    )?;
    Ok(changed > 0)
}

/// `false`: this device does not know them yet, and reads the event again once it does.
pub(crate) fn from_sibling(conn: &Connection, name: &str, value: &[u8]) -> Result<bool> {
    if exists(conn) {
        conn.execute(
            "INSERT INTO carried(name,value,news) VALUES(?1,?2,1) ON CONFLICT DO UPDATE SET value=excluded.value,news=1
             WHERE value<>excluded.value",
            params![name, value],
        )?;
    }
    Ok(exists(conn))
}
