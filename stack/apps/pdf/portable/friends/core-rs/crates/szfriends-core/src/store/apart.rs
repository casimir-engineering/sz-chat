//! Messages of a linked app that come with a condition: they go away at their end, or nothing may translate or transcribe
//! them. They go only to devices that keep it, whichever other devices the person has.

use rusqlite::{params, types::Value, Connection, OptionalExtension};

use super::linked::{mark_read, takes_ends, CHANGES};
use super::sync_log::{set_state, state, states_with_prefix, Vector};
use super::{OutboxEntry, OutboxKind, Result};

const MARK: &str = "\nSZP2 ";
/// Whether an app's messages may be translated, by conversation and source: the time it said so, even for yes and odd
/// for no. Only on this device.
const SAID: &str = "la/";
/// That what was here before this was kept has been read for it.
const READ: &str = "la";
/// Conversations to which this device gives an app's messages: only there it chooses among the other side's devices.
const GIVES: &str = "lh/";
/// What the devices of the person on the other side can, as that person said.
const LISTED: &str = "ld/";
const LISTED_MAX: usize = 32_768;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub ends: bool,
    pub no_ai: bool,
}

impl Rule {
    pub fn any(self) -> bool {
        self.ends || self.no_ai
    }
}

fn name(device: &[u8; 32]) -> String {
    let digest = szfriends_crypto::blake2b::<20>(None, &[b"apart", device]);
    format!("{CHANGES}{}", hex::encode(digest))
}

/// Whether a device of the person leaves out what an app does not want, and passes such messages on only to devices that
/// do the same.
pub fn takes(conn: &Connection, device: &[u8; 32]) -> bool {
    matches!(state(conn, &name(device)), Ok(Value::Integer(1..)))
}

/// Whether that was news.
pub fn note(conn: &Connection, device: &[u8; 32]) -> Result<bool> {
    mark_read(conn, &name(device), 1)
}

fn meta(text: &str) -> Option<&str> {
    text.rfind(MARK).map(|at| &text[at + MARK.len()..]).filter(|meta| meta.starts_with('{'))
}

fn of_text(text: &str) -> Rule {
    // What the app says of itself goes to everybody: with it alone nothing of the app is shown.
    let Some(meta) = meta(text).filter(|meta| !meta.contains("\"kind\":\"app\"")) else { return Rule::default() };
    Rule { ends: meta.contains("\"expires\":{"), no_ai: meta.contains("\"ai\":false") }
}

/// The condition of a message in this conversation. An earlier version left it out of the message itself: then what its
/// app says of all of them counts.
pub fn of_message(conn: &Connection, conversation: &str, text: &str) -> Rule {
    let mut rule = of_text(text);
    if !rule.no_ai && any_files(conn) {
        let said = meta(text).and_then(|meta| serde_json::from_str::<serde_json::Value>(meta).ok());
        let source = said.as_ref().filter(|said| said["kind"] != "app").and_then(|said| said["source"].as_str());
        rule.no_ai = source.is_some_and(|s| state(conn, &source_key(conversation, s)).is_ok_and(|v| wants_none(&v)));
    }
    rule
}

/// Whether a device of the person may have it.
pub fn may(conn: &Connection, rule: Rule, device: &[u8; 32]) -> bool {
    (!rule.ends || takes_ends(conn, device)) && (!rule.no_ai || takes(conn, device))
}

fn source_key(conversation: &str, source: &str) -> String {
    format!("{SAID}{conversation}/{source}")
}

fn wants_none(value: &Value) -> bool {
    matches!(value, Value::Integer(said) if said & 1 == 1)
}

/// Notes what an app says about its messages. Before anything is passed on.
pub(crate) fn hear(conn: &Connection, conversation: &str, text: &str) -> Result<()> {
    let Some(meta) = meta(text).filter(|meta| meta.contains("\"ai\":")) else { return Ok(()) };
    let Ok(said) = serde_json::from_str::<serde_json::Value>(meta) else { return Ok(()) };
    let (Some(source), Some(ai)) = (said["source"].as_str().filter(|s| s.len() <= 128), said["ai"].as_bool()) else {
        return Ok(());
    };
    let key = source_key(conversation, source);
    if said["kind"] == "app" {
        let at = said["timestamp_ms"].as_i64().unwrap_or(0).clamp(0, i64::MAX / 4);
        mark_read(conn, &key, at * 2 + i64::from(!ai))?;
    } else if !ai && state(conn, &key)? == Value::Null {
        mark_read(conn, &key, 1)?;
    }
    Ok(())
}

/// What apps said before this was kept: their word is among the messages.
fn read_once(conn: &Connection) {
    if !matches!(state(conn, READ), Ok(Value::Null)) {
        return;
    }
    let _ = super::sync_log::atomically(conn, |conn| {
        let sql = "SELECT conversation_id,body FROM messages WHERE kind=0 AND instr(body,char(10)||'SZP2 {')>0
            AND instr(body,'\"kind\":\"app\"')>0 AND instr(body,'\"ai\":')>0";
        let mut q = conn.prepare_cached(sql)?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            hear(conn, &row.get::<_, String>(0)?, &row.get::<_, String>(1)?)?;
        }
        set_state(conn, READ, 1.into())
    });
}

/// Whether files in this conversation belong to an app that wants no translation: a file does not say it itself.
fn files(conn: &Connection, conversation: &str) -> bool {
    read_once(conn);
    let all = states_with_prefix(conn, &format!("{SAID}{conversation}/")).unwrap_or_default();
    all.iter().any(|(_, value)| wants_none(value))
}

/// Whether an app here ever said anything of it: a message of its may have been held back that has no condition now.
pub(crate) fn spoke(conn: &Connection, conversation: &str) -> bool {
    read_once(conn);
    states_with_prefix(conn, &format!("{SAID}{conversation}/")).is_ok_and(|all| !all.is_empty())
}

/// Whether any app wants none.
pub(crate) fn any_files(conn: &Connection) -> bool {
    read_once(conn);
    states_with_prefix(conn, SAID).unwrap_or_default().iter().any(|(_, value)| wants_none(value))
}

pub(crate) fn of_file(conn: &Connection, conversation: &str) -> Rule {
    Rule { ends: false, no_ai: files(conn, conversation) }
}

/// The text of an app's message, or of an answer to it, with the condition in it.
pub fn with_rule(conn: &Connection, conversation: &str, mut text: String) -> String {
    read_once(conn);
    let _ = hear(conn, conversation, &text);
    let Some(said) = meta(&text).filter(|meta| meta.ends_with('}') && !meta.contains("\"ai\":")) else { return text };
    let said: Option<serde_json::Value> = serde_json::from_str(said).ok();
    let source = said.as_ref().and_then(|said| said["source"].as_str());
    let none = source.is_some_and(|s| state(conn, &source_key(conversation, s)).is_ok_and(|v| wants_none(&v)));
    if none {
        text.pop();
        text.push_str(",\"ai\":false}");
    }
    text
}

/// This device gives an app's messages to this person.
pub fn gives(conn: &Connection, conversation: &str) {
    let key = format!("{GIVES}{conversation}");
    if matches!(state(conn, &key), Ok(Value::Null)) {
        let _ = set_state(conn, &key, 1.into());
    }
}

pub fn gives_to(conn: &Connection, conversation: &str) -> bool {
    matches!(state(conn, &format!("{GIVES}{conversation}")), Ok(Value::Integer(1..)))
}

pub fn given(conn: &Connection) -> Vec<String> {
    let all = states_with_prefix(conn, GIVES).unwrap_or_default();
    all.into_iter().filter_map(|(key, _)| key.strip_prefix(GIVES).map(str::to_owned)).collect()
}

fn list(conn: &Connection, conversation: &str) -> Option<serde_json::Value> {
    let Ok(Value::Text(value)) = state(conn, &format!("{LISTED}{conversation}")) else { return None };
    serde_json::from_str(&value).ok()
}

/// What a hello of the person says of their devices. Each of them says hello and may know less than another, an older one
/// nothing of the kind (`every`: only what all of them can): so it is only ever added to. Whether it says something of
/// each: only then its names count too.
pub fn listed(conn: &Connection, conversation: &str, devices: &serde_json::Value, every: bool) -> Result<bool> {
    let key = format!("{LISTED}{conversation}");
    let before = list(conn, conversation).filter(|list| list["devices"].is_object());
    let Some(devices) = devices.as_object() else {
        if before.is_none() {
            set_state(conn, &key, serde_json::json!({ "every": every }).to_string().into())?;
        }
        return Ok(before.is_none());
    };
    let mut all = before.and_then(|list| list["devices"].as_object().cloned()).unwrap_or_default();
    let said = |can: &serde_json::Value| -> Vec<String> {
        let can = can.as_array().into_iter().flatten().filter_map(serde_json::Value::as_str);
        can.filter(|one| one.len() <= 32).take(32).map(str::to_owned).collect()
    };
    for (device, can) in devices.iter().filter(|(device, _)| device.len() == 64).take(64) {
        let mut both = all.get(device).map(said).unwrap_or_default();
        both.extend(said(can));
        both.sort();
        both.dedup();
        all.insert(device.clone(), both.into());
    }
    let value = serde_json::json!({ "devices": all }).to_string();
    let value = if value.len() > LISTED_MAX { serde_json::json!({ "devices": devices }).to_string() } else { value };
    if value.len() <= LISTED_MAX {
        set_state(conn, &key, value.into())?;
    }
    Ok(true)
}

/// What the devices of the person on the other side can between them: those that can have it get it.
pub fn some_may(conn: &Connection, conversation: &str, rule: Rule) -> bool {
    let sql = "SELECT identity_pk FROM friends WHERE conversation_id=?1";
    let root: Option<Vec<u8>> = conn.query_row(sql, [conversation], |r| r.get(0)).optional().ok().flatten().flatten();
    let Some(root) = root.and_then(|root| <[u8; 32]>::try_from(root).ok()) else { return false };
    let devices = super::captions::devices(conn, &root).unwrap_or_default();
    devices.iter().any(|device| friend_may(conn, conversation, rule, device))
}

/// Whether all of the person's devices on the other side take everything, not only one of them.
pub fn all_may(conn: &Connection, conversation: &str) -> bool {
    let sql = "SELECT identity_pk FROM friends WHERE conversation_id=?1";
    let root: Option<Vec<u8>> = conn.query_row(sql, [conversation], |r| r.get(0)).optional().ok().flatten().flatten();
    let Some(root) = root.and_then(|root| <[u8; 32]>::try_from(root).ok()) else { return false };
    let devices = super::captions::devices(conn, &root).unwrap_or_default();
    let rule = Rule { ends: true, no_ai: true };
    !devices.is_empty() && devices.iter().all(|device| friend_may(conn, conversation, rule, device))
}

/// Changes with everything that decides who may have a message.
pub fn known(conn: &Connection) -> [u8; 20] {
    let marks = states_with_prefix(conn, CHANGES).map_or(0, |all| all.len()) as u64;
    let listed = states_with_prefix(conn, LISTED).unwrap_or_default();
    let mut all = marks.to_be_bytes().to_vec();
    for (key, value) in listed {
        all.extend_from_slice(key.as_bytes());
        if let Value::Text(value) = value {
            all.extend_from_slice(value.as_bytes());
        }
    }
    szfriends_crypto::blake2b::<20>(None, &[&all])
}

/// Whether a device of the person on the other side may have it.
pub fn friend_may(conn: &Connection, conversation: &str, rule: Rule, device: &[u8; 32]) -> bool {
    if may(conn, rule, device) {
        return true;
    }
    let Some(value) = list(conn, conversation) else { return false };
    let can = &value["devices"][hex::encode(device)];
    let says = |what: &str| can.as_array().is_some_and(|can| can.iter().any(|one| one == what));
    let ends = !rule.ends || value["every"] == true || takes_ends(conn, device) || says("expires");
    ends && (!rule.no_ai || takes(conn, device) || says("ai"))
}

/// The condition of what waits for a person, where this device chooses among their devices.
pub fn of_entry(conn: &Connection, entry: &OutboxEntry) -> Option<Rule> {
    if !gives_to(conn, &entry.conversation_id) {
        return None;
    }
    let rule = match entry.kind {
        OutboxKind::Message => of_item(conn, &entry.conversation_id, entry.item_id.as_deref()?),
        OutboxKind::Offer => of_file(conn, &entry.conversation_id),
        _ => return None,
    };
    rule.any().then_some(rule)
}

/// The condition of a message that is here.
pub fn of_item(conn: &Connection, conversation: &str, item: &str) -> Rule {
    let sql = "SELECT kind,body FROM messages WHERE conversation_id=?1 AND item_id=?2";
    let row = conn.query_row(sql, [conversation, item], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)));
    match row.optional().ok().flatten() {
        Some((1, _)) => of_file(conn, conversation),
        Some((_, Some(text))) => of_message(conn, conversation, &text),
        _ => Rule::default(),
    }
}

// Events that came without their content, from a device that may not pass it on or never had it. `old`: from before
// this was kept, when such a message counted as deleted; 2: one of those that came since.
// `sync_before`: up to where the events were here by then. Until then a device passed on all it had.
// `sync_first`: what a device held when it first came after that; an empty author stands for that it did.
// `sync_asked`: what a device was asked for already, and what it held then.
const TABLE: &str = "CREATE TABLE sync_withheld(id INTEGER PRIMARY KEY AUTOINCREMENT,author BLOB NOT NULL,
 seq INTEGER NOT NULL,old INTEGER NOT NULL DEFAULT 0,gone BLOB NOT NULL DEFAULT x'',UNIQUE(author,seq));
CREATE TABLE sync_before(author BLOB PRIMARY KEY NOT NULL,seq INTEGER NOT NULL);
INSERT INTO sync_before SELECT author,max(seq) FROM sync_events GROUP BY author;
CREATE TABLE sync_first(device BLOB NOT NULL,author BLOB NOT NULL,seq INTEGER NOT NULL,PRIMARY KEY(device,author));
CREATE TABLE sync_asked(device BLOB PRIMARY KEY NOT NULL,held BLOB NOT NULL,at INTEGER NOT NULL,up_to INTEGER NOT NULL);";
/// So many bytes of a device's key name it in `gone`: those that said they have not got it.
const SHORT: usize = 8;

/// `kinds`: those of events that can be without their content. Whether it was not kept until now.
pub(crate) fn ready(conn: &Connection, kinds: [i64; 2]) -> Result<bool> {
    let there = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='sync_withheld')";
    if conn.query_row(there, [], |r| r.get::<_, bool>(0))? {
        return Ok(false);
    }
    super::sync_log::atomically(conn, |conn| {
        conn.execute_batch(TABLE)?;
        conn.execute(
            "INSERT INTO sync_withheld(author,seq,old) SELECT author,seq,1 FROM sync_events
            WHERE body IS NULL AND applied=1 AND kind IN(?1,?2) ORDER BY author,seq",
            kinds,
        )?;
        Ok(true)
    })
}

/// What another device holds, before anything goes to it. Only the first time counts: it had all that with its content.
pub(crate) fn note_first(conn: &Connection, device: &[u8; 32], holds: &Vector) -> Result<()> {
    let sql = "SELECT EXISTS(SELECT 1 FROM sync_first WHERE device=?1)";
    if conn.query_row(sql, [&device[..]], |r| r.get(0))? {
        return Ok(());
    }
    super::sync_log::atomically(conn, |conn| {
        let mut add = conn.prepare_cached("INSERT INTO sync_first(device,author,seq) VALUES(?1,?2,?3)")?;
        add.execute(params![&device[..], &[0u8; 0][..], 0])?;
        for (author, seq) in holds {
            add.execute(params![&device[..], &author[..], *seq as i64])?;
        }
        Ok(())
    })
}

/// Whether that device had it with its content: it was here already when this began to be kept, and there when it first came.
pub(crate) fn had(conn: &Connection, device: &[u8; 32], author: &[u8; 32], seq: u64) -> bool {
    let sql = "SELECT EXISTS(SELECT 1 FROM sync_before WHERE author=?1 AND seq>=?2)
        AND EXISTS(SELECT 1 FROM sync_first WHERE device=?3 AND author=?1 AND seq>=?2)
        AND NOT EXISTS(SELECT 1 FROM sync_withheld WHERE author=?1 AND seq=?2)";
    conn.query_row(sql, params![&author[..], seq as i64, &device[..]], |r| r.get(0)).unwrap_or(false)
}

pub(crate) fn withhold(conn: &Connection, author: &[u8; 32], seq: u64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_withheld(author,seq) VALUES(?1,?2)",
        params![author.to_vec(), seq as i64],
    )?;
    Ok(())
}

/// Whether it is missing here, and from before.
pub(crate) fn withheld(conn: &Connection, author: &[u8; 32], seq: u64) -> Option<bool> {
    let sql = "SELECT old FROM sync_withheld WHERE author=?1 AND seq=?2 AND old<2";
    conn.query_row(sql, params![author.to_vec(), seq as i64], |r| r.get(0)).optional().ok().flatten()
}

pub(crate) fn settled(conn: &Connection, author: &[u8; 32], seq: u64) -> Result<()> {
    conn.execute("DELETE FROM sync_withheld WHERE author=?1 AND seq=?2", params![author.to_vec(), seq as i64])?;
    Ok(())
}

/// It came. One from before stays noted: only a device that lacked it then can tell it from one deleted there.
pub(crate) fn came(conn: &Connection, author: &[u8; 32], seq: u64) -> Result<()> {
    let sql = "UPDATE sync_withheld SET old=2 WHERE author=?1 AND seq=?2 AND old=1";
    if conn.execute(sql, params![author.to_vec(), seq as i64])? == 0 {
        settled(conn, author, seq)?;
    }
    Ok(())
}

/// `device` says it has not got it, or no longer: with that of every other device of the person that can say so, it is gone.
pub(crate) fn gone(
    conn: &Connection,
    name: (&[u8; 32], u64),
    device: &[u8; 32],
    me: &[u8; 32],
    root: &[u8; 32],
) -> Result<()> {
    let sql = "SELECT gone FROM sync_withheld WHERE author=?1 AND seq=?2 AND old<2";
    let said = conn.query_row(sql, params![name.0.to_vec(), name.1 as i64], |r| r.get::<_, Vec<u8>>(0)).optional()?;
    let Some(mut said) = said else { return Ok(()) };
    if !said.chunks_exact(SHORT).any(|one| one == &device[..SHORT]) {
        said.extend_from_slice(&device[..SHORT]);
    }
    let others = super::captions::devices(conn, root).unwrap_or_default();
    let mut others = others.iter().filter(|one| *one != me && takes(conn, one));
    if others.all(|one| said.chunks_exact(SHORT).any(|said| said == &one[..SHORT])) {
        return settled(conn, name.0, name.1);
    }
    let sql = "UPDATE sync_withheld SET gone=?3 WHERE author=?1 AND seq=?2";
    conn.execute(sql, params![name.0.to_vec(), name.1 as i64, said])?;
    Ok(())
}

const HOUR: i64 = 3600;

/// From where on to ask `device`, at the beginning of a session. What it left unanswered is asked again only once it
/// may have it: an hour later if it holds something new, else a day later.
pub(crate) fn asked(conn: &Connection, device: &[u8; 32], held: &[u8; 20]) -> i64 {
    let sql = "SELECT held,at,up_to FROM sync_asked WHERE device=?1";
    let row = conn.query_row(sql, [&device[..]], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?, r.get(2)?)));
    let now = super::unix_now() as i64;
    match row.optional().ok().flatten() {
        Some((before, at, up_to)) if (0..if before == held { 24 * HOUR } else { HOUR }).contains(&(now - at)) => up_to,
        _ => {
            let _ = conn.execute("DELETE FROM sync_asked WHERE device=?1", [&device[..]]);
            0
        }
    }
}

pub(crate) fn note_asked(conn: &Connection, device: &[u8; 32], held: &[u8; 20], up_to: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_asked(device,held,at,up_to) VALUES(?1,?2,?3,?4) ON CONFLICT DO UPDATE SET up_to=excluded.up_to",
        params![&device[..], &held[..], super::unix_now() as i64, up_to],
    )?;
    Ok(())
}

/// The next ones to ask `device` for, all from before or none of them, and up to where that is.
pub(crate) fn missing(
    conn: &Connection,
    device: &[u8; 32],
    after: i64,
    limit: usize,
) -> Result<(Vec<([u8; 32], u64)>, bool, i64)> {
    let mut q = conn.prepare_cached("SELECT id,author,seq,gone,old FROM sync_withheld WHERE id>?1 AND old<2 ORDER BY id")?;
    let mut rows = q.query([after])?;
    let (mut all, mut old, mut last) = (Vec::new(), false, after);
    while let Some(row) = rows.next()? {
        let one: bool = row.get(4)?;
        if !all.is_empty() && one != old {
            break;
        }
        old = one;
        last = row.get(0)?;
        let said: Vec<u8> = row.get(3)?;
        if said.chunks_exact(SHORT).any(|one| one == &device[..SHORT]) {
            continue;
        }
        if let Ok(author) = row.get::<_, Vec<u8>>(1)?.try_into() {
            all.push((author, row.get::<_, i64>(2)? as u64));
        }
        if all.len() == limit {
            break;
        }
    }
    Ok((all, old, last))
}
