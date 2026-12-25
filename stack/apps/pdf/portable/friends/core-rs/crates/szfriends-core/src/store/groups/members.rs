//! Who is in a group its creator distributes once it was made: leaving it, adding and removing people, ending it.
//!
//! What is said of a person is kept as words that only ever become more, so their order and repeats do not matter. Each
//! names a round: the number of the invitation it is about, always higher than any known for that person. The creator
//! says `in` and `out`, the person `joined`, `declined` or `left`. Somebody is in who joined the newest round, and is
//! not out of it. Being out is final for its round, so adding somebody again is a new one that asks them again.
//! `group_members.answer` follows from this ([`settle`]); it alone counts for people of whom nothing was said here.
use super::*;
use szfriends_identity::Identity;

/// The level ([`files::level`]) of an app that knows all this.
pub(super) const TAKES: u8 = 5;
const IN: &str = "in";
const OUT: &str = "out";
const JOINED: &str = "joined";
const DECLINED: &str = "declined";
const LEFT: &str = "left";
/// The creator ended the group; of the creator, in round 0.
const ENDED: &str = "ended";
/// What the creator told the others of a member they may not know, whose key it does not give away.
const LINES: [&str; 3] = ["line.joined", "line.left", "line.removed"];
/// The invitation everybody got when the group was made: an earlier app takes no other. Of nobody.
const FIRST: &str = "first";
/// `value` of an `in` that went as that one.
const PLAIN: &str = "plain";
const NOBODY: Key = [0; 32];
const DAY: i64 = 86_400_000;
/// Refused messages remembered in one group.
const REFUSED: i64 = 2000;

struct Word {
    root: Key,
    what: String,
    round: i64,
    value: String,
    /// Which device said it, and when it came to the first of the person's devices.
    device: Key,
    came: f64,
}
impl Word {
    fn name(&self, gid: &str) -> String {
        // A name has at most 80 bytes (`sync::LABEL_MAX`).
        let of = format!("{}/{}/{}/{}", hex::encode(self.root), self.what, self.round, hex::encode(self.device));
        format!("gd/w/{gid}/{}", hex::encode(&Sha256::digest(of)[..16]))
    }
    /// As the person's other devices are told.
    fn json(&self) -> Value {
        json!({"root": hex::encode(self.root), "what": self.what, "round": self.round, "value": self.value,
            "device": hex::encode(self.device), "came": self.came})
    }
    fn read(value: &Value) -> Result<Self> {
        let what = value["what"].as_str().ok_or(INVALID)?;
        let known = [IN, OUT, JOINED, DECLINED, LEFT, ENDED, FIRST].contains(&what) || LINES.contains(&what);
        let word = Self {
            root: owner::bytes::<32>(&value["root"])?,
            what: what.to_owned(),
            round: value["round"].as_i64().filter(|n| *n >= 0).ok_or(INVALID)?,
            value: value["value"].as_str().filter(|v| v.len() <= 4096).ok_or(INVALID)?.to_owned(),
            device: owner::bytes::<32>(&value["device"])?,
            came: value["came"].as_f64().unwrap_or(0.0).min(unix_now()),
        };
        known.then_some(word).ok_or(INVALID)
    }
    /// Said here, or just come here from `device`.
    fn new(root: &Key, what: &str, round: i64, value: &str, device: &Key) -> Self {
        Self { root: *root, what: what.into(), round, value: value.into(), device: *device, came: unix_now() }
    }
}

pub(super) fn installed(c: &Connection) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_words'";
    c.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some()
}
fn install(c: &Connection) -> Result<()> {
    if installed(c) {
        return Ok(());
    }
    c.execute_batch(
        "CREATE TABLE group_words(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, root BLOB NOT NULL, what TEXT NOT NULL,
           round INTEGER NOT NULL, device BLOB NOT NULL, value TEXT NOT NULL, came REAL NOT NULL,
           PRIMARY KEY(gid,root,what,round,device)) WITHOUT ROWID;
         -- The round a person's place in `group_audience` is for, where that is not the first.
         CREATE TABLE group_seats(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, root BLOB NOT NULL, round INTEGER NOT NULL,
           PRIMARY KEY(gid,root)) WITHOUT ROWID;
         -- Messages of somebody who was not in then: they do not come in with a later round either.
         CREATE TABLE group_refused(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, post TEXT NOT NULL,
           PRIMARY KEY(gid,post)) WITHOUT ROWID;
         -- What another of the person's devices told while this one had an earlier app.
         UPDATE sync_events SET applied=0 WHERE kind=3 AND substr(subject,1,5)='gd/w/';",
    )?;
    Ok(())
}
fn words(c: &Connection, which: &str, by: &[&dyn rusqlite::ToSql]) -> Result<Vec<Word>> {
    if !installed(c) {
        return Ok(vec![]);
    }
    let mut q = c.prepare(&format!("SELECT root,what,round,value,device,came FROM group_words WHERE {which}"))?;
    let all = q.query_map(by, |r| {
        Ok(Word {
            root: r.get(0)?,
            what: r.get(1)?,
            round: r.get(2)?,
            value: r.get(3)?,
            device: r.get(4)?,
            came: r.get(5)?,
        })
    })?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}

// ---- where a person stands ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Now {
    Invited,
    In,
    Declined,
    Left,
    Out,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Standing {
    pub round: i64,
    pub now: Now,
    /// When they joined this round, as the first of the person's devices heard; 0 where that is not known.
    since: f64,
}
/// None: nothing was said of them, so their answer alone counts.
fn said(c: &Connection, gid: &str, root: &Key) -> Result<Option<Standing>> {
    let all = words(c, "gid=?1 AND root=?2 AND what IN('in','out','joined','declined','left')", params![gid, root])?;
    if all.is_empty() {
        return Ok(None);
    }
    let round = all.iter().filter(|w| w.what != OUT).map(|w| w.round).max().unwrap_or(0);
    let is = |what: &str| all.iter().any(|w| w.what == what && w.round == round);
    let now = if all.iter().any(|w| w.what == OUT && w.round >= round) {
        Now::Out
    } else if is(LEFT) {
        Now::Left
    } else if is(DECLINED) {
        Now::Declined
    } else if is(JOINED) {
        Now::In
    } else {
        Now::Invited
    };
    let since = all.iter().filter(|w| w.what == JOINED && w.round == round).map(|w| w.came).reduce(f64::min);
    Ok(Some(Standing { round, now, since: since.unwrap_or(0.0) }))
}
pub(super) fn standing(c: &Connection, gid: &str, root: &Key) -> Result<Option<Standing>> {
    if let Some(said) = said(c, gid, root)? {
        return Ok(Some(said));
    }
    let sql = "SELECT answer FROM group_members WHERE gid=?1 AND root=?2";
    let answer: Option<i64> = c.query_row(sql, params![gid, root], |r| r.get(0)).optional()?;
    let now = |answer: i64| match answer.signum() {
        1 => Now::In,
        0 => Now::Invited,
        _ => Now::Declined,
    };
    Ok(answer.map(|answer| Standing { round: 0, now: now(answer), since: 0.0 }))
}
/// Something was said of them, so an answer without a round is only one of the words.
pub(super) fn counted(c: &Connection, gid: &str, root: &Key) -> Result<bool> {
    Ok(said(c, gid, root)?.is_some())
}
/// A message or file of that time is for them: not one from before they joined again.
pub(super) fn covers(c: &Connection, gid: &str, root: &Key, at: f64) -> Result<bool> {
    let standing = standing(c, gid, root)?;
    Ok(standing.is_some_and(|s| s.now == Now::In && s.since <= at))
}
pub(super) fn ended(c: &Connection, gid: &str) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM group_words WHERE gid=?1 AND what=?2)";
    Ok(installed(c) && c.query_row(sql, [gid, ENDED], |r| r.get(0))?)
}
/// Why this person has no part in the group any more.
pub(super) fn over(c: &Connection, gid: &str, me: &Key) -> Result<Option<&'static str>> {
    if !installed(c) {
        return Ok(None);
    }
    let mine = said(c, gid, me)?.map(|s| s.now);
    Ok(match mine {
        Some(Now::Left) => Some("left"),
        _ if ended(c, gid)? => Some("ended"),
        Some(Now::Out) => Some("removed"),
        _ => None,
    })
}

// ---- keeping what was said ----

/// Whether it was news.
fn note(c: &Connection, gid: &str, word: &Word) -> Result<bool> {
    install(c)?;
    let person = !LINES.contains(&word.what.as_str()) && ![ENDED, FIRST].contains(&word.what.as_str());
    if person && said(c, gid, &word.root)?.is_none() {
        // The answer from before is one of the words from now on.
        let sql = "INSERT OR IGNORE INTO group_words(gid,root,what,round,device,value,came)
            SELECT gid,root,CASE WHEN answer>0 THEN 'joined' ELSE 'declined' END,0,?3,'',0 FROM group_members
            WHERE gid=?1 AND root=?2 AND answer<>0";
        c.execute(sql, params![gid, word.root, NOBODY])?;
    }
    let sql = "INSERT OR IGNORE INTO group_words(gid,root,what,round,device,value,came) VALUES(?1,?2,?3,?4,?5,?6,?7)";
    let key = params![gid, word.root, word.what, word.round, word.device, word.value, word.came];
    if c.execute(sql, key)? == 0 {
        let which = "gid=?1 AND root=?2 AND what=?3 AND round=?4 AND device=?5";
        let held = words(c, which, params![gid, word.root, word.what, word.round, word.device])?;
        for held in held {
            own::told_by_me(c, &held.name(gid), Some(&held.json()))?;
        }
        return Ok(false);
    }
    own::tell(c, &word.name(gid), Some(&word.json()))?;
    if person {
        settle(c, gid, &word.root)?;
    } else if word.what == ENDED {
        let me = own(c)?;
        if word.root != me {
            settle(c, gid, &me)?;
        }
    }
    Ok(true)
}
/// The person's row, place and waiting events follow from what is known of them.
fn settle(c: &Connection, gid: &str, root: &Key) -> Result<()> {
    let sql = "SELECT answer,conv FROM group_members WHERE gid=?1 AND root=?2";
    let row: Option<(i64, Option<String>)> =
        c.query_row(sql, params![gid, root], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((before, conv)) = row else { return Ok(()) };
    let (me, creator) = (own(c)?, owner::creator(c, gid)?);
    // Nothing is left of what was said: only the first invitation holds.
    let s = said(c, gid, root)?.unwrap_or(Standing { round: 0, now: Now::Invited, since: 0.0 });
    let mut now = match s.now {
        Now::In => 1,
        Now::Invited => 0,
        _ => -1,
    };
    if *root == me && now == 0 && ended(c, gid)? {
        now = -1;
    }
    match conv {
        Some(conv) if creator == me => {
            let seat = "SELECT coalesce((SELECT round FROM group_seats s WHERE s.gid=a.gid AND s.root=a.root),0)
                FROM group_audience a WHERE gid=?1 AND root=?2";
            let seat: Option<i64> = c.query_row(seat, params![gid, root], |r| r.get(0)).optional()?;
            let stays = now == 1 && seat == Some(s.round);
            if !stays {
                drop_waiting(c, gid, root, &conv, (s.now == Now::Invited).then_some(s.round))?;
                // Their place is never given to anybody else: what went up to it was for them.
                let gone = "UPDATE group_audience SET root=x'' WHERE gid=?1 AND root=?2";
                c.execute(gone, params![gid, root])?;
            }
            if now == 1 && !stays {
                owner::append(c, gid, root)?;
                let sql = "INSERT OR REPLACE INTO group_seats(gid,root,round) VALUES(?1,?2,?3)";
                c.execute(sql, params![gid, root, s.round])?;
            }
        }
        None if creator != me && (before != now || ended(c, gid)?) => {
            let sql = "SELECT root,conv FROM group_members WHERE gid=?1 AND root=?2 AND conv IS NOT NULL";
            let theirs: Option<(Key, String)> =
                c.query_row(sql, params![gid, creator], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            if let Some((root, conv)) = theirs {
                drop_waiting(c, gid, &root, &conv, None)?;
            }
            c.execute("UPDATE group_threads SET decision_id=NULL WHERE gid=?1", [gid])?;
        }
        _ => {}
    }
    c.execute("UPDATE group_members SET answer=?3 WHERE gid=?1 AND root=?2", params![gid, root, now])?;
    if before != now {
        own::member(c, gid, root)?;
    }
    if creator == me {
        recount(c, gid)?;
    }
    Ok(())
}
/// What waits here for them of this group goes to them no more, except that they are out of it, and the invitation to
/// the round `invited`.
fn drop_waiting(c: &Connection, gid: &str, root: &Key, conv: &str, invited: Option<i64>) -> Result<()> {
    let me = own(c)?;
    let sql = "SELECT entry_id,item_id,payload FROM outbox WHERE conversation_id=?1 AND kind=?2 AND state<>?3";
    let mut q = c.prepare(sql)?;
    let waits = q.query_map(params![conv, OutboxKind::Group as i64, OutboxState::Delivered as i64], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    type Row = (String, Option<String>, Option<Vec<u8>>);
    let fewer = "UPDATE group_posts SET targets=targets-1 WHERE wire=?1 AND targets>0";
    for (entry, item, payload) in waits.collect::<rusqlite::Result<Vec<Row>>>()? {
        let event: Value = payload.and_then(|p| serde_json::from_slice(&p).ok()).unwrap_or(Value::Null);
        let op = event[1].as_str().unwrap_or("");
        let this = event[0] == 2 && if op == "invite" { owner::group_id(&me, &event) == gid } else { event[2] == gid };
        let asks = invited.is_some_and(|round| op == "invite" || op == "add" && event[3] == round);
        if !this || asks || matches!(op, "out" | "ended" | "leave" | "text") {
            continue;
        }
        c.execute("DELETE FROM outbox WHERE entry_id=?1", [&entry])?;
        // The author's own then reads as not sent; the creator's went to one fewer.
        if op == "post" && owner::creator(c, gid)? == me {
            c.execute(fewer, [&item])?;
        }
    }
    let pos = "SELECT pos FROM group_audience WHERE gid=?1 AND root=?2";
    if let Some(pos) = c.query_row(pos, params![gid, root], |r| r.get::<_, i64>(0)).optional()? {
        let mut q = c.prepare(
            "SELECT wire FROM group_dispatch WHERE gid=?1 AND position<?2 AND through>=?2 AND (skip IS NULL OR skip<>?3)",
        )?;
        for wire in q.query_map(params![gid, pos, root], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
            c.execute(fewer, [&Some(wire)])?;
        }
    }
    files::drop_waiting(c, gid, conv)?;
    Ok(())
}

/// Everybody who is in or invited, and as ever those who declined; not who left or was removed.
fn recount(c: &Connection, gid: &str) -> Result<i64> {
    let mut q = c.prepare("SELECT root FROM group_members WHERE gid=?1")?;
    let mut count = 0;
    for root in q.query_map([gid], |r| r.get::<_, Key>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        let gone = said(c, gid, &root)?.is_some_and(|s| matches!(s.now, Now::Left | Now::Out));
        count += i64::from(!gone);
    }
    c.execute("UPDATE group_distribution SET invited=?2 WHERE gid=?1", params![gid, count])?;
    Ok(count)
}

// ---- the person's other devices ----

/// False: it needs something that is not here yet.
pub(super) fn from_sibling(c: &Connection, gid: &str, value: &Value) -> Result<bool> {
    let Ok(word) = Word::read(value) else { return Ok(true) };
    if !owner::managed(c, gid)? || own::gone_since(c, &word.device)?.is_some_and(|gone| word.came >= gone) {
        return Ok(true);
    }
    let person = [IN, OUT, JOINED, DECLINED, LEFT].contains(&word.what.as_str());
    let here = "SELECT EXISTS(SELECT 1 FROM group_members WHERE gid=?1 AND root=?2)";
    if person && !c.query_row(here, params![gid, word.root], |r| r.get::<_, bool>(0))? {
        let Some(conv) = own::conversation(c, &word.root)? else { return Ok(false) };
        let add = "INSERT OR IGNORE INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,0)";
        c.execute(add, params![gid, word.root, conv])?;
    }
    if LINES.contains(&word.what.as_str()) {
        count_said(c, gid, &word.value)?;
    }
    note(c, gid, &word)?;
    Ok(true)
}
/// See `own::fits`.
pub(super) fn is_named(gid: &str, value: &Value, name: &str) -> bool {
    Word::read(value).is_ok_and(|word| word.name(gid) == name)
}
/// One of the person's devices was removed, and nobody else told this.
pub(super) fn forget(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    let Some(word) = Word::read(value).ok().filter(|_| installed(c)) else { return Ok(()) };
    let sql = "DELETE FROM group_words WHERE gid=?1 AND root=?2 AND what=?3 AND round=?4 AND device=?5";
    if c.execute(sql, params![gid, word.root, word.what, word.round, word.device])? > 0 {
        again(c, gid, &word.root)?;
    }
    Ok(())
}
fn again(c: &Connection, gid: &str, root: &Key) -> Result<()> {
    settle(c, gid, root)?;
    let me = own(c)?;
    if *root != me {
        settle(c, gid, &me)?;
    }
    Ok(())
}
/// A friend's list says whom they removed: what one of those said after that counts for nothing.
pub(super) fn drop_gone(c: &Connection, root: &Key) -> Result<()> {
    if !installed(c) {
        return Ok(());
    }
    let late = "EXISTS(SELECT 1 FROM chain_devices d WHERE d.device_pk=device AND d.root_pk=?1 AND d.state<>1
        AND came>=coalesce(d.revoked_at,0))";
    let mut q = c.prepare(&format!("SELECT DISTINCT gid,root FROM group_words WHERE {late}"))?;
    let all = q.query_map([root], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, Key)>>>()?;
    c.execute(&format!("DELETE FROM group_words WHERE {late}"), [root])?;
    all.iter().try_for_each(|(gid, root)| again(c, gid, root))
}

// ---- events ----

fn me(c: &Connection) -> Result<Key> {
    Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)
}
fn takes(c: &Connection, root: &Key) -> Result<bool> {
    Ok(files::level(c, root)? >= TAKES)
}
pub(super) fn queue(c: &Connection, conv: &str, item: &str, event: &Value) -> Result<()> {
    c.execute(
        "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id,payload)
         VALUES(?1,?2,?3,0,?4,?4,?4,?5,?6)",
        params![new_identifier(), conv, OutboxKind::Group as i64, unix_now(), item, event.to_string().into_bytes()],
    )?;
    Ok(())
}
/// The number an answer without a round is about: the newest invitation that went as in an earlier app.
fn round_of(c: &Connection, gid: &str, root: &Key, round: i64) -> Result<i64> {
    let known = words(c, "gid=?1 AND root=?2 AND what='in'", params![gid, root])?;
    if round == 0 {
        return Ok(known.iter().filter(|w| w.value == PLAIN).map(|w| w.round).max().unwrap_or(0));
    }
    // Another of the creator's devices invited them.
    known.iter().any(|w| w.round == round).then_some(round).ok_or(StoreError::Invalid(LATER))
}
/// `[2,"join"|"decline"|"leave",group,round]`, to the creator.
pub(super) fn answered(c: &Connection, gid: &str, from: &Key, device: &Key, op: &str, round: &Value) -> Result<Vec<String>> {
    let round = round_of(c, gid, from, round.as_i64().unwrap_or(0))?;
    let what = match op {
        "join" => JOINED,
        "decline" => DECLINED,
        _ => LEFT,
    };
    let before = standing(c, gid, from)?.map(|s| s.now);
    note(c, gid, &Word::new(from, what, round, "", device))?;
    let now = standing(c, gid, from)?.map(|s| s.now);
    if before == now {
        return Ok(vec![]);
    }
    let mut all = match (before, now) {
        (_, Some(Now::In)) => {
            let mut targets = own::tell_members(c, gid, Some(from), false)?;
            targets.extend(changes::tell(c, gid, true)?);
            targets.extend(about::tell(c, gid, Some(from))?);
            if round > 0 {
                targets.extend(tell(c, gid, LINES[0], from, round)?);
            }
            targets
        }
        (Some(Now::In), Some(Now::Left)) => tell(c, gid, LINES[1], from, round)?,
        _ => vec![],
    };
    all.extend(mentions::tell(c, gid)?);
    Ok(all)
}
/// The person's own answer to the newest invitation: its number, which an earlier one has not.
pub(super) fn answer(c: &Connection, gid: &str, mine: &Key, accept: bool) -> Result<i64> {
    let Some(s) = said(c, gid, mine)?.filter(|s| s.round > 0) else { return Ok(0) };
    note(c, gid, &Word::new(mine, if accept { JOINED } else { DECLINED }, s.round, "", &me(c)?))?;
    Ok(s.round)
}
/// As they call themselves, not as the person does.
pub(super) fn alias(c: &Connection, gid: &str, who: &Key) -> Result<String> {
    let alias = "SELECT p.alias FROM group_posts p JOIN group_history h USING(gid,sender,mid)
        WHERE p.gid=?1 AND p.sender=?2 ORDER BY h.seq DESC LIMIT 1";
    let alias: Option<String> = c.query_row(alias, params![gid, who], |r| r.get(0)).optional()?;
    Ok(match alias {
        Some(alias) => alias,
        None => c
            .query_row("SELECT name FROM friends WHERE identity_pk=?1", [who], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten()
            .filter(|name| valid_title(name))
            .unwrap_or_else(|| "Somebody".into()),
    })
}
/// Whether the creator's lines say that they left or were removed, and did not join again since.
pub(super) fn gone(c: &Connection, gid: &str, who: &Key) -> Result<bool> {
    let lines = words(c, "gid=?1 AND root=?2 AND what LIKE 'line.%'", params![gid, who])?;
    let last = lines.iter().max_by_key(|w| (w.round, w.what != LINES[0]));
    Ok(last.is_some_and(|w| w.what != LINES[0]))
}
/// `[2,"members",group,outs,count,line,who,alias,round,time]` from the creator to everybody in who knows it: how many there
/// are now, and who joined, left or was removed. `who` is a name for them in this group alone, `outs` how many
/// this device of the creator's removed: whoever writes next says so to the creator's others ([`after`]).
fn tell(c: &Connection, gid: &str, line: &str, who: &Key, round: i64) -> Result<Vec<String>> {
    let count = recount(c, gid)?;
    let outs = outs(c, gid, &me(c)?)?;
    let alias = alias(c, gid, who)?;
    let at = (unix_now() * 1000.0) as i64;
    let event = json!([2, "members", gid, outs, count, line, hex::encode(hidden(gid, who)), alias, round, at]);
    let mut q = c.prepare("SELECT root,conv FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL AND root<>?2")?;
    let joined = q.query_map(params![gid, who], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut targets = vec![];
    for (root, conv) in joined.collect::<rusqlite::Result<Vec<(Key, String)>>>()? {
        if takes(c, &root)? {
            queue(c, &conv, &new_identifier(), &event)?;
            targets.push(conv);
        }
    }
    Ok(targets)
}
pub(super) fn hidden(gid: &str, who: &Key) -> Key {
    Sha256::digest([b"SZFriends group member v1\0".as_slice(), gid.as_bytes(), who].concat()).into()
}
fn outs(c: &Connection, gid: &str, device: &Key) -> Result<i64> {
    let sql = "SELECT count(*) FROM group_words WHERE gid=?1 AND what='out' AND device=?2";
    Ok(if installed(c) { c.query_row(sql, params![gid, device], |r| r.get(0))? } else { 0 })
}
fn count_said(c: &Connection, gid: &str, value: &str) -> Result<()> {
    let said: Value = serde_json::from_str(value).unwrap_or(Value::Null);
    let (Some(count), Some(at)) = (said[1].as_i64().filter(|n| *n > 0), said[2].as_i64()) else { return Ok(()) };
    let key = format!("groups.count.{gid}");
    let sql = "INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT DO UPDATE SET value=excluded.value
        WHERE CAST(excluded.value AS INTEGER)>CAST(value AS INTEGER)";
    if c.execute(sql, params![key, at.to_string()])? > 0 {
        c.execute("UPDATE group_distribution SET invited=?2 WHERE gid=?1", params![gid, count.min(i32::MAX as i64)])?;
    }
    Ok(())
}
/// From the creator, on their device `device`: `out`, `ended` or `members`.
pub(super) fn heard(c: &Connection, gid: &str, creator: &Key, device: &Key, event: &[Value]) -> Result<()> {
    let number = |at: usize| event[at].as_i64().filter(|n| *n >= 0).ok_or(INVALID);
    match (event[1].as_str(), event.len()) {
        (Some("out"), 4) => {
            // A round this device has not heard of: another may have. Never a number to be out for good by.
            let mine = standing(c, gid, &own(c)?)?.map_or(0, |s| s.round);
            let round = number(3)?;
            if round > mine && round > (unix_now() * 1000.0) as i64 + DAY {
                return Err(StoreError::Invalid(LATER));
            }
            note(c, gid, &Word::new(&own(c)?, OUT, round, "", device)).map(drop)
        }
        (Some("ended"), 3) => note(c, gid, &Word::new(creator, ENDED, 0, "", device)).map(drop),
        (Some("members"), 10) => {
            let line = event[5].as_str().filter(|l| LINES.contains(l)).ok_or(INVALID)?;
            let who = owner::bytes::<32>(&event[6])?;
            let alias = event[7].as_str().filter(|a| valid_title(a)).ok_or(INVALID)?;
            let value = json!([alias, number(4)?, own::soon(number(9)?), number(3)?]).to_string();
            count_said(c, gid, &value)?;
            note(c, gid, &Word::new(&who, line, number(8)?, &value, device)).map(drop)
        }
        _ => Err(INVALID),
    }
}
/// `[2,"add",group,round,title,count,first]` from the creator: asked in, for the first time or again.
pub(super) fn added(c: &Connection, conv: &str, creator: &Key, device: &Key, me: &Key, event: &[Value]) -> Result<()> {
    let [_, _, gid, round, title, count, first] = event else { return Err(INVALID) };
    let gid = gid.as_str().ok_or(INVALID)?;
    let title = title.as_str().filter(|t| valid_title(t)).ok_or(INVALID)?;
    let count = count.as_i64().filter(|n| (2..=i32::MAX as i64).contains(n)).ok_or(INVALID)?;
    let round = round.as_i64().filter(|n| *n > 0).ok_or(INVALID)?;
    if round > (unix_now() * 1000.0) as i64 + DAY {
        return Err(StoreError::Invalid(LATER));
    }
    // The first invitation gives the group its number: with it nobody else can say they made this one.
    let theirs = first.is_array() && owner::group_id(creator, first) == gid;
    if !first.is_null() && !theirs {
        return Err(INVALID);
    }
    let held: Option<Key> =
        c.query_row("SELECT owner FROM group_threads WHERE gid=?1", [gid], |r| r.get(0)).optional()?;
    match held {
        Some(held) if held == *creator => {}
        Some(_) if !theirs => return Err(INVALID),
        _ => {
            c.execute("DELETE FROM group_threads WHERE gid=?1", [gid])?;
            owner::invited(c, conv, creator, me, gid, title, count)?;
        }
    }
    if !owner::managed(c, gid)? {
        return Err(INVALID);
    }
    if note(c, gid, &Word::new(me, IN, round, "", device))? {
        c.execute("UPDATE group_threads SET updated=max(updated,?2) WHERE gid=?1", params![gid, unix_now()])?;
        c.execute("UPDATE group_distribution SET invited=?2 WHERE gid=?1", params![gid, count])?;
    }
    Ok(())
}
/// Something for the people in a group from somebody who is not one of them. They are told so again if nothing waits that says it.
pub(super) fn refused(c: &Connection, from: &Key, event: &Value) -> Result<()> {
    let event = inner(event);
    let Some(gid) = event[2].as_str() else { return Ok(()) };
    if !installed(c) || !owner::managed(c, gid)? || owner::creator(c, gid)? != own(c)? {
        return Ok(());
    }
    let sql = "SELECT conv FROM group_members WHERE gid=?1 AND root=?2 AND conv IS NOT NULL";
    let conv: Option<String> = c.query_row(sql, params![gid, from], |r| r.get(0)).optional()?;
    let (Some(conv), Some(s)) = (conv, said(c, gid, from)?) else { return Ok(()) };
    let over = ended(c, gid)?;
    if s.now != Now::Out && !over {
        return Ok(());
    }
    let mid = match event[1].as_str() {
        Some("text") => event[3].as_str(),
        Some("file") => event[3][3].as_str(),
        _ => None,
    };
    let sql = "INSERT OR IGNORE INTO group_refused SELECT ?1,?2 WHERE (SELECT count(*) FROM group_refused WHERE gid=?1)<?3";
    if let Some(mid) = mid.filter(|mid| valid_id(mid)) {
        c.execute(sql, params![gid, own::post_key(from, mid), REFUSED])?;
    }
    let event = if s.now == Now::Out { json!([2, "out", gid, s.round]) } else { json!([2, "ended", gid]) };
    let waits = "SELECT EXISTS(SELECT 1 FROM outbox WHERE conversation_id=?1 AND kind=?2 AND payload=?3 AND state IN(0,1,2))";
    let payload = event.to_string().into_bytes();
    if takes(c, from)? && !c.query_row(waits, params![conv, OutboxKind::Group as i64, payload], |r| r.get::<_, bool>(0))? {
        queue(c, &conv, &new_identifier(), &event)?;
    }
    Ok(())
}
/// It was refused once, for they were not in.
pub(super) fn was_refused(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM group_refused WHERE gid=?1 AND post=?2)";
    Ok(installed(c) && c.query_row(sql, params![gid, own::post_key(sender, mid)], |r| r.get(0))?)
}

/// What a member writes goes to the creator with what this device heard of removals, `[2,"after",group,[[device,outs],…],event]`:
/// a device of the creator's that has not heard of one yet passes nothing on until it has.
pub(super) fn after(c: &Connection, entry: &OutboxEntry, event: Vec<u8>) -> Result<Vec<u8>> {
    if !installed(c) {
        return Ok(event);
    }
    let what: Value = serde_json::from_slice(&event).map_err(|_| INVALID)?;
    let Some(gid) = what[2].as_str().filter(|_| matches!(what[1].as_str(), Some("text" | "file" | "change"))) else {
        return Ok(event);
    };
    let creator = owner::creator(c, gid)?;
    if creator == own(c)? || !takes(c, &creator)? || friend(c, &entry.conversation_id)? != creator {
        return Ok(event);
    }
    let mut known = std::collections::BTreeMap::new();
    for word in words(c, "gid=?1 AND what LIKE 'line.%'", params![gid])? {
        let outs = serde_json::from_str::<Value>(&word.value).ok().and_then(|v| v[3].as_i64()).unwrap_or(0);
        let most: &mut i64 = known.entry(word.device).or_default();
        *most = outs.max(*most);
    }
    let known: Vec<Value> =
        known.iter().filter(|(_, outs)| **outs > 0).take(16).map(|(by, outs)| json!([hex::encode(by), outs])).collect();
    if known.is_empty() {
        return Ok(event);
    }
    let all = json!([2, "after", gid, known, what]).to_string().into_bytes();
    Ok(if all.len() <= 25_600 { all } else { event })
}
/// The event itself, whatever goes around it.
pub(super) fn inner(event: &Value) -> &Value {
    if event[0] == 2 && event[1] == "after" {
        &event[4]
    } else {
        event
    }
}
/// The creator's device has heard of all removals that the writer has.
pub(super) fn up_to_date(c: &Connection, gid: &str, known: &Value) -> Result<()> {
    for one in known.as_array().filter(|k| k.len() <= 16).ok_or(INVALID)? {
        let (device, count) = (owner::bytes::<32>(&one[0])?, one[1].as_i64().ok_or(INVALID)?);
        let theirs = own::person(c, &device)? == own(c)? && own::gone_since(c, &device)?.is_none();
        if theirs && outs(c, gid, &device)? < count {
            return Err(StoreError::Invalid(LATER));
        }
    }
    Ok(())
}
/// Whether an event about being in the group may go to `key` now.
pub(super) fn authorize(c: &Connection, gid: &str, key: &Key, creator: &Key, event: &Value) -> Result<()> {
    let mine = own(c)?;
    let s = standing(c, gid, key)?.ok_or(INVALID)?;
    let good = match event[1].as_str() {
        Some("add") => mine == *creator && s.now == Now::Invited && event[3] == s.round,
        Some("out" | "ended" | "text") => mine == *creator,
        Some("members" | "people") => mine == *creator && s.now == Now::In,
        Some("leave") => key == creator,
        _ => false,
    };
    if !good {
        return Err(INVALID);
    }
    require_devices(event[1] == "text" || takes(c, key)?)
}

// ---- what the person does ----

/// Everybody who can be asked in needs this: the invitation that made the group.
fn first(c: &Connection, gid: &str) -> Result<Option<Value>> {
    let held = words(c, "gid=?1 AND what='first' LIMIT 1", params![gid])?.pop();
    if let Some(held) = held {
        return Ok(serde_json::from_str(&held.value).ok());
    }
    let mine = own(c)?;
    let sql = "SELECT payload FROM outbox WHERE kind=?1 AND substr(CAST(payload AS TEXT),1,12)='[2,\"invite\",'";
    let mut q = c.prepare(sql)?;
    let mut rows = q.query([OutboxKind::Group as i64])?;
    while let Some(row) = rows.next()? {
        let event: Value = serde_json::from_slice(&row.get::<_, Vec<u8>>(0)?).unwrap_or(Value::Null);
        if owner::group_id(&mine, &event) == gid {
            return Ok(Some(event));
        }
    }
    Ok(None)
}
pub(super) fn made(c: &Connection, gid: &str, invite: &Value) -> Result<()> {
    note(c, gid, &Word::new(&NOBODY, FIRST, 0, &invite.to_string(), &me(c)?)).map(drop)
}
/// The person created it, it goes on, and all their devices know this.
fn may(c: &Connection, gid: &str) -> Result<bool> {
    Ok(owner::managed(c, gid)? && owner::creator(c, gid)? == own(c)? && !ended(c, gid)? && !own::removed(c)?)
}
#[derive(PartialEq, Clone, Copy)]
enum Can {
    Yes,
    /// In, or invited.
    Here,
    Update,
}
fn can_add(c: &Connection, gid: &str, root: &Key, first: bool, one_each: bool) -> Result<Can> {
    let known = "SELECT EXISTS(SELECT 1 FROM group_members WHERE gid=?1 AND root=?2)";
    let known = c.query_row(known, params![gid, root], |r| r.get::<_, bool>(0))?;
    if known && standing(c, gid, root)?.is_some_and(|s| matches!(s.now, Now::In | Now::Invited)) {
        return Ok(Can::Here);
    }
    let devices = own::able(c, root)? || one_each && own::single(c, root)?;
    // An earlier app takes only the first invitation, once.
    Ok(if devices && (takes(c, root)? || !known && first) { Can::Yes } else { Can::Update })
}
/// Everybody in the group has one device.
fn one_each(c: &Connection, gid: &str) -> Result<bool> {
    let mut q = c.prepare("SELECT root FROM group_members WHERE gid=?1 AND answer>=0")?;
    for root in q.query_map([gid], |r| r.get::<_, Key>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        if !own::single(c, &root)? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn invite(c: &Connection, gid: &str, root: &Key, conv: &str) -> Result<()> {
    let add = "INSERT INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,0)
        ON CONFLICT(gid,root) DO UPDATE SET conv=excluded.conv";
    let new = c.query_row("SELECT NOT EXISTS(SELECT 1 FROM group_members WHERE gid=?1 AND root=?2)", params![gid, root], |r| r.get(0))?;
    c.execute(add, params![gid, root, conv])?;
    let last = if new { 0 } else { standing(c, gid, root)?.map_or(0, |s| s.round) };
    let out = "SELECT coalesce(max(round),0) FROM group_words WHERE gid=?1 AND root=?2";
    install(c)?;
    let last = last.max(c.query_row(out, params![gid, root], |r| r.get(0))?);
    let round = ((unix_now() * 1000.0) as i64).max(last + 1);
    let first = first(c, gid)?;
    let old = !takes(c, root)?;
    note(c, gid, &Word::new(root, IN, round, if old { PLAIN } else { "" }, &me(c)?))?;
    if old {
        let first = first.ok_or(StoreError::Invalid(NEEDS_UPDATE))?;
        let id = first[2].as_str().ok_or(INVALID)?.to_owned();
        return queue(c, conv, &id, &first);
    }
    let sql = "SELECT title,invited FROM group_threads JOIN group_distribution USING(gid) WHERE gid=?1";
    let (title, count): (String, i64) = c.query_row(sql, [gid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    queue(c, conv, &new_identifier(), &json!([2, "add", gid, round, title, count, first]))
}
/// An ordinary message to somebody with an earlier app, who would go on writing to nobody.
fn farewell(c: &Connection, identity: &Identity, gid: &str, conv: &str, text: &str) -> Result<()> {
    let id = new_identifier();
    queue(c, conv, &id, &owner::written(c, identity, gid, &id, text)?)
}

impl Store {
    /// Once per start.
    pub(super) fn start_group_members(&mut self) -> Result<()> {
        self.write(|c| {
            if !super::installed(c)? || !owner::available(c)? {
                return Ok(());
            }
            install(c)?;
            mentions::install(c)?;
            changes::install(c)?;
            let mut q = c.prepare("SELECT gid FROM group_threads JOIN group_distribution USING(gid) WHERE owner=?1")?;
            let mine = q.query_map([own(c)?], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for gid in mine {
                if words(c, "gid=?1 AND what='first' LIMIT 1", params![gid])?.is_empty() {
                    if let Some(event) = first(c, &gid)? {
                        made(c, &gid, &event)?;
                    }
                }
            }
            Ok(())
        })
    }
    /// The creator asks people in and takes others out: all of it, or nothing. Who already is where they should be is
    /// passed over.
    pub fn change_group_members(
        &mut self,
        identity: &Identity,
        gid: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<Vec<String>> {
        if !super::installed(&self.conn)? {
            return Err(StoreError::NotFound);
        }
        self.write(|c| {
            if !may(c, gid)? {
                return Err(INVALID);
            }
            require_devices(takes(c, &own(c)?)?)?;
            let mut targets = vec![];
            for conv in remove {
                let sql = "SELECT root FROM group_members WHERE gid=?1 AND conv=?2";
                let root: Key = c.query_row(sql, [gid, conv], |r| r.get(0)).optional()?.ok_or(StoreError::NotFound)?;
                let Some(s) = standing(c, gid, &root)?.filter(|s| matches!(s.now, Now::In | Now::Invited)) else {
                    continue;
                };
                note(c, gid, &Word::new(&root, OUT, s.round, "", &me(c)?))?;
                if takes(c, &root)? {
                    queue(c, conv, &new_identifier(), &json!([2, "out", gid, s.round]))?;
                } else if s.now == Now::In {
                    let text = "I removed you from this group. New messages no longer reach you here, and nobody gets what you write here.";
                    farewell(c, identity, gid, conv, text)?;
                }
                targets.push(conv.clone());
                if s.now == Now::In {
                    targets.extend(tell(c, gid, LINES[2], &root, s.round)?);
                }
            }
            targets.extend(mentions::tell(c, gid)?);
            let (first, one_each) = (first(c, gid)?.is_some(), one_each(c, gid)?);
            for conv in add {
                let root = friend(c, conv)?;
                match can_add(c, gid, &root, first, one_each)? {
                    Can::Yes => invite(c, gid, &root, conv)?,
                    Can::Here => continue,
                    Can::Update => return Err(StoreError::Invalid(NEEDS_UPDATE)),
                }
                targets.push(conv.clone());
            }
            Ok(targets)
        })
    }
    /// The person has no part in the group any more; the creator ends it for everybody.
    pub fn leave_group(&mut self, identity: &Identity, gid: &str) -> Result<Vec<String>> {
        if !super::installed(&self.conn)? {
            return Err(StoreError::NotFound);
        }
        self.write(|c| {
            if !owner::managed(c, gid)? {
                return Err(INVALID);
            }
            let (mine, creator) = (own(c)?, owner::creator(c, gid)?);
            if over(c, gid, &mine)?.is_some() {
                return Ok(vec![]);
            }
            let sql = "SELECT root,conv,answer FROM group_members WHERE gid=?1 AND answer>=0 AND conv IS NOT NULL";
            let mut q = c.prepare(sql)?;
            let people = q.query_map([gid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let people = people.collect::<rusqlite::Result<Vec<(Key, String, i64)>>>()?;
            if creator != mine {
                let s = standing(c, gid, &mine)?.filter(|s| s.now == Now::In).ok_or(StoreError::Stale)?;
                note(c, gid, &Word::new(&mine, LEFT, s.round, "", &me(c)?))?;
                let conv = people.into_iter().find(|(root, ..)| *root == creator).ok_or(INVALID)?.1;
                queue(c, &conv, &new_identifier(), &json!([2, "leave", gid, s.round]))?;
                return Ok(vec![conv]);
            }
            let mut targets = vec![];
            for (root, conv, answer) in people {
                if takes(c, &root)? {
                    queue(c, &conv, &new_identifier(), &json!([2, "ended", gid]))?;
                } else if answer > 0 {
                    farewell(c, identity, gid, &conv, "I ended this group. Nobody gets what you write here any more.")?;
                }
                targets.push(conv);
            }
            // Last: from now on nothing else is said in it.
            note(c, gid, &Word::new(&mine, ENDED, 0, "", &me(c)?))?;
            Ok(targets)
        })
    }
    /// Friends who cannot be added, and of those who has to update first, with their names.
    pub fn group_cannot_add(&self, gid: &str) -> Result<(Vec<String>, Vec<(String, String)>)> {
        let c = &self.conn;
        let (first, one_each) = (first(c, gid)?.is_some(), one_each(c, gid)?);
        let sql = format!(
            "SELECT f.identity_pk,f.conversation_id,{} FROM friends f WHERE f.relation=?1 AND f.key_change_pending=0
             AND f.identity_pk IS NOT NULL AND f.static_pk IS NOT NULL AND f.conversation_id<>?2 ORDER BY 3",
            friend_name()
        );
        let mut q = c.prepare(&sql)?;
        let people = q.query_map(params![Relation::Friend as i64, crate::store::sync_log::YOU], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?))
        })?;
        let (mut out, mut names) = (vec![], vec![]);
        for (root, conv, name) in people.collect::<rusqlite::Result<Vec<(Key, String, Option<String>)>>>()? {
            let can = can_add(c, gid, &root, first, one_each)?;
            if can == Can::Update {
                names.push((conv.clone(), name.unwrap_or_else(|| "Friend".into())));
            }
            if can != Can::Yes {
                out.push(conv);
            }
        }
        Ok((out, names))
    }
    /// What this person can do about who is in the group.
    pub fn group_members_can(&self, gid: &str) -> Members {
        let c = &self.conn;
        let can = || -> Result<Members> {
            if !super::installed(c)? {
                return Ok(Members::Nothing);
            }
            if !owner::managed(c, gid)? {
                return Ok(Members::Fixed);
            }
            let mine = own(c)?;
            if over(c, gid, &mine)?.is_some() {
                return Ok(Members::Nothing);
            }
            if owner::creator(c, gid)? != mine {
                let joined = standing(c, gid, &mine)?.is_some_and(|s| s.now == Now::In);
                return Ok(if joined { Members::Leave } else { Members::Nothing });
            }
            Ok(if takes(c, &mine)? { Members::Change } else { Members::Update })
        };
        can().unwrap_or(Members::Nothing)
    }
    /// Something the person or somebody else wrote in a group they made, on one of several devices of theirs.
    pub fn group_entry_of_creator(&self, entry: &OutboxEntry) -> bool {
        let c = &self.conn;
        let made = || -> Result<bool> {
            let event: Value = serde_json::from_slice(entry.payload.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let gid = event[2].as_str().ok_or(INVALID)?;
            Ok(event[0] == 2
                && matches!(event[1].as_str(), Some("post" | "change"))
                && own::several(c)?
                && owner::creator(c, gid)? == own(c)?)
        };
        made().unwrap_or(false)
    }
}
pub enum Members {
    Nothing,
    /// Everybody is everybody's friend, and agreed to just these people.
    Fixed,
    Leave,
    /// The creator, who has another device with an earlier app.
    Update,
    Change,
}

// ---- how it is shown ----

/// What the group's view says instead of taking new messages.
pub(super) fn notice(c: &Connection, gid: &str, me: &Key, why: &str, creator: &str) -> Result<String> {
    let joined = "SELECT EXISTS(SELECT 1 FROM group_words WHERE gid=?1 AND root=?2 AND what='joined')";
    Ok(match why {
        "left" => "You left this group.".into(),
        "ended" if owner::creator(c, gid)? == *me => "You ended this group.".into(),
        "ended" => format!("{creator} ended this group."),
        _ if c.query_row(joined, params![gid, me], |r| r.get(0))? => "You were removed from this group.".into(),
        _ => "This invitation was taken back.".into(),
    })
}
/// Who came and went, as lines among the messages: when, and what it says.
pub(super) fn lines(c: &Connection, gid: &str) -> Result<Vec<(f64, Value)>> {
    if !installed(c) {
        return Ok(vec![]);
    }
    let mine = own(c)?;
    let creator = owner::creator(c, gid)? == mine;
    let which = match creator {
        true => "gid=?1 AND what IN('joined','left','out') AND came>0 ORDER BY came",
        false => "gid=?1 AND what LIKE 'line.%' ORDER BY came",
    };
    let cleared = own::lines_cleared(c, gid)?;
    let all = words(c, which, params![gid])?;
    let mut done = std::collections::BTreeSet::new();
    let mut out = vec![];
    for word in &all {
        if word.root == mine || word.came <= cleared || !done.insert((word.root, word.what.as_str(), word.round)) {
            continue;
        }
        let name = if creator {
            owner::author_name(c, gid, &mine, &word.root)?
        } else {
            let said: Value = serde_json::from_str(&word.value).unwrap_or(Value::Null);
            named(c, gid, &mine, &word.root)?.unwrap_or_else(|| said[0].as_str().unwrap_or("Somebody").to_owned())
        };
        let joined = || {
            let sql = "SELECT EXISTS(SELECT 1 FROM group_words WHERE gid=?1 AND root=?2 AND what='joined' AND round=?3)";
            c.query_row(sql, params![gid, word.root, word.round], |r| r.get::<_, bool>(0))
        };
        let text = match word.what.as_str() {
            JOINED if word.round == 0 => continue,
            OUT if !joined()? => continue,
            OUT => format!("You removed {name}"),
            "line.removed" => format!("{name} was removed"),
            LEFT | "line.left" => format!("{name} left"),
            _ => format!("{name} joined"),
        };
        let id = hex::encode(&Sha256::digest(word.name(gid))[..16]);
        let line = json!({"message_id": id, "history_id": format!("e{id}"), "kind": "event", "event": true, "label": text, "text": text,
            "sender": "", "outgoing": false, "sent_at": word.came, "state": "received"});
        out.push((word.came, line));
    }
    Ok(out)
}
/// The message that one of those stands after, for whoever names the line where a message is meant.
pub(super) fn before_line(c: &Connection, gid: &str, handle: &str) -> Result<Option<i64>> {
    let Some((at, _)) = lines(c, gid)?.into_iter().find(|(_, line)| line["history_id"] == handle) else {
        return Err(INVALID);
    };
    let sql = "SELECT seq FROM group_history WHERE gid=?1 AND body!='' AND pos<=?2 ORDER BY pos DESC,seq DESC LIMIT 1";
    Ok(c.query_row(sql, params![gid, at], |r| r.get(0)).optional()?)
}
/// When the newest of those came.
pub(super) fn newest_line(c: &Connection, gid: &str) -> Result<f64> {
    let sql = "SELECT coalesce(max(came),0.0) FROM group_words WHERE gid=?1 AND (what IN('joined','left','out') OR what LIKE 'line.%')";
    Ok(if installed(c) { c.query_row(sql, [gid], |r| r.get(0))? } else { 0.0 })
}
/// A guest this person knows, as a friend or by what they wrote.
fn named(c: &Connection, gid: &str, mine: &Key, who: &Key) -> Result<Option<String>> {
    let sql = "SELECT DISTINCT sender FROM group_posts WHERE gid=?1 UNION SELECT identity_pk FROM friends WHERE identity_pk IS NOT NULL";
    let mut q = c.prepare(sql)?;
    for key in q.query_map([gid], |r| r.get::<_, Key>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        if hidden(gid, &key) == *who {
            let friend = format!("SELECT {} FROM friends f WHERE f.identity_pk=?1 AND f.relation=2", friend_name());
            let name: Option<Option<String>> = c.query_row(&friend, [key], |r| r.get(0)).optional()?;
            return Ok(Some(match name.flatten() {
                Some(name) => name,
                None => owner::author_name(c, gid, mine, &key)?,
            }));
        }
    }
    Ok(None)
}
/// What a row of the list of people says besides.
pub(super) fn describe(c: &Connection, gid: &str, key: &Key, row: &mut Value) -> Result<()> {
    let mine = own(c)?;
    let Some(s) = standing(c, gid, key)? else { return Ok(()) };
    if matches!(s.now, Now::Left | Now::Out) {
        row["left"] = json!(true);
        row["declined"] = json!(false);
        return Ok(());
    }
    if *key != mine && s.now != Now::Declined && may(c, gid)? && takes(c, &mine)? {
        let name = row["name"].as_str().unwrap_or("").to_owned();
        let body = match s.now {
            Now::In => format!("{name} gets nothing that is written in this group from now on, and can no longer write here."),
            _ => format!("{name} has not joined yet. The invitation stops working."),
        };
        row["can_remove"] = json!(true);
        row["remove_confirm"] = json!({"title": format!("Remove {name}?"), "body": body, "confirm_label": "Remove",
            "cancel_label": "Cancel", "destructive": true});
    }
    Ok(())
}
