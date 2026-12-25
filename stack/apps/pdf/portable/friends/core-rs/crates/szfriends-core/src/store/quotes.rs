//! Which message a message answers. Its text quotes the words too; this is what a tap on them opens.

use rusqlite::{params, Connection, OptionalExtension, Result};

/// `> quote`, an empty line, and the text: how an answer is written, by every version. The quote's lines, and the text.
pub fn split(text: &str) -> Option<(Vec<&str>, &str)> {
    let (quote, body) = text.split_once("\n\n")?;
    let lines: Vec<&str> = quote.lines().map(|l| l.strip_prefix('>').map(str::trim)).collect::<Option<_>>()?;
    (lines.iter().any(|l| !l.is_empty()) && !body.trim().is_empty()).then_some((lines, body))
}

/// The person's own words, without the ones they answer: what lists, search and notifications say.
pub fn own_words(text: &str) -> &str {
    split(text).map_or(text, |(_, body)| body)
}

/// The person's own words with a file, which may answer without any: then there is only the quote.
pub fn words_with_file(text: &str) -> Option<&str> {
    let own = own_words(text).trim();
    let only_quote = split(text).is_none() && own.lines().all(|line| line.starts_with('>'));
    (!only_quote).then_some(own)
}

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
