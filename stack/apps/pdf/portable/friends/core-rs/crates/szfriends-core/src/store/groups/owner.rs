//! Creator-distributed groups. Each guest has one trusted relationship, with the creator.
//! The creator authenticates membership, but cannot sign a post for another member.
//! Who is in it can change (`members.rs`). There is no relay-visible topic or shared encryption key.
use super::*;
use szfriends_identity::Identity;
mod delivery;
pub(super) use delivery::{append, enqueue};
mod views;
pub(super) use views::{author_name, summary, view};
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
    // Written on another device of its author than their first: which, and how the first one vouches for it.
    if !has_column(c, "group_posts", "device")? {
        c.execute_batch(
            "ALTER TABLE group_posts ADD COLUMN device BLOB; ALTER TABLE group_posts ADD COLUMN proof TEXT;",
        )?;
    }
    // The key its author goes by where that is not their first device's.
    if !has_column(c, "group_posts", "named")? {
        c.execute_batch("ALTER TABLE group_posts ADD COLUMN named BLOB;")?;
    }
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
    /// Why the person has no part in it any more.
    fn over(&self, c: &Connection, gid: &str) -> Result<Option<&'static str>> {
        members::over(c, gid, &self.me)
    }
    fn owner(&self) -> bool {
        self.creator == self.me
    }
    fn eligible(&self, c: &Connection, gid: &str) -> Result<bool> {
        if self.answer == 0 {
            return own::pair(c, &self.me, &self.creator);
        }
        Ok(own::allowed(c, gid, &self.me)? && (self.owner() || own::allowed(c, gid, &self.creator)?))
    }
    fn state(&self, c: &Connection, gid: &str) -> Result<&'static str> {
        if self.over(c, gid)?.is_some() {
            return Ok("unavailable");
        }
        if self.answer < 0 {
            return Ok("declined");
        }
        if !self.eligible(c, gid)? {
            // Just joined: the creator says next whether everybody takes people with several devices.
            let told = self.owner() || own::was_told(c, gid)? || !own::pair(c, &self.me, &self.creator)?;
            return Ok(if told { "unavailable" } else { "waiting" });
        }
        if self.answer == 1 && !own::vouched(c)? {
            return Ok("waiting");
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
        // Answered on another of the person's devices.
        if self.decision.is_none() {
            return Ok("active");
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
    require_devices(t.eligible(c, gid)?)?;
    if t.state(c, gid)? == "active" {
        Ok(())
    } else {
        Err(StoreError::Stale)
    }
}
// The invitation stays constant in size as the group grows. Only the creator stores the full invitee list.
pub(super) fn group_id(creator: &Key, invite: &Value) -> String {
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
    // Not those the person left, was removed from or declined.
    let sql = "SELECT count(*) FROM group_threads t JOIN group_members m USING(gid) WHERE m.conv IS NULL AND m.answer>=0";
    if c.query_row(sql, [], |r| r.get::<_, i64>(0))? >= LIMIT {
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

/// A group that is new here, which its creator asked this person into.
pub(super) fn invited(
    c: &Connection,
    conv: &str,
    creator: &Key,
    me: &Key,
    gid: &str,
    title: &str,
    count: i64,
) -> Result<()> {
    let pending: i64 = c.query_row(
        "SELECT count(*) FROM group_threads t JOIN group_members m USING(gid)
        WHERE t.owner=?1 AND m.conv IS NULL AND m.answer=0",
        [creator],
        |r| r.get(0),
    )?;
    if pending >= 8 {
        return Err(INVALID);
    }
    add(c, gid, creator, title, count, None, me)?;
    track_read(c, gid)?;
    c.execute("INSERT INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,1)", params![gid, creator, conv])?;
    delivery::append(c, gid, creator)?;
    own::everything(c, gid)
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
    require_devices(t.eligible(c, gid)?)?;
    if t.state(c, gid)? != "invited" {
        return Err(StoreError::Stale);
    }
    let id = new_identifier();
    let round = members::answer(c, gid, &t.me, accept)?;
    if round == 0 {
        c.execute("UPDATE group_members SET answer=?1 WHERE gid=?2 AND root=?3", params![answer, gid, t.me])?;
        own::member(c, gid, &t.me)?;
    }
    c.execute("UPDATE group_threads SET updated=?1,decision_id=?2 WHERE gid=?3", params![unix_now(), id, gid])?;
    own::everything_again(c, gid)?;
    let op = if accept { "join" } else { "decline" };
    let event = if round == 0 { json!([2, op, gid]) } else { json!([2, op, gid, round]) };
    enqueue(c, gid, &id, &event, None, false)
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
            let mut invited=c.prepare("SELECT root FROM group_members WHERE gid=?1")?;
            let invited=invited.query_map([&gid],|r|r.get(0))?.collect::<rusqlite::Result<Vec<Key>>>()?;
            // Somebody with one device invites whom they like: who cannot join yet gets the invitation once they can.
            require_devices(own::single(c,&me)? || own::may_invite(c,invited.iter())?)?;
            own::everything(c,&gid)?;
            members::made(c,&gid,&invite)?;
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
        self.send_group_words(identity, gid, text, token, &Value::Null)
    }
    /// `chosen`: whom the person picked after "@", `[{conversation_id, name}]`.
    pub fn send_group_words(
        &mut self,
        identity: &Identity,
        gid: &str,
        text: &str,
        token: &str,
        chosen: &Value,
    ) -> Result<(String, Vec<String>)> {
        if !managed(&self.conn, gid)? {
            return self.send_direct_group_message(gid, text, token, chosen);
        }
        if !valid_text(text) {
            return Err(INVALID);
        }
        self.write(|c| say(c, identity, gid, text, token, chosen))
    }
}
/// The person writes `text`: the message, and who gets it.
pub(super) fn say(
    c: &Connection,
    identity: &Identity,
    gid: &str,
    text: &str,
    token: &str,
    chosen: &Value,
) -> Result<(String, Vec<String>)> {
    let t = Thread::load(c, gid)?;
    if let Some(id) = c
        .query_row("SELECT mid FROM group_history WHERE gid=?1 AND token=?2", params![gid, token], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    {
        return Ok((id, vec![]));
    }
    require_devices(t.eligible(c, gid)?)?;
    if t.state(c, gid)? != "active" {
        return Err(StoreError::Stale);
    }
    let id = mentions::id_for(c, gid, text, chosen)?;
    let signed = written(c, identity, gid, &id, text)?;
    let targets = post(c, &t, &signed, unix_now(), Some(token))?;
    Ok((id, targets))
}
/// `text` as this device signs it.
pub(super) fn written(c: &Connection, identity: &Identity, gid: &str, id: &str, text: &str) -> Result<Value> {
    let alias = super::super::sync_records::profile(c)?.0.filter(|s| valid_title(s)).unwrap_or_else(|| "Member".into());
    let words = [
        json!(2),
        json!("text"),
        json!(gid),
        json!(id),
        json!(hex::encode(own::name(c)?)),
        json!(alias),
        json!(text),
    ];
    Ok(Value::Array(own::sign(c, identity, words.to_vec(), DOMAIN)?))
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
    from: &Key,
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
            if creator(c, &gid)? == *device {
                own::everything_again(c, &gid)?;
                return Ok(vec![]);
            }
            // Somebody else had said they made it (`members::added`).
            c.execute("DELETE FROM group_threads WHERE gid=?1", [&gid])?;
        }
        invited(c, conv, device, me, &gid, title, count)?;
        return Ok(vec![]);
    }
    if op == "add" {
        members::added(c, conv, device, from, me, event.as_array().ok_or(INVALID)?)?;
        return Ok(vec![]);
    }
    if !managed(c, gid)? {
        return Err(unknown(c));
    }
    let t = Thread::load(c, gid)?;
    let previous: Option<i64> = c
        .query_row(
            "SELECT answer FROM group_members WHERE gid=?1 AND root=?2 AND conv=?3",
            params![gid, device, conv],
            |r| r.get(0),
        )
        .optional()?;
    // Another of the creator's devices may have asked them in.
    let previous = previous.ok_or_else(|| unknown(c))?;
    let over = t.over(c, gid)?;
    if t.owner() && over.is_some() && op != "leave" {
        return Err(INVALID);
    }
    if let Some(why) = over.filter(|_| !t.owner() && !matches!(op, "out" | "ended" | "members")) {
        // Another of the person's devices may know that they are in it again.
        return if why != "ended" && own::several(c)? { Err(StoreError::Invalid(LATER)) } else { Ok(vec![]) };
    }
    match (op, len) {
        ("after", 5) if t.owner() && event[4][2] == gid && matches!(event[4][1].as_str(), Some("text" | "file" | "change")) => {
            members::up_to_date(c, gid, &event[3])?;
            receive(c, conv, device, from, me, mid, sent, &event[4])
        }
        ("join" | "decline" | "leave", 4) if t.owner() => members::answered(c, gid, device, from, op, &event[3]),
        ("join" | "decline", 3) if t.owner() && members::counted(c, gid, device)? => {
            members::answered(c, gid, device, from, op, &json!(0))
        }
        ("out" | "ended" | "members", _) if t.creator == *device => {
            members::heard(c, gid, device, from, event.as_array().ok_or(INVALID)?).map(|()| vec![])
        }
        ("people", 4) if t.creator == *device => mentions::heard(c, gid, &event[3]).map(|()| vec![]),
        ("join" | "decline", 3) if t.owner() => {
            let answer = if op == "join" { 1 } else { -1 };
            if previous == answer {
                own::member_again(c, gid, device)?;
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
            own::member(c, gid, device)?;
            if answer < 0 {
                return Ok(vec![]);
            }
            let mut targets = own::tell_members(c, gid, Some(device), false)?;
            targets.extend(changes::tell(c, gid, true)?);
            targets.extend(about::tell(c, gid, Some(device))?);
            targets.extend(mentions::tell(c, gid)?);
            Ok(targets)
        }
        // The person's other device has their answer, or this one's join is on its way.
        ("change" | "text" | "title" | "picture" | "file" | "fetch", _) if previous == 0 || t.answer == 0 => Err(unknown(c)),
        ("change", 11 | 13) if previous == 1 && t.answer == 1 => {
            let author = own::person(c, &bytes::<32>(&event[4])?)?;
            if author == t.me || (t.owner() && author != *device) || (!t.owner() && t.creator != *device) {
                return Err(INVALID);
            }
            changes::receive_signed(c, gid, t.owner(), event.as_array().ok_or(INVALID)?, sent)
        }
        ("changes", 4) if t.creator == *device => changes::heard(c, gid, &event[3]).map(|()| vec![]),
        ("devices", 5) if t.creator == *device => own::heard(c, gid, &event[3], &event[4]).map(|()| vec![]),
        _ if about::is(event) && t.creator == *device => about::receive(c, gid, from, event).map(|()| vec![]),
        ("text", 8 | 10) if previous == 1 && t.answer == 1 => {
            let author = own::person(c, &bytes::<32>(&event[4])?)?;
            if author == t.me || (t.owner() && author != *device) || (!t.owner() && t.creator != *device) {
                return Err(INVALID);
            }
            post(c, &t, event, sent.min(unix_now() + 300.), None)
        }
        // A post, which an earlier app gets alone, and what file it is.
        ("file", 6) if previous == 1 && t.answer == 1 => {
            let said = &event[3];
            if said[0] != 2 || said[1] != "text" || said[2] != event[2] {
                return Err(INVALID);
            }
            let targets = receive(c, conv, device, from, me, mid, sent, said)?;
            files::take(c, gid, event)?;
            Ok(targets)
        }
        ("fetch", 4) if previous == 1 && t.answer == 1 => files::wanted(c, gid, conv, &event[3]),
        _ => Err(INVALID),
    }
}

fn post(c: &Connection, t: &Thread, event: &Value, sent: f64, token: Option<&str>) -> Result<Vec<String>> {
    let gid = event[2].as_str().ok_or(INVALID)?;
    let mid = event[3].as_str().filter(|id| valid_id(id)).ok_or(INVALID)?;
    let named = bytes::<32>(&event[4])?;
    let alias = event[5].as_str().filter(|n| valid_title(n)).ok_or(INVALID)?;
    let text = event[6].as_str().filter(|s| valid_text(s)).ok_or(INVALID)?;
    if event.to_string().len() > 25_600 {
        return Err(INVALID);
    }
    let signer = own::check(c, gid, &named, event.as_array().ok_or(INVALID)?, 7, DOMAIN, sent, true)?;
    let author = own::person(c, &named)?;
    if t.owner() && members::was_refused(c, gid, &author, mid)? {
        return Err(INVALID);
    }
    // A retry, including after local history deletion, must never trigger a second distribution.
    let by = signer.device.unwrap_or(named);
    let stood = match own::same_post(c, gid, &author, mid, text, Some(&by))? {
        Some(own::Seen::Same) => return Ok(vec![]),
        Some(own::Seen::Other) => return Err(INVALID),
        Some(own::Seen::Replaced(at)) => Some(at),
        None => None,
    };
    // From a device that was removed since: it stands where it was written, not as something new.
    let pos = if own::gone_since(c, &by)?.is_some() { sent } else { stood.unwrap_or_else(unix_now) };
    remember(c, gid, &author, mid, text, sent, token, pos)?;
    // Never reuse a guest-controlled identifier on a different authenticated connection.
    let wire = if token.is_some() { mid.to_owned() } else { new_identifier() };
    let count =
        if t.owner() { delivery::people(c, gid)? - i64::from(author != t.me) } else { i64::from(token.is_some()) };
    let targets = if t.owner() || token.is_some() {
        enqueue(c, gid, &wire, &json!([2, "post", gid]), Some(&author), false)?
    } else {
        vec![]
    };
    c.execute(
        "INSERT INTO group_posts(wire,gid,sender,mid,alias,signature,targets,device,proof,named)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            wire,
            gid,
            author,
            mid,
            alias,
            event[7].as_str(),
            count,
            signer.device,
            signer.proof.to_string(),
            (named != author).then_some(named)
        ],
    )?;
    if !targets.is_empty() && own::is_cleared(c, gid, &author, mid)? {
        keep_one(c, gid, &wire, event.to_string().as_bytes())?;
    }
    Ok(targets)
}

pub(super) fn payload(c: &Connection, entry: &OutboxEntry) -> Result<Vec<u8>> {
    let bytes = entry.payload.as_ref().ok_or(INVALID)?;
    let event = if bytes.starts_with(b"[2,\"post\",") {
        let wire = entry.item_id.as_deref().ok_or(INVALID)?;
        files::dressed(c, entry, signed(c, wire).or_else(|e| kept(c, wire)?.ok_or(e))?)?
    } else if bytes.starts_with(b"[2,\"change\",") {
        bytes.clone()
    } else {
        return Ok(bytes.clone());
    };
    members::after(c, entry, event)
}
fn keeps(c: &Connection) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_kept')";
    Ok(c.query_row(sql, [], |r| r.get(0))?)
}
fn kept(c: &Connection, wire: &str) -> Result<Option<Vec<u8>>> {
    if !keeps(c)? {
        return Ok(None);
    }
    Ok(c.query_row("SELECT event FROM group_kept WHERE wire=?1", [wire], |r| r.get(0)).optional()?)
}
fn keep_one(c: &Connection, gid: &str, wire: &str, event: &[u8]) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_kept(wire TEXT PRIMARY KEY NOT NULL,
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, event BLOB NOT NULL) WITHOUT ROWID;",
    )?;
    c.execute("INSERT OR IGNORE INTO group_kept(wire,gid,event) VALUES(?1,?2,?3)", params![wire, gid, event])?;
    Ok(())
}
/// Still to be handed to somebody: as SQL over `table.wire`.
pub(super) fn on_its_way(table: &str) -> String {
    format!(
        "(EXISTS(SELECT 1 FROM outbox o WHERE o.kind={} AND o.item_id={table}.wire AND o.state NOT IN({},{}))
        OR EXISTS(SELECT 1 FROM group_dispatch d WHERE d.wire={table}.wire))",
        OutboxKind::Group as i64,
        OutboxState::Delivered as i64,
        OutboxState::Failed as i64
    )
}
/// The person deletes this group's messages: those not everybody has yet still reach them, as their authors signed them.
pub(super) fn keep(c: &Connection, gid: &str) -> Result<()> {
    if !managed(c, gid)? {
        return Ok(());
    }
    let mut q = c.prepare(&format!("SELECT wire FROM group_posts WHERE gid=?1 AND {}", on_its_way("group_posts")))?;
    for wire in q.query_map([gid], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()? {
        if let Ok(event) = signed(c, &wire) {
            keep_one(c, gid, &wire, &event)?;
        }
    }
    Ok(())
}
/// Everybody has them now.
fn forget_kept(c: &Connection) -> Result<()> {
    if keeps(c)? {
        c.execute(&format!("DELETE FROM group_kept WHERE NOT {}", on_its_way("group_kept")), [])?;
    }
    Ok(())
}
/// A post as its author signed it.
fn signed(c: &Connection, wire: &str) -> Result<Vec<u8>> {
    let value = c
        .query_row(
            "SELECT gid,mid,sender,alias,body,signature,device,proof,named FROM group_posts JOIN group_history USING(gid,sender,mid)
        WHERE wire=?1 AND body NOT IN('',char(0))",
            [wire],
            |r| {
                let text = |at| r.get::<_, String>(at);
                let by = (r.get::<_, Option<Key>>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<Key>>(8)?);
                Ok((text(0)?, text(1)?, r.get::<_, Key>(2)?, text(3)?, text(4)?, text(5)?, by))
            },
        )
        .optional()?;
    let (gid, mid, sender, alias, body, signature, by) = value.ok_or(INVALID)?;
    let body = changes::first_words(c, &gid, &sender, &mid, body)?;
    let mut value = json!([2, "text", gid, mid, hex::encode(by.2.unwrap_or(sender)), alias, body, signature]);
    if let (Some(device), proof, _) = by {
        let proof = proof.and_then(|p| serde_json::from_str(&p).ok()).unwrap_or(json!([]));
        value.as_array_mut().ok_or(INVALID)?.extend([json!(hex::encode(device)), proof]);
    }
    serde_json::to_vec(&value).map_err(|_| INVALID)
}
/// The post that is here as its author signed it.
pub(super) fn event_of(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<Option<Value>> {
    let sql = "SELECT wire FROM group_posts WHERE gid=?1 AND sender=?2 AND mid=?3";
    let wire: Option<String> = c.query_row(sql, params![gid, sender, mid], |r| r.get(0)).optional()?;
    let Some(Ok(event)) = wire.map(|wire| signed(c, &wire)) else { return Ok(None) };
    serde_json::from_slice(&event).map(Some).map_err(|_| INVALID)
}
/// Whether the post that is here was signed by its author, in a name that is theirs, whoever told of it.
pub(super) fn genuine(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<bool> {
    let Some(event) = event_of(c, gid, sender, mid)? else { return Ok(false) };
    let theirs = own::person(c, &bytes::<32>(&event[4])?)? == *sender;
    Ok(theirs && own::signs(event.as_array().ok_or(INVALID)?, 7, DOMAIN).is_ok())
}

pub(super) fn authorize(c: &Connection, entry: &OutboxEntry, event: &Value) -> Result<()> {
    let op = event[1].as_str().ok_or(INVALID)?;
    let gid = if op == "invite" { group_id(&own(c)?, event) } else { event[2].as_str().ok_or(INVALID)?.to_owned() };
    let t = Thread::load(c, &gid)?;
    let key = friend(c, &entry.conversation_id)?;
    if matches!(op, "add" | "out" | "ended" | "text" | "members" | "people" | "leave") {
        return members::authorize(c, &gid, &key, &t.creator, event);
    }
    let joining = matches!(op, "invite" | "join" | "decline");
    let reached =
        if joining { own::pair(c, &t.me, &key)? } else { t.eligible(c, &gid)? && own::reaches(c, &gid, &key)? };
    require_devices(reached || matches!(op, "devices" | "changes" | "title" | "picture") && own::able(c, &key)?)?;
    let answer: i64 = c
        .query_row(
            "SELECT answer FROM group_members WHERE gid=?1 AND root=?2 AND conv=?3",
            params![gid, key, entry.conversation_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(INVALID)?;
    match op {
        "invite" if t.owner() && answer == 0 => Ok(()),
        "join" if key == t.creator && t.answer == 1 => Ok(()),
        "decline" if key == t.creator && t.answer < 0 => Ok(()),
        "changes" | "devices" | "title" | "picture" if t.owner() && answer == 1 => Ok(()),
        // Only to one who passes files on, or whose file it is.
        "fetch" if answer == 1 && t.answer == 1 && (t.owner() || key == t.creator) => {
            require_devices(files::level(c, &key)? >= files::TAKES)
        }
        "change" if answer == 1 && t.answer == 1 => {
            let new = event.as_array().is_some_and(|e| e.len() > 11);
            let named = bytes::<32>(&event[4])?;
            let author = own::person(c, &named)?;
            let device = if new { bytes::<32>(&event[11])? } else { named };
            if author != t.me && !own::in_time(c, &device, entry.created_at)? {
                return Err(INVALID);
            }
            require_devices(own::allowed(c, &gid, &author)? && (!new || own::able(c, &key)?))
        }
        "post" if answer == 1 && t.answer == 1 => {
            let (author, new, device): (Key, bool, Key) = c
                .query_row(
                    "SELECT sender,device IS NOT NULL,coalesce(device,named,sender) FROM group_posts WHERE wire=?1 AND gid=?2",
                    params![entry.item_id, gid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
                .ok_or(INVALID)?;
            require_devices(own::allowed(c, &gid, &author)? && (!new || own::able(c, &key)?))?;
            if author != t.me {
                if !own::in_time(c, &device, entry.created_at)? {
                    return Err(INVALID);
                }
                let (conv, answer): (String, i64) = c
                    .query_row(
                        "SELECT conv,answer FROM group_members WHERE gid=?1 AND root=?2",
                        params![gid, author],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or(INVALID)?;
                // Who left since wrote it while they were in.
                if answer == 1 && friend(c, &conv)? != author {
                    return Err(INVALID);
                }
            }
            Ok(())
        }
        _ => Err(INVALID),
    }
}
