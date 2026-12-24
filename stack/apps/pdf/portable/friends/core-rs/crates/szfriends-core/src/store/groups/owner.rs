//! Creator-distributed groups. Each guest has one trusted relationship, with the creator.
//! The creator authenticates membership, but cannot sign a post for another member.
//! Membership is fixed. There is no relay-visible topic or shared encryption key.
use super::*;
use szfriends_identity::{identity::verify, Identity};
mod delivery;
pub(super) use delivery::enqueue;
mod views;
pub(super) use views::{summary, view};
const DOMAIN: &str = "SZFriends group post v2\0";

pub(super) fn install(c: &Connection) -> Result<()> {
    c.execute_batch(
        "
    CREATE TABLE IF NOT EXISTS group_distribution(
      gid TEXT PRIMARY KEY REFERENCES group_threads(gid) ON DELETE CASCADE,
      invited INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS group_joined ON group_members(gid,answer);
    CREATE TABLE IF NOT EXISTS group_posts(
      wire TEXT PRIMARY KEY NOT NULL, gid TEXT NOT NULL, sender BLOB NOT NULL, mid TEXT NOT NULL,
      alias TEXT NOT NULL, signature TEXT NOT NULL, targets INTEGER NOT NULL,
      FOREIGN KEY(gid,sender,mid) REFERENCES group_history(gid,sender,mid) ON DELETE CASCADE,
      UNIQUE(gid,sender,mid));
    ",
    )?;
    delivery::install(c)
}
pub(super) fn available(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_distribution')",
        [],
        |r| r.get(0),
    )?)
}
pub(super) fn managed(c: &Connection, gid: &str) -> Result<bool> {
    Ok(available(c)?
        && c.query_row("SELECT EXISTS(SELECT 1 FROM group_distribution WHERE gid=?1)", [gid], |r| r.get(0))?)
}
pub(super) fn clear(c: &Connection) -> Result<()> {
    if available(c)? {
        c.execute(
            "DELETE FROM outbox WHERE kind=?1 AND item_id IN (SELECT wire FROM group_posts)",
            [OutboxKind::Group as i64],
        )?;
        c.execute("DELETE FROM group_dispatch WHERE wire IN (SELECT wire FROM group_posts)", [])?;
        c.execute("DELETE FROM group_posts", [])?;
    }
    Ok(())
}

struct Thread {
    me: Key,
    creator: Key,
    answer: i64,
    decision: Option<String>,
}
impl Thread {
    fn load(c: &Connection, gid: &str) -> Result<Self> {
        if !managed(c, gid)? {
            return Err(StoreError::NotFound);
        }
        let me = own(c)?;
        Ok(c.query_row(
            "SELECT t.owner,m.answer,t.decision_id FROM group_threads t JOIN group_members m USING(gid)
          WHERE t.gid=?1 AND m.root=?2 AND m.conv IS NULL",
            params![gid, me],
            |r| Ok(Self { me, creator: r.get(0)?, answer: r.get(1)?, decision: r.get(2)? }),
        )?)
    }
    fn owner(&self) -> bool {
        self.creator == self.me
    }
    fn eligible(&self, c: &Connection) -> Result<bool> {
        Ok(original_only(c, &self.me)? && (self.owner() || original_only(c, &self.creator)?))
    }
    fn state(&self, c: &Connection, gid: &str) -> Result<&'static str> {
        if self.answer < 0 {
            return Ok("declined");
        }
        if !self.eligible(c)? {
            return Ok("unavailable");
        }
        if self.owner() {
            return Ok(
                if c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL)",
                    [gid],
                    |r| r.get(0),
                )? {
                    "active"
                } else {
                    "waiting"
                },
            );
        }
        let conv: String =
            c.query_row("SELECT conv FROM group_members WHERE gid=?1 AND root=?2", params![gid, self.creator], |r| {
                r.get(0)
            })?;
        if friend(c, &conv).ok() != Some(self.creator) {
            return Ok("unavailable");
        }
        if self.answer == 0 {
            return Ok("invited");
        }
        let state: Option<i64> = c
            .query_row(
                "SELECT state FROM outbox WHERE conversation_id=?1 AND item_id=?2 AND kind=?3",
                params![conv, self.decision, OutboxKind::Group as i64],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match state {
            Some(s) if s == OutboxState::Delivered as i64 => "active",
            Some(s) if s != OutboxState::Failed as i64 => "waiting",
            _ => "unavailable",
        })
    }
}
pub(super) fn creator(c: &Connection, gid: &str) -> Result<Key> {
    Ok(Thread::load(c, gid)?.creator)
}
pub(super) fn require_active(c: &Connection, gid: &str) -> Result<()> {
    let t = Thread::load(c, gid)?;
    require_original(t.eligible(c)?)?;
    if t.state(c, gid)? == "active" { Ok(()) } else { Err(StoreError::Stale) }
}
// The invitation stays constant in size as the group grows. Only the creator stores the full invitee list.
fn group_id(creator: &Key, invite: &Value) -> String {
    let mut h = Sha256::new();
    h.update(b"SZFriends creator group v2\0");
    h.update(creator);
    h.update(invite.to_string());
    hex::encode(&h.finalize()[..16])
}
fn add(
    c: &Connection,
    gid: &str,
    creator: &Key,
    title: &str,
    invited: i64,
    token: Option<&str>,
    me: &Key,
) -> Result<()> {
    if c.query_row("SELECT count(*) FROM group_threads", [], |r| r.get::<_, i64>(0))? >= LIMIT {
        return Err(INVALID);
    }
    c.execute(
        "INSERT INTO group_threads(gid,title,owner,token,updated) VALUES(?1,?2,?3,?4,?5)",
        params![gid, title, creator, token, unix_now()],
    )?;
    c.execute("INSERT INTO group_distribution VALUES(?1,?2)", params![gid, invited])?;
    c.execute("INSERT INTO group_members(gid,root,answer) VALUES(?1,?2,?3)", params![gid, me, me == creator])?;
    Ok(())
}

pub(super) fn answer(c: &Connection, gid: &str, accept: bool) -> Result<Vec<String>> {
    let t = Thread::load(c, gid)?;
    let answer = if accept { 1 } else { -1 };
    if t.owner() {
        return Err(StoreError::Stale);
    }
    if t.answer == answer {
        return Ok(vec![]);
    }
    require_original(t.eligible(c)?)?;
    if t.state(c, gid)? != "invited" {
        return Err(StoreError::Stale);
    }
    let id = new_identifier();
    c.execute("UPDATE group_members SET answer=?1 WHERE gid=?2 AND root=?3", params![answer, gid, t.me])?;
    c.execute("UPDATE group_threads SET updated=?1,decision_id=?2 WHERE gid=?3", params![unix_now(), id, gid])?;
    enqueue(c, gid, &id, &json!([2, if accept { "join" } else { "decline" }, gid]), None, false)
}

impl Store {
    pub fn create_owner_group(
        &mut self,
        title: &str,
        conversations: &[String],
        token: &str,
    ) -> Result<(String, Vec<String>)> {
        if !valid_title(title) || conversations.len() < 2 {
            return Err(INVALID);
        }
        self.write(|c| {
            super::install(c)?;
            let existing = c.query_row(
                "SELECT gid FROM group_threads WHERE token=?1",
                [token], |r| r.get::<_, String>(0)
            ).optional()?;
            if let Some(gid) = existing {
                if !managed(c,&gid)? {return Err(INVALID);}
                return Ok((gid,vec![]));
            }
            let me=own(c)?;
            require_original(original_only(c,&me)?)?;
            let id=new_identifier();
            let count=conversations.len() as i64 + 1;
            let invite=json!([2,"invite",id,title,count]);
            let gid=group_id(&me,&invite);
            add(c,&gid,&me,title,count,Some(token),&me)?;
            let mut insert=c.prepare("INSERT OR IGNORE INTO group_members(gid,root,conv,answer)
              SELECT ?1,identity_pk,conversation_id,0 FROM friends
              WHERE conversation_id=?2 AND relation=?3 AND key_change_pending=0 AND identity_pk IS NOT NULL AND static_pk IS NOT NULL")?;
            for conv in conversations {
                if insert.execute(params![gid,conv,Relation::Friend as i64])? !=1 {return Err(INVALID);}
            }
            let targets=enqueue(c,&gid,&id,&invite,None,true)?;
            Ok((gid,targets))
        })
    }
    pub fn send_signed_group_message(
        &mut self,
        identity: &Identity,
        gid: &str,
        text: &str,
        token: &str,
    ) -> Result<(String, Vec<String>)> {
        if !managed(&self.conn, gid)? {
            return self.send_group_message(gid, text, token);
        }
        if !valid_text(text) {
            return Err(INVALID);
        }
        self.write(|c| {
            let t = Thread::load(c, gid)?;
            if t.me != identity.public_key() {
                return Err(StoreError::IdentityMismatch);
            }
            if let Some(id) = c
                .query_row("SELECT mid FROM group_history WHERE gid=?1 AND token=?2", params![gid, token], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
            {
                return Ok((id, vec![]));
            }
            require_original(t.eligible(c)?)?;
            if t.state(c, gid)? != "active" {
                return Err(StoreError::Stale);
            }
            let id = new_identifier();
            let alias =
                super::super::sync_records::profile(c)?.0.filter(|s| valid_title(s)).unwrap_or_else(|| "Member".into());
            let body = json!([2, "text", gid, id, hex::encode(t.me), alias, text]);
            let sig = hex::encode(identity.sign(body.to_string().as_bytes(), DOMAIN));
            let mut signed = body;
            signed.as_array_mut().ok_or(INVALID)?.push(json!(sig));
            let targets = post(c, &t, &signed, unix_now(), Some(token))?;
            Ok((id, targets))
        })
    }
}

pub(super) fn bytes<const N: usize>(v: &Value) -> Result<[u8; N]> {
    let mut out = [0u8; N];
    let s = v.as_str().ok_or(INVALID)?;
    hex::decode_to_slice(s, &mut out).map_err(|_| INVALID)?;
    if hex::encode(out) != s {
        return Err(INVALID);
    }
    Ok(out)
}

pub(super) fn receive(
    c: &Connection,
    conv: &str,
    device: &Key,
    me: &Key,
    mid: &str,
    sent: f64,
    event: &Value,
) -> Result<Vec<String>> {
    let gid = event[2].as_str().ok_or(INVALID)?;
    let len = event.as_array().ok_or(INVALID)?.len();
    let op = event[1].as_str().ok_or(INVALID)?;
    if op == "invite" && len == 5 && gid == mid {
        let title = event[3].as_str().filter(|s| valid_title(s)).ok_or(INVALID)?;
        let count = event[4].as_i64().filter(|n| (3..=i32::MAX as i64).contains(n)).ok_or(INVALID)?;
        let gid = group_id(device, event);
        if managed(c, &gid)? {
            return Ok(vec![]);
        }
        let pending: i64 = c.query_row(
            "SELECT count(*) FROM group_threads t JOIN group_members m USING(gid)
            WHERE t.owner=?1 AND m.conv IS NULL AND m.answer=0",
            [device],
            |r| r.get(0),
        )?;
        if pending >= 8 {
            return Err(INVALID);
        }
        add(c, &gid, device, title, count, None, me)?;
        c.execute("INSERT INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,1)", params![gid, device, conv])?;
        delivery::append(c, &gid, device)?;
        return Ok(vec![]);
    }
    if !managed(c, gid)? {
        return Err(INVALID);
    }
    let t = Thread::load(c, gid)?;
    let previous: i64 = c
        .query_row(
            "SELECT answer FROM group_members WHERE gid=?1 AND root=?2 AND conv=?3",
            params![gid, device, conv],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(INVALID)?;
    match (op, len) {
        ("join" | "decline", 3) if t.owner() => {
            let answer = if op == "join" { 1 } else { -1 };
            if previous == answer {
                return Ok(vec![]);
            }
            if previous != 0 {
                return Err(INVALID);
            }
            if answer == 1 {
                delivery::append(c, gid, device)?;
            }
            c.execute("UPDATE group_members SET answer=?1 WHERE gid=?2 AND root=?3", params![answer, gid, device])?;
            c.execute("UPDATE group_threads SET updated=?1 WHERE gid=?2", params![unix_now(), gid])?;
            if answer == 1 { changes::tell(c, gid, true) } else { Ok(vec![]) }
        }
        ("change", 11) if previous == 1 && t.answer == 1 => {
            let author = bytes::<32>(&event[4])?;
            if author == t.me || (t.owner() && author != *device) || (!t.owner() && t.creator != *device) {
                return Err(INVALID);
            }
            changes::receive_signed(c, gid, t.owner(), author, event.as_array().ok_or(INVALID)?)
        }
        ("changes", 4) if t.creator == *device => changes::heard(c, gid, &event[3]).map(|()| vec![]),
        ("text", 8) if previous == 1 && t.answer == 1 => {
            let author = bytes::<32>(&event[4])?;
            if author == t.me || (t.owner() && author != *device) || (!t.owner() && t.creator != *device) {
                return Err(INVALID);
            }
            post(c, &t, event, sent.min(unix_now() + 300.), None)
        }
        _ => Err(INVALID),
    }
}

fn post(c: &Connection, t: &Thread, event: &Value, sent: f64, token: Option<&str>) -> Result<Vec<String>> {
    let gid = event[2].as_str().ok_or(INVALID)?;
    let mid = event[3].as_str().filter(|id| valid_id(id)).ok_or(INVALID)?;
    let author = bytes::<32>(&event[4])?;
    let alias = event[5].as_str().filter(|n| valid_title(n)).ok_or(INVALID)?;
    let text = event[6].as_str().filter(|s| valid_text(s)).ok_or(INVALID)?;
    let sig = bytes::<64>(&event[7])?;
    if event.to_string().len() > 25_600 {
        return Err(INVALID);
    }
    if token.is_none() {
        let body = serde_json::to_vec(&event.as_array().ok_or(INVALID)?[..7]).map_err(|_| INVALID)?;
        if !verify(&sig, &body, DOMAIN, &author) {
            return Err(INVALID);
        }
    }
    // A retry, including after local history deletion, must never trigger a second distribution.
    if let Some(old) = c
        .query_row(
            "SELECT body FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3",
            params![gid, author, mid],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        let same = old.is_empty() || old == text || changes::changed(c, gid, &author, mid)?;
        return if same { Ok(vec![]) } else { Err(INVALID) };
    }
    remember(c, gid, &author, mid, text, sent, token)?;
    // Never reuse a guest-controlled identifier on a different authenticated connection.
    let wire = if token.is_some() { mid.to_owned() } else { new_identifier() };
    let count =
        if t.owner() { delivery::joined(c, gid)? - i64::from(author != t.me) } else { i64::from(token.is_some()) };
    let targets = if t.owner() || token.is_some() {
        enqueue(c, gid, &wire, &json!([2, "post", gid]), Some(&author), false)?
    } else {
        vec![]
    };
    c.execute(
        "INSERT INTO group_posts(wire,gid,sender,mid,alias,signature,targets) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![wire, gid, author, mid, alias, hex::encode(sig), count],
    )?;
    Ok(targets)
}

pub(super) fn payload(c: &Connection, entry: &OutboxEntry) -> Result<Vec<u8>> {
    let bytes = entry.payload.as_ref().ok_or(INVALID)?;
    if !bytes.starts_with(b"[2,\"post\",") {
        return Ok(bytes.clone());
    }
    let wire = entry.item_id.as_deref().ok_or(INVALID)?;
    let value = c
        .query_row(
            "SELECT gid,mid,sender,alias,body,signature FROM group_posts JOIN group_history USING(gid,sender,mid)
        WHERE wire=?1 AND body NOT IN('',char(0))",
            [wire],
            |r| {
                let text = |at| r.get::<_, String>(at);
                Ok((text(0)?, text(1)?, r.get::<_, Key>(2)?, text(3)?, text(4)?, text(5)?))
            },
        )
        .optional()?;
    let (gid, mid, sender, alias, body, signature) = value.ok_or(INVALID)?;
    let body = changes::first_words(c, &gid, &sender, &mid, body)?;
    let value = json!([2, "text", gid, mid, hex::encode(sender), alias, body, signature]);
    serde_json::to_vec(&value).map_err(|_| INVALID)
}

pub(super) fn authorize(c: &Connection, entry: &OutboxEntry, event: &Value) -> Result<()> {
    let op = event[1].as_str().ok_or(INVALID)?;
    let gid = if op == "invite" { group_id(&own(c)?, event) } else { event[2].as_str().ok_or(INVALID)?.to_owned() };
    let t = Thread::load(c, &gid)?;
    let key = friend(c, &entry.conversation_id)?;
    require_original(t.eligible(c)? && original_only(c, &key)?)?;
    let answer: i64 = c
        .query_row(
            "SELECT answer FROM group_members WHERE gid=?1 AND root=?2 AND conv=?3",
            params![gid, key, entry.conversation_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(INVALID)?;
    match op {
        "invite" if t.owner() => Ok(()),
        "join" if key == t.creator && t.answer == 1 => Ok(()),
        "decline" if key == t.creator && t.answer < 0 => Ok(()),
        "changes" if t.owner() && answer == 1 => Ok(()),
        "change" if answer == 1 && t.answer == 1 => require_original(original_only(c, &bytes::<32>(&event[4])?)?),
        "post" if answer == 1 && t.answer == 1 => {
            let author: Key = c
                .query_row(
                    "SELECT sender FROM group_posts WHERE wire=?1 AND gid=?2",
                    params![entry.item_id, gid],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(INVALID)?;
            require_original(original_only(c, &author)?)?;
            if author != t.me {
                let conv: String = c
                    .query_row(
                        "SELECT conv FROM group_members WHERE gid=?1 AND root=?2 AND answer=1",
                        params![gid, author],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or(INVALID)?;
                if friend(c, &conv)? != author {
                    return Err(INVALID);
                }
            }
            Ok(())
        }
        _ => Err(INVALID),
    }
}
