//! Messages that carry a linked app's events (the helper's `service/plugins.rs`): a line `SZP2 {json}` ends the text.
//! What counts as unread must be the same in Rust and in SQL, and SQLite is built without its JSON functions, so both
//! look for the same compact fields after the marker.

use rusqlite::{params, Connection, OptionalExtension, Result};

use super::sync_log::{set_state, states_with_prefix};
use rusqlite::types::Value;

/// How far a linked app's conversation was read, as the person's devices tell each other: this and a key only they
/// can make, to a time in milliseconds. It only moves on.
pub const READ: &str = "lr/";
/// How far a friend's chat was read (`store/presence.rs`). A name of its own, which older helpers leave alone: they
/// would cut a time of a friend's clock that is ahead, and tell theirs back without end.
pub const SEEN: &str = "lp/";
/// Under the same prefix, first in order: up to where a friend is never told that the person read.
pub const UNSAID: &str = "lp/-";
/// Whether it is muted, told the same way: the time it was said, even for sound and odd for none.
pub const MUTE: &str = "lm/";
/// When it is heard again, if the person said so: under the name of its mute, that mute's time and the end. It counts
/// only beside that very mute. Older helpers leave it alone and hear of the end once it is there.
const MUTE_END: &str = "lu/";

/// How far the person deleted it, told the same way.
pub const DELETED: &str = "lx/";
/// The same, as far as this device did it; never told.
pub const DELETED_HERE: &str = "lz/";

/// Which devices of friends take reactions, edits and taking back: this and a key made from the device's. One of the
/// person's devices hears it, and all of them know.
pub const CHANGES: &str = "lc/";

fn changes_name(device: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"changes", device]);
    format!("{CHANGES}{}", hex::encode(digest))
}
pub fn takes_changes(conn: &Connection, device: &[u8; 32]) -> bool {
    matches!(super::sync_log::state(conn, &changes_name(device)), Ok(Value::Integer(1..)))
}
/// Whether that was news.
pub fn note_changes(conn: &Connection, device: &[u8; 32]) -> super::Result<bool> {
    mark_read(conn, &changes_name(device), 1)
}

/// The same for words with a file and albums, which its app has to draw.
fn captions_name(device: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"captions", device]);
    format!("{CHANGES}{}", hex::encode(digest))
}
pub fn shows_captions(conn: &Connection, device: &[u8; 32]) -> bool {
    matches!(super::sync_log::state(conn, &captions_name(device)), Ok(Value::Integer(1..)))
}
/// Whether that was news.
pub fn note_captions(conn: &Connection, device: &[u8; 32]) -> super::Result<bool> {
    mark_read(conn, &captions_name(device), 1)
}

/// The same for messages of a linked app that disappear by themselves.
fn ends_name(device: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"ends", device]);
    format!("{CHANGES}{}", hex::encode(digest))
}
pub fn takes_ends(conn: &Connection, device: &[u8; 32]) -> bool {
    matches!(super::sync_log::state(conn, &ends_name(device)), Ok(Value::Integer(1..)))
}
/// Whether that was news.
pub fn note_ends(conn: &Connection, device: &[u8; 32]) -> super::Result<bool> {
    mark_read(conn, &ends_name(device), 1)
}

/// The same for leaving out translation and voice to text in the chats of an app that wants neither.
fn without_ai_name(device: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"without ai", device]);
    format!("{CHANGES}{}", hex::encode(digest))
}
pub fn takes_without_ai(conn: &Connection, device: &[u8; 32]) -> bool {
    matches!(super::sync_log::state(conn, &without_ai_name(device)), Ok(Value::Integer(1..)))
}
/// Whether that was news.
pub fn note_without_ai(conn: &Connection, device: &[u8; 32]) -> super::Result<bool> {
    mark_read(conn, &without_ai_name(device), 1)
}

/// The same for comparing by scan and by three words.
fn compares_name(device: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"compares", device]);
    format!("{CHANGES}{}", hex::encode(digest))
}
pub fn compares(conn: &Connection, device: &[u8; 32]) -> bool {
    matches!(super::sync_log::state(conn, &compares_name(device)), Ok(Value::Integer(1..)))
}
/// Whether that was news.
pub fn note_compares(conn: &Connection, device: &[u8; 32]) -> super::Result<bool> {
    mark_read(conn, &compares_name(device), 1)
}

/// Feedback the person sent carries no name, so their devices tell each other which was theirs, the same way.
fn feedback_name(item: &str) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"feedback", item.as_bytes()]);
    format!("{CHANGES}{}", hex::encode(digest))
}
pub fn is_own_feedback(conn: &Connection, item: &str) -> bool {
    matches!(super::sync_log::state(conn, &feedback_name(item)), Ok(Value::Integer(1..)))
}
pub fn note_own_feedback(conn: &Connection, item: &str) -> super::Result<bool> {
    mark_read(conn, &feedback_name(item), 1)
}

/// The same for a group's messages, which came later.
const GROUP_CHANGES: &str = "lg/";
pub fn takes_group_changes(conn: &Connection, device: &[u8; 32]) -> bool {
    let name = changes_name(device).replacen(CHANGES, GROUP_CHANGES, 1);
    matches!(super::sync_log::state(conn, &name), Ok(Value::Integer(1..)))
}
/// Whether that was news.
pub fn note_group_changes(conn: &Connection, device: &[u8; 32]) -> super::Result<bool> {
    mark_read(conn, &changes_name(device).replacen(CHANGES, GROUP_CHANGES, 1), 1)
}

/// What each device tells the person's others about linked conversations.
pub(crate) fn shared_marks(conn: &Connection) -> Vec<(String, i64)> {
    [SEEN, READ, MUTE, CHANGES, DELETED].into_iter().flat_map(|prefix| marks(conn, prefix)).collect()
}

pub fn read_marks(conn: &Connection) -> Vec<(String, i64)> {
    marks(conn, READ)
}
/// What was deleted on another device and not yet here.
pub fn marks_to_delete(conn: &Connection) -> Vec<(String, i64)> {
    let done: std::collections::HashMap<_, _> = marks(conn, DELETED_HERE).into_iter().collect();
    let here = |name: &str| done.get(&name.replacen(DELETED, DELETED_HERE, 1)).copied().unwrap_or(0);
    marks(conn, DELETED).into_iter().filter(|(name, at)| *at > here(name)).collect()
}
/// Whether the person deleted this chat, on any of their devices, whatever came since.
pub fn was_deleted(conn: &Connection, name: &str) -> bool {
    [DELETED, DELETED_HERE]
        .iter()
        .any(|kind| matches!(super::sync_log::state(conn, &format!("{kind}{name}")), Ok(Value::Integer(_))))
}
fn marks(conn: &Connection, prefix: &str) -> Vec<(String, i64)> {
    let marks = states_with_prefix(conn, prefix).unwrap_or_default();
    marks.into_iter().filter_map(|(name, at)| if let Value::Integer(at) = at { Some((name, at)) } else { None }).collect()
}

pub fn is_muted(conn: &Connection, name: &str) -> bool {
    matches!(super::sync_log::state(conn, name), Ok(Value::Integer(at)) if at & 1 == 1)
        && said_end(conn, name).is_none_or(|until| until > now_ms())
}
fn now_ms() -> i64 {
    (super::unix_now() * 1000.0) as i64
}

/// Until when it is muted, in milliseconds, if that ends by itself.
pub fn muted_until(conn: &Connection, name: &str) -> Option<i64> {
    said_end(conn, name).filter(|until| *until > now_ms())
}
/// The same, also when it is over and nobody noted that yet.
fn said_end(conn: &Connection, name: &str) -> Option<i64> {
    let Ok(Value::Integer(at)) = super::sync_log::state(conn, name) else { return None };
    let end = super::sync_log::state_bytes(conn, &name.replacen(MUTE, MUTE_END, 1)).ok().flatten()?;
    (at & 1 == 1 && mark_time(&end) == at).then(|| mark_time(end.get(8..).unwrap_or_default()))
}

/// The person muted a chat, until a time or for good, or wants to hear it again.
pub fn mute(conn: &Connection, name: &str, on: bool, until: Option<i64>) -> super::Result<()> {
    let at = next_switch(conn, name, on);
    if let Some(until) = until.filter(|_| on) {
        // First: a mute is never kept without its end.
        set_state(conn, &name.replacen(MUTE, MUTE_END, 1), Value::Blob(end_bytes(at, until).to_vec()))?;
    }
    mark_read(conn, name, at)?;
    Ok(())
}
fn end_bytes(at: i64, until: i64) -> [u8; 32] {
    let mut bytes = mark_bytes(at);
    bytes[8..16].copy_from_slice(&until.to_be_bytes());
    bytes
}

pub(crate) fn is_mute_end(name: &str) -> bool {
    name.starts_with(MUTE_END)
}
/// The ends as this device's others are told of them.
pub(crate) fn mute_ends(conn: &Connection) -> Vec<(String, Vec<u8>)> {
    let ends = states_with_prefix(conn, MUTE_END).unwrap_or_default();
    ends.into_iter().filter_map(|(name, end)| if let Value::Blob(end) = end { Some((name, end)) } else { None }).collect()
}
/// One another device told. The later mute's is kept, as the later mute is, and of one time the later end: whichever
/// comes first, both devices keep the same.
pub(crate) fn note_mute_end(conn: &Connection, name: &str, end: &[u8]) -> super::Result<()> {
    let held = super::sync_log::state_bytes(conn, name)?;
    if held.is_none_or(|held| held.as_slice() < end) {
        set_state(conn, name, Value::Blob(end.to_vec()))?;
    }
    Ok(())
}

/// Chats whose time is over are heard again. Every device of the person's says so with the same mark, next after the
/// mute's own: whatever they said later stands, and older devices hear it too. Whether there was one.
pub fn end_mutes(conn: &Connection) -> super::Result<bool> {
    // Keep the active deadlines until the store changes. Expired or superseded
    // end records remain available to sync without being re-read on every tick.
    let (earliest, active) = super::memo::kept(conn, "active_mute_ends", &[], || {
        let mut active = Vec::new();
        for (name, value) in states_with_prefix(conn, MUTE_END)? {
            let Value::Blob(end) = value else { continue };
            let name = name.replacen(MUTE_END, MUTE, 1);
            let Value::Integer(at) = super::sync_log::state(conn, &name)? else { continue };
            if at & 1 == 1 && mark_time(&end) == at {
                let until = mark_time(end.get(8..).unwrap_or_default());
                active.push((name, at, until));
            }
        }
        let earliest = active.iter().map(|(_, _, until)| *until).min();
        Ok((earliest, std::sync::Arc::new(active)))
    })?;
    if earliest.is_none_or(|until| until > now_ms()) {
        return Ok(false);
    }
    let mut ended = false;
    for (name, at, until) in active.iter() {
        if *until <= now_ms() {
            ended |= mark_read(conn, name, *at + 1)?;
        }
    }
    Ok(ended)
}

/// What was muted as `gone` is `kept` now: the later word of the two stands, with its end. Whether that was news.
pub fn follow_mute(conn: &Connection, gone: &str, kept: &str) -> super::Result<bool> {
    let Ok(Value::Integer(at)) = super::sync_log::state(conn, gone) else { return Ok(false) };
    if let Some(end) = super::sync_log::state_bytes(conn, &gone.replacen(MUTE, MUTE_END, 1))? {
        note_mute_end(conn, &kept.replacen(MUTE, MUTE_END, 1), &end)?;
    }
    mark_read(conn, kept, at)
}

/// Whether the person switched "accept files" of a friend off: then photos don't come by themselves either. Told like
/// a mute, under a name of its own. Never touched is not off.
fn files_name(friend: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"files", friend]);
    format!("{MUTE}{}", hex::encode(digest))
}
pub fn refuses_files(conn: &Connection, friend: &[u8; 32]) -> bool {
    is_muted(conn, &files_name(friend))
}
pub fn set_refuses_files(conn: &Connection, friend: &[u8; 32], refuses: bool) -> super::Result<bool> {
    set_switch(conn, &files_name(friend), refuses)
}

/// A switch the person moved on this device, under [`MUTE`]: odd for on. Their last word counts whatever the clocks
/// say, so it is always later than the one held, which may come from a clock that was ahead.
pub fn set_switch(conn: &Connection, name: &str, on: bool) -> super::Result<bool> {
    mark_read(conn, name, next_switch(conn, name, on))
}
fn next_switch(conn: &Connection, name: &str, on: bool) -> i64 {
    let held = match super::sync_log::state(conn, name) {
        Ok(Value::Integer(held)) => held,
        _ => 0,
    };
    let at = held.saturating_add(1).max((super::unix_now() * 1000.0) as i64);
    if (at & 1 == 1) == on { at } else { at.saturating_add(1) }
}

/// `name` with its prefix. Whether that was news.
pub fn mark_read(conn: &Connection, name: &str, at: i64) -> super::Result<bool> {
    let held = match super::sync_log::state(conn, name) {
        Ok(Value::Integer(held)) => held,
        _ => 0,
    };
    if at > held {
        set_state(conn, name, at.into())?;
    }
    Ok(at > held)
}

/// A mark as an event carries it: older helpers take a setting of 32 bytes and leave one they don't know alone.
pub(crate) fn mark_bytes(at: i64) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&at.to_be_bytes());
    bytes
}
pub(crate) fn mark_time(bytes: &[u8]) -> i64 {
    bytes.get(..8).and_then(|b| b.try_into().ok()).map_or(0, i64::from_be_bytes)
}


const MARKER: &str = "\nSZP2 {";
const QUIET: [&str; 16] = [
    "\"from_me\":true",
    "\"history\":true",
    "\"update\":true",
    "\"kind\":\"thread\"",
    "\"kind\":\"result\"",
    "\"kind\":\"pair\"",
    "\"kind\":\"refused\"",
    "\"notice\":true",
    "\"kind\":\"members\"",
    "\"kind\":\"reactions\"",
    "\"kind\":\"app\"",
    "\"kind\":\"request\"",
    "\"kind\":\"media\"",
    "\"kind\":\"action\"",
    "\"kind\":\"hello\"",
    "\"kind\":\"read\"",
];
/// Records about an app and its conversations, never a line of one.
const RECORDS: [&str; 10] = [
    "\"kind\":\"result\"",
    "\"kind\":\"thread\"",
    "\"kind\":\"members\"",
    "\"kind\":\"reactions\"",
    "\"kind\":\"app\"",
    "\"kind\":\"request\"",
    "\"kind\":\"media\"",
    "\"kind\":\"action\"",
    "\"kind\":\"hello\"",
    "\"kind\":\"read\"",
];

/// Whether a message never counts as unread and never notifies: imports, the person's own messages from the other
/// app, corrections, conversation records and reply results.
pub fn is_quiet(body: &str) -> bool {
    says(body, &QUIET)
}

/// Whether a sleeping device is worth waking for it: a message, someone who asks to become a contact, or an app that
/// needs the person.
pub fn is_news(body: &str) -> bool {
    !is_quiet(body) || (says(body, &["\"kind\":\"request\""]) && says(body, &["\"state\":\"waiting\""]))
        || (says(body, &["\"kind\":\"app\""]) && says(body, &["\"alert\":true"]))
}

/// Whether the line that ends `body` is an app's and has one of `fields` itself: what a card in it or the words of a
/// person say doesn't count.
fn says(body: &str, fields: &[&str]) -> bool {
    let Some(own) = body.rfind(MARKER).and_then(|at| own_fields(body[at + MARKER.len() - 1..].trim_end())) else {
        return false;
    };
    let written = |(key, value): &(&str, &str)| {
        fields.iter().any(|f| f.strip_prefix(key).and_then(|rest| rest.strip_prefix(':')) == Some(value))
    };
    own.iter().any(|(key, _)| *key == "\"source\"") && own.iter().any(written)
}

/// The fields of the JSON object `raw` as they are written, without those inside them. `None` when it isn't one object.
fn own_fields(raw: &str) -> Option<Vec<(&str, &str)>> {
    let (mut own, mut key, mut start, mut depth) = (Vec::new(), None, 0, 0usize);
    let (mut quoted, mut escaped) = (false, false);
    for (at, byte) in raw.bytes().enumerate() {
        if quoted {
            (quoted, escaped) = (escaped || byte != b'"', !escaped && byte == b'\\');
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => {
                depth += 1;
                if depth == 1 {
                    start = at + 1;
                }
            }
            b':' if depth == 1 && key.is_none() => {
                key = Some(raw[start..at].trim());
                start = at + 1;
            }
            b',' | b'}' if depth == 1 => {
                if let Some(key) = key.take() {
                    own.push((key, raw[start..at].trim()));
                }
                start = at + 1;
                if byte == b'}' {
                    return (start == raw.len()).then_some(own);
                }
            }
            b'}' | b']' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

/// Lets SQL ask what [`says`] does: `linked_says(body, 'field field')`.
pub(super) fn teach(conn: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("linked_says", 2, flags, |ctx| {
        let (body, fields) = (ctx.get_raw(0).as_str_or_null()?, ctx.get_raw(1).as_str()?);
        Ok(body.is_some_and(|body| says(body, &fields.split(' ').collect::<Vec<_>>())))
    })
}

/// [`says`] as SQL over `messages.body`.
pub fn says_sql(fields: &[&str]) -> String {
    format!("(instr(coalesce(body,''),char(10)||'SZP2 {{')>0 AND linked_says(body,'{}'))", fields.join(" "))
}

/// SQL over `messages.body`: the text after the marker holds one of `fields` somewhere. For reading again what may
/// matter; [`says_sql`] decides what a message is.
pub fn carries(fields: &[&str]) -> String {
    let marker = "instr(coalesce(body,''),char(10)||'SZP2 {')";
    let any: Vec<String> = fields.iter().map(|f| format!("instr(substr(body,{marker}),'{f}')>0")).collect();
    format!("({marker}>0 AND ({}))", any.join(" OR "))
}

/// [`is_quiet`] as SQL over `messages.body`.
pub fn quiet_sql() -> String {
    says_sql(&QUIET)
}

/// SQL over a row of `messages`: never a bubble or a preview. The source reads what it sends and receives while
/// pairing: the incoming pair message, and whether its own refusal was delivered.
pub fn hidden_sql() -> String {
    format!(
        "({} OR (direction=1 AND {}) OR (direction=0 AND {}))",
        says_sql(&RECORDS),
        says_sql(&["\"kind\":\"pair\""]),
        says_sql(&["\"kind\":\"refused\""])
    )
}

/// SQL that leaves out, among the messages `m`, those shown in a linked app's chats and those shown nowhere.
pub(crate) fn not_linked_sql(conn: &Connection) -> String {
    let any = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='szp_items'";
    if !conn.prepare(any).and_then(|mut q| q.exists([])).unwrap_or(false) {
        return String::new();
    }
    " AND (instr(coalesce(m.body,''),char(10)||'SZP2 {')=0 OR (NOT EXISTS(SELECT 1 FROM szp_apps a
     WHERE a.peer=m.conversation_id AND a.linked=1) AND EXISTS(SELECT 1 FROM szp_items i WHERE i.seq=m.seq
     AND i.kind=i.outgoing)))".to_owned()
}

// Contacts that are only an app's sender. The device that scanned the app's code marks them, and its other devices note
// it from the contact's own sync event (`sync/capture.rs`, `sync/apply.rs`).
const SENDER: &str = "app_sender/";
const NOTED: &str = "app_sender_noted/";

fn set(conn: &Connection, key: String, source: &str) -> Result<()> {
    conn.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![key, source]).map(drop)
}

/// `conversation` is only the sender of the app `source`.
pub fn mark_sender(conn: &Connection, conversation: &str, source: &str) -> Result<()> {
    set(conn, format!("{SENDER}{conversation}"), source)
}

/// The app `conversation` was marked as the sender of.
pub fn marked_sender(conn: &Connection, conversation: &str) -> Option<String> {
    let key = format!("{SENDER}{conversation}");
    conn.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
}

/// Another of the person's devices marked `conversation`.
pub fn note_sender(conn: &Connection, conversation: &str, source: &str) -> Result<()> {
    set(conn, format!("{NOTED}{conversation}"), source)
}

/// What [`note_sender`] noted: (conversation, source).
pub fn noted_senders(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut find = conn.prepare("SELECT substr(key,?2),value FROM meta WHERE key>=?1 AND key<?1||x'7f'")?;
    let rows = find.query_map(params![NOTED, NOTED.len() as i64 + 1], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

pub fn forget_noted_sender(conn: &Connection, conversation: &str) -> Result<()> {
    conn.execute("DELETE FROM meta WHERE key=?1", [format!("{NOTED}{conversation}")]).map(drop)
}
