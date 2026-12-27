//! "@name" in a group: who a message means, and whom everybody can mention.
//!
//! Whom the author chose is in the message's ID, which the author picks and signs and every earlier app passes on as it is: a
//! random number, then for each of them the start of a hash of that number and of what the group calls them
//! ([`members::hidden`]). So an earlier app shows the text alone, and none stands between two people who can do this. A
//! message whose words name nobody means nobody, whatever its ID. An edit has an ID of its own, which counts from then on.
//! To whoever does not know the group, every one of these IDs looks random.
//!
//! A guest knows the creator, and who has written. The creator tells those whose apps take it ([`TAKES`]) who else is in.
use super::*;

/// The level ([`files::level`]) of an app that takes the list of members.
pub(super) const TAKES: u8 = 6;
/// People one message can mean.
pub const MOST: usize = 7;
const DOMAIN: &[u8] = b"SZFriends group mention v1\0";
/// Bits of an ID for the people: before them 32 random ones, 12 that check the rest ([`CHECK`]), and 3 for how many.
const ROOM: u32 = 81;
const CHECK: u32 = 12;
const REST: u32 = ROOM + 3;
/// Rows in one event.
const ROWS: usize = 40;

// ---- in the ID ----

fn hash(what: &[u8], nonce: u32, of: &[u8]) -> u128 {
    let all = Sha256::digest([DOMAIN, what, nonce.to_be_bytes().as_slice(), of].concat());
    u128::from_be_bytes(all[..16].try_into().expect("16 of 32 bytes"))
}
fn check(gid: &str, nonce: u32, rest: u128) -> u128 {
    hash(b"check", nonce, &[gid.as_bytes(), rest.to_be_bytes().as_slice()].concat()) >> (128 - CHECK)
}
/// `who` is a hash that depends on the group too.
fn part(nonce: u32, who: &Key, bits: u32) -> u128 {
    hash(b"who", nonce, who) >> (128 - bits)
}
/// An ID that means somebody: its random number, the bits for each of them, and those.
fn parts(gid: &str, id: &str) -> Option<(u32, u32, Vec<u128>)> {
    let id = u128::from_str_radix(id, 16).ok().filter(|_| valid_id(id))?;
    let (nonce, rest) = ((id >> 96) as u32, id & ((1 << REST) - 1));
    let count = (rest >> ROOM) as u32;
    if count == 0 || (id >> REST) & ((1 << CHECK) - 1) != check(gid, nonce, rest) {
        return None;
    }
    let bits = ROOM / count;
    let all = (1..=count).map(|at| (rest >> (ROOM - at * bits)) & ((1 << bits) - 1));
    Some((nonce, bits, all.collect()))
}
fn means(gid: &str, id: &str, who: &Key) -> bool {
    parts(gid, id).is_some_and(|(nonce, bits, all)| all.contains(&part(nonce, who, bits)))
}
/// A new ID that means `who`, and none of the `others`.
fn new_id(gid: &str, who: &[Key], others: &[Key]) -> String {
    let mut id = new_identifier();
    for _ in 0..500 {
        if who.is_empty() {
            if parts(gid, &id).is_none() {
                break;
            }
        } else {
            let nonce = (u128::from_str_radix(&id, 16).unwrap_or(0) >> 96) as u32;
            let (count, bits) = (who.len() as u32, ROOM / who.len() as u32);
            let mut rest = u128::from(count);
            who.iter().for_each(|one| rest = rest << bits | part(nonce, one, bits));
            rest <<= ROOM - bits * count;
            id = format!("{:032x}", u128::from(nonce) << 96 | check(gid, nonce, rest) << REST | rest);
            if !others.iter().any(|one| means(gid, &id, one)) {
                break;
            }
        }
        id = new_identifier();
    }
    id
}

// ---- in the text ----

/// A letter or digit of a script that puts spaces between words.
fn spaced(c: char) -> bool {
    c.is_alphanumeric() && c < '\u{530}'
}
/// Where names may stand in `text`: after each "@" that is not in a quoted line or an e-mail address.
fn places(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| !line.starts_with('>')).flat_map(|line| {
        line.match_indices('@')
            .filter(|(at, _)| !line[..*at].chars().next_back().is_some_and(spaced))
            .map(|(at, _)| &line[at + 1..])
    })
}
/// Who `text` mentions, of `members` (ID, name): after each "@" the longest name that stands there, which
/// means whom the person chose by it, in the order of the text, else its only bearer; of two nobody.
/// Quoted lines and e-mail addresses mention nobody.
pub fn mentions_in(text: &str, members: &[(String, String)], chosen: &Value) -> Vec<Value> {
    let chosen: Vec<(&str, &str)> = chosen
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some((m["id"].as_str()?, m["name"].as_str()?)))
        .filter(|(id, _)| members.iter().any(|(member, _)| member == id))
        .collect();
    let mut names: Vec<&str> = members.iter().map(|(_, name)| name.as_str()).chain(chosen.iter().map(|c| c.1)).collect();
    names.retain(|name| !name.trim().is_empty());
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let mut met: Vec<&str> = vec![];
    let mut found: Vec<(&str, &str)> = vec![];
    for line in text.lines().filter(|line| !line.starts_with('>')) {
        let mut from = 0;
        while let Some(at) = line[from..].find('@').map(|at| from + at) {
            from = at + 1;
            if line[..at].chars().next_back().is_some_and(spaced) {
                continue;
            }
            let rest = &line[from..];
            let fits = |name: &&&str| {
                rest.strip_prefix(**name).is_some_and(|after| {
                    !(name.chars().next_back().is_some_and(spaced) && after.chars().next().is_some_and(spaced))
                })
            };
            let Some(name) = names.iter().find(fits).copied() else { continue };
            from += name.len();
            let before = met.iter().filter(|m| **m == name).count();
            met.push(name);
            let picks: Vec<&str> = chosen.iter().filter(|c| c.1 == name).map(|c| c.0).collect();
            match picks.get(before).or(picks.last()) {
                Some(id) => found.push((id, name)),
                None => {
                    let mut named = members.iter().filter(|m| m.1 == name);
                    if let (Some(member), None) = (named.next(), named.next()) {
                        found.push((&member.0, name));
                    }
                }
            }
        }
    }
    let mut all: Vec<Value> = vec![];
    for (id, name) in found {
        if all.len() < 50 && !all.iter().any(|m| m["id"] == id) {
            all.push(json!({"id":id,"name":name}));
        }
    }
    all
}

// ---- writing ----

/// Somebody else in a group, as this person sees them.
struct Person {
    /// `conversation_id` in the group's views.
    id: String,
    name: String,
    /// What they call themselves, where `name` has a number after it.
    alias: Option<String>,
    who: Key,
}
/// Everybody else who is in it, as far as this person knows.
fn people(c: &Connection, gid: &str) -> Result<Vec<Person>> {
    let mut q = c.prepare(&format!(
        "SELECT m.root,m.conv,{} FROM group_members m LEFT JOIN friends f ON m.conv=f.conversation_id AND m.root=f.identity_pk
         WHERE m.gid=?1 AND m.answer=1 AND m.conv IS NOT NULL",
        friend_name()
    ))?;
    let rows = q.query_map([gid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let mut all = vec![];
    for (root, id, name) in rows.collect::<rusqlite::Result<Vec<(Key, String, Option<String>)>>>()? {
        let who = members::hidden(gid, &called(c, gid, &root)?);
        all.push(Person { id, name: name.unwrap_or_else(|| "Friend".into()), alias: None, who });
    }
    all.extend(guests(c, gid)?);
    Ok(all)
}
/// The key the others know a member by, who may not go by their first device's ([`own::name`]).
fn called(c: &Connection, gid: &str, root: &Key) -> Result<Key> {
    if !owner::managed(c, gid)? {
        return Ok(*root);
    }
    let sql = "SELECT p.named FROM group_posts p JOIN group_history h USING(gid,sender,mid)
        WHERE p.gid=?1 AND p.sender=?2 ORDER BY h.seq DESC LIMIT 1";
    let named: Option<Option<Key>> = c.query_row(sql, params![gid, root], |r| r.get(0)).optional()?;
    Ok(named.flatten().unwrap_or(*root))
}
/// The ID for a new message or edit that reads `text`: it means whom that names, `chosen` (`[{conversation_id, name}]`) first.
pub(super) fn id_for(c: &Connection, gid: &str, text: &str, chosen: &Value) -> Result<String> {
    let all = if places(text).next().is_some() { people(c, gid)? } else { vec![] };
    let chosen: Vec<Value> = chosen
        .as_array()
        .into_iter()
        .flatten()
        .map(|one| json!({"id": one["conversation_id"], "name": one["name"]}))
        .collect();
    let names: Vec<(String, String)> = all
        .iter()
        .flat_map(|p| std::iter::once(&p.name).chain(&p.alias).map(|name| (p.id.clone(), name.clone())))
        .collect();
    let found = mentions_in(text, &names, &Value::Array(chosen));
    let who: Vec<Key> =
        found.iter().filter_map(|m| all.iter().find(|p| m["id"] == p.id.as_str())).map(|p| p.who).take(MOST).collect();
    let others: Vec<Key> = all.iter().map(|p| p.who).filter(|one| !who.contains(one)).collect();
    let mine = own(c)?;
    loop {
        let id = new_id(gid, &who, &others);
        let used = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3)";
        if !c.query_row(used, params![gid, mine, id], |r| r.get::<_, bool>(0))? {
            return Ok(id);
        }
    }
}
/// Whom one of the person's own messages means now, for an app that changes its words without saying.
pub(super) fn kept(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<Value> {
    let id = newest_id(c, gid, sender, mid)?;
    let meant = people(c, gid)?.into_iter().filter(|p| means(gid, &id, &p.who));
    let named = meant.flat_map(|p| {
        let id = p.id;
        std::iter::once(p.name).chain(p.alias).map(move |name| json!({"conversation_id": id, "name": name}))
    });
    Ok(Value::Array(named.collect()))
}

/// `chosen`, then those of `kept` whose names it doesn't say.
pub(super) fn besides(chosen: &Value, kept: Value) -> Value {
    let mut all = chosen.as_array().cloned().unwrap_or_default();
    let said: Vec<Value> = all.iter().map(|one| one["name"].clone()).collect();
    let kept = kept.as_array().cloned().unwrap_or_default();
    all.extend(kept.into_iter().filter(|one| !said.contains(&one["name"])));
    Value::Array(all)
}

// ---- reading ----

/// Of the message, or of its author's newest words.
fn newest_id(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<String> {
    Ok(changes::edit_id(c, gid, sender, mid)?.unwrap_or_else(|| mid.to_owned()))
}
/// What the others may call this person.
fn mine(c: &Connection, gid: &str) -> Result<Vec<Key>> {
    let mut keys = vec![own(c)?];
    keys.extend(own::name(c).ok());
    keys.extend(Store::read_identity(c)?);
    keys.dedup();
    Ok(keys.iter().map(|key| members::hidden(gid, key)).collect())
}
/// Whether a message of somebody else's, which reads `body`, means this person.
pub(super) fn of_me(c: &Connection, gid: &str, sender: &Key, mid: &str, body: &str) -> Result<bool> {
    if places(body).next().is_none() {
        return Ok(false);
    }
    let id = newest_id(c, gid, sender, mid)?;
    Ok(parts(gid, &id).is_some() && mine(c, gid)?.iter().any(|who| means(gid, &id, who)))
}
/// Whether an unread one does.
pub(super) fn waits(c: &Connection, gid: &str) -> Result<bool> {
    let unseen = if own::installed(c) { own::UNSEEN } else { "1" };
    let sql = format!(
        "SELECT h.sender,h.mid,h.body FROM group_history h WHERE h.gid=?1 AND h.seq>
           (SELECT CAST(value AS INTEGER) FROM meta WHERE key='groups.read.'||?1)
         AND h.token IS NULL AND instr(h.body,'@')>0 AND {unseen}"
    );
    let mut q = c.prepare(&sql)?;
    let mut rows = q.query([gid])?;
    while let Some(r) = rows.next()? {
        if of_me(c, gid, &r.get(0)?, &r.get::<_, String>(1)?, &r.get::<_, String>(2)?)? {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Store {
    /// Whether the message in that row means this person.
    pub fn group_post_mentions(&self, seq: i64) -> bool {
        let c = &self.conn;
        let sql = "SELECT gid,sender,mid,body FROM group_history WHERE seq=?1";
        let row = c.query_row(sql, [seq], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
        row.is_ok_and(|(gid, sender, mid, body): (String, Key, String, String)| {
            of_me(c, &gid, &sender, &mid, &body).unwrap_or(false)
        })
    }
    /// Whether what waits in the outbox is a message that means the one it goes to.
    pub fn group_entry_mentions(&self, entry: &OutboxEntry) -> bool {
        let c = &self.conn;
        let meant = || -> Result<bool> {
            let event = owner::payload(c, entry)?;
            let event: Value = serde_json::from_slice(&event).map_err(|_| INVALID)?;
            let event = members::inner(&event);
            let event = if event[1] == "file" { &event[3] } else { event };
            let (id, text) = match (event[0].as_i64(), event[1].as_str()) {
                (Some(1), Some("text")) => (entry.item_id.as_deref(), event[3].as_str()),
                (Some(2), Some("text")) => (event[3].as_str(), event[6].as_str()),
                _ => return Ok(false),
            };
            let (Some(gid), Some(id), Some(text)) = (event[2].as_str(), id, text) else { return Ok(false) };
            if parts(gid, id).is_none() || places(text).next().is_none() {
                return Ok(false);
            }
            let root = friend(c, &entry.conversation_id)?;
            Ok([root, called(c, gid, &root)?].iter().any(|key| means(gid, id, &members::hidden(gid, key))))
        };
        meant().unwrap_or(false)
    }
}

// ---- who is in it, for guests ----

/// Once per start, and with the first list that comes.
pub(super) fn install(c: &Connection) -> Result<()> {
    if installed(c) {
        return Ok(());
    }
    c.execute_batch(
        "CREATE TABLE group_people(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, who BLOB NOT NULL, label TEXT NOT NULL,
           alias TEXT NOT NULL, here INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY(gid,who)) WITHOUT ROWID;
         -- Up to which `at` the creator told a member.
         CREATE TABLE group_people_told(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, root BLOB NOT NULL, at INTEGER NOT NULL,
           PRIMARY KEY(gid,root)) WITHOUT ROWID;
         -- What another of the person's devices told while this one had an earlier app.
         UPDATE sync_events SET applied=0 WHERE kind=3 AND substr(subject,1,5)='gd/p/';",
    )?;
    Ok(())
}
fn installed(c: &Connection) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_people'";
    c.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some()
}
/// One row of the list, as it travels: what the group calls them, the end of their `member-…`, their own name for
/// themselves, whether they are in, and when the creator said so.
struct Row {
    who: Key,
    label: String,
    alias: String,
    here: bool,
    at: i64,
}
impl Row {
    fn json(&self) -> Value {
        json!([hex::encode(self.who), self.label, self.alias, i64::from(self.here), self.at])
    }
    fn read(v: &Value) -> Result<Self> {
        let hex = |s: &&str| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        Ok(Self {
            who: owner::bytes::<32>(&v[0])?,
            label: v[1].as_str().filter(hex).ok_or(INVALID)?.to_owned(),
            alias: v[2].as_str().filter(|a| valid_title(a)).ok_or(INVALID)?.to_owned(),
            here: v[3].as_i64().filter(|n| (0..=1).contains(n)).ok_or(INVALID)? == 1,
            at: v[4].as_i64().filter(|at| *at > 0).ok_or(INVALID)?,
        })
    }
    /// Whether it was news. The newest counts.
    fn keep(&self, c: &Connection, gid: &str) -> Result<bool> {
        let sql = "INSERT INTO group_people(gid,who,label,alias,here,at) VALUES(?1,?2,?3,?4,?5,?6)
            ON CONFLICT DO UPDATE SET label=excluded.label,alias=excluded.alias,here=excluded.here,at=excluded.at
            WHERE (excluded.at,excluded.here,excluded.alias)>(at,here,alias)";
        Ok(c.execute(sql, params![gid, self.who, self.label, self.alias, self.here, self.at])? > 0)
    }
    /// Under which name the person's other devices are told.
    fn shelf(&self, gid: &str) -> String {
        format!("gd/p/{gid}/{}", &hex::encode(self.who)[..1])
    }
}
fn rows(c: &Connection, gid: &str, which: &str, of: &dyn rusqlite::ToSql) -> Result<Vec<Row>> {
    if !installed(c) {
        return Ok(vec![]);
    }
    let mut q = c.prepare(&format!("SELECT who,label,alias,here,at FROM group_people WHERE gid=?1 AND {which}"))?;
    let all = q.query_map(params![gid, of], |r| {
        Ok(Row { who: r.get(0)?, label: r.get(1)?, alias: r.get(2)?, here: r.get(3)?, at: r.get(4)? })
    })?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}
/// The creator's list follows who is in now, and everybody whose app takes it hears what they have not heard.
pub(super) fn tell(c: &Connection, gid: &str) -> Result<Vec<String>> {
    if !owner::managed(c, gid)? || owner::creator(c, gid)? != own(c)? || own::removed(c)? || members::ended(c, gid)? {
        return Ok(vec![]);
    }
    install(c)?;
    let mut q = c.prepare("SELECT root,conv FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL")?;
    let joined = q.query_map([gid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let joined = joined.collect::<rusqlite::Result<Vec<(Key, String)>>>()?;
    let before = rows(c, gid, "?2=?2", &0)?;
    let at = own::next(before.iter().map(|row| row.at).max().unwrap_or(0), false);
    let mut now = std::collections::BTreeMap::new();
    for (root, _) in &joined {
        let known = called(c, gid, root)?;
        let (_, label) = guest_name(gid, &known, "");
        let label = label.trim_start_matches("member-").to_owned();
        let who = members::hidden(gid, &known);
        now.insert(who, Row { who, label, alias: members::alias(c, gid, root)?, here: true, at });
    }
    for old in before {
        match now.get(&old.who) {
            Some(new) if old.here && old.alias == new.alias => drop(now.remove(&old.who)),
            None if old.here => drop(now.insert(old.who, Row { here: false, at, ..old })),
            _ => {}
        }
    }
    for row in now.values() {
        row.keep(c, gid)?;
    }
    // Whoever comes back gets all of it again.
    c.execute(
        "DELETE FROM group_people_told WHERE gid=?1 AND root NOT IN(SELECT root FROM group_members WHERE gid=?1 AND answer=1)",
        [gid],
    )?;
    let mut targets = vec![];
    for (root, conv) in joined {
        if files::level(c, &root)? < TAKES {
            continue;
        }
        let sql = "SELECT at FROM group_people_told WHERE gid=?1 AND root=?2";
        let told: Option<i64> = c.query_row(sql, params![gid, root], |r| r.get(0)).optional()?;
        let new = match told {
            Some(told) => rows(c, gid, "at>?2", &told)?,
            None => rows(c, gid, "here=?2", &1)?,
        };
        let Some(last) = new.iter().map(|row| row.at).max() else { continue };
        for part in new.chunks(ROWS) {
            let part: Vec<Value> = part.iter().map(Row::json).collect();
            members::queue(c, &conv, &new_identifier(), &json!([2, "people", gid, part]))?;
        }
        c.execute("INSERT OR REPLACE INTO group_people_told(gid,root,at) VALUES(?1,?2,?3)", params![gid, root, last])?;
        targets.push(conv);
    }
    Ok(targets)
}
/// `[2,"people",group,rows]` from the creator.
pub(super) fn heard(c: &Connection, gid: &str, all: &Value) -> Result<()> {
    let all = all.as_array().filter(|all| all.len() <= ROWS).ok_or(INVALID)?;
    let all = all.iter().map(Row::read).collect::<Result<Vec<_>>>()?;
    install(c)?;
    let mut shelves = std::collections::BTreeSet::new();
    for mut row in all {
        row.at = own::soon(row.at);
        if row.keep(c, gid)? {
            shelves.insert(row.shelf(gid));
        }
    }
    shelves.iter().try_for_each(|name| own::tell(c, name, None))
}
/// A part of the list, as the person's other devices are told: those whose `who` begins with that digit.
pub(super) fn shelf(c: &Connection, gid: &str, digit: &str) -> Result<Option<Value>> {
    let all = rows(c, gid, "substr(lower(hex(who)),1,1)=?2", &digit)?;
    Ok((!all.is_empty()).then(|| json!({"people": all.iter().map(Row::json).collect::<Vec<_>>()})))
}
/// One of those told it. Whether this device knows no more than that.
pub(super) fn from_sibling(c: &Connection, gid: &str, digit: &str, value: &Value) -> Result<bool> {
    install(c)?;
    for row in value["people"].as_array().into_iter().flatten().filter_map(|row| Row::read(row).ok()) {
        row.keep(c, gid)?;
    }
    let same = shelf(c, gid, digit)?.is_none_or(|here| here == *value);
    if !same {
        own::tell(c, &format!("gd/p/{gid}/{digit}"), None)?;
    }
    Ok(same)
}

/// Whether the creator says this person is in the group now.
pub(super) fn is_here(c: &Connection, gid: &str, root: &Key) -> Result<bool> {
    Ok(rows(c, gid, "who=?2", &members::hidden(gid, root))?.first().is_some_and(|row| row.here))
}
/// The conversations with friends who are in a group somebody else made, as its creator says.
pub(super) fn friends_here(c: &Connection, gid: &str) -> Result<Vec<String>> {
    let here: std::collections::BTreeSet<Key> = rows(c, gid, "here=?2", &1)?.into_iter().map(|row| row.who).collect();
    if here.is_empty() {
        return Ok(vec![]);
    }
    let mut q = c.prepare("SELECT identity_pk,conversation_id FROM friends WHERE relation=2 AND identity_pk IS NOT NULL")?;
    let friends = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(Key, String)>>>()?;
    Ok(friends.into_iter().filter(|(key, _)| here.contains(&members::hidden(gid, key))).map(|(_, conv)| conv).collect())
}

/// The other guests of a group somebody else made: those its creator told of, or with an earlier app of theirs those who
/// have written and not left since.
fn guests(c: &Connection, gid: &str) -> Result<Vec<Person>> {
    if !owner::managed(c, gid)? || owner::creator(c, gid)? == own(c)? {
        return Ok(vec![]);
    }
    let not = [mine(c, gid)?, vec![members::hidden(gid, &owner::creator(c, gid)?)]].concat();
    let mut found: Vec<(Key, String, String)> = rows(c, gid, "here=?2", &1)?
        .into_iter()
        .map(|row| (row.who, format!("member-{}", row.label), row.alias))
        .collect();
    if found.is_empty() {
        let mut q = c.prepare("SELECT DISTINCT sender FROM group_posts WHERE gid=?1")?;
        for key in q.query_map([gid], |r| r.get(0))?.collect::<rusqlite::Result<Vec<Key>>>()? {
            let who = members::hidden(gid, &key);
            if !members::gone(c, gid, &who)? {
                found.push((who, guest_name(gid, &key, "").1, members::alias(c, gid, &key)?));
            }
        }
    }
    found.retain(|(who, ..)| !not.contains(who));
    if found.is_empty() {
        return Ok(vec![]);
    }
    let friends = format!("SELECT f.identity_pk,{} FROM friends f WHERE f.relation=2 AND f.identity_pk IS NOT NULL", friend_name());
    let mut q = c.prepare(&friends)?;
    let friends = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let friends = friends.collect::<rusqlite::Result<Vec<(Key, Option<String>)>>>()?;
    let friends: std::collections::BTreeMap<Key, String> =
        friends.into_iter().filter_map(|(key, name)| Some((members::hidden(gid, &key), name?))).collect();
    let mut all: Vec<Person> = found
        .into_iter()
        .map(|(who, id, alias)| match friends.get(&who) {
            Some(name) => Person { id, name: name.clone(), alias: None, who },
            None => Person { name: format!("{alias} · {}", id.trim_start_matches("member-")), id, alias: Some(alias), who },
        })
        .collect();
    all.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
    Ok(all)
}
/// As the rows of the list of members say it.
pub(super) fn guest_rows(c: &Connection, gid: &str) -> Result<Vec<Value>> {
    let row = |p: Person| {
        let mut row = json!({"name": p.name, "conversation_id": p.id, "self": false, "creator": false, "joined": true, "declined": false});
        if let Some(alias) = p.alias {
            row["alias"] = json!(alias);
        }
        row
    };
    Ok(guests(c, gid)?.into_iter().map(row).collect())
}
/// A guest who has written nothing: what the views call them. Nobody knows their key.
pub(super) fn guest(c: &Connection, gid: &str, id: &str) -> Result<Option<(Key, String)>> {
    Ok(guests(c, gid)?.into_iter().find(|p| p.id == id).map(|p| (p.who, p.name)))
}

impl Store {
    /// Whoever is in a group this person made and has not heard who else is.
    pub fn tell_group_people(&mut self) -> Result<Vec<String>> {
        if !super::installed(&self.conn)? || !owner::available(&self.conn)? || own::removed(&self.conn)? {
            return Ok(vec![]);
        }
        self.write(|c| {
            let mut q = c.prepare("SELECT gid FROM group_threads JOIN group_distribution USING(gid) WHERE owner=?1")?;
            let made = q.query_map([own(c)?], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            let mut targets = vec![];
            for gid in made {
                targets.extend(tell(c, &gid)?);
            }
            Ok(targets)
        })
    }
}
