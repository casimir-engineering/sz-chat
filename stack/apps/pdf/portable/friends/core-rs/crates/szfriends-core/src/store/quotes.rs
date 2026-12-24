//! Which message a message answers. Its text quotes the words too; this is what a tap on them opens.

use rusqlite::{params, Connection, OptionalExtension, Result};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS message_quotes(item_id TEXT PRIMARY KEY, quoted TEXT NOT NULL);
 CREATE TRIGGER IF NOT EXISTS message_quotes_gone AFTER DELETE ON messages
 BEGIN DELETE FROM message_quotes WHERE item_id=old.item_id; END;";

/// `item` answers `quoted`: both are message IDs, 32 hex digits, the same on every device that has the messages.
pub fn set(conn: &Connection, item: &str, quoted: &str) -> Result<()> {
    if quoted.len() != 32 || !quoted.bytes().all(|b| b.is_ascii_hexdigit()) || quoted == item {
        return Ok(());
    }
    conn.execute_batch(TABLE)?;
    conn.execute("INSERT OR IGNORE INTO message_quotes(item_id,quoted) VALUES(?1,?2)", params![item, quoted]).map(drop)
}

pub fn of(conn: &Connection, item: &str) -> Option<String> {
    // No table: nothing here answers anything.
    let mut q = conn.prepare("SELECT quoted FROM message_quotes WHERE item_id=?1").ok()?;
    q.query_row([item], |r| r.get(0)).optional().ok().flatten()
}
