//! A friend whose clock is ahead: their message is kept with the time it arrived, so that it sorts among the others, but
//! only the time they gave it says to them which one was read. Kept for the few that need it.

use rusqlite::{params, Connection, OptionalExtension};

use super::Result;

/// A clock further ahead than this is simply wrong, and its times are no use: what is written once it is right again
/// would count as read.
pub const MOST_MS: i64 = 3_600_000;

const TABLE: &str = "CREATE TABLE IF NOT EXISTS sent_ahead(
  conversation_id TEXT NOT NULL, item_id TEXT NOT NULL, sent_at REAL NOT NULL, PRIMARY KEY(conversation_id, item_id));
 CREATE TRIGGER IF NOT EXISTS sent_ahead_gone AFTER DELETE ON messages
 BEGIN DELETE FROM sent_ahead WHERE conversation_id=old.conversation_id AND item_id=old.item_id; END;";

/// For a friend's message that is in the store.
pub fn keep(conn: &Connection, conversation: &str, item: &str, sent: f64, received: f64) -> Result<()> {
    if !(sent > received && sent <= received + MOST_MS as f64 / 1000.0) {
        return Ok(());
    }
    conn.execute_batch(TABLE)?;
    conn.execute("INSERT OR IGNORE INTO sent_ahead VALUES(?1,?2,?3)", params![conversation, item, sent])?;
    Ok(())
}

pub fn of(conn: &Connection, conversation: &str, item: &str) -> Option<f64> {
    // No table: nobody's clock was ahead yet.
    let sql = "SELECT sent_at FROM sent_ahead WHERE conversation_id=?1 AND item_id=?2";
    conn.query_row(sql, [conversation, item], |r| r.get(0)).optional().ok().flatten()
}

/// The latest such time among the messages sorted up to `to`, and the earliest among those after it.
pub fn around(conn: &Connection, conversation: &str, to: f64) -> (Option<f64>, Option<f64>) {
    let sql = "SELECT max(CASE WHEN m.sent_at<=?2 THEN a.sent_at END), min(CASE WHEN m.sent_at>?2 THEN a.sent_at END)
        FROM sent_ahead a JOIN messages m USING(conversation_id, item_id)
        WHERE a.conversation_id=?1 AND m.direction=0 AND m.kind IN (0,1)";
    conn.query_row(sql, params![conversation, to], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_default()
}
