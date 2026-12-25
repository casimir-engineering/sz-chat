//! What people change about a message after it was sent: each side's reaction, its author's new words, or that the
//! author took it back. A change is kept by the message's ID, so it holds whichever of the two comes first, and the
//! newest one wins on every device. The message row takes the words; its time, place and unread count stay.

use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension};

use super::outbox::{withdraw, OutboxEntry, OutboxKind, OutboxState};
use super::{linked, new_identifier, unix_now, Result, Store, StoreError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    React = 1,
    Edit = 2,
    Recall = 3,
}

/// One change, as a frame and an event between own devices carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub what: What,
    /// The message's ID, 32 hex digits.
    pub item: String,
    /// Milliseconds.
    pub at: i64,
    /// The emoji (empty: none any more) or the new words.
    pub text: String,
}

/// The size of a change's fixed part: what, item, time.
pub const HEAD: usize = 25;

impl Change {
    pub fn head(&self) -> Option<Vec<u8>> {
        let mut out = vec![self.what as u8];
        out.extend(hex::decode(&self.item).ok().filter(|i| i.len() == 16)?);
        out.extend(self.at.to_be_bytes());
        Some(out)
    }

    pub fn read(head: &[u8], text: &str) -> Option<Self> {
        let what = [What::React, What::Edit, What::Recall].into_iter().find(|w| Some(&(*w as u8)) == head.first())?;
        let at = i64::from_be_bytes(head.get(17..HEAD)?.try_into().ok()?);
        let fits = match what {
            What::React => text.chars().count() <= 32,
            What::Edit => !text.trim().is_empty(),
            What::Recall => text.is_empty(),
        };
        (head.len() == HEAD && at >= 0 && fits).then(|| Self {
            what,
            item: hex::encode(&head[1..17]),
            at,
            text: text.to_owned(),
        })
    }

    /// Edits and taking back replace each other; reactions stand beside them.
    fn slot(&self, own: bool) -> &'static str {
        match (self.what, own) {
            (What::React, true) => "rm",
            (What::React, false) => "rt",
            (_, true) => "wm",
            (_, false) => "wt",
        }
    }
}

/// The setting that carries one between own devices: older ones take it for a setting they do not know.
pub(crate) const SHARED: &str = "mc/";

const TABLE: &str = "CREATE TABLE message_changes(
  person BLOB NOT NULL, item TEXT NOT NULL, slot TEXT NOT NULL, at INTEGER NOT NULL, gone INTEGER NOT NULL,
  text TEXT NOT NULL, seen INTEGER NOT NULL, shared INTEGER NOT NULL, PRIMARY KEY(person,item,slot)) WITHOUT ROWID;
 CREATE INDEX message_changes_new ON message_changes(shared) WHERE shared=0;";

/// Once per start. A device that was too old for changes until now takes those its siblings sent it before.
pub fn prepare(conn: &Connection) -> Result<()> {
    if exists(conn) {
        return Ok(());
    }
    conn.execute_batch(TABLE)?;
    conn.execute(
        "UPDATE sync_events SET applied=0 WHERE kind=?1 AND subject LIKE 'mc/%'",
        [crate::sync::Kind::Setting as i64],
    )?;
    Ok(())
}

fn exists(conn: &Connection) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='message_changes'";
    conn.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some()
}

/// Whether it was news. One taken back stays so.
fn put(conn: &Connection, person: &[u8], own: bool, change: &Change, shared: bool) -> Result<bool> {
    let seen = (unix_now() * 1000.0) as i64;
    let gone = change.what == What::Recall;
    let news = conn.execute(
        "INSERT INTO message_changes(person,item,slot,at,gone,text,seen,shared) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT DO UPDATE SET at=excluded.at,gone=excluded.gone,text=excluded.text,seen=excluded.seen,
         shared=excluded.shared WHERE (excluded.gone,excluded.at,excluded.text)>(gone,at,text)",
        params![person, change.item, change.slot(own), change.at, gone, change.text, seen, shared],
    )?;
    Ok(news > 0)
}

/// What stands for one message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub edited: bool,
    pub gone: bool,
    /// The person's own reaction and the friend's.
    pub mine: Option<String>,
    pub theirs: Option<String>,
    words: Option<String>,
}

impl State {
    /// Each emoji once, with how many chose it and whether the person did.
    pub fn reactions(&self) -> Vec<(String, i64, bool)> {
        match (&self.mine, &self.theirs) {
            (Some(mine), Some(theirs)) if mine == theirs => vec![(mine.clone(), 2, true)],
            (mine, theirs) => {
                let one = |e: &Option<String>, own| e.clone().map(|e| (e, 1, own));
                one(theirs, false).into_iter().chain(one(mine, true)).collect()
            }
        }
    }
}

/// `outgoing`: the person wrote the message, so only their words count for it.
pub fn of(conn: &Connection, conversation: &str, item: &str, outgoing: bool) -> State {
    let mut state = State::default();
    let sql = "SELECT c.slot,c.gone,c.text FROM message_changes c JOIN friends f ON f.identity_pk=c.person
        WHERE f.conversation_id=?1 AND c.item=?2";
    let Ok(mut q) = conn.prepare(sql) else { return state };
    let rows = q.query_map([conversation, item], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?)));
    for (slot, gone, text) in rows.into_iter().flatten().flatten() {
        let some = Some(text).filter(|t| !t.is_empty());
        match (slot.as_str(), gone, outgoing) {
            ("rm", ..) => state.mine = some,
            ("rt", ..) => state.theirs = some,
            ("wm", gone, true) | ("wt", gone, false) => (state.gone, state.edited, state.words) = (gone, !gone, some),
            _ => {}
        }
    }
    state
}

/// SQL over a row of `row` (`messages` or its alias): the friend took it back, so there is nothing left to read.
pub(super) fn gone_sql(conn: &Connection, row: &str) -> String {
    if !exists(conn) {
        return "0".to_owned();
    }
    format!(
        "EXISTS(SELECT 1 FROM message_changes c JOIN friends p ON p.identity_pk=c.person
          WHERE p.conversation_id={row}.conversation_id AND c.item={row}.item_id AND c.slot='wt' AND c.gone=1)"
    )
}

/// The friend just took `item` back. Unread before, it is not counted any more: the unread ones are the newest.
fn no_longer_unread(conn: &Connection, conversation: &str, item: &str) -> Result<()> {
    let counts = format!("direction=0 AND kind IN(0,1) AND NOT {}", linked::quiet_sql());
    let sql = format!(
        "UPDATE friends SET unread_count=unread_count-1 WHERE conversation_id=?1 AND unread_count>(
          SELECT count(*) FROM messages WHERE conversation_id=?1 AND {counts} AND NOT {gone}
           AND (received_at,item_id)>(SELECT received_at,item_id FROM messages WHERE conversation_id=?1 AND item_id=?2))
         AND EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND item_id=?2 AND {counts})",
        gone = gone_sql(conn, "messages")
    );
    conn.execute(&sql, [conversation, item])?;
    Ok(())
}

/// The message takes what is known about it. Private files of one that was taken back are left to delete.
pub(crate) fn settle(conn: &Connection, conversation: &str, item: &str) -> Result<Vec<PathBuf>> {
    let row: Option<(i64, i64, Option<String>)> = match exists(conn) {
        true => conn
            .query_row(
                "SELECT direction,kind,transfer_id FROM messages WHERE conversation_id=?1 AND item_id=?2",
                [conversation, item],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?,
        false => None,
    };
    let Some((direction, kind, transfer)) = row.filter(|(_, kind, _)| *kind != 2) else { return Ok(Vec::new()) };
    let state = of(conn, conversation, item, direction == 1);
    let set = |text: &str| {
        let folded = crate::presentation::search::fold_item(text, true);
        conn.execute(
            "UPDATE messages SET body=?1,folded=?2 WHERE conversation_id=?3 AND item_id=?4 AND body IS NOT ?1",
            params![text, folded, conversation, item],
        )
    };
    let mut files = Vec::new();
    if state.gone {
        set("")?;
        super::captions::forget(conn, item)?;
        if let Some(transfer) = &transfer {
            files = forget_file(conn, transfer)?;
            conn.execute(
                "UPDATE messages SET transfer_id=NULL WHERE conversation_id=?1 AND item_id=?2",
                [conversation, item],
            )?;
        }
        withdraw(conn, item, conversation, OutboxKind::Message)?;
    } else if let Some(words) = state.words {
        match kind {
            0 => drop(set(&words)?),
            _ => super::captions::edit(conn, item, &words)?,
        }
    }
    Ok(files)
}

pub(super) fn forget_file(conn: &Connection, transfer: &str) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = Vec::new();
    let paths = "SELECT staged_path,partial_path,received_path FROM transfers WHERE transfer_id=?1";
    let paths: Option<[Option<String>; 3]> =
        conn.query_row(paths, [transfer], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?])).optional()?;
    files.extend(paths.into_iter().flatten().flatten().filter(|p| !p.is_empty()).map(PathBuf::from));
    files.extend(super::transfer_files::unused_copy(conn, transfer)?.map(PathBuf::from));
    let mut previews = conn.prepare("SELECT png_name FROM transfer_thumbnails WHERE transfer_id=?1")?;
    for name in previews.query_map([transfer], |r| r.get::<_, String>(0))? {
        files.push(PathBuf::from("thumbnails").join(name?));
    }
    conn.execute("DELETE FROM transfers WHERE transfer_id=?1", [transfer])?;
    conn.execute("DELETE FROM sync_files WHERE transfer_id=?1", [transfer])?;
    conn.execute(
        "UPDATE sync_events SET body=NULL WHERE subject=?1 AND kind=?2",
        params![transfer, crate::sync::Kind::File as i64],
    )?;
    Ok(files)
}

/// Settles a message that just arrived; `true` when it had been taken back before.
pub(super) fn arrived(conn: &Connection, conversation: &str, item: &str) -> Result<bool> {
    settle(conn, conversation, item)?;
    let outgoing = "SELECT direction FROM messages WHERE conversation_id=?1 AND item_id=?2";
    let outgoing: i64 = conn.query_row(outgoing, [conversation, item], |r| r.get(0))?;
    Ok(of(conn, conversation, item, outgoing == 1).gone)
}

/// Changes when anything here does.
pub fn cursor(conn: &Connection) -> i64 {
    conn.query_row("SELECT coalesce(max(seen),0)+count(*) FROM message_changes", [], |r| r.get(0)).unwrap_or(0)
        + super::groups::changes::cursor(conn)
}

/// What the person's other devices have not been told yet: a name and its value.
pub(crate) fn unshared(conn: &Connection) -> Vec<(String, Vec<u8>)> {
    let sql = "SELECT person,item,slot,at,gone,text FROM message_changes WHERE shared=0 LIMIT 400";
    let Ok(mut q) = conn.prepare(sql) else { return Vec::new() };
    let rows = q.query_map([], |r| {
        let (person, item, slot): (Vec<u8>, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let what = match (slot.starts_with('r'), r.get(4)?) {
            (true, _) => What::React,
            (_, true) => What::Recall,
            _ => What::Edit,
        };
        Ok((person, slot, Change { what, item, at: r.get(3)?, text: r.get(5)? }))
    });
    rows.into_iter()
        .flatten()
        .flatten()
        .filter_map(|(person, slot, change)| {
            let value = [&person[..], &change.head()?, change.text.as_bytes()].concat();
            Some((format!("{SHARED}{}/{slot}", change.item), value))
        })
        .collect()
}

pub(crate) fn mark_shared(conn: &Connection, name: &str) -> Result<()> {
    if let Some((item, slot)) = name.strip_prefix(SHARED).and_then(|n| n.split_once('/')) {
        conn.execute("UPDATE message_changes SET shared=1 WHERE item=?1 AND slot=?2", [item, slot])?;
    }
    Ok(())
}

/// One another of the person's devices told us. The conversation it touches.
pub(crate) fn from_sibling(conn: &Connection, name: &str, value: &[u8]) -> Result<(Option<String>, Vec<PathBuf>)> {
    let slot = name.rsplit('/').next().unwrap_or("");
    let parts = value.split_at_checked(32).and_then(|(p, rest)| Some((p, rest.split_at_checked(HEAD)?)));
    let Some((person, (head, text))) = parts else { return Ok((None, Vec::new())) };
    let Some(change) = std::str::from_utf8(text).ok().and_then(|t| Change::read(head, t)) else {
        return Ok((None, Vec::new()));
    };
    let own = slot.ends_with('m');
    let conversation = "SELECT conversation_id FROM friends WHERE identity_pk=?1";
    let conversation: Option<String> = conn.query_row(conversation, [person], |r| r.get(0)).optional()?;
    let before = conversation.as_ref().is_some_and(|c| of(conn, c, &change.item, false).gone);
    if change.slot(own) != slot || !exists(conn) || !put(conn, person, own, &change, true)? {
        return Ok((None, Vec::new()));
    }
    if let Some(conversation) = conversation.as_ref().filter(|_| change.what == What::Recall && !own && !before) {
        no_longer_unread(conn, conversation, &change.item)?;
    }
    let files = match &conversation {
        Some(conversation) => settle(conn, conversation, &change.item)?,
        None => Vec::new(),
    };
    Ok((conversation, files))
}

/// Whether every device of this friend said it takes changes.
pub fn taken_by(conn: &Connection, root: &[u8; 32]) -> bool {
    let devices = devices_of(conn, root);
    !devices.is_empty() && devices.iter().all(|device| linked::takes_changes(conn, device))
}

/// Whether one of them did: a missed call ([`super::calls::Unanswered`]) goes to those, and only to those.
pub fn taken_by_one(conn: &Connection, root: &[u8; 32]) -> bool {
    devices_of(conn, root).iter().any(|device| linked::takes_changes(conn, device))
}

fn devices_of(conn: &Connection, root: &[u8; 32]) -> Vec<[u8; 32]> {
    match super::devices::chain_for_root(conn, root) {
        Ok(Some(chain)) => chain.authorized_devices().map(|d| d.device_key).collect(),
        Ok(None) => vec![*root],
        Err(_) => vec![],
    }
}

impl Store {
    fn delete_private(&self, files: Vec<PathBuf>) {
        super::transfer_files::delete_private(&self.state_dir, files);
    }

    fn friend_key(conn: &Connection, conversation: &str) -> Result<Vec<u8>> {
        let sql = "SELECT identity_pk FROM friends WHERE conversation_id=?1 AND identity_pk IS NOT NULL";
        conn.query_row(sql, [conversation], |r| r.get(0)).optional()?.ok_or(StoreError::NotFound)
    }

    /// The person's own change: held here, and queued for the friend.
    pub fn change_message(&mut self, conversation: &str, what: What, item: &str, text: &str) -> Result<()> {
        let files = self.write(|conn| {
            let person = Self::friend_key(conn, conversation)?;
            let mut change =
                Change { what, item: item.to_owned(), at: (unix_now() * 1000.0) as i64, text: text.to_owned() };
            let slot = change.slot(true);
            let held = "SELECT at FROM message_changes WHERE person=?1 AND item=?2 AND slot=?3";
            let held: Option<i64> = conn.query_row(held, params![person, item, slot], |r| r.get(0)).optional()?;
            change.at = change.at.max(held.unwrap_or(0) + 1);
            if !put(conn, &person, true, &change, false)? {
                return Ok(Vec::new());
            }
            let payload = format!("{item}/{slot}").into_bytes();
            conn.execute(
                "DELETE FROM outbox WHERE conversation_id=?1 AND kind=?2 AND payload=?3 AND state=0 AND attempts=0",
                params![conversation, OutboxKind::Change as i64, payload],
            )?;
            let now = unix_now();
            conn.execute(
                "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,payload)
                 VALUES(?1,?2,?3,?4,?5,?5,?5,?6)",
                params![new_identifier(), conversation, OutboxKind::Change as i64, OutboxState::Queued as i64, now, payload],
            )?;
            settle(conn, conversation, item)
        })?;
        self.delete_private(files);
        Ok(())
    }

    /// What a queued change says now: the newest, if the person changed their mind while it waited.
    pub fn queued_change(&self, entry: &OutboxEntry) -> Option<Change> {
        let payload = std::str::from_utf8(entry.payload.as_deref()?).ok()?;
        let (item, slot) = payload.split_once('/')?;
        let person = Self::friend_key(&self.conn, &entry.conversation_id).ok()?;
        let sql = "SELECT at,gone,text FROM message_changes WHERE person=?1 AND item=?2 AND slot=?3";
        let (at, gone, text): (i64, bool, String) =
            self.conn.query_row(sql, params![person, item, slot], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
        let what = match (slot.starts_with('r'), gone) {
            (true, _) => What::React,
            (_, true) => What::Recall,
            _ => What::Edit,
        };
        Some(Change { what, item: item.to_owned(), at, text })
    }

    /// A friend's change. Whether it was news.
    pub fn changed_by_friend(&mut self, conversation: &str, change: &Change) -> Result<bool> {
        let (news, files) = self.write(|conn| {
            let person = Self::friend_key(conn, conversation)?;
            let before = of(conn, conversation, &change.item, false).gone;
            if !put(conn, &person, false, change, false)? {
                return Ok((false, Vec::new()));
            }
            if change.what == What::Recall && !before {
                no_longer_unread(conn, conversation, &change.item)?;
            }
            Ok((true, settle(conn, conversation, &change.item)?))
        })?;
        self.delete_private(files);
        Ok(news)
    }
}
