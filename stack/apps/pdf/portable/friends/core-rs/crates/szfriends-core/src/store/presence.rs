//! What friends share with each other of themselves: how far they read, whether they write, when they were last here.
//! The person's three choices, which all of their devices share, and what each friend told.

use rusqlite::{params, Connection, OptionalExtension};
use szfriends_wire::presence::bit;

use super::linked::{is_muted, set_switch, MUTE};
use super::{sync_history, sync_log, unix_now, Result};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS presence(
  conversation_id TEXT PRIMARY KEY, bits INTEGER NOT NULL, read_to INTEGER NOT NULL, last_seen INTEGER NOT NULL)";

/// The three choices, as the bits of what is shared.
pub const CHOICES: [u8; 3] = [bit::READ, bit::TYPING, bit::LAST_SEEN];

/// Told like a mute, under names of its own: the time it was said, odd for on.
fn name(choice: u8) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"privacy", &[choice]]);
    format!("{MUTE}{}", hex::encode(digest))
}

/// What the person shares, once they were asked. `None`: not yet, and then nothing is sent.
pub fn shared(conn: &Connection) -> Option<u8> {
    let said = |choice: u8| matches!(sync_log::state(conn, &name(choice)), Ok(rusqlite::types::Value::Integer(1..)));
    CHOICES.into_iter().any(said).then(|| {
        // Only what the person switched on: one that was never said is off.
        CHOICES.into_iter().filter(|c| is_muted(conn, &name(*c))).fold(0, |all, c| all | c)
    })
}

/// What the person chose now. The others are not said again: another device may have changed them meanwhile.
pub fn share(conn: &Connection, choices: &[(u8, bool)]) -> Result<()> {
    for (choice, on) in choices {
        set_switch(conn, &name(*choice), *on)?;
    }
    Ok(())
}

/// What a friend told, on any of their devices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Told {
    pub bits: u8,
    pub read_to: i64,
    pub last_seen: i64,
}

pub fn told(conn: &Connection, conversation: &str) -> Told {
    // No table: nobody told anything yet.
    let Ok(mut q) = conn.prepare("SELECT bits,read_to,last_seen FROM presence WHERE conversation_id=?1") else {
        return Told::default();
    };
    let row = q.query_row([conversation], |r| Ok(Told { bits: r.get(0)?, read_to: r.get(1)?, last_seen: r.get(2)? }));
    row.optional().ok().flatten().unwrap_or_default()
}

/// Keeps `news`; its times only move on, and never past now. Whether anything changed.
pub fn tell(conn: &Connection, conversation: &str, news: Told) -> Result<bool> {
    let held = told(conn, conversation);
    let now = (unix_now() * 1000.0) as i64;
    let next = Told {
        bits: news.bits & (bit::READ | bit::TYPING | bit::LAST_SEEN),
        read_to: held.read_to.max(news.read_to.min(now)),
        last_seen: held.last_seen.max(news.last_seen.min(now)),
    };
    if next == held {
        return Ok(false);
    }
    conn.execute_batch(TABLE)?;
    conn.execute(
        "INSERT OR REPLACE INTO presence(conversation_id,bits,read_to,last_seen) VALUES(?1,?2,?3,?4)",
        params![conversation, next.bits, next.read_to, next.last_seen],
    )?;
    Ok(true)
}

/// A time as a frame carries it.
pub fn millis(at: f64) -> i64 {
    (at * 1000.0 + 0.001).max(0.0) as i64
}

/// Up to which SENT_AT of a friend's messages the person has read: before the oldest unread one, or all of them.
pub fn read_to(conn: &Connection, conversation: &str) -> i64 {
    let unread: i64 = conn
        .query_row("SELECT unread_count FROM friends WHERE conversation_id=?1", [conversation], |r| r.get(0))
        .unwrap_or(0);
    if unread <= 0 {
        let sql = "SELECT max(sent_at) FROM messages WHERE conversation_id=?1 AND direction=0 AND kind IN (0,1)";
        let newest: Option<f64> = conn.query_row(sql, [conversation], |r| r.get(0)).unwrap_or(None);
        return newest.map_or(0, millis);
    }
    // The unread ones are the newest that arrived, whenever they were sent.
    let newest = (0..unread.min(500) as u64)
        .map_while(|newer| sync_history::incoming_item(conn, conversation, newer).ok().flatten());
    newest.map(|item| millis(item.sent_at) - 1).min().unwrap_or(0).max(0)
}
