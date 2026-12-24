//! Reactions to a group's messages, their author's new words, and taking one back. Kept by the message's author and
//! ID, so a change holds whichever of the two comes first; the newest one wins. In a group its creator distributes,
//! each change is signed by whoever made it and passed on like a post. They are offered once every member's device
//! takes them: the creator, who alone knows them all, tells the others.
use super::*;
use crate::store::changes::What;
use crate::store::linked::takes_group_changes;
use szfriends_identity::{identity::verify, Identity};

const DOMAIN: &str = "SZFriends group change v1\0";
/// The body of a message that was taken back. Nobody can write it (`valid_text`).
pub const GONE: &str = "\0";
/// Changes kept for messages that are not here, per group.
const EARLY: i64 = 256;

struct Change<'a> {
    author: Key,
    what: What,
    sender: Key,
    mid: &'a str,
    at: i64,
    text: &'a str,
}

impl<'a> Change<'a> {
    fn read(author: Key, v: &'a [Value]) -> Result<Self> {
        let [what, sender, mid, at, text] = v else { return Err(INVALID) };
        let kinds = [What::React, What::Edit, What::Recall];
        let what = kinds.into_iter().find(|w| what.as_u64() == Some(*w as u64)).ok_or(INVALID)?;
        let change = Self {
            author,
            what,
            sender: owner::bytes::<32>(sender)?,
            mid: mid.as_str().filter(|id| valid_id(id)).ok_or(INVALID)?,
            at: at.as_i64().filter(|at| *at >= 0).ok_or(INVALID)?,
            text: text.as_str().ok_or(INVALID)?,
        };
        let fits = match change.what {
            What::React => change.text.chars().count() <= 32,
            What::Edit => valid_text(change.text),
            What::Recall => change.text.is_empty(),
        };
        // Only a message's author changes its words.
        (fits && (change.what == What::React || change.author == change.sender)).then_some(change).ok_or(INVALID)
    }
    fn fields(&self) -> [Value; 5] {
        [json!(self.what as u8), json!(hex::encode(self.sender)), json!(self.mid), json!(self.at), json!(self.text)]
    }
    fn slot(&self) -> &'static str {
        if self.what == What::React {
            "r"
        } else {
            "w"
        }
    }
}

fn install(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_changes(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, sender BLOB NOT NULL, mid TEXT NOT NULL,
           slot TEXT NOT NULL, author BLOB NOT NULL, at INTEGER NOT NULL, gone INTEGER NOT NULL, text TEXT NOT NULL,
           PRIMARY KEY(gid,sender,mid,slot,author)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS group_first_words(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, sender BLOB NOT NULL, mid TEXT NOT NULL,
           body TEXT NOT NULL, PRIMARY KEY(gid,sender,mid)) WITHOUT ROWID;",
    )?;
    Ok(())
}
fn installed(c: &Connection) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_changes'";
    c.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some()
}
/// Differs once a change came.
pub(in crate::store) fn cursor(c: &Connection) -> i64 {
    c.query_row("SELECT coalesce(sum(at),0)+count(*) FROM group_changes", [], |r| r.get(0)).unwrap_or(0)
}
pub(super) fn clear(c: &Connection) -> Result<()> {
    if installed(c) {
        c.execute_batch("DELETE FROM group_changes; DELETE FROM group_first_words;")?;
    }
    Ok(())
}

/// Whether it was news. One taken back stays so.
fn put(c: &Connection, gid: &str, change: &Change) -> Result<bool> {
    install(c)?;
    let key = params![gid, change.sender, change.mid];
    let here = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3)";
    if !c.query_row(here, key, |r| r.get::<_, bool>(0))? {
        let early = "SELECT count(*) FROM group_changes g WHERE gid=?1 AND NOT EXISTS(
            SELECT 1 FROM group_history h WHERE h.gid=g.gid AND h.sender=g.sender AND h.mid=g.mid)";
        if c.query_row(early, [gid], |r| r.get::<_, i64>(0))? >= EARLY {
            return Ok(false);
        }
    }
    let news = c.execute(
        "INSERT INTO group_changes(gid,sender,mid,slot,author,at,gone,text) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT DO UPDATE SET at=excluded.at,gone=excluded.gone,text=excluded.text
         WHERE (excluded.gone,excluded.at,excluded.text)>(gone,at,text)",
        params![
            gid,
            change.sender,
            change.mid,
            change.slot(),
            change.author,
            change.at,
            change.what == What::Recall,
            change.text
        ],
    )?;
    if news > 0 && change.what != What::React {
        settle(c, gid, &change.sender, change.mid)?;
    }
    Ok(news > 0)
}

/// Its author's newest words, or that they took it back.
fn words(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<Option<(bool, String)>> {
    if !installed(c) {
        return Ok(None);
    }
    let sql = "SELECT gone,text FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot='w'";
    Ok(c.query_row(sql, params![gid, sender, mid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}
/// A copy of a message whose words changed since is the same message.
pub(super) fn changed(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<bool> {
    Ok(words(c, gid, sender, mid)?.is_some())
}

/// The message takes what is known about it, also when it came later.
pub(super) fn settle(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<()> {
    let Some((gone, text)) = words(c, gid, sender, mid)? else { return Ok(()) };
    let key = params![gid, sender, mid];
    // Its signature is of the first words: whoever has not got it yet gets those, then the change.
    c.execute(
        "INSERT OR IGNORE INTO group_first_words SELECT gid,sender,mid,body FROM group_history
         WHERE gid=?1 AND sender=?2 AND mid=?3 AND body NOT IN('',char(0))",
        key,
    )?;
    let body = if gone { GONE } else { &text };
    c.execute(
        "UPDATE group_history SET body=?4 WHERE gid=?1 AND sender=?2 AND mid=?3 AND body!='' AND body!=?4",
        params![gid, sender, mid, body],
    )?;
    if gone {
        c.execute("DELETE FROM group_first_words WHERE gid=?1 AND sender=?2 AND mid=?3", key)?;
        let wire = "SELECT wire FROM group_posts WHERE gid=?1 AND sender=?2 AND mid=?3";
        let wire: Option<String> = match owner::available(c)? {
            true => c.query_row(wire, key, |r| r.get(0)).optional()?,
            false => None,
        };
        let wire = wire.unwrap_or_else(|| mid.to_owned());
        c.execute(
            "DELETE FROM outbox WHERE item_id=?1 AND kind=?2 AND state<>?3",
            params![wire, OutboxKind::Group as i64, OutboxState::Delivered as i64],
        )?;
        if owner::available(c)? {
            c.execute("DELETE FROM group_dispatch WHERE wire=?1", [&wire])?;
        }
    } else {
        search::index_again(c, gid, sender, mid)?;
    }
    Ok(())
}

/// The words a post was signed with.
pub(super) fn first_words(c: &Connection, gid: &str, sender: &Key, mid: &str, body: String) -> Result<String> {
    if !installed(c) {
        return Ok(body);
    }
    let sql = "SELECT body FROM group_first_words WHERE gid=?1 AND sender=?2 AND mid=?3";
    Ok(c.query_row(sql, params![gid, sender, mid], |r| r.get(0)).optional()?.unwrap_or(body))
}

/// What a view says of a message besides its words.
pub(super) fn describe(
    c: &Connection,
    gid: &str,
    me: &Key,
    sender: &Key,
    mid: &str,
    message: &mut Value,
) -> Result<()> {
    if !installed(c) {
        return Ok(());
    }
    if message["text"] == GONE {
        message["text"] = json!("");
        message["gone"] = json!(true);
        return Ok(());
    }
    if changed(c, gid, sender, mid)? {
        message["edited"] = json!(true);
    }
    let mut q = c.prepare(
        "SELECT text,count(*),max(author=?4) FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot='r'
         AND text!='' GROUP BY text ORDER BY min(at)",
    )?;
    let all = q
        .query_map(params![gid, sender, mid, me], |r| {
            Ok(json!({"emoji":r.get::<_,String>(0)?,"count":r.get::<_,i64>(1)?,"mine":r.get::<_,bool>(2)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !all.is_empty() {
        message["reactions"] = Value::Array(all);
    }
    Ok(())
}

/// The newest message's words for a row, and whose it was when they took it back.
pub(super) fn preview(c: &Connection, gid: &str) -> Result<(String, Option<Key>)> {
    let sql = "SELECT body,sender FROM group_history WHERE gid=?1 AND body!='' ORDER BY seq DESC LIMIT 1";
    let row: Option<(String, Key)> = c.query_row(sql, [gid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(match row {
        Some((body, sender)) if body == GONE => (String::new(), Some(sender)),
        Some((body, _)) => (crate::store::quotes::own_words(&body).chars().take(140).collect(), None),
        None => (String::new(), None),
    })
}

fn told(gid: &str) -> String {
    format!("groups.changes.{gid}")
}
/// Whether every member who joined takes them.
pub(super) fn offered(c: &Connection, gid: &str) -> Result<bool> {
    if !owner::managed(c, gid)? {
        let g = Group::load(c, gid)?;
        return Ok(g.members.iter().all(|m| m.conv.is_none() || takes_group_changes(c, &m.key)));
    }
    let (me, creator) = (own(c)?, owner::creator(c, gid)?);
    if me != creator {
        let sql = "SELECT value FROM meta WHERE key=?1";
        let said: Option<String> = c.query_row(sql, [told(gid)], |r| r.get(0)).optional()?;
        return Ok(said.as_deref() == Some("1") && takes_group_changes(c, &creator));
    }
    let joined = joined(c, gid)?;
    Ok(!joined.is_empty() && joined.iter().all(|(key, _)| takes_group_changes(c, key)))
}
fn joined(c: &Connection, gid: &str) -> Result<Vec<(Key, String)>> {
    let mut q = c.prepare("SELECT root,conv FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL")?;
    let rows = q.query_map([gid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
/// The creator tells the members when it changed whether they are offered, or when somebody joined.
pub(super) fn tell(c: &Connection, gid: &str, somebody_new: bool) -> Result<Vec<String>> {
    if own(c)? != owner::creator(c, gid)? {
        return Ok(vec![]);
    }
    let now = if offered(c, gid)? { "1" } else { "0" };
    let before: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key=?1", [told(gid)], |r| r.get(0)).optional()?;
    if before.as_deref().unwrap_or("0") == now && !somebody_new {
        return Ok(vec![]);
    }
    c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![told(gid), now])?;
    let (id, at) = (new_identifier(), unix_now());
    let payload = json!([2, "changes", gid, i64::from(now == "1")]).to_string().into_bytes();
    let mut targets = vec![];
    for (_, conv) in joined(c, gid)?.into_iter().filter(|(key, _)| takes_group_changes(c, key)) {
        c.execute(
            "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id,payload)
             VALUES(?1,?2,?3,0,?4,?4,?4,?5,?6)",
            params![new_identifier(), conv, OutboxKind::Group as i64, at, id, payload],
        )?;
        targets.push(conv);
    }
    Ok(targets)
}
/// What the creator said.
pub(super) fn heard(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    let value = value.as_i64().filter(|n| (0..=1).contains(n)).ok_or(INVALID)?;
    c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![told(gid), value.to_string()])?;
    Ok(())
}

/// `[2,"change",group,id,author,what,sender,message,time,text,signature]`: kept, and passed on by the creator.
pub(super) fn receive_signed(
    c: &Connection,
    gid: &str,
    creator: bool,
    author: Key,
    event: &[Value],
) -> Result<Vec<String>> {
    let signature = owner::bytes::<64>(&event[10])?;
    let signed = serde_json::to_vec(&event[..10]).map_err(|_| INVALID)?;
    if signed.len() > 25_000 || !verify(&signature, &signed, DOMAIN, &author) {
        return Err(INVALID);
    }
    let change = Change::read(author, &event[5..10])?;
    if !put(c, gid, &change)? || !creator {
        return Ok(vec![]);
    }
    owner::enqueue(c, gid, &new_identifier(), &json!(event), Some(&author), false)
}
/// `[1,"change",group,what,sender,message,time,text]`, from the member who made it.
pub(super) fn receive_direct(c: &Connection, gid: &str, author: Key, event: &[Value]) -> Result<()> {
    put(c, gid, &Change::read(author, &event[3..8])?).map(drop)
}

/// Whether a queued group event is one that only a device that takes changes knows.
pub fn is_change(payload: Option<&[u8]>) -> bool {
    let event: Option<Value> = payload.and_then(|p| serde_json::from_slice(p).ok());
    event.is_some_and(|e| matches!(e[1].as_str(), Some("change" | "changes")))
}

impl Store {
    /// The words of the message a view calls `handle`, and whether the person wrote it. None: not here, or taken back.
    pub fn group_words(&self, gid: &str, handle: &str) -> Result<Option<(String, bool)>> {
        let Some(seq) = history_seq(handle).filter(|_| super::installed(&self.conn).unwrap_or(false)) else {
            return Ok(None);
        };
        let me = own(&self.conn)?;
        let sql = "SELECT body,sender=?3 FROM group_history WHERE gid=?1 AND seq=?2 AND body NOT IN('',char(0))";
        Ok(self.conn.query_row(sql, params![gid, seq, me], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// The person's own change to a message, for every member.
    pub fn change_group_message(
        &mut self,
        identity: &Identity,
        gid: &str,
        what: What,
        handle: &str,
        text: &str,
    ) -> Result<Vec<String>> {
        let seq = history_seq(handle).ok_or(StoreError::NotFound)?;
        self.write(|c| {
            let me = own(c)?;
            if me != identity.public_key() {
                return Err(StoreError::IdentityMismatch);
            }
            if !offered(c, gid)? {
                return Err(StoreError::Stale);
            }
            let sql = "SELECT sender,mid FROM group_history WHERE gid=?1 AND seq=?2 AND body NOT IN('',char(0))";
            let (sender, mid): (Key, String) = c
                .query_row(sql, params![gid, seq], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .ok_or(StoreError::NotFound)?;
            install(c)?;
            let slot = if what == What::React { "r" } else { "w" };
            let held = "SELECT at FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot=?4 AND author=?5";
            let held: Option<i64> = c.query_row(held, params![gid, sender, mid, slot, me], |r| r.get(0)).optional()?;
            let at = ((unix_now() * 1000.0) as i64).max(held.unwrap_or(0) + 1);
            let fields = Change { author: me, what, sender, mid: &mid, at, text }.fields();
            let change = Change::read(me, &fields)?;
            if owner::managed(c, gid)? {
                owner::require_active(c, gid)?;
                if !put(c, gid, &change)? {
                    return Ok(vec![]);
                }
                let id = new_identifier();
                let mut event = vec![json!(2), json!("change"), json!(gid), json!(id), json!(hex::encode(me))];
                event.extend(fields);
                let signature = identity.sign(Value::Array(event.clone()).to_string().as_bytes(), DOMAIN);
                event.push(json!(hex::encode(signature)));
                return owner::enqueue(c, gid, &id, &Value::Array(event), Some(&me), false);
            }
            let g = local_group(c, gid)?;
            require_original(g.single_device)?;
            if g.state() != "active" {
                return Err(StoreError::Stale);
            }
            if !put(c, gid, &change)? {
                return Ok(vec![]);
            }
            let mut event = vec![json!(1), json!("change"), json!(gid)];
            event.extend(fields);
            g.enqueue(c, &new_identifier(), &Value::Array(event), unix_now())
        })
    }

    /// Tells the members of the person's groups when changes became possible, or stopped being so.
    pub fn tell_group_changes(&mut self) -> Result<Vec<String>> {
        if !super::installed(&self.conn)? || !owner::available(&self.conn)? {
            return Ok(vec![]);
        }
        self.write(|c| {
            let mut q = c.prepare("SELECT gid FROM group_distribution")?;
            let all = q.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut targets = vec![];
            for gid in all {
                targets.extend(tell(c, &gid, false)?);
            }
            Ok(targets)
        })
    }

    /// What a group's notification of the message is called, if `event` took that message back.
    pub fn group_notice_gone(&self, event: &Value) -> Option<(String, String)> {
        let at = match (event[0].as_i64()?, event[1].as_str()?) {
            (2, "change") => 5,
            (1, "change") => 3,
            _ => return None,
        };
        let (gid, mid) = (event[2].as_str()?, event[at + 2].as_str()?);
        let sender = owner::bytes::<32>(&event[at + 1]).ok()?;
        let sql = "SELECT seq FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3 AND body=char(0)";
        let seq: i64 = self.conn.query_row(sql, params![gid, sender, mid], |r| r.get(0)).ok()?;
        Some((format!("group:{gid}"), format!("group:{gid}:{seq}:{mid}")))
    }
}
