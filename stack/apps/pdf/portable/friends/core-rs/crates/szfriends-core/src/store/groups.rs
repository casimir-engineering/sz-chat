//! Fixed Friends rosters. Direct groups exchange decisions among mutual friends.
//! In creator-distributed groups, the creator forwards signed posts to joined guests.
//! Both modes use existing authenticated sessions and encrypted per-recipient mailboxes.
pub mod about;
pub mod changes;
pub mod files;
pub mod members;
pub mod mentions;
pub(crate) mod own;
mod owner;
mod views;
pub mod person;
mod search;
pub(super) use search::prepare_search;

/// A local history handle identifies one row even when two senders reuse a wire id.
/// Scope every lookup to its group. These handles are never sent to a peer.
pub fn history_seq(handle: &str) -> Option<i64> {
    let seq = handle.strip_prefix('h')?.parse::<i64>().ok()?;
    (seq > 0 && handle == format!("h{seq}")).then_some(seq)
}

/// Whether it can be the `history_id` of a message, or of a line about who came or went (`members::lines`).
pub fn is_handle(handle: &str) -> bool {
    history_seq(handle).is_some() || handle.strip_prefix('e').is_some_and(valid_id)
}

use super::{
    devices, new_identifier, unix_now, OutboxEntry, OutboxKind, OutboxState, Relation, Result, Store, StoreError,
};
use crate::wire::{tag, Frame, FrameType};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

type Key = [u8; 32];

pub(super) fn guest_name(gid: &str, author: &Key, alias: &str) -> (String, String) {
    let mut h = Sha256::new();
    h.update(gid.as_bytes());
    h.update(author);
    let label = hex::encode(&h.finalize()[..4]);
    (format!("{alias} · {label}"), format!("member-{label}"))
}
const INVALID: StoreError = StoreError::Invalid("group event");
/// Somebody has several devices, and somebody's app takes people with one only.
pub const NEEDS_UPDATE: &str = "group_needs_update";
/// What came needs something this device has not heard yet: another of the person's devices may have.
pub const LATER: &str = "group_later";
/// The newest message last, whichever of the person's devices had it first.
const NEWEST: &str = "h.pos DESC,h.seq DESC";
const LIMIT: i64 = 128;

// An optional, local extension like the search index. Install lazily in the transaction creating the
// first group. History, group membership and every fan-out job share the store's durability boundary.
// Existing histories start read. New inbound posts advance the count, never
// an outgoing post, a duplicate or a cleared tombstone.
fn track_read(c:&Connection,gid:&str)->Result<()> {
    c.execute("INSERT OR IGNORE INTO meta(key,value) SELECT 'groups.read.'||?1,coalesce(max(seq),0) FROM group_history WHERE gid=?1",[gid])?;
    Ok(())
}
fn latest_history_id(c:&Connection,gid:&str)->Result<Option<String>> {
    Ok(c.query_row(&format!("SELECT 'h'||h.seq FROM group_history h WHERE gid=?1 AND body!='' ORDER BY {NEWEST} LIMIT 1"),[gid],|r|r.get(0)).optional()?)
}
fn unread(c:&Connection,gid:&str)->Result<i64> {
    let unseen = if own::installed(c) { own::UNSEEN } else { "1" };
    Ok(c.query_row(&format!("SELECT count(*) FROM group_history h WHERE h.gid=?1 AND h.seq>
        (SELECT CAST(value AS INTEGER) FROM meta WHERE key='groups.read.'||?1)
        AND h.token IS NULL AND h.body NOT IN('',char(0)) AND {unseen}"),[gid],|r|r.get(0))?)
}

fn install(c: &Connection) -> Result<()> {
    c.execute_batch(
        "
    CREATE TABLE IF NOT EXISTS group_threads(
      gid TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, owner BLOB NOT NULL, updated REAL NOT NULL,
      token TEXT UNIQUE, decision_id TEXT);
    CREATE TABLE IF NOT EXISTS group_members(
      gid TEXT REFERENCES group_threads(gid) ON DELETE CASCADE, root BLOB NOT NULL, conv TEXT,
      answer INTEGER NOT NULL, PRIMARY KEY(gid,root), UNIQUE(gid,conv)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS group_history(
      seq INTEGER PRIMARY KEY, gid TEXT REFERENCES group_threads(gid) ON DELETE CASCADE, sender BLOB NOT NULL,
      mid TEXT NOT NULL, body TEXT NOT NULL, sent REAL NOT NULL, token TEXT UNIQUE, UNIQUE(gid,sender,mid));
    CREATE INDEX IF NOT EXISTS group_order ON group_history(gid,seq);
    CREATE INDEX IF NOT EXISTS group_receipts ON outbox(kind,item_id,state);
    CREATE TABLE IF NOT EXISTS group_early(
      gid TEXT NOT NULL, sender BLOB NOT NULL, answer INTEGER NOT NULL,
      PRIMARY KEY(gid,sender)) WITHOUT ROWID;",
    )?;
    // Where a message stands: when the first of the person's devices had it. Before, the order it came here in.
    if !has_column(c, "group_history", "pos")? {
        c.execute_batch(
            "ALTER TABLE group_history ADD COLUMN pos REAL;
             UPDATE group_history SET pos=o.pos FROM
               (SELECT seq,max(sent) OVER(PARTITION BY gid ORDER BY seq) AS pos FROM group_history) o
               WHERE o.seq=group_history.seq;
             CREATE INDEX group_position ON group_history(gid,pos,seq);",
        )?;
    }
    // What the person's devices call a message among themselves.
    if !has_column(c, "group_history", "post")? {
        c.execute_batch("ALTER TABLE group_history ADD COLUMN post TEXT;")?;
        let mut q = c.prepare("SELECT seq,sender,mid FROM group_history")?;
        let all = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        for (seq, sender, mid) in all.collect::<rusqlite::Result<Vec<(i64, Key, String)>>>()? {
            c.execute("UPDATE group_history SET post=?2 WHERE seq=?1", params![seq, own::post_key(&sender, &mid)])?;
        }
        c.execute_batch("CREATE INDEX group_post ON group_history(gid,post);")?;
    }
    owner::install(c)?;
    own::install(c)
}
fn has_column(c: &Connection, table: &str, column: &str) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)";
    Ok(c.query_row(sql, [table, column], |r| r.get(0))?)
}

pub(super) fn installed(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_threads')",
        [],
        |r| r.get(0),
    )?)
}

pub fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn valid_title(s: &str) -> bool {
    s.trim() == s
        && (1..=80).contains(&s.chars().count())
        && !s
            .chars()
            .any(|ch| crate::presentation::text::is_control_or_format(ch) || matches!(ch, '\u{2028}' | '\u{2029}'))
}
pub fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 4096 && !s.contains('\0')
}

fn own(c: &Connection) -> Result<Key> {
    let key = Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)?;
    root(c, &key)
}
fn root(c: &Connection, key: &Key) -> Result<Key> {
    if devices::is_revoked_device(c, key)? {
        return Err(INVALID);
    }
    Ok(devices::root_for_device(c, key)?.unwrap_or(*key))
}
fn friend(c: &Connection, conv: &str) -> Result<Key> {
    c.query_row("SELECT identity_pk FROM friends WHERE conversation_id=?1 AND relation=?2 AND key_change_pending=0 AND identity_pk IS NOT NULL AND static_pk IS NOT NULL",
        params![conv, Relation::Friend as i64], |r|r.get(0)).optional()?.ok_or(INVALID)
}

// Membership is a person's. An app that knows people with one device only is never sent anything it would refuse or
// lose, so the verified device index is read on each use: a job queued before a link waits (`own.rs`).
fn require_devices(eligible: bool) -> Result<()> {
    if eligible {
        Ok(())
    } else {
        Err(StoreError::Invalid(NEEDS_UPDATE))
    }
}
/// What is not known here may be known to another of the person's devices, and on its way.
fn unknown(c: &Connection) -> StoreError {
    match own::several(c) {
        Ok(true) => StoreError::Invalid(LATER),
        _ => INVALID,
    }
}

struct Member {
    key: Key,
    conv: Option<String>,
    answer: i64,
    name: String,
    trusted: bool,
}
struct Group {
    id: String,
    title: String,
    owner: Key,
    updated: f64,
    members: Vec<Member>,
    announced: bool,
    failed: bool,
    /// Everybody takes part with the devices they have.
    devices: bool,
}
/// What the person's other lists call a friend (`f` is their row in `friends`): one without a name goes by their
/// Friends ID as text shows it.
pub fn friend_name() -> &'static str {
    "coalesce(nullif(trim(f.name),''),replace(nullif(f.friends_id,''),'-',char(8209)))"
}

impl Group {
    fn load(c: &Connection, gid: &str) -> Result<Self> {
        if owner::managed(c, gid)? {
            return Err(INVALID);
        }
        let (title, owner, updated, decision): (String, Key, f64, Option<String>) = c
            .query_row("SELECT title,owner,updated,decision_id FROM group_threads WHERE gid=?1", [gid], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?
            .ok_or(StoreError::NotFound)?;
        let me = own(c)?;
        let mut q = c.prepare(&format!(
            "SELECT m.root,m.conv,m.answer,{},
          COALESCE(f.relation=?2 AND f.key_change_pending=0 AND f.static_pk IS NOT NULL,0)
          FROM group_members m LEFT JOIN friends f ON m.root=f.identity_pk AND m.conv=f.conversation_id
          WHERE m.gid=?1 ORDER BY m.root=?3 DESC,m.root",
            friend_name()
        ))?;
        let members = q
            .query_map(params![gid, Relation::Friend as i64, owner], |r| {
                let key: Key = r.get(0)?;
                let conv: Option<String> = r.get(1)?;
                let (name, trusted) = if conv.is_some() {
                    (r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "Friend".into()), r.get(4)?)
                } else {
                    ("You".into(), key == me)
                };
                Ok(Member { key, conv, name, trusted, answer: r.get(2)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !(3..=8).contains(&members.len()) || !members.iter().any(|m| m.key == me && m.conv.is_none()) {
            return Err(INVALID);
        }
        // A join travels independently to each peer. Wait for all copies to be acknowledged before
        // sending text. This prevents text overtaking our own join on a different route.
        let (announced, failed) = match decision {
            None => (true, false),
            Some(id) => {
                let (n,ok,failed):(i64,i64,i64)=c.query_row(
                    "SELECT count(*),coalesce(sum(state=?3),0),coalesce(sum(state=?4),0) FROM outbox WHERE item_id=?1 AND kind=?2",
                    params![id,OutboxKind::Group as i64,OutboxState::Delivered as i64,OutboxState::Failed as i64],
                    |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
                (ok == n, n != members.len() as i64 - 1 || failed != 0)
            }
        };
        let mut devices = own::full(c, gid)?;
        if !devices {
            devices = true;
            for member in &members {
                devices &= own::single(c, &member.key)?;
            }
        }
        Ok(Self { id: gid.to_owned(), title, owner, updated, members, announced, failed, devices })
    }
    fn me(&self) -> &Member {
        self.members.iter().find(|m| m.conv.is_none()).expect("own row checked")
    }
    fn agreed(&self) -> bool {
        self.members.iter().all(|m| m.answer == 1)
    }
    fn state(&self) -> &'static str {
        if self.members.iter().any(|m| m.answer < 0) {
            "declined"
        } else if !self.devices || self.failed || self.members.iter().any(|m| !m.trusted) {
            "unavailable"
        } else if self.me().answer == 0 {
            "invited"
        } else if self.agreed() && self.announced {
            "active"
        } else {
            "waiting"
        }
    }

    fn enqueue(&self, c: &Connection, id: &str, data: &Value, now: f64) -> Result<Vec<String>> {
        let payload = serde_json::to_vec(data).map_err(|_| INVALID)?;
        let mut targets = Vec::new();
        for conv in self.members.iter().filter_map(|m| m.conv.as_ref()) {
            c.execute("INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id,payload)
              VALUES(?1,?2,?3,0,?4,?4,?4,?5,?6)",params![new_identifier(),conv,OutboxKind::Group as i64,now,id,payload])?;
            targets.push(conv.clone());
        }
        Ok(targets)
    }
}

fn invitation_id(invite: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(b"SZFriends group invitation v1\0");
    hash.update(invite.to_string().as_bytes());
    hex::encode(&hash.finalize()[..16])
}
fn local_group(c: &Connection, gid: &str) -> Result<Group> {
    if !installed(c)? {
        return Err(StoreError::NotFound);
    }
    Group::load(c, gid)
}

// The first identity owns the invitation. Everyone else is sorted, so the exact title and roster
// that each person saw and agreed to form part of the group id.
fn install_invite(c: &Connection, sender: &Key, event: &Value, token: Option<&str>) -> Result<String> {
    let me = own(c)?;
    let title = event[3].as_str().filter(|s| valid_title(s)).ok_or(INVALID)?;
    let list = event[4].as_array().filter(|v| (3..=8).contains(&v.len())).ok_or(INVALID)?;
    let mut keys = Vec::new();
    for key in list {
        let text = key.as_str().filter(|s| s.len() == 64).ok_or(INVALID)?;
        let mut key = [0u8; 32];
        hex::decode_to_slice(text, &mut key).map_err(|_| INVALID)?;
        if hex::encode(key) != text || keys.contains(&key) {
            return Err(INVALID);
        }
        keys.push(key);
    }
    if &keys[0] != sender || !keys.contains(&me) || !keys[1..].windows(2).all(|p| p[0] < p[1]) {
        return Err(INVALID);
    }
    // Somebody's new device may be news to the inviter: the group then waits here, and says why.
    if sender == &me {
        require_devices(own::may_invite(c, keys.iter())?)?;
    }
    let gid = invitation_id(event);
    if c.query_row("SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1)", [&gid], |r| r.get::<_, bool>(0))? {
        return Ok(gid);
    }
    let total: i64 = c.query_row("SELECT count(*) FROM group_threads", [], |r| r.get(0))?;
    if total >= LIMIT {
        return Err(INVALID);
    }
    if sender != &me {
        let pending: i64 = c.query_row(
            "SELECT count(*) FROM group_threads t JOIN group_members m ON t.gid=m.gid
            WHERE t.owner=?1 AND m.conv IS NULL AND m.answer=0",
            [sender],
            |r| r.get(0),
        )?;
        if pending >= 8 {
            return Err(INVALID);
        }
    }
    c.execute(
        "INSERT INTO group_threads(gid,title,owner,token,updated) VALUES(?1,?2,?3,?4,?5)",
        params![gid, title, sender, token, unix_now()],
    )?;
    for key in keys {
        let conv: Option<String> = if key == me {
            None
        } else {
            let conv: String = c
                .query_row("SELECT conversation_id FROM friends WHERE identity_pk=?1", [key], |r| r.get(0))
                .optional()?
                .ok_or(INVALID)?;
            if friend(c, &conv)? != key {
                return Err(INVALID);
            }
            Some(conv)
        };
        let answer = if key == *sender {
            1
        } else if key == me {
            0
        } else {
            c.query_row("SELECT answer FROM group_early WHERE gid=?1 AND sender=?2", params![gid, key], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .unwrap_or(0)
        };
        c.execute(
            "INSERT INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,?4)",
            params![gid, key, conv, answer],
        )?;
    }
    c.execute("DELETE FROM group_early WHERE gid=?1", [&gid])?;
    own::everything(c, &gid)?;
    Ok(gid)
}

fn decide(c: &Connection, g: &Group, sender: &Key, answer: i64) -> Result<()> {
    let member = g.members.iter().find(|m| m.key == *sender).ok_or(INVALID)?;
    if member.answer == answer {
        return own::member_again(c, &g.id, sender);
    }
    if member.answer != 0 || g.owner == *sender {
        return Err(INVALID);
    }
    c.execute("UPDATE group_members SET answer=?1 WHERE gid=?2 AND root=?3", params![answer, g.id, sender])?;
    own::member(c, &g.id, sender)?;
    c.execute("UPDATE group_threads SET updated=?1 WHERE gid=?2", params![unix_now(), g.id])?;
    if answer < 0 {
        // Discard any messages that raced the last membership decision and were never visible.
        c.execute("DELETE FROM group_history WHERE gid=?1", [&g.id])?;
    }
    Ok(())
}

fn remember(
    c: &Connection,
    gid: &str,
    sender: &Key,
    mid: &str,
    text: &str,
    sent: f64,
    token: Option<&str>,
    pos: f64,
) -> Result<()> {
    let text = if own::is_cleared(c, gid, sender, mid)? { "" } else { text };
    let pos = match own::same_post(c, gid, sender, mid, text, None)? {
        Some(own::Seen::Same) => return Ok(()),
        Some(own::Seen::Other) => return Err(INVALID),
        Some(own::Seen::Replaced(at)) => at,
        None => pos,
    };
    c.execute(
        "INSERT INTO group_history(gid,sender,mid,body,sent,token,pos,post) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![gid, sender, mid, text, sent, token, pos, own::post_key(sender, mid)],
    )?;
    c.execute("UPDATE group_threads SET updated=max(updated,?1) WHERE gid=?2", params![pos, gid])?;
    own::posted(c, gid, sender, mid, token.is_some_and(|t| own::elsewhere(Some(t)).is_none()))?;
    changes::settle(c, gid, sender, mid)
}

/// Direct-chat deletion does not delete independent group traffic with that friend. A global
/// history deletion erases group text and stops its outstanding jobs, retaining only replay ids.
pub(super) fn clear_history(c: &Connection) -> Result<()> {
    if installed(c)? {
        c.execute(
            "DELETE FROM outbox WHERE kind=?1 AND item_id IN (SELECT mid FROM group_history WHERE token IS NOT NULL)",
            [OutboxKind::Group as i64],
        )?;
        owner::clear(c)?;
        own::cleared(c)?;
        changes::clear(c)?;
        c.execute("UPDATE group_history SET body='' WHERE body!=''", [])?;
    }
    Ok(())
}

/// The same for one group: the person stays a member, and what is on its way to the others still goes.
pub(super) fn clear_one(c: &Connection, gid: &str) -> Result<()> {
    if !installed(c)? || !valid_id(gid) {
        return Err(StoreError::NotFound);
    }
    own::clear_one(c, gid)
}

impl Store {
    pub fn has_group(&self, gid: &str) -> bool {
        let here = "SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1)";
        installed(&self.conn).unwrap_or(false) && self.conn.query_row(here, [gid], |r| r.get(0)).unwrap_or(false)
    }

    pub fn clear_group_history(&mut self) -> Result<()> {
        self.write(clear_history)
    }

    pub fn create_group(
        &mut self,
        title: &str,
        conversations: &[String],
        token: &str,
    ) -> Result<(String, Vec<String>)> {
        if !valid_title(title) || !(2..=7).contains(&conversations.len()) {
            return Err(INVALID);
        }
        self.write(|c| {
            install(c)?;
            if let Some(gid) = c
                .query_row("SELECT gid FROM group_threads WHERE token=?1", [token], |r| r.get::<_, String>(0))
                .optional()?
            {
                return Ok((gid, vec![]));
            }
            let me = own(c)?;
            let mut peers = conversations.iter().map(|conv| friend(c, conv)).collect::<Result<Vec<_>>>()?;
            peers.sort_unstable();
            peers.insert(0, me);
            let nonce = new_identifier();
            let invite = json!([1, "invite", nonce, title, peers.iter().map(hex::encode).collect::<Vec<_>>()]);
            let gid = install_invite(c, &me, &invite, Some(token))?;
            let targets = Group::load(c, &gid)?.enqueue(c, &nonce, &invite, unix_now())?;
            c.execute("UPDATE group_threads SET decision_id=?1 WHERE gid=?2", params![nonce, gid])?;
            Ok((gid, targets))
        })
    }
    pub fn answer_group(&mut self, gid: &str, accept: bool) -> Result<Vec<String>> {
        self.write(|c| {
            if owner::managed(c, gid)? {
                return owner::answer(c, gid, accept);
            }
            let g = local_group(c, gid)?;
            if g.owner == g.me().key {
                return Err(StoreError::Stale);
            }
            let answer = if accept { 1 } else { -1 };
            if g.me().answer == answer {
                return Ok(vec![]);
            }
            require_devices(g.devices)?;
            if g.state() != "invited" {
                return Err(StoreError::Stale);
            }
            let id = new_identifier();
            decide(c, &g, &g.me().key, answer)?;
            own::everything_again(c, gid)?;
            c.execute("UPDATE group_threads SET decision_id=?1 WHERE gid=?2", params![id, gid])?;
            g.enqueue(c, &id, &json!([1, if accept { "join" } else { "decline" }, gid]), unix_now())
        })
    }
    pub fn send_group_message(&mut self, gid: &str, text: &str, token: &str) -> Result<(String, Vec<String>)> {
        self.send_direct_group_message(gid, text, token, &Value::Null)
    }
    fn send_direct_group_message(
        &mut self,
        gid: &str,
        text: &str,
        token: &str,
        chosen: &Value,
    ) -> Result<(String, Vec<String>)> {
        if !valid_text(text) {
            return Err(INVALID);
        }
        self.write(|c| {
            let g = local_group(c, gid)?;
            if let Some(mid) = c
                .query_row("SELECT mid FROM group_history WHERE gid=?1 AND token=?2", params![gid, token], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
            {
                return Ok((mid, vec![]));
            }
            require_devices(g.devices)?;
            if g.state() != "active" {
                return Err(StoreError::Stale);
            }
            let (mid, now) = (mentions::id_for(c, gid, text, chosen)?, unix_now());
            remember(c, gid, &g.me().key, &mid, text, now, Some(token), now)?;
            let targets = g.enqueue(c, &mid, &json!([1, "text", gid, text]), now)?;
            Ok((mid, targets))
        })
    }

    pub fn group_frame(&self, entry: &OutboxEntry) -> Result<Frame> {
        authorize(&self.conn, entry)?;
        let wire = hex::decode(entry.item_id.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
        Ok(Frame::new(FrameType::Message)
            .with(tag::ID, wire)
            .with(tag::SENT_AT, ((entry.created_at * 1000.0) as u64).to_be_bytes())
            .with(tag::GROUP, owner::payload(&self.conn, entry)?))
    }

    /// Only the session's authenticated device (or the verified sealed-envelope device) identifies
    /// the sender. JSON cannot nominate a sender or change another member's answer.
    pub fn receive_group(&mut self, conv: &str, device: &Key, frame: &Frame) -> Result<()> {
        self.receive_group_with_targets(conv, device, frame).map(|_| ())
    }

    pub fn receive_group_with_targets(&mut self, conv: &str, device: &Key, frame: &Frame) -> Result<Vec<String>> {
        if frame.frame_type != FrameType::Message || frame.fields.len() != 3 {
            return Err(INVALID);
        }
        let data = frame.get(tag::GROUP).ok_or(INVALID)?;
        let mid = hex::encode(frame.get(tag::ID).ok_or(INVALID)?);
        let sent = frame.integer(tag::SENT_AT).ok_or(INVALID)? as f64 / 1000.0;
        let event: Value = serde_json::from_slice(data).map_err(|_| INVALID)?;
        let len = event.as_array().ok_or(INVALID)?.len();
        let id = event[2].as_str().filter(|s| valid_id(s)).ok_or(INVALID)?;
        if !valid_id(&mid) {
            return Err(INVALID);
        }
        if event[0] == 2 {
            let taken = self.write(|c| {
                let me = own(c)?;
                let sender = root(c, device)?;
                if sender == me || friend(c, conv)? != sender {
                    return Err(INVALID);
                }
                if event[1] == "chain" && len == 7 {
                    return Ok(if own::take_chain(c, &sender, device, &event)? { vec![conv.to_owned()] } else { vec![] });
                }
                // An upgraded store can already contain the direct-group tables.
                if !owner::available(c)? {
                    install(c)?;
                }
                track_read(c,id)?;
                owner::receive(c, conv, &sender, device, &me, &mid, sent, &event)
            });
            if matches!(taken, Err(StoreError::Invalid(why)) if why != LATER) {
                let _ = self.write(|c| members::refused(c, &root(c, device)?, &event));
            }
            return taken;
        }
        if event[0] != 1 {
            return Err(INVALID);
        }
        self.write(|c| {
            let sender = root(c, device)?;
            let me = own(c)?;
            if sender == me || friend(c, conv)? != sender {
                return Err(INVALID);
            }
            if !installed(c)? {
                install(c)?;
            }
            track_read(c,id)?;
            let op = event[1].as_str().ok_or(INVALID)?;
            if op == "invite" && len == 5 && mid == id {
                install_invite(c, &sender, &event, None)?;
                return Ok(vec![]);
            }
            let decision = match (op, len) {
                ("join", 3) => Some(1),
                ("decline", 3) => Some(-1),
                ("text", 4) | ("change", 8) => None,
                _ if about::is(&event) => None,
                _ => return Err(INVALID),
            };
            let g = match Group::load(c, id) {
                Ok(g) => g,
                Err(StoreError::NotFound) => {
                    // Different peer links reorder. A decision can precede the creator's invitation.
                    // Keep only a bounded (id,authenticated sender,decision), never a body or a thread.
                    let answer = decision.ok_or_else(|| unknown(c))?;
                    let old = c
                        .query_row(
                            "SELECT answer FROM group_early WHERE gid=?1 AND sender=?2",
                            params![id, sender],
                            |r| r.get::<_, i64>(0),
                        )
                        .optional()?;
                    if let Some(old) = old {
                        return if old == answer { Ok(vec![]) } else { Err(INVALID) };
                    }
                    let count: i64 = c.query_row("SELECT count(*) FROM group_early", [], |r| r.get(0))?;
                    let peer_count: i64 =
                        c.query_row("SELECT count(*) FROM group_early WHERE sender=?1", [sender], |r| r.get(0))?;
                    if count >= LIMIT || peer_count >= 16 {
                        return Err(INVALID);
                    }
                    c.execute(
                        "INSERT INTO group_early(gid,sender,answer) VALUES(?1,?2,?3)",
                        params![id, sender, answer],
                    )?;
                    return Ok(vec![]);
                }
                Err(e) => return Err(e),
            };
            if g.members.iter().any(|m| !m.trusted) {
                return Err(INVALID);
            }
            if let Some(answer) = decision {
                decide(c, &g, &sender, answer)?;
                return if answer > 0 { about::tell(c, id, Some(&sender)) } else { Ok(vec![]) };
            }
            if about::is(&event) {
                if g.owner != sender || g.me().answer != 1 {
                    return Err(if g.me().answer == 0 { unknown(c) } else { INVALID });
                }
                return about::receive(c, id, device, &event).map(|()| vec![]);
            }
            if op == "change" {
                if g.me().answer != 1 || g.state() == "declined" {
                    return Err(if g.me().answer == 0 { unknown(c) } else { INVALID });
                }
                return changes::receive_direct(c, id, sender, &mid, event.as_array().ok_or(INVALID)?).map(|()| vec![]);
            }
            let text = event[3].as_str().filter(|s| valid_text(s)).ok_or(INVALID)?;
            if g.me().answer != 1
                || !g.members.iter().any(|m| m.key == sender && m.answer == 1)
                || g.state() == "declined"
            {
                return Err(if g.members.iter().any(|m| m.answer < 0) { INVALID } else { unknown(c) });
            }
            // The creator may have seen everyone's consent while another member's join is in flight.
            // Keep a bounded number out of view until the missing independent decisions arrive.
            if !g.agreed() && c.query_row(
                "SELECT count(*) >= 32 AND NOT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3)
                 FROM group_history WHERE gid=?1",params![id,sender,mid],|r|r.get::<_,bool>(0))? {
                return Err(INVALID);
            }
            let now = unix_now();
            remember(c, id, &sender, &mid, text, sent.min(now + 300.0), None, now).map(|()| vec![])
        })
    }
}

pub(super) fn authorize(c: &Connection, entry: &OutboxEntry) -> Result<()> {
    let still_live:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE entry_id=?1 AND conversation_id=?2 AND kind=?3 AND item_id=?4 AND state IN (0,1,2))",
        params![entry.entry_id,entry.conversation_id,OutboxKind::Group as i64,entry.item_id],|r|r.get(0))?;
    if !still_live {
        return Err(StoreError::Stale);
    }
    if entry.kind != OutboxKind::Group || matches!(entry.state, OutboxState::Delivered | OutboxState::Failed) {
        return Err(INVALID);
    }
    let event: Value = serde_json::from_slice(entry.payload.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
    if event[1] == "chain" {
        return require_devices(own::able(c, &friend(c, &entry.conversation_id)?)?);
    }
    if event[0] == 2 {
        return owner::authorize(c, entry, &event);
    }
    let op = event[1].as_str().ok_or(INVALID)?;
    let gid = if op == "invite" { invitation_id(&event) } else { event[2].as_str().ok_or(INVALID)?.to_owned() };
    let g = local_group(c, &gid)?;
    require_devices(g.devices && own::reaches(c, &gid, &friend(c, &entry.conversation_id)?)?)?;
    if g.members.iter().any(|m| !m.trusted)
        || !g.members.iter().any(|m| m.conv.as_ref() == Some(&entry.conversation_id))
    {
        return Err(INVALID);
    }
    match op {
        "invite" if g.owner == g.me().key => Ok(()),
        "join" if g.me().answer == 1 => Ok(()),
        "decline" if g.me().answer < 0 => Ok(()),
        "text" | "change" if g.state() == "active" => Ok(()),
        _ if about::is(&event) && g.owner == g.me().key && g.me().answer == 1 => Ok(()),
        _ => Err(INVALID),
    }
}
