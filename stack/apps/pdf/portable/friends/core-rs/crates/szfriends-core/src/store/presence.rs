//! What friends share with each other of themselves: how far they read, whether they write, when they were last here.
//! The person's three choices, which all of their devices share, and what each friend told.

use rusqlite::{params, Connection, OptionalExtension};
use szfriends_wire::presence::bit;

use super::linked::{is_muted, mark_read, set_switch, MUTE, SEEN, UNSAID};
use super::{sent_ahead, sync_history, sync_log, unix_now, Result};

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

/// What the person chose now. The others are not said again: another device may have changed them meanwhile. Nor is one
/// that is on already: it counts from when it was switched on.
pub fn share(conn: &Connection, choices: &[(u8, bool)]) -> Result<()> {
    for (choice, on) in choices.iter().filter(|(choice, on)| !on || !is_muted(conn, &name(*choice))) {
        set_switch(conn, &name(*choice), *on)?;
    }
    Ok(())
}

/// What a friend told, on any of their devices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Told {
    pub bits: u8,
    /// Only in news: nothing is said of what was sent up to here.
    pub read_from: i64,
    pub read_to: i64,
    pub last_seen: i64,
}

pub fn told(conn: &Connection, conversation: &str) -> Told {
    // No table: nobody told anything yet.
    let Ok(mut q) = conn.prepare_cached("SELECT bits,read_to,last_seen FROM presence WHERE conversation_id=?1") else {
        return Told::default();
    };
    let row = q.query_row([conversation], |r| Ok(Told { bits: r.get(0)?, read_from: 0, read_to: r.get(1)?, last_seen: r.get(2)? }));
    row.optional().ok().flatten().unwrap_or_default()
}

/// What a friend read while they didn't share it: sent after the one time and up to the other.
const GAPS: &str = "CREATE TABLE IF NOT EXISTS presence_gaps(
  conversation_id TEXT NOT NULL, after INTEGER NOT NULL, upto INTEGER NOT NULL, PRIMARY KEY(conversation_id, after))";
const MOST_GAPS: i64 = 64;

fn keep_gap(conn: &Connection, conversation: &str, after: i64, upto: i64) -> Result<()> {
    conn.execute_batch(GAPS)?;
    let sql = "SELECT count(*), max(after) FROM presence_gaps WHERE conversation_id=?1";
    let (count, last): (i64, Option<i64>) = conn.query_row(sql, [conversation], |r| Ok((r.get(0)?, r.get(1)?)))?;
    // Somebody who goes on switching: one long gap says too little, never too much.
    let after = last.filter(|_| count >= MOST_GAPS).map_or(after, |last| last.min(after));
    let sql = "INSERT INTO presence_gaps VALUES(?1,?2,?3) ON CONFLICT DO UPDATE SET upto=max(upto, excluded.upto)";
    conn.execute(sql, params![conversation, after, upto])?;
    Ok(())
}

/// Whether a friend said that they read what the person sent at `at`.
pub fn friend_read(conn: &Connection, conversation: &str, at: i64) -> bool {
    // No table: they always shared it.
    let sql = "SELECT 1 FROM presence_gaps WHERE conversation_id=?1 AND after<?2 AND upto>=?2";
    at <= told(conn, conversation).read_to && conn.query_row(sql, params![conversation, at], |_| Ok(())).is_err()
}

/// Which device of a friend told how far they read.
const BY: &str = "CREATE TABLE IF NOT EXISTS presence_by(conversation_id TEXT PRIMARY KEY, device BLOB NOT NULL)";

fn told_by(conn: &Connection, conversation: &str, device: &[u8; 32]) -> bool {
    let sql = "SELECT 1 FROM presence_by WHERE conversation_id=?1 AND device=?2";
    conn.query_row(sql, params![conversation, device], |_| Ok(())).is_ok()
}

/// Whether the person sent something at exactly this SENT_AT.
fn sent_at(conn: &Connection, conversation: &str, at: i64) -> bool {
    let near = (at as f64 / 1000.0 - 0.002, at as f64 / 1000.0 + 0.002);
    let sql = "SELECT sent_at FROM messages WHERE conversation_id=?1 AND direction=1 AND sent_at BETWEEN ?2 AND ?3";
    let Ok(mut q) = conn.prepare_cached(sql) else { return false };
    let found = q.query_map(params![conversation, near.0, near.1], |r| r.get::<_, f64>(0));
    found.is_ok_and(|mut rows| rows.any(|row| row.is_ok_and(|sent| millis(sent) == at)))
}

/// What a friend's `device` says now. It may take back how far they read when something the person wrote earlier got
/// there late: then it names the time just before that. The time of a message itself is no such word: the friend only
/// removed what came after it, unless the next one, a millisecond later as in an album, is the late one. Another device
/// of theirs may not know yet what they read on this one.
pub fn tell_live(conn: &Connection, conversation: &str, news: Told, device: &[u8; 32]) -> Result<bool> {
    let held = told(conn, conversation).read_to;
    let back = news.bits & bit::READ != 0 && (1..held).contains(&news.read_to);
    let late = |at| !sent_at(conn, conversation, at) || sent_at(conn, conversation, at + 1);
    let back = back && told_by(conn, conversation, device) && late(news.read_to);
    if back {
        conn.execute("UPDATE presence SET read_to=?2 WHERE conversation_id=?1", params![conversation, news.read_to])?;
    } else if news.read_to >= held.max(1) && !told_by(conn, conversation, device) {
        // The first one to say it; how far they read may have come with a message before.
        conn.execute_batch(BY)?;
        let how = if news.read_to > held { "REPLACE" } else { "IGNORE" };
        let sql = format!("INSERT OR {how} INTO presence_by VALUES(?1,?2)");
        conn.execute(&sql, params![conversation, device])?;
    }
    Ok(tell(conn, conversation, news)? || back)
}

/// What came with a friend's message, which may have waited: it only moves on. Which device it was is not known, so no
/// device may take it back until one says as much itself.
pub fn tell_sent(conn: &Connection, conversation: &str, news: Told) -> Result<bool> {
    if news.read_to > told(conn, conversation).read_to {
        // No table: no device said anything yet.
        let _ = conn.execute("DELETE FROM presence_by WHERE conversation_id=?1", [conversation]);
    }
    tell(conn, conversation, news)
}

/// Keeps `news`; its times only move on, and never past now. Whether anything changed.
pub fn tell(conn: &Connection, conversation: &str, news: Told) -> Result<bool> {
    let held = told(conn, conversation);
    let now = (unix_now() * 1000.0) as i64;
    // By the clock of the device that wrote the message, which may be ahead of this one.
    let read_to = news.read_to.min(now + sent_ahead::MOST_MS);
    let hidden = news.read_from.min(read_to);
    if hidden > held.read_to {
        keep_gap(conn, conversation, held.read_to, hidden)?;
    }
    let next = Told {
        bits: news.bits & (bit::READ | bit::TYPING | bit::LAST_SEEN),
        read_from: 0,
        read_to: held.read_to.max(read_to),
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

// Two marks of a chat with a friend, which all of the person's devices know. How far they saw it: one for each time
// "read" was switched on, named by when, so that what was read at another time never counts, whenever it is heard of.
// And up to where nothing is ever told, by the friend's clock.

fn friend_key(conn: &Connection, conversation: &str) -> Option<[u8; 32]> {
    let sql = "SELECT identity_pk FROM friends WHERE conversation_id=?1";
    conn.query_row(sql, [conversation], |r| r.get::<_, Option<[u8; 32]>>(0)).ok()?
}
fn seen_name(friend: &[u8; 32], said: i64) -> String {
    format!("{SEEN}{}", hex::encode(szfriends_crypto::blake2b::<20>(None, &[b"seen", &said.to_be_bytes(), friend])))
}
fn unsaid_name(friend: &[u8; 32]) -> String {
    format!("{UNSAID}{}", hex::encode(szfriends_crypto::blake2b::<20>(None, &[b"unsaid", friend])))
}
fn integer(conn: &Connection, name: &str) -> Option<i64> {
    match sync_log::state(conn, name) {
        Ok(rusqlite::types::Value::Integer(at)) => Some(at),
        _ => None,
    }
}
/// The switch for "read": when it was last moved, odd for on; 0 before the person answered.
fn read_switch(conn: &Connection) -> i64 {
    integer(conn, &name(bit::READ)).unwrap_or(0)
}

/// The switch as this device last found it.
const NOTICED: &str = "presence_read_noticed";

/// Once per start. A device that was too old for these marks takes what its siblings told it before.
pub fn prepare(conn: &Connection) -> Result<()> {
    if integer(conn, NOTICED).is_none() {
        let sql = "UPDATE sync_events SET applied=0 WHERE kind=?1 AND substr(subject,1,3)=?2";
        conn.execute(sql, params![crate::sync::Kind::Setting as i64, SEEN])?;
    }
    Ok(())
}

/// Before anything is told: was "read" switched since, here or on another of the person's devices? What they read until
/// it was switched on is never told. `joined`: when this device came to the profile; what was on by then isn't news.
pub fn notice_sharing(conn: &Connection, joined: f64) -> Result<()> {
    let (said, before) = (read_switch(conn), integer(conn, NOTICED));
    // Not before the marks are in that `prepare` found: until then nothing is told either.
    let waiting = "SELECT 1 FROM sync_events WHERE applied=0 AND kind=?1 AND substr(subject,1,3)=?2 AND body IS NOT NULL";
    let waits = |conn: &Connection| {
        conn.query_row(waiting, params![crate::sync::Kind::Setting as i64, SEEN], |_| Ok(())).is_ok()
    };
    if before == Some(said) || before.is_none() && waits(conn) {
        return Ok(());
    }
    let on = said & 1 == 1;
    let mut chats = conn.prepare_cached("SELECT conversation_id, identity_pk FROM friends WHERE identity_pk IS NOT NULL")?;
    let chats: Vec<(String, [u8; 32])> =
        chats.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    for (chat, friend) in chats {
        let Some(before) = before else {
            // Never looked: a library before this one shared it already, and an opened chat was a read one.
            if on && integer(conn, &unsaid_name(&friend)).is_none() {
                let opened = before_unread(conn, &chat).unwrap_or_else(|| newest_incoming(conn, &chat));
                seen(conn, &chat, opened)?;
            }
            continue;
        };
        let last = seen_name(&friend, before);
        let mut read = integer(conn, &last).unwrap_or(0);
        if on && said > millis(joined) {
            // This device may hear of the switch late, when more was read elsewhere: that was written after it.
            read = read.max(newest_read(conn, &chat).min(said));
        }
        leave_unsaid(conn, &chat, &friend, read)?;
        if before != said {
            sync_log::set_state(conn, &last, rusqlite::types::Value::Null)?;
        }
    }
    sync_log::set_state(conn, NOTICED, said.into())
}

/// Never told: that the person read a chat up to the message with this time in the store.
fn leave_unsaid(conn: &Connection, conversation: &str, friend: &[u8; 32], at: i64) -> Result<bool> {
    Ok(at > 0 && mark_read(conn, &unsaid_name(friend), sent_up_to(conn, conversation, at).0)?)
}

/// The person saw a chat up to the message with this time in the store. While it isn't shared, that is said to no one,
/// and the person's other devices, which may have it on by now, hear so too.
fn seen(conn: &Connection, conversation: &str, at: i64) -> Result<bool> {
    // The time of a message, which another device of the person may have kept by its own clock: this one may be behind.
    let at = at.min((unix_now() * 1000.0) as i64 + 300_000);
    let Some(friend) = friend_key(conn, conversation).filter(|_| at > 0) else { return Ok(false) };
    match read_switch(conn) {
        said if said & 1 == 1 => mark_read(conn, &seen_name(&friend, said), at),
        _ => leave_unsaid(conn, conversation, &friend, at),
    }
}

/// The newest message that was on the screen. `None`: there is no such message.
pub fn seen_item(conn: &Connection, conversation: &str, item: &str) -> Result<Option<bool>> {
    let Some(item) = sync_history::item(conn, conversation, item)? else { return Ok(None) };
    let sql = "SELECT max(sent_at) FROM messages WHERE conversation_id=?1 AND direction=0 AND kind IN (0,1) AND sent_at<=?2";
    let newest: Option<f64> = conn.query_row(sql, params![conversation, item.sent_at], |r| r.get(0))?;
    Ok(Some(seen(conn, conversation, newest.map_or(0, millis))?))
}

/// The person said they read all of a chat, or an app that can't say what was on the screen showed it.
pub fn seen_all(conn: &Connection, conversation: &str) -> Result<bool> {
    seen(conn, conversation, newest_incoming(conn, conversation))
}

fn newest_incoming(conn: &Connection, conversation: &str) -> i64 {
    let sql = "SELECT max(sent_at) FROM messages WHERE conversation_id=?1 AND direction=0 AND kind IN (0,1)";
    let newest: Option<f64> = conn.query_row(sql, [conversation], |r| r.get(0)).unwrap_or(None);
    newest.map_or(0, millis)
}

/// The newest message that isn't unread, also with an unread one before it that got here late.
fn newest_read(conn: &Connection, conversation: &str) -> i64 {
    // The unread ones are the newest that arrived.
    let last = sync_history::incoming_item(conn, conversation, unread(conn, conversation));
    let Ok(Some(last)) = last else { return 0 };
    let sql = "SELECT max(sent_at) FROM messages WHERE conversation_id=?1 AND direction=0 AND kind IN (0,1)
        AND (received_at<?2 OR (received_at=?2 AND item_id<=?3))";
    let newest = conn.query_row(sql, params![conversation, last.received_at, last.item_id], |r| r.get(0));
    newest.unwrap_or(None).map_or(0, millis)
}

/// What a friend is told: the person read what was sent after the one SENT_AT and up to the other. (0, 0): nothing.
pub fn read_span(conn: &Connection, conversation: &str) -> (i64, i64) {
    let said = read_switch(conn);
    let Some(friend) = friend_key(conn, conversation).filter(|_| said & 1 == 1) else { return (0, 0) };
    let seen = integer(conn, &seen_name(&friend, said)).unwrap_or(0);
    let read = before_unread(conn, conversation).map_or(seen, |before| seen.min(before));
    let (from, to) = (integer(conn, &unsaid_name(&friend)).unwrap_or(0), sent_up_to(conn, conversation, read).1);
    if to > from { (from, to) } else { (0, 0) }
}

/// The SENT_AT of the friend's messages up to the one with the time `at` in the store: the latest of them, and the one
/// that says "read up to here". A friend's clock may have been ahead, so that the message was kept with another time.
fn sent_up_to(conn: &Connection, conversation: &str, at: i64) -> (i64, i64) {
    let to = (at as f64 + 0.999) / 1000.0;
    let one = |sql: &str| conn.query_row(sql, params![conversation, to], |r| r.get::<_, Option<f64>>(0)).unwrap_or(None);
    let (ahead, next) = sent_ahead::around(conn, conversation, to);
    let Some(ahead) = ahead.map(millis).filter(|ahead| *ahead > at) else { return (at, at) };
    // Another device of theirs may have the right time: nothing that comes after counts as read with it.
    let after = one("SELECT min(sent_at) FROM messages WHERE conversation_id=?1 AND direction=0 AND kind IN (0,1) AND sent_at>?2
        AND NOT EXISTS(SELECT 1 FROM sent_ahead a WHERE a.conversation_id=messages.conversation_id AND a.item_id=messages.item_id)");
    let next = [after, next].into_iter().flatten().map(millis).min();
    (ahead, next.map_or(ahead, |next| ahead.min(next - 1)))
}

fn unread(conn: &Connection, conversation: &str) -> u64 {
    let sql = "SELECT max(unread_count, 0) FROM friends WHERE conversation_id=?1";
    conn.query_row(sql, [conversation], |r| r.get::<_, i64>(0)).unwrap_or(0) as u64
}

/// Just before the oldest unread one. `None`: nothing is unread.
fn before_unread(conn: &Connection, conversation: &str) -> Option<i64> {
    let unread = unread(conn, conversation);
    if unread == 0 {
        return None;
    }
    // The unread ones are the newest that arrived, whenever they were sent.
    let newest = (0..unread.min(500))
        .map_while(|newer| sync_history::incoming_item(conn, conversation, newer).ok().flatten());
    Some(newest.map(|item| millis(item.sent_at) - 1).min().unwrap_or(0).max(0))
}
