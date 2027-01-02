//! What is asked for every message and every refresh, made cheap: whether a table is there is asked once, and the few
//! statements that looked through the whole history have an index.

use std::sync::Mutex;

use rusqlite::{Connection, Params, Result, Row};

pub trait Often {
    /// `query_row`, for a statement that is asked again and again: it is parsed once.
    fn often<T, P: Params, F: FnOnce(&Row<'_>) -> Result<T>>(&self, sql: &str, params: P, read: F) -> Result<T>;
}

impl Often for Connection {
    fn often<T, P: Params, F: FnOnce(&Row<'_>) -> Result<T>>(&self, sql: &str, params: P, read: F) -> Result<T> {
        self.prepare_cached(sql)?.query_row(params, read)
    }
}

/// The tables seen, by connection (its address). Nothing takes one away while the store is open.
static SEEN: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

/// Another store may stand at the same address.
pub(crate) fn forget() {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Whether the table is there. Only a yes is remembered, and none from inside a transaction, which may be undone.
pub fn there(conn: &Connection, table: &str) -> bool {
    let at = conn as *const Connection as usize;
    if SEEN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(c, t)| *c == at && t == table) {
        return true;
    }
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)";
    let there = conn.query_row(sql, [table], |r| r.get(0)).unwrap_or(false);
    if there && conn.is_autocommit() {
        SEEN.lock().unwrap_or_else(|e| e.into_inner()).push((at, table.to_owned()));
    }
    there
}

/// Each is made once, in a transaction of its own; a version without them reads and writes the store as before, and
/// SQLite keeps them right there too.
const INDEXES: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS sync_events_lamport ON sync_events(lamport)",
    // Read markers need the last incoming item in receipt order, even in long linked histories.
    "CREATE INDEX IF NOT EXISTS messages_incoming ON messages(conversation_id,received_at DESC,item_id DESC) WHERE direction=0 AND kind IN (0,1)",
    "CREATE INDEX IF NOT EXISTS szp_member_picture ON szp_members(app,member,thread) WHERE picture<>''",
    "CREATE INDEX IF NOT EXISTS messages_calls ON messages(conversation_id,sent_at) WHERE kind=2 AND event_kind='call'",
    "CREATE INDEX IF NOT EXISTS messages_item ON messages(item_id)",
    "CREATE INDEX IF NOT EXISTS szp_shown ON szp_items(app,thread,ts DESC,seq DESC) WHERE kind=outgoing",
    "CREATE INDEX IF NOT EXISTS szp_offers ON szp_items(seq) WHERE kind=1 AND outgoing=0",
    "CREATE INDEX IF NOT EXISTS outbox_waiting_since ON outbox(created_at) WHERE state IN (0,1,2)",
    "CREATE INDEX IF NOT EXISTS transfers_incoming_wait ON transfers(conversation_id) WHERE outgoing=0 AND state IS 4",
    "CREATE INDEX IF NOT EXISTS sync_again_asked ON sync_state(key) WHERE key >= 'again/' AND key < 'again0' AND typeof(value)='integer' AND value=1",
];

/// Makes the index with this number. False: there are no more. One that can't be made now (a full disk, no linked
/// apps yet) is tried again after the next start; without it everything works, only slower.
pub fn index(conn: &Connection, number: usize) -> bool {
    let Some(sql) = INDEXES.get(number) else { return false };
    let _ = conn.execute_batch(sql);
    true
}
