//! Reactions to a group's messages, their author's new words, and taking one back. Kept by the message's author and
//! ID, so a change holds whichever of the two comes first; the newest one wins. In a group its creator distributes,
//! each change is signed by whoever made it and passed on like a post. They are offered once every member's device
//! takes them: the creator, who alone knows them all, tells the others.
use super::*;
use crate::store::changes::What;
use szfriends_identity::Identity;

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
    /// Of an edit: whom its words mention (`mentions`). Empty where that is not known.
    id: &'a str,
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
            id: "",
        };
        let fits = match change.what {
            What::React => change.text.chars().count() <= 32,
            What::Edit => valid_text(change.text),
            What::Recall => change.text.is_empty(),
        };
        // Only a message's author changes its words.
        (fits && (change.what == What::React || change.author == change.sender)).then_some(change).ok_or(INVALID)
    }
    fn called(self, id: &'a str) -> Self {
        let id = if self.what == What::Edit && valid_id(id) { id } else { "" };
        Self { id, ..self }
    }
    fn fields(&self) -> [Value; 5] {
        [json!(self.what as u8), json!(hex::encode(self.sender)), json!(self.mid), json!(self.at), json!(self.text)]
    }
    /// As the person's other devices are told.
    fn value(&self, gid: &str) -> Value {
        let mut value = json!({"g": gid, "by": hex::encode(self.author), "v": self.fields()});
        if !self.id.is_empty() {
            value["id"] = json!(self.id);
        }
        value
    }
    fn slot(&self) -> &'static str {
        if self.what == What::React {
            "r"
        } else {
            "w"
        }
    }
}

pub(super) fn install(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_changes(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, sender BLOB NOT NULL, mid TEXT NOT NULL,
           slot TEXT NOT NULL, author BLOB NOT NULL, at INTEGER NOT NULL, gone INTEGER NOT NULL, text TEXT NOT NULL,
           PRIMARY KEY(gid,sender,mid,slot,author)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS group_first_words(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, sender BLOB NOT NULL, mid TEXT NOT NULL,
           body TEXT NOT NULL, PRIMARY KEY(gid,sender,mid)) WITHOUT ROWID;",
    )?;
    if !has_column(c, "group_changes", "id")? {
        c.execute_batch("ALTER TABLE group_changes ADD COLUMN id TEXT NOT NULL DEFAULT '';")?;
    }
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
/// Everything kept, as [`Change::value`].
pub(super) fn all(c: &Connection) -> Result<Vec<(String, Value)>> {
    if !installed(c) {
        return Ok(vec![]);
    }
    install(c)?;
    let mut q = c.prepare("SELECT gid,sender,mid,slot,author,at,gone,text,id FROM group_changes ORDER BY at")?;
    let rows = q.query_map([], |r| {
        let what = match (r.get::<_, String>(3)?.as_str(), r.get(6)?) {
            ("r", _) => What::React,
            (_, true) => What::Recall,
            _ => What::Edit,
        };
        let (gid, mid, text, id): (String, String, String, String) = (r.get(0)?, r.get(2)?, r.get(7)?, r.get(8)?);
        let change = Change { author: r.get(4)?, what, sender: r.get(1)?, mid: &mid, at: r.get(5)?, text: &text, id: &id };
        let value = change.value(&gid);
        Ok((gid, value))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
/// One the person's other device told of. Whether it was news.
pub(super) fn from_sibling(c: &Connection, gid: &str, value: &Value) -> Result<bool> {
    let by = owner::bytes::<32>(&value["by"])?;
    let author = own::person(c, &by)?;
    // The device that told it did not know yet whose it is, or that it was removed.
    if by != author && own::gone_since(c, &by)?.is_some() {
        return Ok(false);
    }
    let mut fields = value["v"].as_array().ok_or(INVALID)?.clone();
    if fields.len() > 1 {
        fields[1] = json!(hex::encode(own::person(c, &owner::bytes::<32>(&fields[1])?)?));
    }
    put(c, gid, &Change::read(author, &fields)?.called(value["id"].as_str().unwrap_or("")))
}
/// What came under the key of `device` is `root`'s, as is now known.
pub(super) fn theirs(c: &Connection, root: &Key, device: &Key) -> Result<()> {
    if !installed(c) {
        return Ok(());
    }
    let device = hex::encode(device);
    for (gid, value) in all(c)? {
        if value["by"] != device && value["v"][1] != device {
            continue;
        }
        let (by, sender) = (owner::bytes::<32>(&value["by"])?, owner::bytes::<32>(&value["v"][1])?);
        let slot = if value["v"][0] == 1 { "r" } else { "w" };
        c.execute(
            "DELETE FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot=?4 AND author=?5",
            params![gid, sender, value["v"][2].as_str(), slot, by],
        )?;
        own::changed_owner(c, &gid, &value, |c| from_sibling(c, &gid, &value).map(drop))?;
    }
    let device = owner::bytes::<32>(&json!(device))?;
    c.execute("UPDATE OR IGNORE group_first_words SET sender=?1 WHERE sender=?2", [root, &device])?;
    c.execute("DELETE FROM group_first_words WHERE sender=?1", [device])?;
    // One that waited for the message.
    let mut q = c.prepare("SELECT DISTINCT gid,mid FROM group_changes WHERE sender=?1 AND slot='w'")?;
    let all =
        q.query_map([root], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    all.iter().try_for_each(|(gid, mid)| settle(c, gid, root, mid))
}
/// The person deleted their history: what was said of messages that went goes too.
pub(super) fn clear_gone(c: &Connection) -> Result<()> {
    if installed(c) {
        for table in ["group_changes", "group_first_words"] {
            let sql = format!(
                "DELETE FROM {table} AS g WHERE EXISTS(SELECT 1 FROM group_history h
                 WHERE h.gid=g.gid AND h.sender=g.sender AND h.mid=g.mid AND h.body='')"
            );
            c.execute(&sql, [])?;
        }
    }
    Ok(())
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
        "INSERT INTO group_changes(gid,sender,mid,slot,author,at,gone,text,id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT DO UPDATE SET at=excluded.at,gone=excluded.gone,text=excluded.text,id=excluded.id
         WHERE (excluded.gone,excluded.at,excluded.text)>(gone,at,text)",
        params![
            gid,
            change.sender,
            change.mid,
            change.slot(),
            change.author,
            change.at,
            change.what == What::Recall,
            change.text,
            change.id
        ],
    )?;
    if news == 0 && !change.id.is_empty() {
        // One of the person's devices with an earlier app told of it first.
        let sql = "UPDATE group_changes SET id=?6 WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot='w' AND at=?4 AND text=?5 AND id=''";
        c.execute(sql, params![gid, change.sender, change.mid, change.at, change.text, change.id])?;
    }
    if news > 0 {
        own::changed(c, gid, &change.value(gid))?;
        if change.what != What::React {
            settle(c, gid, &change.sender, change.mid)?;
        }
    }
    Ok(news > 0)
}
/// A change another of the person's devices told of, which was removed before it could: as if it never came.
pub(super) fn undo(c: &Connection, value: &Value) -> Result<()> {
    let (gid, by) = (value["g"].as_str().ok_or(INVALID)?, owner::bytes::<32>(&value["by"])?);
    // By the names it was kept under.
    let by = own::person(c, &by)?;
    let mut fields = value["v"].as_array().ok_or(INVALID)?.clone();
    if fields.len() > 1 {
        fields[1] = json!(hex::encode(own::person(c, &owner::bytes::<32>(&fields[1])?)?));
    }
    drop_one(c, gid, &Change::read(by, &fields)?)
}
/// None of what a removed device changed counts; what this device called each of them is given.
pub(super) fn drop_all(c: &Connection, device: &Key) -> Result<Vec<String>> {
    if !installed(c) {
        return Ok(vec![]);
    }
    let by = hex::encode(device);
    let mut names = vec![];
    for (gid, value) in all(c)?.into_iter().filter(|(_, value)| value["by"] == by) {
        drop_one(c, &gid, &Change::read(*device, value["v"].as_array().ok_or(INVALID)?)?)?;
        names.push(own::change_name(&gid, &value));
    }
    Ok(names)
}
/// The message has its first words again; one taken back stays away.
fn drop_one(c: &Connection, gid: &str, change: &Change) -> Result<()> {
    if !installed(c) {
        return Ok(());
    }
    let by = change.author;
    let sql = "DELETE FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot=?4 AND author=?5 AND at=?6 AND text=?7";
    let gone = c.execute(sql, params![gid, change.sender, change.mid, change.slot(), by, change.at, change.text])?;
    if gone > 0 && change.what == What::Edit {
        let key = params![gid, change.sender, change.mid];
        c.execute(
            "UPDATE group_history AS h SET body=(SELECT w.body FROM group_first_words w WHERE w.gid=h.gid AND w.sender=h.sender AND w.mid=h.mid)
             WHERE gid=?1 AND sender=?2 AND mid=?3 AND body!='' AND EXISTS(
               SELECT 1 FROM group_first_words w WHERE w.gid=h.gid AND w.sender=h.sender AND w.mid=h.mid)",
            key,
        )?;
        c.execute("DELETE FROM group_first_words WHERE gid=?1 AND sender=?2 AND mid=?3", key)?;
        search::index_again(c, gid, &change.sender, change.mid)?;
    }
    Ok(())
}

/// Its author's newest words, or that they took it back.
fn words(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<Option<(bool, String)>> {
    if !installed(c) {
        return Ok(None);
    }
    let sql = "SELECT gone,text FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot='w'";
    Ok(c.query_row(sql, params![gid, sender, mid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}
/// The ID of the edit whose words count; empty where it is not known.
pub(super) fn edit_id(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<Option<String>> {
    if !installed(c) || !has_column(c, "group_changes", "id")? {
        return Ok(None);
    }
    let sql = "SELECT id FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot='w'";
    Ok(c.query_row(sql, params![gid, sender, mid], |r| r.get(0)).optional()?)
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
        own::gone(c, gid, sender, mid)?;
    } else {
        search::index_again(c, gid, sender, mid)?;
    }
    Ok(())
}

/// The message reads as `words` here; what was signed stays beside it.
pub(super) fn shown_as(c: &Connection, gid: &str, sender: &Key, mid: &str, words: &str) -> Result<()> {
    install(c)?;
    let key = params![gid, sender, mid, words];
    c.execute(
        "INSERT OR IGNORE INTO group_first_words SELECT gid,sender,mid,body FROM group_history
         WHERE gid=?1 AND sender=?2 AND mid=?3 AND body NOT IN('',char(0),?4)",
        key,
    )?;
    let sql = "UPDATE group_history SET body=?4 WHERE gid=?1 AND sender=?2 AND mid=?3 AND body NOT IN('',char(0))";
    c.execute(sql, key)?;
    search::index_again(c, gid, sender, mid)
}
pub(super) fn forget_first(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<()> {
    if installed(c) {
        c.execute("DELETE FROM group_first_words WHERE gid=?1 AND sender=?2 AND mid=?3", params![gid, sender, mid])?;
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
    if sender != me && mentions::of_me(c, gid, sender, mid, message["text"].as_str().unwrap_or(""))? {
        message["mentioned"] = json!(true);
    }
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
    let sql = format!("SELECT body,sender,mid FROM group_history h WHERE gid=?1 AND body!='' ORDER BY {NEWEST} LIMIT 1");
    let row: Option<(String, Key, String)> =
        c.query_row(&sql, [gid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    Ok(match row {
        Some((body, sender, _)) if body == GONE => (String::new(), Some(sender)),
        Some((body, sender, mid)) => {
            let body = files::row_words(c, gid, &sender, &mid, &body)?.unwrap_or(body);
            let own = crate::store::quotes::own_words(&body);
            let mut line: String = own.chars().take(140).collect();
            // So the apps know that the end of something hidden can be missing.
            if own.chars().nth(140).is_some() {
                line.push('…');
            }
            (line, None)
        }
        None => (String::new(), None),
    })
}

fn told(gid: &str) -> String {
    format!("groups.changes.{gid}")
}
/// Whether every member who joined takes them.
pub(super) fn offered(c: &Connection, gid: &str) -> Result<bool> {
    // Who takes several devices takes those too.
    if own::full(c, gid)? {
        return Ok(true);
    }
    if !owner::managed(c, gid)? {
        let g = Group::load(c, gid)?;
        return Ok(g.members.iter().all(|m| m.conv.is_none() || own::takes_changes(c, &m.key).unwrap_or(false)));
    }
    let (me, creator) = (own(c)?, owner::creator(c, gid)?);
    if me != creator {
        let sql = "SELECT value FROM meta WHERE key=?1";
        let said: Option<String> = c.query_row(sql, [told(gid)], |r| r.get(0)).optional()?;
        return Ok(said.as_deref() == Some("1") && own::takes_changes(c, &creator)?);
    }
    let joined = joined(c, gid)?;
    Ok(!joined.is_empty() && joined.iter().all(|(key, _)| own::takes_changes(c, key).unwrap_or(false)))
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
    for (_, conv) in joined(c, gid)?.into_iter().filter(|(key, _)| own::takes_changes(c, key).unwrap_or(false)) {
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

/// `[2,"change",group,id,author,what,sender,message,time,text,signature]`, or longer (`own::sign`): kept, and passed on by the creator.
pub(super) fn receive_signed(
    c: &Connection,
    gid: &str,
    creator: bool,
    event: &[Value],
    sent: f64,
) -> Result<Vec<String>> {
    if serde_json::to_vec(event).map_err(|_| INVALID)?.len() > 25_600 {
        return Err(INVALID);
    }
    let named = owner::bytes::<32>(&event[4])?;
    // None of a removed device's: it could take away what the person wrote, and only its own clock says when.
    own::check(c, gid, &named, event, 10, DOMAIN, sent, false)?;
    // The names members go by, as the people they are here.
    let author = own::person(c, &named)?;
    let mut fields = event[5..10].to_vec();
    fields[1] = json!(hex::encode(own::person(c, &owner::bytes::<32>(&fields[1])?)?));
    let change = Change::read(author, &fields)?.called(event[3].as_str().unwrap_or(""));
    if !put(c, gid, &change)? {
        again(c, gid, &change)?;
        return Ok(vec![]);
    }
    if !creator {
        return Ok(vec![]);
    }
    owner::enqueue(c, gid, &new_identifier(), &json!(event), Some(&author), false)
}
/// `[1,"change",group,what,sender,message,time,text]`, from the member who made it.
pub(super) fn receive_direct(c: &Connection, gid: &str, author: Key, id: &str, event: &[Value]) -> Result<()> {
    let change = Change::read(author, &event[3..8])?.called(id);
    if !put(c, gid, &change)? {
        again(c, gid, &change)?;
    }
    Ok(())
}
fn again(c: &Connection, gid: &str, change: &Change) -> Result<()> {
    let same = "SELECT EXISTS(SELECT 1 FROM group_changes WHERE gid=?1 AND sender=?2 AND mid=?3 AND slot=?4 AND author=?5 AND at=?6 AND text=?7)";
    let key = params![gid, change.sender, change.mid, change.slot(), change.author, change.at, change.text];
    if installed(c) && c.query_row(same, key, |r| r.get(0))? {
        own::changed_again(c, gid, &change.value(gid))?;
    }
    Ok(())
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
        // Whom an edit means, as in [`Store::send_group_words`]. Whom the message
        // meant before stays meant where they are still named, unless this list has the name for somebody else.
        chosen: Option<&Value>,
    ) -> Result<Vec<String>> {
        let seq = history_seq(handle).ok_or(StoreError::NotFound)?;
        self.write(|c| {
            let me = own(c)?;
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
            let at = ((unix_now() * 1000.0) as i64).max(held.unwrap_or(0).saturating_add(1));
            let id = match (what, chosen) {
                (What::Edit, Some(chosen)) => {
                    let kept = mentions::kept(c, gid, &sender, &mid)?;
                    mentions::id_for(c, gid, text, &mentions::besides(chosen, kept))?
                }
                (What::Edit, None) => mentions::id_for(c, gid, text, &mentions::kept(c, gid, &sender, &mid)?)?,
                _ => new_identifier(),
            };
            let fields = Change { author: me, what, sender, mid: &mid, at, text, id: "" }.fields();
            let change = Change::read(me, &fields)?.called(&id);
            if owner::managed(c, gid)? {
                owner::require_active(c, gid)?;
                if !put(c, gid, &change)? {
                    return Ok(vec![]);
                }
                let mut event =
                    vec![json!(2), json!("change"), json!(gid), json!(id), json!(hex::encode(own::name(c)?))];
                let named = "SELECT named FROM group_posts WHERE gid=?1 AND sender=?2 AND mid=?3 AND named IS NOT NULL";
                let named: Option<Key> = c.query_row(named, params![gid, sender, mid], |r| r.get(0)).optional()?;
                let mut fields = fields;
                fields[1] = json!(hex::encode(named.unwrap_or(sender)));
                event.extend(fields);
                let event = own::sign(c, identity, event, DOMAIN)?;
                return owner::enqueue(c, gid, &id, &Value::Array(event), Some(&me), false);
            }
            let g = local_group(c, gid)?;
            require_devices(g.devices)?;
            if g.state() != "active" {
                return Err(StoreError::Stale);
            }
            if !put(c, gid, &change)? {
                return Ok(vec![]);
            }
            let mut event = vec![json!(1), json!("change"), json!(gid)];
            event.extend(fields);
            g.enqueue(c, &id, &Value::Array(event), unix_now())
        })
    }

    /// Tells the members of the person's groups when changes became possible, or stopped being so.
    pub fn tell_group_changes(&mut self) -> Result<Vec<String>> {
        if !super::installed(&self.conn)? || !owner::available(&self.conn)? || own::removed(&self.conn)? {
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
        let event = members::inner(event);
        let at = match (event[0].as_i64()?, event[1].as_str()?) {
            (2, "change") => 5,
            (1, "change") => 3,
            _ => return None,
        };
        let (gid, mid) = (event[2].as_str()?, event[at + 2].as_str()?);
        let sender = own::person(&self.conn, &owner::bytes::<32>(&event[at + 1]).ok()?).ok()?;
        let sql = "SELECT seq FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3 AND body=char(0)";
        let seq: i64 = self.conn.query_row(sql, params![gid, sender, mid], |r| r.get(0)).ok()?;
        Some((format!("group:{gid}"), format!("group:{gid}:{seq}:{mid}")))
    }
}
