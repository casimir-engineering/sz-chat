//! Groups on every device of a person. Membership is the person's: their first device's key names them, and any device
//! their chain authorizes speaks for them. A person's own devices tell each other about their groups over the sync they
//! have anyway (`gd/` settings): the group, who is in it, what was written, changed and read.
//!
//! Between people nothing secret is shared. A post is signed by the device it was written on, and carries the word of
//! the person's first device, directly or through one of their others, that this device is theirs. So a device that was
//! removed holds nothing that would have to be renewed: nobody sends to it, and the creator passes nothing on for it.
//!
//! An earlier app knows people with one device only. Whatever it could not read is never sent to it, and a group goes
//! this way only while everybody who joined said that all their devices take it ([`full`]).
use super::*;
use crate::store::linked::takes_group_changes;
use crate::store::sync_log::YOU;
use crate::sync::Kind;
use szfriends_identity::{identity::verify, Identity};

pub(crate) const PREFIX: &str = "gd/";
const VOUCH: &[u8] = b"SZFriends group device v1\0";
const VOUCH_DOMAIN: &str = "SZFriends group device v1\0";
/// Devices between one and its person's first, at most.
const DEPTH: usize = 8;
const SEEN_PART: usize = 500;
/// What was written before its device was removed is taken for so long after that.
const LATE: f64 = 7.0 * 86400.0;
/// Bytes of a list of devices or a picture in one event, and events at most.
const PART: usize = 12_000;
const PARTS: usize = 6;
/// Of one sender, lists of which some parts are still missing.
const UNFINISHED: usize = 4;
/// What the creator says once a device of theirs was removed has a time this far ahead (milliseconds): newer than all that
/// one can have said, for no member takes a time for later than [`soon`].
const AFTER_REMOVAL: i64 = 86_400_000;
/// `token` of a post the person wrote on another of their devices; the second once everybody it went to has it.
const ELSEWHERE: &str = "own:";
const ARRIVED: &str = "own+:";
const CLEARED: &str = "groups.cleared";
/// The devices this person last told the people in their groups of.
const CHAIN: &str = "groups.chain";
/// How many of the person's devices were removed when the members were last told.
const GONE: &str = "groups.gone";

/// `group_own.state`: to be told, told, told once delivered.
const NEW: i64 = 0;
const TOLD: i64 = 1;
const UNDELIVERED: i64 = 2;

pub(super) fn installed(c: &Connection) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_own'";
    c.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some()
}

pub(super) fn install(c: &Connection) -> Result<()> {
    if installed(c) {
        return Ok(());
    }
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_own(
           name TEXT PRIMARY KEY NOT NULL, state INTEGER NOT NULL, value BLOB);
         CREATE INDEX IF NOT EXISTS group_own_new ON group_own(state);
         CREATE TABLE IF NOT EXISTS group_able(device BLOB PRIMARY KEY NOT NULL) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS group_vouch(
           device BLOB NOT NULL, name BLOB NOT NULL, signer BLOB NOT NULL, signature BLOB NOT NULL,
           PRIMARY KEY(device,name)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS group_seen(gid TEXT NOT NULL, post TEXT NOT NULL, PRIMARY KEY(gid,post)) WITHOUT ROWID;
         -- What another of the person's devices told while this one had an earlier app.
         UPDATE sync_events SET applied=0 WHERE kind=3 AND substr(subject,1,3)='gd/';",
    )?;
    if super::installed(c)? {
        super::install(c)?;
        fill(c)?;
    }
    Ok(())
}

/// Everything there already is, for the person's other devices. What was read goes before the messages.
fn fill(c: &Connection) -> Result<()> {
    c.execute_batch(
        "INSERT OR IGNORE INTO group_own SELECT 'gd/t/'||gid,0,NULL FROM group_threads;
         INSERT OR IGNORE INTO group_own SELECT 'gd/m/'||gid||'/'||substr(lower(hex(root)),1,40),0,NULL FROM group_members;",
    )?;
    let mut q = c.prepare("SELECT gid FROM group_threads")?;
    for gid in q.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        let read = "h.seq<=(SELECT CAST(value AS INTEGER) FROM meta WHERE key='groups.read.'||?1)";
        tell_seen(c, &gid, &posts(c, &gid, read, 0, 0)?)?;
    }
    c.execute_batch(
        "INSERT OR IGNORE INTO group_own
           SELECT 'gd/h/'||gid||'/'||post,0,NULL FROM group_history WHERE body!='' ORDER BY seq;
         INSERT OR IGNORE INTO group_own
           SELECT 'gd/d/'||gid||'/'||mid,2,NULL FROM group_history WHERE body!='' AND token IS NOT NULL;",
    )?;
    for (gid, value) in changes::all(c)? {
        changed(c, &gid, &value)?;
    }
    Ok(())
}

/// Another of the person's devices has to hear of `name`, with `value` or with what the store then says of it.
pub(super) fn tell(c: &Connection, name: &str, value: Option<&Value>) -> Result<()> {
    if installed(c) {
        c.execute(
            "INSERT INTO group_own(name,state,value) VALUES(?1,?2,?3)
             ON CONFLICT DO UPDATE SET state=excluded.state,value=excluded.value",
            params![name, NEW, value.map(|v| v.to_string().into_bytes())],
        )?;
    }
    Ok(())
}
fn post_name(gid: &str, sender: &Key, mid: &str) -> String {
    format!("gd/h/{gid}/{}", post_key(sender, mid))
}
/// Of the whole key: nobody can make a message that is taken for somebody else's.
pub(super) fn post_key(sender: &Key, mid: &str) -> String {
    hex::encode(&Sha256::digest([sender.as_slice(), mid.as_bytes()].concat())[..16])
}
/// A group that is new here: itself and who is in it.
pub(super) fn everything(c: &Connection, gid: &str) -> Result<()> {
    tell(c, &format!("gd/t/{gid}"), None)?;
    let mut q = c.prepare("SELECT root FROM group_members WHERE gid=?1")?;
    for root in q.query_map([gid], |r| r.get(0))?.collect::<rusqlite::Result<Vec<Key>>>()? {
        member(c, gid, &root)?;
    }
    Ok(())
}
/// The same came here too ([`again`]).
pub(super) fn everything_again(c: &Connection, gid: &str) -> Result<()> {
    told_by_me(c, &format!("gd/t/{gid}"), None)
}
pub(super) fn member_again(c: &Connection, gid: &str, root: &Key) -> Result<()> {
    told_by_me(c, &format!("gd/m/{gid}/{}", &hex::encode(root)[..40]), None)
}
/// A title with its time, or that the picture is another now.
pub(super) fn about(c: &Connection, gid: &str, title: Option<&Value>) -> Result<()> {
    match title {
        Some(title) => tell(c, &format!("gd/n/{gid}"), Some(title)),
        None => {
            forget_pictures(c, gid)?;
            tell(c, &format!("gd/pic/{gid}"), None)
        }
    }
}
pub(super) fn member(c: &Connection, gid: &str, root: &Key) -> Result<()> {
    tell(c, &format!("gd/m/{gid}/{}", &hex::encode(root)[..40]), None)
}
/// A new message is here; `mine`: written on this device.
pub(super) fn posted(c: &Connection, gid: &str, sender: &Key, mid: &str, mine: bool) -> Result<()> {
    tell(c, &post_name(gid, sender, mid), None)?;
    if mine && installed(c) {
        let sql = "INSERT OR IGNORE INTO group_own(name,state) VALUES(?1,?2)";
        c.execute(sql, params![format!("gd/d/{gid}/{mid}"), UNDELIVERED])?;
        everything_again(c, gid)?;
    }
    Ok(())
}
/// It came here too, after another of the person's devices told of it: this one stands for it as well, should that one be
/// removed.
pub(super) fn again(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<()> {
    let name = post_name(gid, sender, mid);
    told_by_me(c, &name, None)
}
/// More is known of it than was told.
pub(super) fn post_again(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<()> {
    tell(c, &post_name(gid, sender, mid), None)
}
/// What an app takes in groups ([`files`]).
pub(super) fn tell_level(c: &Connection, device: &Key, level: u8, new: bool) -> Result<()> {
    let name = format!("gd/l/{}", hex::encode(device));
    match new {
        true => tell(c, &name, Some(&json!(level))),
        false => told_by_me(c, &name, Some(&json!(level))),
    }
}
/// The same for a change.
pub(super) fn changed_again(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    told_by_me(c, &change_name(gid, value), Some(value))
}
/// What this device told last under that name. Some(None): its words are gone since.
fn my_word(c: &Connection, name: &str) -> Result<Option<Option<Vec<u8>>>> {
    let me = Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)?;
    let sql = "SELECT body FROM sync_events WHERE author=?1 AND kind=3 AND subject=?2 ORDER BY seq DESC LIMIT 1";
    let body: Option<Option<Vec<u8>>> = c.query_row(sql, params![me, name], |r| r.get(0)).optional()?;
    Ok(body.map(|body| told_value(&body?)))
}
fn told_value(body: &[u8]) -> Option<Vec<u8>> {
    Some(crate::sync::Fields::decode(body)?.data(2)?.to_vec())
}
/// It is still to be told by this device.
fn untold(c: &Connection, name: &str) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM group_own WHERE name=?1 AND state=?2)";
    Ok(c.query_row(sql, params![name, NEW], |r| r.get(0))?)
}
/// This device tells it as well, unless it told just that already. Of a group itself, that it is there is enough.
pub(super) fn told_by_me(c: &Connection, name: &str, value: Option<&Value>) -> Result<()> {
    if !installed(c) || !several(c)? {
        return Ok(());
    }
    let same = match my_word(c, name)? {
        None => false,
        Some(None) => true,
        Some(Some(_)) if name.starts_with("gd/t/") => true,
        Some(Some(before)) => {
            let now = value.map_or_else(|| said_now(c, name), |v| Ok(Some(v.to_string().into_bytes())))?;
            now.is_none_or(|now| now == before)
        }
    };
    if !same {
        tell(c, name, value)?;
    }
    Ok(())
}
/// A post that is here comes again, signed. False: its words are others. None: only another of the person's devices told
/// them without a signature that holds, so what its author signed takes their place; where it stood is given. Nothing gives
/// way to a removed device's words. `by`: who signed it, in a group its creator distributes.
pub(super) fn same_post(
    c: &Connection,
    gid: &str,
    sender: &Key,
    mid: &str,
    text: &str,
    by: Option<&Key>,
) -> Result<Option<Seen>> {
    let sql = "SELECT body,pos,token FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3";
    let old: Option<(String, f64, Option<String>)> =
        c.query_row(sql, params![gid, sender, mid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let Some((body, pos, token)) = old else { return Ok(None) };
    if body.is_empty() || body == changes::GONE || changes::first_words(c, gid, sender, mid, body)? == text {
        again(c, gid, sender, mid)?;
        return Ok(Some(Seen::Same));
    }
    let name = post_name(gid, sender, mid);
    if !installed(c) || token.is_some() || my_word(c, &name)?.is_some() || untold(c, &name)? {
        return Ok(Some(Seen::Other));
    }
    if let Some(by) = by {
        if gone_since(c, by)?.is_some() || owner::genuine(c, gid, sender, mid)? {
            return Ok(Some(Seen::Other));
        }
    }
    c.execute("DELETE FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3", params![gid, sender, mid])?;
    changes::forget_first(c, gid, sender, mid)?;
    Ok(Some(Seen::Replaced(pos)))
}
pub(super) enum Seen {
    Same,
    Other,
    Replaced(f64),
}
/// A reaction, an edit or a taking back: with that, the earlier words go. Those of an edit stay, for the edit may turn out
/// to be a removed device's.
pub(super) fn changed(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    let name = change_name(gid, value);
    if value["v"][0] == 3 {
        forget_events(c, "subject=?2 AND applied=1", &name)?;
    }
    tell(c, &name, Some(value))
}
/// Older pictures of a group leave the log; the last few stay, for the newest may turn out to be a removed device's.
fn forget_pictures(c: &Connection, gid: &str) -> Result<()> {
    let name = format!("gd/pic/{gid}");
    let which = "subject=?2 AND applied=1 AND (author,seq) NOT IN(
        SELECT author,seq FROM sync_events WHERE kind=?1 AND subject=?2 AND body IS NOT NULL ORDER BY lamport DESC LIMIT 3)";
    forget_events(c, which, &name)
}
pub(super) fn change_name(gid: &str, value: &Value) -> String {
    let v = &value["v"];
    let key = json!([gid, v[1], v[2], v[0] == 1, value["by"]]).to_string();
    format!("gd/c/{}", &hex::encode(Sha256::digest(key.as_bytes()))[..32])
}
/// A message was taken back: its words leave the log of this person's devices too.
pub(super) fn gone(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<()> {
    let name = post_name(gid, sender, mid);
    forget_events(c, "subject=?2", &name)?;
    tell(c, &name, None)
}
fn forget_events(c: &Connection, which: &str, name: &str) -> Result<()> {
    let sql = format!("UPDATE sync_events SET body=NULL WHERE kind=?1 AND body IS NOT NULL AND {which}");
    c.execute(&sql, params![Kind::Setting as i64, name])?;
    Ok(())
}
/// The person deleted their history here.
pub(super) fn cleared(c: &Connection) -> Result<()> {
    if installed(c) {
        let at = unix_now();
        c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![CLEARED, at.to_string()])?;
        c.execute(
            "DELETE FROM group_own WHERE substr(name,1,5) IN ('gd/h/','gd/c/','gd/r/','gd/d/') AND state<>1",
            [],
        )?;
        for prefix in ["gd/h/", "gd/c/"] {
            forget_events(c, "substr(subject,1,5)=?2", prefix)?;
        }
        tell(c, "gd/x", Some(&json!({ "at": at })))?;
    }
    Ok(())
}
fn cleared_key(gid: &str) -> String {
    format!("{CLEARED}.{gid}")
}
/// Until when the person deleted this group's messages, and the newest of those.
fn cleared_here(c: &Connection, gid: &str) -> Result<Option<(f64, Vec<String>)>> {
    let value: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key=?1", [cleared_key(gid)], |r| r.get(0)).optional()?;
    Ok(value.and_then(|value| cleared_value(&serde_json::from_str(&value).ok()?)))
}
fn cleared_value(value: &Value) -> Option<(f64, Vec<String>)> {
    let posts = value["posts"].as_array()?.iter().take(NEWEST_CLEARED).filter_map(|p| p.as_str().map(str::to_owned));
    Some((value["at"].as_f64()?, posts.collect()))
}
/// How many of the deleted messages are named: a copy of one that comes late, from its author, stays away.
const NEWEST_CLEARED: usize = 100;
pub(super) fn is_cleared(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<bool> {
    Ok(cleared_here(c, gid)?.is_some_and(|(_, posts)| posts.contains(&post_key(sender, mid))))
}
/// The person deleted this group's messages and none came since.
pub(super) fn chat_deleted(c: &Connection, gid: &str) -> Result<bool> {
    let any = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND body!='')";
    Ok(cleared_here(c, gid)?.is_some() && !c.query_row(any, [gid], |r| r.get::<_, bool>(0))?)
}
/// The person deletes one group's messages here.
pub(super) fn clear_one(c: &Connection, gid: &str) -> Result<()> {
    // Not the time it is now: what only another device has yet was not in front of the person.
    let sql = "SELECT coalesce(max(pos),0) FROM group_history WHERE gid=?1 AND body!=''";
    let at: f64 = c.query_row(sql, [gid], |r| r.get(0))?;
    let mut q = c.prepare("SELECT post FROM group_history WHERE gid=?1 AND body!='' ORDER BY pos DESC,seq DESC LIMIT ?2")?;
    let posts = q.query_map(params![gid, NEWEST_CLEARED as i64], |r| r.get(0))?;
    let posts = posts.collect::<rusqlite::Result<Vec<String>>>()?;
    // A second deletion of an empty group takes nothing back from the first.
    let lines = members::newest_line(c, gid)?;
    let value = match cleared_here(c, gid)?.filter(|_| posts.is_empty()) {
        Some((at, posts)) => json!({ "at": at, "posts": posts, "lines": lines }),
        None => json!({ "at": at, "posts": posts, "lines": lines }),
    };
    clear_group(c, gid, &value)?;
    if installed(c) {
        let untold = "DELETE FROM group_own WHERE state<>?2 AND (substr(name,1,length(?1)+6)='gd/h/'||?1||'/'
            OR substr(name,1,length(?1)+6)='gd/r/'||?1||'/')";
        c.execute(untold, params![gid, TOLD])?;
        tell(c, &format!("gd/x/{gid}"), Some(&value))?;
    }
    Ok(())
}
/// What `value` names of a group goes, on whichever device it was deleted.
fn clear_group(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    let Some((at, posts)) = cleared_value(value) else { return Ok(()) };
    let lines = value["lines"].as_f64().unwrap_or(0.0).max(lines_cleared(c, gid)?);
    owner::keep(c, gid)?;
    c.execute("UPDATE group_history SET body='' WHERE gid=?1 AND body!='' AND pos<=?2", params![gid, at])?;
    for post in &posts {
        c.execute("UPDATE group_history SET body='' WHERE gid=?1 AND post=?2 AND body!=''", params![gid, post])?;
    }
    forget_cleared(c)?;
    let value = json!({ "at": at, "posts": posts, "lines": lines }).to_string();
    c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![cleared_key(gid), value])?;
    Ok(())
}
/// Until when the lines about who came and went are deleted.
pub(super) fn lines_cleared(c: &Connection, gid: &str) -> Result<f64> {
    let value: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key=?1", [cleared_key(gid)], |r| r.get(0)).optional()?;
    let value: Value = value.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or(Value::Null);
    let of = |key: &str| value[key].as_f64().unwrap_or(0.0);
    Ok(of("lines").max(of("at")).max(cleared_at(c)?))
}
/// Until when the person deleted their history.
fn cleared_at(c: &Connection) -> Result<f64> {
    let at: Option<String> = c.query_row("SELECT value FROM meta WHERE key=?1", [CLEARED], |r| r.get(0)).optional()?;
    Ok(at.and_then(|at| at.parse().ok()).unwrap_or(0.0))
}
/// Others' messages of a group that match `which` (`?2` and `?3` are `a` and `b`), as [`post_key`].
fn posts(c: &Connection, gid: &str, which: &str, a: i64, b: i64) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT h.post,?2,?3 FROM group_history h WHERE h.gid=?1 AND h.token IS NULL AND h.body!='' AND {which}
         ORDER BY h.seq"
    );
    let mut q = c.prepare(&sql)?;
    let rows = q.query_map(params![gid, a, b], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn tell_seen(c: &Connection, gid: &str, seen: &[String]) -> Result<()> {
    for part in seen.chunks(SEEN_PART) {
        tell(c, &format!("gd/r/{gid}/{}", &new_identifier()[..16]), Some(&json!({ "seen": part })))?;
    }
    Ok(())
}
fn keep_seen(c: &Connection, gid: &str, seen: &[String]) -> Result<()> {
    let mut keep = c.prepare("INSERT OR IGNORE INTO group_seen(gid,post) VALUES(?1,?2)")?;
    for post in seen {
        keep.execute(params![gid, post])?;
    }
    Ok(())
}
impl Store {
    /// The person read a group up to the row `through`. Whether that was news.
    pub fn read_group(&mut self, gid: &str, through: i64) -> Result<bool> {
        self.write(|c| {
            let key = format!("groups.read.{gid}");
            let sql = "SELECT CAST(value AS INTEGER) FROM meta WHERE key=?1";
            let before: i64 = c.query_row(sql, [&key], |r| r.get(0)).optional()?.unwrap_or(0);
            if !installed(c) {
                let sql = "UPDATE meta SET value=?2 WHERE key=?1 AND CAST(value AS INTEGER)<?2";
                return Ok(c.execute(sql, params![key, through])? > 0);
            }
            let new = posts(c, gid, &format!("h.seq>?2 AND h.seq<=?3 AND {UNSEEN}"), before, through)?;
            // Came later, and stands above: another of the person's devices had it first.
            let above = format!(
                "h.seq>max(?2,?3) AND {UNSEEN} AND (h.pos,h.seq)<=(SELECT t.pos,t.seq FROM group_history t WHERE t.seq=?3)"
            );
            let above = posts(c, gid, &above, before, through)?;
            c.execute("UPDATE meta SET value=?2 WHERE key=?1 AND CAST(value AS INTEGER)<?2", params![key, through])?;
            keep_seen(c, gid, &above)?;
            tell_seen(c, gid, &new)?;
            tell_seen(c, gid, &above)?;
            Ok(through > before || !above.is_empty())
        })
    }
}
/// SQL that leaves out of `h` (a row of `group_history`) what was read on another device.
pub(super) const UNSEEN: &str = "NOT EXISTS(SELECT 1 FROM group_seen s WHERE s.gid=h.gid AND s.post=h.post)";

// ---- who takes it ----

/// The person has one device, their first: every app knows them. A profile without a chain is its own first device.
pub(super) fn single(c: &Connection, root: &Key) -> Result<bool> {
    Ok(c.prepare(
        "SELECT NOT EXISTS(SELECT 1 FROM chain_devices WHERE root_pk=?1 AND device_pk<>?1 AND state=1)
          AND NOT EXISTS(SELECT 1 FROM chain_devices WHERE device_pk=?1 AND (root_pk<>?1 OR state<>1))",
    )?
    .query_row([root.as_slice()], |r| r.get(0))?)
}
pub(super) fn devices_of(c: &Connection, root: &Key) -> Result<Vec<Key>> {
    let mut q = c.prepare("SELECT device_pk FROM chain_devices WHERE root_pk=?1 AND state=1 ORDER BY device_pk")?;
    let all = q.query_map([root], |r| r.get(0))?.collect::<rusqlite::Result<Vec<Key>>>()?;
    let known = "SELECT EXISTS(SELECT 1 FROM chain_devices WHERE root_pk=?1)";
    Ok(if all.is_empty() && !c.query_row(known, [root], |r| r.get::<_, bool>(0))? { vec![*root] } else { all })
}
/// The same for a friend, by their chat.
pub(in crate::store) fn devices_of_friend(c: &Connection, conversation: &str) -> Result<Vec<Key>> {
    devices_of(c, &friend(c, conversation)?)
}
fn marked(c: &Connection, device: &Key) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM group_able WHERE device=?1)";
    Ok(installed(c) && c.query_row(sql, [device], |r| r.get(0))?)
}
/// Every device the person has now takes it.
pub(super) fn able(c: &Connection, root: &Key) -> Result<bool> {
    let all = devices_of(c, root)?;
    for device in &all {
        if !marked(c, device)? {
            return Ok(false);
        }
    }
    Ok(!all.is_empty())
}
/// They said so once. Another device of theirs may be news here: that one is asked for by [`able`].
pub(super) fn knows(c: &Connection, root: &Key) -> Result<bool> {
    marked(c, root)
}
/// The first library that takes people with several devices says this Android release in its STATUS.
const TAKES_SEVERAL: u32 = 44;
fn too_old(device: &Key) -> String {
    format!("groups.old.{}", hex::encode(device))
}
fn said_too_old(c: &Connection, device: &Key) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM meta WHERE key=?1)";
    Ok(c.query_row(sql, [too_old(device)], |r| r.get(0))?)
}
/// Nothing of a group goes between the two before `root` updates: a device of theirs said that its app is too old. One that
/// said nothing, or was never heard, does not count.
pub(super) fn must_update(c: &Connection, me: &Key, root: &Key) -> Result<bool> {
    if pair(c, me, root)? {
        return Ok(false);
    }
    for device in devices_of(c, root)? {
        if said_too_old(c, &device)? && !marked(c, &device)? {
            return Ok(true);
        }
    }
    Ok(false)
}
fn told_friend(conversation: &str) -> String {
    format!("groups.told.{conversation}")
}
fn told(gid: &str) -> String {
    format!("groups.devices.{gid}")
}
fn said(c: &Connection, gid: &str) -> Result<(bool, i64)> {
    let said: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key=?1", [told(gid)], |r| r.get(0)).optional()?;
    let mut parts = said.as_deref().unwrap_or("0:0").split(':');
    Ok((parts.next() == Some("1"), parts.next().and_then(|at| at.parse().ok()).unwrap_or(0)))
}
/// Another device of the person said it: further ahead only after a removal, in a group they created.
pub(super) fn soon_own(c: &Connection, gid: &str, at: i64) -> Result<i64> {
    let sql = "SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1 AND owner=?2)";
    if !c.query_row(sql, params![gid, own(c)?], |r| r.get::<_, bool>(0))? {
        return Ok(soon(at));
    }
    Ok(at.min(((unix_now() * 1000.0) as i64).saturating_add(2 * AFTER_REMOVAL)))
}
/// No later than a clock may be ahead: nothing said now counts for ever.
pub(super) fn soon(at: i64) -> i64 {
    at.min(((unix_now() + 300.0) * 1000.0) as i64)
}
fn say(c: &Connection, gid: &str, full: bool, at: i64) -> Result<()> {
    let value = format!("{}:{at}", i64::from(full));
    c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![told(gid), value])?;
    tell(c, &format!("gd/f/{gid}"), Some(&json!({ "full": full, "at": at })))
}
/// Everybody in the group takes people with several devices: the creator, who alone knows them all, says so.
pub(super) fn full(c: &Connection, gid: &str) -> Result<bool> {
    let me = own(c)?;
    if !able(c, &me)? {
        return Ok(false);
    }
    if owner::managed(c, gid)? && owner::creator(c, gid)? != me {
        return Ok(said(c, gid)?.0);
    }
    let joined = if owner::managed(c, gid)? { "AND m.answer=1" } else { "" };
    let sql = format!(
        "SELECT NOT EXISTS(SELECT 1 FROM group_members m WHERE m.gid=?1 AND m.conv IS NOT NULL {joined}
           AND NOT EXISTS(SELECT 1 FROM group_able a WHERE a.device=m.root))"
    );
    Ok(c.query_row(&sql, [gid], |r| r.get(0))?)
}
/// This person takes part in this group with the devices they have.
pub(super) fn allowed(c: &Connection, gid: &str, root: &Key) -> Result<bool> {
    Ok(single(c, root)? || full(c, gid)?)
}
/// Something of this group may go to them now.
pub(super) fn reaches(c: &Connection, gid: &str, root: &Key) -> Result<bool> {
    Ok(single(c, root)? || (able(c, root)? && full(c, gid)?))
}
/// Two people can deal with each other's devices.
pub(super) fn pair(c: &Connection, a: &Key, b: &Key) -> Result<bool> {
    Ok((single(c, a)? && single(c, b)?) || (able(c, a)? && able(c, b)?))
}
pub(super) fn was_told(c: &Connection, gid: &str) -> Result<bool> {
    Ok(said(c, gid)?.1 > 0)
}
/// The person has another device now.
pub(super) fn several(c: &Connection) -> Result<bool> {
    Ok(devices_of(c, &own(c)?)?.len() > 1)
}
/// People may be asked into a group: each of them has one device, or everybody takes several.
pub(super) fn may_invite<'a>(c: &Connection, all: impl Iterator<Item = &'a Key> + Clone) -> Result<bool> {
    let every = |test: fn(&Connection, &Key) -> Result<bool>| -> Result<bool> {
        for key in all.clone() {
            if !test(c, key)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    Ok(every(single)? || every(able)?)
}
/// Whether this device was taken out of the profile: it reads, and sends nothing.
pub(super) fn removed(c: &Connection) -> Result<bool> {
    let me = Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)?;
    devices::is_revoked_device(c, &me)
}
/// Which devices a person has, and that all of them take it: compared with the sender's own list.
fn digest(devices: &[Key]) -> [u8; 8] {
    let mut hash = Sha256::new();
    hash.update(VOUCH);
    devices.iter().for_each(|d| hash.update(d));
    hash.finalize()[..8].try_into().expect("8 of 32")
}

/// The person has just the devices the sender said.
pub(super) fn has_devices(c: &Connection, root: &Key, said: [u8; 8]) -> Result<bool> {
    Ok(digest(&devices_of(c, root)?) == said)
}
/// What a friend was told: the devices, and what they take besides.
fn told_value_of(c: &Connection, mine: &[u8; 8]) -> String {
    let level = own(c).and_then(|me| files::level(c, &me)).unwrap_or(0);
    format!("{}{level:02x}", hex::encode(mine))
}

impl Store {
    /// Once per start: this device says that it takes groups with several devices.
    pub fn start_group_devices(&mut self, identity: &Identity) -> Result<()> {
        let me = identity.public_key();
        self.write(|c| {
            install(c)?;
            note(c, &me)
        })?;
        self.start_group_files(&me)
    }
    /// What this person tells friends: their devices, once all of them take it.
    pub fn group_devices(&self) -> Option<[u8; 8]> {
        let c = &self.conn;
        let me = own(c).ok()?;
        (!removed(c).ok()? && able(c, &me).ok()?).then(|| devices_of(c, &me).ok().map(|all| digest(&all)))?
    }
    /// Whether that friend was told `mine`, what [`Store::group_devices`] says now, in a session.
    pub fn group_devices_told(&self, conversation: &str, mine: &[u8; 8]) -> bool {
        let sql = "SELECT EXISTS(SELECT 1 FROM meta WHERE key=?1 AND value=?2)";
        self.conn.query_row(sql, [told_friend(conversation), told_value_of(&self.conn, mine)], |r| r.get(0)).unwrap_or(false)
    }
    pub fn note_group_devices_told(&mut self, conversation: &str, mine: &[u8; 8]) -> Result<()> {
        if self.group_devices_told(conversation, mine) {
            return Ok(());
        }
        self.write(|c| {
            let sql = "INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)";
            c.execute(sql, [told_friend(conversation), told_value_of(c, mine)])?;
            Ok(())
        })
    }
    /// A friend said that of theirs. Whether it was news.
    pub fn friend_group_devices(&mut self, conversation: &str, theirs: [u8; 8]) -> Result<bool> {
        let c = &self.conn;
        let Ok(root) = friend(c, conversation) else { return Ok(false) };
        let all = devices_of(c, &root)?;
        if !installed(c) || digest(&all) != theirs || (knows(c, &root)? && able(c, &root)?) {
            return Ok(false);
        }
        self.write(|c| {
            for device in all.iter().chain([&root]) {
                note(c, device)?;
            }
            Ok(true)
        })
    }
    /// A friend's device said which release its app is of. Whether that was news to [`must_update`].
    pub fn friend_release(&mut self, device: &[u8; 32], android: u32) -> Result<bool> {
        let old = android < TAKES_SEVERAL;
        if said_too_old(&self.conn, device)? == old {
            return Ok(false);
        }
        let sql = if old { "INSERT INTO meta(key,value) VALUES(?1,1)" } else { "DELETE FROM meta WHERE key=?1" };
        self.write(|c| Ok(c.execute(sql, [too_old(device)])? > 0))
    }
    /// The creator tells the members when it changed whether people take part with several devices, and `friend`, whose
    /// app was updated, in any case. Everybody in a group hears of a device this person added or removed, also asleep.
    pub fn tell_group_devices(&mut self, friend: Option<&str>) -> Result<Vec<String>> {
        if !installed(&self.conn) || removed(&self.conn)? {
            return Ok(vec![]);
        }
        self.write(|c| {
            let me = own(c)?;
            let removal = fewer(c)?;
            let friend = friend.map(|conversation| super::friend(c, conversation)).transpose()?;
            let mut targets = tell_chain(c, &me)?;
            if !super::installed(c)? {
                return Ok(targets);
            }
            if let Some(friend) = &friend {
                targets.extend(about::tell_friend(c, friend)?);
            }
            let mut q = c.prepare("SELECT gid FROM group_threads WHERE owner=?1")?;
            for gid in q.query_map([me], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
                if owner::managed(c, &gid)? {
                    targets.extend(tell_members(c, &gid, friend.as_ref(), removal)?);
                    if removal {
                        targets.extend(changes::tell(c, &gid, true)?);
                    }
                }
                if removal {
                    targets.extend(about::tell_again(c, &gid)?);
                }
            }
            Ok(targets)
        })
    }
    /// The answer to a group event was no: it may only have come before they heard of a new device, or of a member, so
    /// it goes again later. The entry's new name, which their mailbox does not know yet.
    pub fn group_event_again(&mut self, entry: &str) -> Result<Option<String>> {
        self.write(|c| {
            let payload: Option<Vec<u8>> = c
                .query_row(
                    "SELECT payload FROM outbox WHERE entry_id=?1 AND kind=?2 AND state IN (0,1,2)",
                    params![entry, OutboxKind::Group as i64],
                    |r| r.get(0),
                )
                .optional()?;
            let event: Value = payload.and_then(|p| serde_json::from_slice(&p).ok()).unwrap_or(Value::Null);
            // Whom a member of a group without distribution does not know, they know no better later.
            if event.is_null() || event[0] == 1 && event[1] == "invite" {
                return Ok(None);
            }
            let id = new_identifier();
            c.execute(
                "UPDATE outbox SET entry_id=?2,state=0,updated_at=?3 WHERE entry_id=?1",
                params![entry, id, unix_now()],
            )?;
            Ok(Some(id))
        })
    }
    /// Whether that friend's app sends a group event again after a refusal.
    pub fn sends_groups_again(&self, conversation: &str) -> bool {
        friend(&self.conn, conversation).and_then(|root| knows(&self.conn, &root)).unwrap_or(false)
    }
    pub fn takes_group_changes(&self, root: &Key) -> bool {
        takes_changes(&self.conn, root).unwrap_or(false)
    }
    /// The groups this profile joined, and those it created that others joined: their titles.
    pub fn groups_here(&self) -> Result<(Vec<String>, Vec<String>)> {
        let c = &self.conn;
        if !super::installed(c)? {
            return Ok(Default::default());
        }
        let list = |sql: &str| -> Result<Vec<String>> {
            Ok(c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        };
        let made = if owner::available(c)? {
            list(
                "SELECT t.title FROM group_threads t JOIN group_distribution USING(gid)
                 JOIN group_members me ON me.gid=t.gid AND me.conv IS NULL AND me.root=t.owner
                 WHERE EXISTS(SELECT 1 FROM group_members m WHERE m.gid=t.gid AND m.conv IS NOT NULL AND m.answer=1)
                 ORDER BY t.updated DESC,t.gid",
            )?
        } else {
            vec![]
        };
        let all = list(
            "SELECT t.title FROM group_threads t JOIN group_members me ON me.gid=t.gid AND me.conv IS NULL
             WHERE me.answer=1 AND me.root<>t.owner ORDER BY t.updated DESC,t.gid",
        )?;
        Ok((all, made))
    }
    pub fn group_unread(&self, gid: &str) -> i64 {
        unread(&self.conn, gid).unwrap_or(0)
    }
    /// A message of a group that is here and was not read, on no device.
    pub fn group_post_waits(&self, row: i64) -> bool {
        let c = &self.conn;
        let unseen = if installed(c) { UNSEEN } else { "1" };
        let sql = format!(
            "SELECT EXISTS(SELECT 1 FROM group_history h WHERE h.seq=?1 AND h.token IS NULL AND h.body NOT IN('',char(0))
               AND h.seq>(SELECT CAST(value AS INTEGER) FROM meta WHERE key='groups.read.'||h.gid) AND {unseen})"
        );
        c.query_row(&sql, [row], |r| r.get(0)).unwrap_or(false)
    }
    /// Whether that post was taken back or deleted.
    pub fn group_post_gone(&self, row: i64) -> bool {
        let sql = "SELECT NOT EXISTS(SELECT 1 FROM group_history WHERE seq=?1 AND body NOT IN('',char(0)))";
        self.conn.query_row(sql, [row], |r| r.get(0)).unwrap_or(false)
    }
    /// The events of the person's devices that tell of `name` ([`Store::group_post_event`]).
    pub fn group_post_origins(&self, name: &str) -> Vec<(Key, u64)> {
        let sql = "SELECT author,seq FROM sync_events WHERE kind=?1 AND subject=?2";
        let rows = self.conn.prepare(sql).and_then(|mut q| {
            q.query_map(params![Kind::Setting as i64, name], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?
                .collect::<rusqlite::Result<_>>()
        });
        rows.unwrap_or_default()
    }
    /// What the person's other devices call a message of a group, and whether one of them told it to this one.
    pub fn group_post_event(&self, seq: i64, me: &Key) -> Option<(String, bool)> {
        let c = &self.conn;
        let sql = "SELECT gid,sender,mid FROM group_history WHERE seq=?1";
        let (gid, sender, mid): (String, Key, String) =
            c.query_row(sql, [seq], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
        let name = post_name(&gid, &sender, &mid);
        let told = "SELECT EXISTS(SELECT 1 FROM sync_events WHERE kind=3 AND subject=?1 AND author<>?2)";
        let told = c.query_row(told, params![name, me], |r| r.get(0)).ok()?;
        Some((name, told))
    }
}

fn note(c: &Connection, device: &Key) -> Result<()> {
    if c.execute("INSERT OR IGNORE INTO group_able(device) VALUES(?1)", [device])? > 0 {
        return tell(c, &format!("gd/a/{}", hex::encode(device)), Some(&json!(1)));
    }
    told_by_me(c, &format!("gd/a/{}", hex::encode(device)), Some(&json!(1)))
}

/// Whether this device removed another of the person's since the last time. Only that one says everything again: the others
/// may not have heard yet what was changed before.
fn fewer(c: &Connection) -> Result<bool> {
    let sql = "SELECT count(*) FROM chain_devices WHERE root_pk=?1 AND state<>1";
    let now: i64 = c.query_row(sql, [own(c)?], |r| r.get(0))?;
    let sql = "SELECT CAST(value AS INTEGER) FROM meta WHERE key=?1";
    let before: Option<i64> = c.query_row(sql, [GONE], |r| r.get(0)).optional()?;
    if before != Some(now) {
        c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", params![GONE, now.to_string()])?;
    }
    if before.is_none_or(|before| before >= now) {
        return Ok(false);
    }
    let me = Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)?;
    let chain = devices::own_chain(c)?;
    Ok(chain.is_some_and(|chain| {
        chain
            .links()
            .iter()
            .rfind(|l| l.kind == szfriends_identity::chain::LinkKind::Revoke)
            .is_some_and(|l| l.signer == me)
    }))
}
/// The time of something the creator says: after everything said before. `removal`: also after what a removed device said
/// without them knowing.
pub(super) fn next(last: i64, removal: bool) -> i64 {
    let now = (unix_now() * 1000.0) as i64 + if removal { AFTER_REMOVAL } else { 0 };
    now.max(last.saturating_add(1))
}
pub(super) fn tell_members(c: &Connection, gid: &str, new: Option<&Key>, removal: bool) -> Result<Vec<String>> {
    let now = full(c, gid)?;
    let (before, last) = said(c, gid)?;
    let changed = before != now || removal;
    if !installed(c) || (!changed && new.is_none()) {
        return Ok(vec![]);
    }
    let mut at = last;
    if changed || last == 0 {
        at = next(last, removal);
        say(c, gid, now, at)?;
    }
    let event = json!([2, "devices", gid, i64::from(now), at]);
    let mut q = c.prepare("SELECT root,conv FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL")?;
    let joined: Vec<(Key, String)> =
        q.query_map([gid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let joined = joined.into_iter().filter(|(root, _)| changed || new == Some(root));
    send(c, joined.map(|(root, conv)| (root, conv, event.clone())))
}
/// To those of them whose app knows it.
pub(super) fn send(c: &Connection, all: impl Iterator<Item = (Key, String, Value)>) -> Result<Vec<String>> {
    let mut targets = vec![];
    for (root, conv, event) in all {
        if !knows(c, &root)? {
            continue;
        }
        c.execute(
            "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id,payload)
             VALUES(?1,?2,?3,0,?4,?4,?4,?5,?6)",
            params![
                new_identifier(),
                conv,
                OutboxKind::Group as i64,
                unix_now(),
                new_identifier(),
                event.to_string().into_bytes()
            ],
        )?;
        targets.push(conv);
    }
    Ok(targets)
}
/// `[2,"chain",any,id,part,of,bytes]`: the person's list of devices, when it changed, to every friend: two of them may be in
/// a group somebody else created. A session brings it too; this one also reaches people who are away, so nobody goes on writing to a device
/// that was removed. Each of the person's devices says it: one that is about to be removed cannot say that it did.
fn tell_chain(c: &Connection, me: &Key) -> Result<Vec<String>> {
    let now = hex::encode(digest(&devices_of(c, me)?));
    let before: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key=?1", [CHAIN], |r| r.get(0)).optional()?;
    if before.as_ref() == Some(&now) {
        return Ok(vec![]);
    }
    c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [CHAIN, &now])?;
    let Some(chain) = devices::own_chain(c)?.filter(|_| before.is_some()) else { return Ok(vec![]) };
    let parts = parts(chain.encoded());
    let mut q = c.prepare(
        "SELECT f.identity_pk,f.conversation_id FROM friends f JOIN group_able a ON a.device=f.identity_pk
         WHERE f.relation=2 AND f.conversation_id<>?1",
    )?;
    let people: Vec<(Key, String)> =
        q.query_map([YOU], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let any = new_identifier();
    let events = people.iter().flat_map(|(root, conv)| {
        let event = |[id, n, of, part]: &[Value; 4]| (*root, conv.clone(), json!([2, "chain", any, id, n, of, part]));
        parts.iter().map(event).collect::<Vec<_>>()
    });
    send(c, events)
}
/// Kept until all its parts are here. Each device of theirs has its own place, so that none can undo another's. Whether
/// the list is another now.
pub(super) fn take_chain(c: &Connection, sender: &Key, device: &Key, event: &Value) -> Result<bool> {
    chain_part(c, sender, &hex::encode(device), &event.as_array().ok_or(INVALID)?[3..7])
}
/// `id,part,of,bytes`
pub(super) fn parts(chain: &[u8]) -> Vec<[Value; 4]> {
    let id = hex::encode(&Sha256::digest(chain)[..8]);
    let parts: Vec<&[u8]> = chain.chunks(PART).collect();
    parts
        .iter()
        .enumerate()
        .map(|(n, part)| [json!(id), json!(n), json!(parts.len()), json!(hex::encode(part))])
        .collect()
}
/// A friend's list of devices changed here: what a device of theirs wrote is theirs, what a removed one wrote since goes to
/// nobody, and the person's other devices hear of the list at once, so that none of them goes on with that one.
pub(in crate::store) fn friend_chain(c: &Connection, root: &Key) -> Result<()> {
    if super::installed(c)? && installed(c) {
        crate::store::sync_log::atomically(c, |c| {
            // A message and what was passed on of it change hands one after the other.
            c.execute_batch("PRAGMA defer_foreign_keys=ON")?;
            theirs(c, root)?;
            drop_late(c, root)
        })?;
    }
    if super::installed(c)? {
        about::drop_gone(c, root)?;
        members::drop_gone(c, root)?;
    }
    // Lists they began to tell.
    c.execute(
        "DELETE FROM meta WHERE key IN(SELECT ?1||'.'||lower(hex(device_pk)) FROM chain_devices WHERE root_pk=?2 AND state<>1)",
        params![CHAIN, root],
    )?;
    let Some(chain) = devices::chain_for_root(c, root)?.filter(|_| installed(c)) else { return Ok(()) };
    if !several(c).unwrap_or(false) {
        return Ok(());
    }
    for (n, part) in parts(chain.encoded()).iter().enumerate() {
        let value = json!([hex::encode(root), part[0], part[1], part[2], part[3]]);
        tell(c, &format!("gd/k/{}/{n}", &hex::encode(root)[..40]), Some(&value))?;
    }
    Ok(())
}
/// Messages and changes that came before the list that says whose device made them.
fn theirs(c: &Connection, root: &Key) -> Result<()> {
    let mut q = c.prepare("SELECT device_pk FROM chain_devices WHERE root_pk=?1 AND device_pk<>?1")?;
    for device in q.query_map([root], |r| r.get(0))?.collect::<rusqlite::Result<Vec<Key>>>()? {
        let gone = gone_since(c, &device)?.is_some();
        if gone {
            for name in changes::drop_all(c, &device)? {
                c.execute("DELETE FROM group_own WHERE name=?1", [name])?;
            }
        }
        let mut q = c.prepare("SELECT seq,gid,mid,post,sent,pos FROM group_history WHERE sender=?1")?;
        let rows = q.query_map([device], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
        for (seq, gid, mid, post, sent, came) in
            rows.collect::<rusqlite::Result<Vec<(i64, String, String, String, f64, f64)>>>()?
        {
            if !credible(c, &device, sent, came)? {
                c.execute("DELETE FROM group_history WHERE seq=?1", [seq])?;
                c.execute("DELETE FROM group_own WHERE name=?1", [format!("gd/h/{gid}/{post}")])?;
                continue;
            }
            let now = post_key(root, &mid);
            let seen = "INSERT OR IGNORE INTO group_seen SELECT gid,?3 FROM group_seen WHERE gid=?1 AND post=?2";
            c.execute(seen, params![gid, post, now])?;
            // It stands where it was written, not as something new.
            let pos = if gone { sent } else { came };
            let sql = "UPDATE OR IGNORE group_history SET sender=?2,post=?3,pos=?4 WHERE seq=?1";
            if c.execute(sql, params![seq, root, now, pos])? == 0 {
                c.execute("DELETE FROM group_history WHERE seq=?1", [seq])?;
            }
            renamed(c, &format!("gd/h/{gid}/{post}"), &format!("gd/h/{gid}/{now}"), None)?;
            if owner::available(c)? {
                let sql = "UPDATE OR IGNORE group_posts SET sender=?1,named=coalesce(named,?2) WHERE gid=?3 AND sender=?2 AND mid=?4";
                c.execute(sql, params![root, device, gid, mid])?;
                c.execute("DELETE FROM group_posts WHERE gid=?1 AND sender=?2 AND mid=?3", params![gid, device, mid])?;
            }
        }
        changes::theirs(c, root, &device)?;
    }
    Ok(())
}
/// What came from that device at `came`, said to be of `sent`, counts as its person's: all of it, or once the device was
/// removed what was written before and did not come much later. One that never was theirs says nothing.
fn credible(c: &Connection, device: &Key, sent: f64, came: f64) -> Result<bool> {
    let sql = "SELECT state,coalesce(revoked_at,0) FROM chain_devices WHERE device_pk=?1";
    let held: Option<(i64, f64)> = c.query_row(sql, [device], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(match held {
        None | Some((1, _)) => true,
        Some((2, at)) => sent < at && came <= at + LATE,
        _ => false,
    })
}
/// Something is known by another name now. The person's other devices find that name themselves: only what this one had not
/// told yet it still tells, so that it does not stand for what it has from them.
pub(super) fn renamed(c: &Connection, before: &str, now: &str, value: Option<&Value>) -> Result<()> {
    let waits = untold(c, before)?;
    c.execute("DELETE FROM group_own WHERE name=?1", [before])?;
    if waits {
        tell(c, now, value)
    } else {
        mark_told(c, now)
    }
}
/// The same for a change that `put` keeps under its new name.
pub(super) fn changed_owner(
    c: &Connection,
    gid: &str,
    value: &Value,
    put: impl FnOnce(&Connection) -> Result<()>,
) -> Result<()> {
    let before = change_name(gid, value);
    let waits = untold(c, &before)?;
    c.execute("DELETE FROM group_own WHERE name=?1", [&before])?;
    put(c)?;
    let now = name_here(c, &before, value)?;
    if !waits && untold(c, &now)? {
        mark_told(c, &now)?;
    }
    Ok(())
}
fn mark_told(c: &Connection, name: &str) -> Result<()> {
    let sql =
        "INSERT INTO group_own(name,state) VALUES(?1,?2) ON CONFLICT DO UPDATE SET state=excluded.state,value=NULL";
    c.execute(sql, params![name, TOLD])?;
    Ok(())
}
/// One of the person's devices that never was one: a removed device had let it in.
pub(crate) fn is_void(c: &Connection, device: &[u8]) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM chain_devices WHERE device_pk=?1 AND state=3)";
    Ok(c.query_row(sql, [device], |r| r.get(0))?)
}
/// The creator had it from that device after its removal, and has not passed it on to everybody: nobody else gets it.
fn drop_late(c: &Connection, root: &Key) -> Result<()> {
    if !owner::available(c)? || *root == own(c)? {
        return Ok(());
    }
    let mut q =
        c.prepare("SELECT device_pk,coalesce(revoked_at,0) FROM chain_devices WHERE root_pk=?1 AND state<>1")?;
    let gone = q.query_map([root], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(Key, f64)>>>()?;
    for (device, at) in gone {
        let posts = "(SELECT wire FROM group_posts WHERE sender=?1 AND coalesce(device,named,sender)=?2)";
        let sql = format!("DELETE FROM group_dispatch WHERE created>=?3 AND wire IN {posts}");
        c.execute(&sql, params![root, device, at])?;
        let sql =
            format!("DELETE FROM outbox WHERE kind=?4 AND state IN (0,1,2) AND created_at>=?3 AND item_id IN {posts}");
        c.execute(&sql, params![root, device, at, OutboxKind::Group as i64])?;
        let by = hex::encode(device);
        for (table, id, time) in [("outbox", "entry_id", "created_at"), ("group_dispatch", "wire", "created")] {
            let which = if table == "outbox" { "AND state IN (0,1,2) AND kind=5" } else { "" };
            let sql = format!("SELECT {id},payload FROM {table} WHERE {time}>=?1 {which} AND substr(CAST(payload AS TEXT),1,12)='[2,\"change\",'");
            let mut q = c.prepare(&sql)?;
            let rows = q.query_map([at], |r| Ok((r.get(0)?, r.get(1)?)))?;
            for (entry, payload) in rows.collect::<rusqlite::Result<Vec<(String, Vec<u8>)>>>()? {
                let event: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
                let signer = if event[11].is_string() { &event[11] } else { &event[4] };
                if *signer == by {
                    c.execute(&format!("DELETE FROM {table} WHERE {id}=?1"), [entry])?;
                }
            }
        }
    }
    Ok(())
}
fn chain_part(c: &Connection, person: &Key, from: &str, event: &[Value]) -> Result<bool> {
    let Some(chain) = gather(c, &format!("{CHAIN}.{from}"), event)? else { return Ok(false) };
    devices::merge_friend_chain(c, &chain, person).map(|m| m == devices::ChainMerge::Changed).map_err(|_| INVALID)
}
/// Keeps `id,part,of,bytes` under `key` until all are here: then what they are together.
pub(super) fn gather(c: &Connection, key: &str, event: &[Value]) -> Result<Option<Vec<u8>>> {
    let [id, part, of, bytes] = event else { return Err(INVALID) };
    let id = id.as_str().filter(|id| id.len() == 16).ok_or(INVALID)?;
    let of = of.as_u64().filter(|of| (1..=PARTS as u64).contains(of)).ok_or(INVALID)? as usize;
    let part = part.as_u64().filter(|n| *n < of as u64).ok_or(INVALID)? as usize;
    let bytes = bytes.as_str().filter(|b| b.len() <= 2 * PART).ok_or(INVALID)?;
    let held: Option<String> = c.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional()?;
    let mut held: Vec<Value> = held.and_then(|h| serde_json::from_str(&h).ok()).unwrap_or_default();
    let same = |h: &Value| h["id"] == id && h["parts"].as_array().is_some_and(|p| p.len() == of);
    let mut list = match held.iter().position(same) {
        Some(at) => held.remove(at),
        None => json!({ "id": id, "parts": vec![Value::Null; of] }),
    };
    list["parts"][part] = json!(bytes);
    let all: Option<String> = list["parts"].as_array().ok_or(INVALID)?.iter().map(Value::as_str).collect();
    if all.is_none() {
        held.push(list);
        held.drain(..held.len().saturating_sub(UNFINISHED));
    }
    c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [key, &Value::Array(held).to_string()])?;
    let Some(all) = all else { return Ok(None) };
    let all = hex::decode(all).map_err(|_| INVALID)?;
    (hex::encode(&Sha256::digest(&all)[..8]) == id).then_some(Some(all)).ok_or(INVALID)
}
/// `[2,"devices",group,0|1,time]`: what the creator said last holds.
pub(super) fn heard(c: &Connection, gid: &str, full: &Value, at: &Value) -> Result<()> {
    let full = full.as_i64().filter(|n| (0..=1).contains(n)).ok_or(INVALID)? == 1;
    let at = soon(at.as_i64().filter(|at| *at > 0).ok_or(INVALID)?);
    if at >= said(c, gid)?.1 {
        say(c, gid, full, at)?;
    }
    Ok(())
}
/// Reactions and edits: whoever takes several devices takes those too.
pub(super) fn takes_changes(c: &Connection, root: &Key) -> Result<bool> {
    Ok(takes_group_changes(c, root) || knows(c, root)?)
}

// ---- whose device ----

fn vouched_words(name: &Key, device: &Key) -> Vec<u8> {
    [name.as_slice(), device.as_slice()].concat()
}
fn left(c: &Connection, root: &Key) -> Result<Vec<Key>> {
    let mut q =
        c.prepare("SELECT device_pk FROM chain_devices WHERE root_pk=?1 AND state=1 ORDER BY added_at,device_pk")?;
    let all = q.query_map([root], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(all)
}
/// `[[device,signer,signature],…]` from this device to the one the person is known by. None: that one has not given
/// its word yet.
fn word(c: &Connection, name: &Key, device: &Key) -> Result<Option<Vec<Value>>> {
    let (mut links, mut at) = (vec![], *device);
    while at != *name {
        let sql = "SELECT signer,signature FROM group_vouch WHERE device=?1 AND name=?2";
        let held: Option<(Key, Vec<u8>)> =
            c.query_row(sql, params![at, name], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((signer, signature)) = held.filter(|_| links.len() < DEPTH) else { return Ok(None) };
        links.push(json!([hex::encode(at), hex::encode(signer), hex::encode(signature)]));
        at = signer;
    }
    Ok(Some(links))
}
/// The key that members who are no friends know this person by: their first device's. Was that one removed before it
/// gave its word for any device left, one of those stands in, with its own key: to these members it is somebody new,
/// because nothing could prove to them that it is not.
pub(super) fn name(c: &Connection) -> Result<Key> {
    let root = own(c)?;
    if !devices::is_revoked_device(c, &root)? {
        return Ok(root);
    }
    let left = left(c, &root)?;
    for device in &left {
        if word(c, &root, device)?.is_some() {
            return Ok(root);
        }
    }
    // The oldest, so that all of the person's devices say the same.
    let mut q = c.prepare(
        "SELECT DISTINCT d.device_pk FROM group_vouch v JOIN chain_devices d ON d.device_pk=v.name
         WHERE d.root_pk=?1 ORDER BY d.added_at,d.device_pk",
    )?;
    for name in q.query_map([root], |r| r.get(0))?.collect::<rusqlite::Result<Vec<Key>>>()? {
        for device in &left {
            if word(c, &name, device)?.is_some() {
                return Ok(name);
            }
        }
    }
    left.first().copied().ok_or(INVALID)
}
/// Whose key that is: the person's first, where their devices are known. A removed one's still is theirs.
pub(super) fn person(c: &Connection, key: &Key) -> Result<Key> {
    let sql = "SELECT root_pk FROM chain_devices WHERE device_pk=?1";
    Ok(c.query_row(sql, [key], |r| r.get(0)).optional()?.unwrap_or(*key))
}
/// Whether others can tell that this device is the person's.
pub(super) fn vouched(c: &Connection) -> Result<bool> {
    let me = Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)?;
    Ok(word(c, &name(c)?, &me)?.is_some())
}
/// This device gives its word for the person's others that have none yet, once it has one itself.
pub(crate) fn vouch(c: &Connection, identity: &Identity) -> Result<()> {
    if !installed(c) || removed(c)? {
        return Ok(());
    }
    let (me, root) = (identity.public_key(), own(c)?);
    let name = name(c)?;
    if word(c, &name, &me)?.is_none() {
        return Ok(());
    }
    for device in left(c, &root)? {
        if word(c, &name, &device)?.is_none() {
            let signature = identity.sign(&vouched_words(&name, &device), VOUCH_DOMAIN);
            keep_vouch(c, &name, &device, &me, &signature)?;
            let value = json!([hex::encode(me), hex::encode(signature), hex::encode(name)]);
            tell(c, &format!("gd/v/{}", hex::encode(device)), Some(&value))?;
        }
    }
    Ok(())
}
fn keep_vouch(c: &Connection, name: &Key, device: &Key, signer: &Key, signature: &[u8; 64]) -> Result<()> {
    let sql = "INSERT OR REPLACE INTO group_vouch(device,name,signer,signature) VALUES(?1,?2,?3,?4)";
    c.execute(sql, params![device, name, signer, signature.as_slice()])?;
    Ok(())
}
/// Another of the person's devices gave its word. Only one that others can follow counts, and none replaces such a one. A
/// device may be known by several names: the word of the first one can come long after another stood in ([`name`]).
/// False: the word for the signer is not here yet.
fn take_vouch(c: &Connection, device: &Value, value: &Value) -> Result<bool> {
    let (Ok(device), Ok(signer), Ok(signature), Ok(by)) = (
        owner::bytes::<32>(device),
        owner::bytes::<32>(&value[0]),
        owner::bytes::<64>(&value[1]),
        owner::bytes::<32>(&value[2]),
    ) else {
        return Ok(true);
    };
    let root = own(c)?;
    for key in [&device, &signer, &by] {
        let state = "SELECT state FROM chain_devices WHERE device_pk=?1";
        let void = c.query_row(state, [key], |r| r.get::<_, i64>(0)).optional()? == Some(3);
        if person(c, key)? != root || void {
            return Ok(true);
        }
    }
    if !verify(&signature, &vouched_words(&by, &device), VOUCH_DOMAIN, &signer) || word(c, &by, &device)?.is_some() {
        return Ok(true);
    }
    if word(c, &by, &signer)?.is_none() {
        return Ok(false);
    }
    keep_vouch(c, &by, &device, &signer, &signature)?;
    Ok(true)
}

/// Who signed: the device the person is known by, or another of theirs.
pub(super) struct Signer {
    pub device: Option<Key>,
    pub proof: Value,
}
/// `event`, which names its author by [`name`], signed by this device: as every app knows it from that one, else with
/// whose device it is.
pub(super) fn sign(c: &Connection, identity: &Identity, mut event: Vec<Value>, domain: &str) -> Result<Vec<Value>> {
    let (me, name) = (identity.public_key(), name(c)?);
    if Store::read_identity(c)? != Some(me) {
        return Err(StoreError::IdentityMismatch);
    }
    if me == name {
        let signature = identity.sign(Value::Array(event.clone()).to_string().as_bytes(), domain);
        event.push(json!(hex::encode(signature)));
        return Ok(event);
    }
    let proof = word(c, &name, &me)?.ok_or(StoreError::Stale)?;
    let words = event.len();
    event.push(json!(hex::encode(me)));
    let signature = identity.sign(Value::Array(event.clone()).to_string().as_bytes(), domain);
    event.insert(words, json!(hex::encode(signature)));
    event.push(Value::Array(proof));
    Ok(event)
}
/// Checks `event`, whose first `words` values are signed for the person known as `named`: by that device, or by the
/// one it names, for which that one gave its word. Who knows the person's list of devices goes by that as well: the
/// creator always does, and takes nothing from a device that is not theirs now. `late`: what a removed device wrote before
/// its removal is taken.
pub(super) fn check(
    c: &Connection,
    gid: &str,
    named: &Key,
    event: &[Value],
    words: usize,
    domain: &str,
    sent: f64,
    late: bool,
) -> Result<Signer> {
    if owner::bytes::<32>(&event[4])? != *named {
        return Err(INVALID);
    }
    let signer = signs(event, words, domain)?;
    let by = signer.device.unwrap_or(*named);
    let creator = owner::creator(c, gid)? == own(c)?;
    if let Some(at) = gone_since(c, &by)? {
        // Written before, and only now here: the creator had it in time. They would have to be in it together to
        // say so of anything newer.
        if creator || !late || sent >= at || unix_now() > at + LATE {
            return Err(INVALID);
        }
    }
    let author = person(c, named)?;
    let listed = "SELECT EXISTS(SELECT 1 FROM chain_devices WHERE root_pk=?1)";
    if (creator || c.query_row(listed, [author], |r| r.get(0))?) && person(c, &by)? != author {
        // A new device of theirs, or none of theirs: their own list says so when it comes.
        return Err(StoreError::Invalid(LATER));
    }
    Ok(signer)
}
/// Who signed it, in the name of whom it says (`event[4]`).
pub(super) fn signs(event: &[Value], words: usize, domain: &str) -> Result<Signer> {
    let named = owner::bytes::<32>(event.get(4).ok_or(INVALID)?)?;
    let signature = owner::bytes::<64>(event.get(words).ok_or(INVALID)?)?;
    let mut signed = event[..words].to_vec();
    let by = match event.len() - words {
        1 => named,
        3 => {
            signed.push(event[words + 1].clone());
            owner::bytes::<32>(&event[words + 1])?
        }
        _ => return Err(INVALID),
    };
    if !verify(&signature, Value::Array(signed).to_string().as_bytes(), domain, &by) {
        return Err(INVALID);
    }
    if event.len() - words == 1 {
        return Ok(Signer { device: None, proof: Value::Null });
    }
    let proof = event[words + 2].clone();
    if by == named || !follows(&named, &by, &proof)? {
        return Err(INVALID);
    }
    Ok(Signer { device: Some(by), proof })
}
/// When the person removed that device; it counts from the start where nobody knows when.
pub(super) fn gone_since(c: &Connection, device: &Key) -> Result<Option<f64>> {
    let sql = "SELECT coalesce(revoked_at,0) FROM chain_devices WHERE device_pk=?1 AND state<>1";
    Ok(c.query_row(sql, [device], |r| r.get(0)).optional()?)
}
/// What the creator has from a member goes on to the others, unless it came after that device was removed.
pub(super) fn in_time(c: &Connection, device: &Key, came: f64) -> Result<bool> {
    Ok(gone_since(c, device)?.is_none_or(|at| came < at))
}
fn follows(named: &Key, device: &Key, proof: &Value) -> Result<bool> {
    let mut at = *device;
    for link in proof.as_array().filter(|p| p.len() <= DEPTH).ok_or(INVALID)? {
        let signer = owner::bytes::<32>(&link[1])?;
        let good = at != *named
            && owner::bytes::<32>(&link[0])? == at
            && verify(&owner::bytes::<64>(&link[2])?, &vouched_words(named, &at), VOUCH_DOMAIN, &signer);
        if !good {
            return Ok(false);
        }
        at = signer;
    }
    Ok(at == *named)
}

// ---- the person's other devices ----

pub(super) fn elsewhere(token: Option<&str>) -> Option<bool> {
    let token = token?;
    token.starts_with(ARRIVED).then_some(true).or_else(|| token.starts_with(ELSEWHERE).then_some(false))
}

/// What the person's other devices have not been told yet: names and values, the oldest first.
pub(crate) fn unshared(c: &Connection) -> Result<Vec<(String, Vec<u8>)>> {
    if !installed(c) {
        return Ok(vec![]);
    }
    // The person's own posts that everybody has by now.
    if super::installed(c)? {
        let wire = if owner::available(c)? {
            "coalesce((SELECT wire FROM group_posts p WHERE p.gid=substr(w.name,6,32) AND p.mid=substr(w.name,39)),substr(w.name,39))"
        } else {
            "substr(w.name,39)"
        };
        let more = if owner::available(c)? {
            format!("AND NOT EXISTS(SELECT 1 FROM group_dispatch d WHERE d.wire={wire})")
        } else {
            String::new()
        };
        c.execute(
            &format!(
                "UPDATE group_own AS w SET state=0 WHERE state=2 {more}
                 AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.item_id={wire} AND o.kind=?1 AND o.state<>?2)"
            ),
            params![OutboxKind::Group as i64, OutboxState::Delivered as i64],
        )?;
    }
    let mut q = c.prepare("SELECT name,value FROM group_own WHERE state=0 ORDER BY rowid LIMIT 400")?;
    let rows = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, Option<Vec<u8>>)>>>()?;
    let mut out = vec![];
    for (name, value) in rows {
        match value.map_or_else(|| said_now(c, &name), |v| Ok(Some(v)))? {
            Some(value) => out.push((name, value)),
            None => mark(c, &name)?,
        }
    }
    Ok(out)
}
fn mark(c: &Connection, name: &str) -> Result<()> {
    c.execute("UPDATE group_own SET state=?2,value=NULL WHERE name=?1", params![name, TOLD])?;
    Ok(())
}
pub(crate) fn mark_shared(c: &Connection, told: &[(String, Vec<u8>)]) -> Result<()> {
    crate::store::sync_log::atomically(c, |c| told.iter().try_for_each(|(name, _)| mark(c, name)))
}
fn said_now(c: &Connection, name: &str) -> Result<Option<Vec<u8>>> {
    let parts: Vec<&str> = name.split('/').collect();
    let value = match parts[..] {
        ["gd", "pic", gid] => return about::picture_value(c, gid),
        ["gd", "t", gid] => thread_value(c, gid)?,
        ["gd", "m", gid, root] => c
            .query_row(
                "SELECT root,answer FROM group_members WHERE gid=?1 AND substr(lower(hex(root)),1,40)=?2",
                params![gid, root],
                |r| Ok(json!({ "root": hex::encode(r.get::<_, Key>(0)?), "answer": r.get::<_, i64>(1)? })),
            )
            .optional()?,
        ["gd", "h", gid, post] => post_value(c, gid, post)?,
        ["gd", "p", gid, digit] => mentions::shelf(c, gid, digit)?,
        ["gd", "d", ..] => Some(json!(1)),
        _ => None,
    };
    Ok(value.map(|v| v.to_string().into_bytes()))
}
fn thread_value(c: &Connection, gid: &str) -> Result<Option<Value>> {
    let sql = "SELECT title,owner,updated FROM group_threads WHERE gid=?1";
    let row: Option<(String, Key, f64)> =
        c.query_row(sql, [gid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let Some((title, owner, updated)) = row else { return Ok(None) };
    let mut value = json!({ "title": title, "owner": hex::encode(owner), "updated": updated });
    if owner::managed(c, gid)? {
        let sql = "SELECT invited FROM group_distribution WHERE gid=?1";
        // Fewer are there only once somebody went, which is told besides; an earlier app takes no group of two.
        value["invited"] = json!(c.query_row(sql, [gid], |r| r.get::<_, i64>(0))?.max(3));
    } else {
        let mut q = c.prepare("SELECT root FROM group_members WHERE gid=?1")?;
        let all = q.query_map([gid], |r| Ok(hex::encode(r.get::<_, Key>(0)?)))?;
        value["members"] = json!(all.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    let sql = "SELECT answer FROM group_members WHERE gid=?1 AND conv IS NULL";
    value["mine"] = json!(c.query_row(sql, [gid], |r| r.get::<_, i64>(0)).optional()?.unwrap_or(0));
    Ok(Some(value))
}
fn post_value(c: &Connection, gid: &str, post: &str) -> Result<Option<Value>> {
    let sql = "SELECT sender,body,sent,pos,mid FROM group_history WHERE gid=?1 AND post=?2 AND body!=''";
    let row: Option<(Key, String, f64, f64, String)> = c
        .query_row(sql, params![gid, post], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .optional()?;
    let Some((sender, body, sent, pos, mid)) = row else { return Ok(None) };
    let gone = body == changes::GONE;
    let text = if gone { String::new() } else { changes::first_words(c, gid, &sender, &mid, body)? };
    let mut value =
        json!({ "mid": mid, "sender": hex::encode(sender), "text": text, "sent": sent, "at": pos, "gone": gone });
    if owner::available(c)? {
        let sql = "SELECT alias,signature,device,proof,named FROM group_posts WHERE gid=?1 AND sender=?2 AND mid=?3";
        let post: Option<(String, String, Option<Key>, Option<String>, Option<Key>)> = c
            .query_row(sql, params![gid, sender, mid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .optional()?;
        if let Some((alias, signature, device, proof, named)) = post {
            value["alias"] = json!(alias);
            value["signature"] = json!(signature);
            value["device"] = json!(device.map(hex::encode));
            value["proof"] = json!(proof);
            value["named"] = json!(named.map(hex::encode));
            files::tell(c, gid, &sender, &mid, &mut value)?;
        }
    }
    Ok(Some(value))
}

/// One of the person's other devices told this. False: it needs something that is not here yet.
pub(crate) fn from_sibling(c: &Connection, name: &str, value: &[u8]) -> Result<bool> {
    if !super::installed(c)? {
        super::install(c)?;
    }
    if let Some(gid) = name.strip_prefix("gd/pic/").filter(|gid| valid_id(gid)) {
        let here = "SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1)";
        if !c.query_row(here, [gid], |r| r.get::<_, bool>(0))? {
            return Ok(false);
        }
        about::picture_from_sibling(c, gid, value)?;
        return Ok(true);
    }
    let Ok(value) = serde_json::from_slice::<Value>(value) else { return Ok(true) };
    let parts: Vec<&str> = name.split('/').collect();
    let here = |gid: &str| -> Result<bool> {
        Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1)", [gid], |r| r.get(0))?)
    };
    if !fits(name, &value) {
        return Ok(true);
    }
    let done = match parts[..] {
        ["gd", "a", device] => {
            let device = owner::bytes::<32>(&json!(device));
            if let Ok(device) = device {
                c.execute("INSERT OR IGNORE INTO group_able(device) VALUES(?1)", [device])?;
            }
            true
        }
        ["gd", "l", device] => {
            files::level_from_sibling(c, &json!(device), &value)?;
            true
        }
        ["gd", "v", device] => take_vouch(c, &json!(device), &value)?,
        ["gd", "t", gid] if valid_id(gid) => here(gid)? || take_thread(c, gid, &value)?,
        ["gd", "k", ..] => {
            let Ok(root) = owner::bytes::<32>(&value[0]) else { return Ok(true) };
            if conversation(c, &root)?.is_none() {
                return Ok(false);
            }
            if let Some(part) = value.as_array().filter(|v| v.len() == 5) {
                chain_part(c, &root, &format!("own.{}", hex::encode(root)), &part[1..]).or_else(invalid)?;
            }
            // This device tells the list itself, when it was news here.
            return Ok(true);
        }
        ["gd", "x"] => {
            let at = value["at"].as_f64().unwrap_or(0.0).min(unix_now() + 300.0);
            clear_through(c, at)?;
            true
        }
        ["gd", "x", gid] if valid_id(gid) => {
            if !here(gid)? {
                return Ok(false);
            }
            let lines = value["lines"].as_f64().unwrap_or(0.0) > lines_cleared(c, gid)?;
            let newer = |(at, _)| value["at"].as_f64().is_some_and(|told| told > at || told == at && lines);
            if cleared_here(c, gid)?.is_none_or(newer) {
                clear_group(c, gid, &value)?;
            }
            true
        }
        // What this device has already, or newer, it tells itself.
        ["gd", "c", _] => match value["g"].as_str() {
            Some(gid) if valid_id(gid) && !here(gid)? => false,
            Some(gid) if valid_id(gid) && changes::from_sibling(c, gid, &value).or_else(invalid)? => true,
            _ => return Ok(true),
        },
        [_, _, gid, ..] if !valid_id(gid) => true,
        ["gd", "f", gid] => {
            let (full, at) = (value["full"] == true, soon_own(c, gid, value["at"].as_i64().unwrap_or(0))?);
            if at <= said(c, gid)?.1 {
                return Ok(true);
            }
            say(c, gid, full, at)?;
            true
        }
        ["gd", "r", gid, _] => {
            let seen: Vec<String> = serde_json::from_value(value["seen"].clone()).unwrap_or_default();
            keep_seen(c, gid, &seen)?;
            true
        }
        [_, _, gid, ..] if !here(gid)? => false,
        ["gd", "n", gid] => {
            about::title_from_sibling(c, gid, &value)?;
            true
        }
        ["gd", "m", gid, _] => take_member(c, gid, &value)?,
        ["gd", "w", gid, ..] => members::from_sibling(c, gid, &value)?,
        ["gd", "p", gid, digit] => {
            if !mentions::from_sibling(c, gid, digit, &value)? {
                // This device tells it with what it knows besides.
                return Ok(true);
            }
            true
        }
        ["gd", "h", gid, _] => {
            let new = take_post(c, gid, &value)?;
            files::from_sibling(c, gid, &value)?;
            if !new {
                return Ok(true);
            }
            true
        }
        ["gd", "d", gid, mid] => {
            let (from, to) = (format!("{ELSEWHERE}{mid}"), format!("{ARRIVED}{mid}"));
            // The post itself may still be on its way here.
            let known = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND mid=?2)";
            c.execute("UPDATE group_history SET token=?2 WHERE gid=?3 AND token=?1", params![from, to, gid])?;
            c.query_row(known, params![gid, mid], |r| r.get(0))?
        }
        _ => true,
    };
    if done {
        mark_told(c, name)?;
        let here = name_here(c, name, &value)?;
        if here != name {
            mark_told(c, &here)?;
        }
    }
    Ok(done)
}
/// Whether an event of the person's other device is called what it tells of: it is undone by that name.
fn fits(name: &str, value: &Value) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    match parts[..] {
        ["gd", "m", _, root] => value["root"].as_str().is_some_and(|key| key.get(..40) == Some(root)),
        ["gd", "w", gid, _] => members::is_named(gid, value, name),
        ["gd", "h", gid, _] => owner::bytes::<32>(&value["sender"])
            .is_ok_and(|sender| value["mid"].as_str().is_some_and(|mid| post_name(gid, &sender, mid) == name)),
        ["gd", "c", _] => value["g"].as_str().is_some_and(|gid| change_name(gid, value) == name),
        _ => true,
    }
}
/// What this device calls the same: it may know whose device that is.
fn name_here(c: &Connection, name: &str, value: &Value) -> Result<String> {
    let whose = |key: &Value| -> Result<Value> {
        Ok(owner::bytes::<32>(key).map_or(Ok(key.clone()), |key| person(c, &key).map(|key| json!(hex::encode(key))))?)
    };
    let parts: Vec<&str> = name.split('/').collect();
    Ok(match parts[..] {
        ["gd", "h", gid, _] => match (owner::bytes::<32>(&whose(&value["sender"])?), value["mid"].as_str()) {
            (Ok(sender), Some(mid)) => post_name(gid, &sender, mid),
            _ => name.to_owned(),
        },
        ["gd", "c", _] if value["v"].is_array() => {
            let mut value = value.clone();
            value["by"] = whose(&value["by"])?;
            value["v"][1] = whose(&value["v"][1])?;
            change_name(value["g"].as_str().unwrap_or(""), &value)
        }
        _ => name.to_owned(),
    })
}

fn invalid(error: StoreError) -> Result<bool> {
    if matches!(error, StoreError::Invalid(_)) {
        Ok(false)
    } else {
        Err(error)
    }
}

/// The conversation this device has with them. None: they are not in its list yet.
pub(super) fn conversation(c: &Connection, root: &Key) -> Result<Option<String>> {
    let sql = "SELECT conversation_id FROM friends WHERE identity_pk=?1 AND conversation_id<>?2";
    Ok(c.query_row(sql, params![root, YOU], |r| r.get(0)).optional()?)
}
fn take_thread(c: &Connection, gid: &str, value: &Value) -> Result<bool> {
    let me = own(c)?;
    let (Some(title), Ok(owner)) =
        (value["title"].as_str().filter(|t| valid_title(t)), owner::bytes::<32>(&value["owner"]))
    else {
        return Ok(true);
    };
    let mut members = vec![];
    let all = value["members"].as_array().cloned().unwrap_or_else(|| vec![value["owner"].clone()]);
    for root in &all {
        let Ok(root) = owner::bytes::<32>(root) else { return Ok(true) };
        if root != me {
            let Some(conv) = conversation(c, &root)? else { return Ok(false) };
            members.push((root, conv));
        }
    }
    // What could not be shown is no group.
    let managed = value["invited"].as_i64();
    let fits = match managed {
        Some(invited) => invited >= 3,
        None => {
            (2..=7).contains(&members.len()) && all.contains(&json!(hex::encode(me))) && all.contains(&value["owner"])
        }
    };
    let distinct: std::collections::BTreeSet<&Key> = members.iter().map(|(root, _)| root).collect();
    if !fits || distinct.len() != members.len() {
        return Ok(true);
    }
    let total: i64 = c.query_row("SELECT count(*) FROM group_threads", [], |r| r.get(0))?;
    if total >= 4 * LIMIT {
        // It waits: some of those may go again.
        return Ok(false);
    }
    let updated = value["updated"].as_f64().unwrap_or(0.0).min(unix_now());
    c.execute(
        "INSERT INTO group_threads(gid,title,owner,updated) VALUES(?1,?2,?3,?4)",
        params![gid, title, owner, updated],
    )?;
    let add = "INSERT OR IGNORE INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,?4)";
    c.execute(add, params![gid, me, None::<String>, value["mine"].as_i64().unwrap_or(0).signum()])?;
    if let Some(invited) = managed {
        c.execute("INSERT INTO group_distribution VALUES(?1,?2)", params![gid, invited])?;
    }
    for (root, conv) in members {
        // Their answer may have come here before the group did.
        let early = "SELECT answer FROM group_early WHERE gid=?1 AND sender=?2";
        let early: Option<i64> = c.query_row(early, params![gid, root], |r| r.get(0)).optional()?;
        let answer = if root == owner { 1 } else { early.unwrap_or(0) };
        c.execute(add, params![gid, root, conv, answer])?;
        if managed.is_some() {
            owner::append(c, gid, &root)?;
        }
    }
    c.execute("DELETE FROM group_early WHERE gid=?1", [gid])?;
    track_read(c, gid)?;
    Ok(true)
}
fn take_member(c: &Connection, gid: &str, value: &Value) -> Result<bool> {
    let (Ok(root), Some(answer)) = (owner::bytes::<32>(&value["root"]), value["answer"].as_i64()) else {
        return Ok(true);
    };
    let me = own(c)?;
    let sql = "SELECT answer FROM group_members WHERE gid=?1 AND root=?2";
    let held: Option<i64> = c.query_row(sql, params![gid, root], |r| r.get(0)).optional()?;
    if members::counted(c, gid, &root)? {
        // Said for earlier apps, of which more is known.
        return Ok(true);
    }
    if held.is_none() {
        // Without distribution, a group's members never change.
        if !owner::managed(c, gid)? {
            return Ok(true);
        }
        let Some(conv) = conversation(c, &root)? else { return Ok(false) };
        let add = "INSERT OR IGNORE INTO group_members(gid,root,conv,answer) VALUES(?1,?2,?3,0)";
        c.execute(add, params![gid, root, conv])?;
    }
    if answer == 0 || held.is_some_and(|held| held != 0) {
        return Ok(true);
    }
    if answer > 0 && root != me && owner::managed(c, gid)? {
        owner::append(c, gid, &root)?;
    }
    let sql = "UPDATE group_members SET answer=?1 WHERE gid=?2 AND root=?3";
    c.execute(sql, params![answer.signum(), gid, root])?;
    Ok(true)
}
/// Whether it was new here.
fn take_post(c: &Connection, gid: &str, value: &Value) -> Result<bool> {
    let Some(mid) = value["mid"].as_str().filter(|mid| valid_id(mid)) else { return Ok(false) };
    let Ok(sender) = owner::bytes::<32>(&value["sender"]) else { return Ok(false) };
    let named = owner::bytes::<32>(&value["named"]).ok().or(Some(sender));
    let (told, sender) = (sender, person(c, &sender)?);
    let named = named.filter(|named| *named != sender);
    let (gone, text) = (value["gone"] == true, value["text"].as_str().unwrap_or(""));
    if !gone && !valid_text(text) {
        return Ok(false);
    }
    let known = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3)";
    if c.query_row(known, params![gid, sender, mid], |r| r.get(0))? {
        return Ok(false);
    }
    let sent = value["sent"].as_f64().unwrap_or(0.0);
    let pos = value["at"].as_f64().unwrap_or(sent).min(unix_now());
    // The device that told it did not know yet whose it is.
    if told != sender && !credible(c, &told, sent, pos)? {
        return Ok(false);
    }
    let cleared: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key=?1", [CLEARED], |r| r.get(0)).optional()?;
    let cleared = cleared.and_then(|at| at.parse::<f64>().ok());
    let cleared = cleared.into_iter().chain(cleared_here(c, gid)?.map(|(at, _)| at)).reduce(f64::max);
    let body = match cleared {
        Some(at) if pos <= at => "",
        _ if gone => changes::GONE,
        _ => text,
    };
    let token = (sender == own(c)?).then(|| format!("{ELSEWHERE}{mid}"));
    remember(c, gid, &sender, mid, body, sent, token.as_deref(), pos)?;
    if owner::managed(c, gid)? {
        c.execute(
            "INSERT OR IGNORE INTO group_posts(wire,gid,sender,mid,alias,signature,targets,device,proof,named)
             VALUES(?1,?2,?3,?4,?5,?6,0,?7,?8,?9)",
            params![
                new_identifier(),
                gid,
                sender,
                mid,
                value["alias"].as_str().unwrap_or("Member"),
                value["signature"].as_str().unwrap_or(""),
                owner::bytes::<32>(&value["device"]).ok(),
                value["proof"].as_str(),
                named
            ],
        )?;
    }
    Ok(true)
}
/// The person deleted their history on another device at that time.
fn clear_through(c: &Connection, at: f64) -> Result<()> {
    c.execute("UPDATE group_history SET body='' WHERE body!='' AND pos<=?1", [at])?;
    forget_cleared(c)?;
    c.execute(
        "INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT DO UPDATE SET value=excluded.value
         WHERE CAST(excluded.value AS REAL)>CAST(value AS REAL)",
        params![CLEARED, at.to_string()],
    )?;
    Ok(())
}
/// The words of deleted messages, and what was said about them, leave the log of this person's devices too.
fn forget_cleared(c: &Connection) -> Result<()> {
    let gone = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND post=?2 AND body='')";
    for (gid, value) in changes::all(c)? {
        let post = post_key(&owner::bytes::<32>(&value["v"][1])?, value["v"][2].as_str().unwrap_or(""));
        if c.query_row(gone, params![gid, post], |r| r.get(0))? {
            let name = change_name(&gid, &value);
            forget_events(c, "subject=?2", &name)?;
            if installed(c) {
                c.execute("DELETE FROM group_own WHERE name=?1 AND state<>?2", params![name, TOLD])?;
            }
        }
    }
    changes::clear_gone(c)?;
    let sql = "UPDATE sync_events SET body=NULL WHERE kind=?1 AND body IS NOT NULL AND substr(subject,1,5)='gd/h/'
        AND EXISTS(SELECT 1 FROM group_history h WHERE h.gid=substr(subject,6,32) AND h.post=substr(subject,39) AND h.body='')";
    c.execute(sql, [Kind::Setting as i64])?;
    Ok(())
}

/// What a removed device told after `covered` counts for nothing: whatever is here only by its word goes, and where others
/// told something too, that holds again. What it took away (a history, a message) stays away: it could have done that before.
/// So does a post that reached the person only over it.
pub(crate) fn forget_late(c: &Connection, device: &Key, covered: u64, late: &[(String, Vec<u8>)]) -> Result<()> {
    if !installed(c) || !super::installed(c)? {
        return Ok(());
    }
    let covered = covered.min(i64::MAX as u64) as i64;
    let mut done = std::collections::BTreeSet::new();
    // All of its changes and vouches go before what the others told is put back: the newest would hide it.
    for (name, value) in late {
        let Some(value) = serde_json::from_slice::<Value>(value).ok().filter(|value| fits(name, value)) else {
            continue;
        };
        if name.starts_with("gd/c/") {
            changes::undo(c, &value).or_else(|e| invalid(e).map(drop))?;
        } else if let Some(who) = name.strip_prefix("gd/v/") {
            let sql = "DELETE FROM group_vouch WHERE lower(hex(device))=?1 AND lower(hex(signature))=?2";
            c.execute(sql, params![who, value[1].as_str()])?;
        }
    }
    'words: for (name, value) in late {
        let parts = name.split('/').collect::<Vec<_>>();
        let value: Value = serde_json::from_slice(value).unwrap_or(Value::Null);
        // Each word of its own. One without a value was taken in before that went.
        if !value.is_null() && !fits(name, &value) {
            continue;
        }
        let here = name_here(c, name, &value)?;
        if !done.insert(name) {
            continue;
        }
        let which = "FROM sync_events WHERE subject IN(?3,?4) AND kind=3 AND NOT(author=?1 AND seq>?2)
            AND author NOT IN(SELECT device_pk FROM chain_devices WHERE state=3)";
        let key = params![device, covered, name, here];
        let other: bool = c.query_row(&format!("SELECT EXISTS(SELECT 1 {which})"), key, |r| r.get(0))?;
        let mut q =
            c.prepare(&format!("SELECT subject,body {which} AND body IS NOT NULL ORDER BY lamport,author,seq"))?;
        let left = q.query_map(key, |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        let left: Vec<(String, Vec<u8>)> = left.collect::<rusqlite::Result<Vec<_>>>()?;
        let left: Vec<_> = left.into_iter().filter_map(|(name, body)| Some((name, told_value(&body)?))).collect();
        match parts[..] {
            ["gd", "h", gid, post] if !other => {
                c.execute("DELETE FROM group_history WHERE gid=?1 AND post=?2", params![gid, post])?;
                let (sender, mid) = (owner::bytes::<32>(&value["sender"]).ok(), value["mid"].as_str());
                if let (Some(sender), Some(mid)) = (sender, mid) {
                    let post = post_key(&person(c, &sender)?, mid);
                    c.execute("DELETE FROM group_history WHERE gid=?1 AND post=?2", params![gid, post])?;
                }
            }
            // It was first to tell this device of a post the others tell otherwise.
            ["gd", "h", gid, _] if !left.is_empty() => {
                let (Ok(sender), Some(mid)) = (owner::bytes::<32>(&value["sender"]), value["mid"].as_str()) else {
                    continue;
                };
                let sender = person(c, &sender)?;
                let kept = "SELECT body FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3";
                let kept: Option<String> = c.query_row(kept, params![gid, sender, mid], |r| r.get(0)).optional()?;
                if let Some(body) = kept {
                    let kept = changes::first_words(c, gid, &sender, mid, body)?;
                    let same =
                        |told: &Vec<u8>| serde_json::from_slice::<Value>(told).is_ok_and(|told| told["text"] == kept);
                    if left.iter().any(|(_, told)| same(told)) {
                        continue;
                    }
                }
                for name in [name.as_str(), here.as_str()] {
                    if my_word(c, name)?.is_some() || untold(c, name)? {
                        continue 'words;
                    }
                }
                if owner::available(c)? && owner::genuine(c, gid, &sender, mid)? {
                    continue;
                }
                c.execute(
                    "DELETE FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3",
                    params![gid, sender, mid],
                )?;
                changes::forget_first(c, gid, &sender, mid)?;
            }
            ["gd", "t", gid] if !other => drop(c.execute("DELETE FROM group_threads WHERE gid=?1", [gid])?),
            ["gd", "a", who] if !other => drop(c.execute("DELETE FROM group_able WHERE lower(hex(device))=?1", [who])?),
            ["gd", "l", who] if !other => files::forget_level(c, who)?,
            ["gd", "w", gid, ..] => {
                if !other {
                    members::forget(c, gid, &value)?;
                }
            }
            ["gd", "m", gid, root] => {
                let answers =
                    left.iter().filter_map(|(_, v)| serde_json::from_slice::<Value>(v).ok()?["answer"].as_i64());
                let answer = answers.map(i64::signum).find(|answer| *answer != 0);
                answer_again(c, gid, root, other.then(|| answer.unwrap_or(0)))?;
            }
            ["gd", "f", gid] => drop(c.execute("DELETE FROM meta WHERE key=?1", [told(gid)])?),
            ["gd", "n" | "pic", gid] => about::forget(c, gid, parts[1] == "n")?,
            ["gd", "c" | "v", _] => {}
            _ => continue,
        }
        c.execute("DELETE FROM group_own WHERE name IN(?1,?2)", [name, &here])?;
        for (name, value) in left {
            from_sibling(c, &name, &value)?;
        }
    }
    Ok(())
}
/// What a member said as the events left tell it. None: nobody but the removed device told of them.
fn answer_again(c: &Connection, gid: &str, root: &str, answer: Option<i64>) -> Result<()> {
    let which = "gid=?1 AND substr(lower(hex(root)),1,40)=?2";
    let sql = format!("SELECT root,answer,conv IS NULL FROM group_members WHERE {which}");
    let held: Option<(Key, i64, bool)> =
        c.query_row(&sql, [gid, root], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let Some((key, held, me)) = held else { return Ok(()) };
    if members::counted(c, gid, &key)? {
        return Ok(());
    }
    if !owner::managed(c, gid)? {
        let sql = format!(
            "UPDATE group_members SET answer=?3 WHERE {which} AND root<>(SELECT owner FROM group_threads WHERE gid=?1)"
        );
        c.execute(&sql, params![gid, root, answer.unwrap_or(0)])?;
        return Ok(());
    }
    if owner::creator(c, gid)? == key {
        return Ok(());
    }
    if held != answer.unwrap_or(0) {
        c.execute(&format!("DELETE FROM group_audience WHERE {which}"), [gid, root])?;
        if answer == Some(1) && !me {
            owner::append(c, gid, &key)?;
        }
    }
    if answer.is_none() && !me {
        c.execute(&format!("DELETE FROM group_members WHERE {which}"), [gid, root])?;
    } else {
        let sql = format!("UPDATE group_members SET answer=?3 WHERE {which}");
        c.execute(&sql, params![gid, root, answer.unwrap_or(0)])?;
    }
    Ok(())
}
