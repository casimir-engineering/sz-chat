//! Photos, files and voice messages in a group its creator distributes.
//!
//! A post with a file is an ordinary signed text post, whose words say in an earlier app what was sent, and beside it
//! what the file is, signed by the same device. Only people all of whose devices know files get that second part
//! ([`TAKES`]); it is chosen for each recipient when the event goes. The bytes go as ordinary files between the author and
//! the creator, and the creator and each member: hidden from the private chat they travel in ([`HIDDEN`]).
use super::*;
use crate::intents::{base64url_decode, base64url_encode};
use crate::store::sync_files::{self, SyncFile};
use crate::store::sync_log::{self, YOU};
use crate::store::transfers::{self, TransferRecord, TransferState};
use std::path::{Path, PathBuf};
use szfriends_identity::{identity::verify, Identity};

/// What the app of a device takes in groups, as the device tells it to others: 4 is files, 5 is
/// [`members`] too, 6 the list of them ([`mentions`]). Library 57 said 2 whatever its app could show, so that counts as nothing.
pub(super) const TAKES: u8 = 4;
/// The highest one of the apps here has announced. Remembered, as a phone is also woken without its app.
const APP: &str = "group_app";
const DOMAIN: &str = "SZFriends group file v1\0";
/// Photos and voice messages up to this size go to everybody without being asked for, in groups up to so many people.
pub const BY_ITSELF: u64 = 10_000_000;
const PUSH_TO: i64 = 32;
/// And later than this only when somebody asks.
const NEW: f64 = 14.0 * 86400.0;
/// Bytes of one event, at most.
const MOST: usize = 25_600;
const UPDATE: &str = "To receive files in groups, update SZ Chat on all your devices.";

pub(in crate::store) fn install(c: &Connection) -> Result<()> {
    let new = !here(c, "group_level");
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_level(device BLOB PRIMARY KEY NOT NULL, level INTEGER NOT NULL) WITHOUT ROWID;
         -- A file that goes for a group: `outgoing` to `conv`, else from there.
         CREATE TABLE IF NOT EXISTS group_transfers(
           transfer TEXT PRIMARY KEY NOT NULL, fid TEXT NOT NULL, gid TEXT NOT NULL, conv TEXT NOT NULL,
           outgoing INTEGER NOT NULL, at REAL NOT NULL);
         CREATE INDEX IF NOT EXISTS group_transfer_file ON group_transfers(fid,conv);
         -- Who waits for a file: it goes to them once it is here.
         CREATE TABLE IF NOT EXISTS group_asks(
           fid TEXT NOT NULL, conv TEXT NOT NULL, at REAL NOT NULL, PRIMARY KEY(fid,conv)) WITHOUT ROWID;",
    )?;
    if new && own::installed(c) {
        // Told while this device had an earlier app.
        c.execute("UPDATE sync_events SET applied=0 WHERE kind=3 AND substr(subject,1,5)='gd/l/'", [])?;
    }
    // Whoever it goes to is not in the group any more.
    if !has_column(c, "group_transfers", "over")? {
        c.execute_batch("ALTER TABLE group_transfers ADD COLUMN over INTEGER NOT NULL DEFAULT 0;")?;
    }
    Ok(())
}
/// With the tables of the groups themselves.
pub(super) fn install_posts(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_files(
           gid TEXT NOT NULL, sender BLOB NOT NULL, mid TEXT NOT NULL, fid TEXT NOT NULL, media TEXT NOT NULL,
           signature TEXT NOT NULL, copy TEXT NOT NULL, path TEXT, wanted REAL NOT NULL DEFAULT 0,
           PRIMARY KEY(gid,sender,mid),
           FOREIGN KEY(gid,sender,mid) REFERENCES group_history(gid,sender,mid) ON DELETE CASCADE);
         CREATE INDEX IF NOT EXISTS group_file ON group_files(fid);
         CREATE INDEX IF NOT EXISTS group_file_copy ON group_files(copy);",
    )?;
    Ok(())
}
/// A table that is made with the first of what it holds.
fn here(c: &Connection, table: &str) -> bool {
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)";
    c.query_row(sql, [table], |r| r.get(0)).unwrap_or(false)
}
/// SQL that leaves out of `transfers` what goes for a group, or nothing where there never was one.
pub fn hidden(c: &Connection) -> &'static str {
    if here(c, "group_transfers") {
        "transfer_id NOT IN (SELECT transfer FROM group_transfers)"
    } else {
        "1"
    }
}
/// The same for the person's own records of files that are here, which their other devices copy them by.
pub fn no_copies(c: &Connection) -> &'static str {
    if here(c, "group_files") {
        "transfer_id NOT IN (SELECT copy FROM group_files)"
    } else {
        "1"
    }
}
/// SQL: somebody still waits for the file `f` of a message, or for the message itself.
fn awaited() -> String {
    use TransferState::{Offered, Queued, Sending};
    format!(
        "(EXISTS(SELECT 1 FROM group_asks a WHERE a.fid=f.fid AND a.at>{})
        OR EXISTS(SELECT 1 FROM group_transfers t JOIN transfers r ON r.transfer_id=t.transfer
            WHERE t.fid=f.fid AND t.outgoing=1 AND r.state IN({},{},{}))
        OR EXISTS(SELECT 1 FROM group_posts p WHERE p.gid=f.gid AND p.sender=f.sender AND p.mid=f.mid AND {}))",
        unix_now() - NEW,
        Queued as i64,
        Offered as i64,
        Sending as i64,
        owner::on_its_way("p")
    )
}

// ---- who takes them ----

fn keep_level(c: &Connection, device: &Key, level: u8) -> Result<bool> {
    // An app is only ever replaced by a newer one.
    let sql = "INSERT INTO group_level(device,level) VALUES(?1,?2)
        ON CONFLICT DO UPDATE SET level=excluded.level WHERE level<excluded.level";
    Ok(c.execute(sql, params![device, level])? > 0)
}
fn app_level(c: &Connection) -> u8 {
    match sync_log::state(c, APP) {
        Ok(rusqlite::types::Value::Integer(level)) => level as u8,
        _ => 0,
    }
}
/// This device's own, and the others hear it.
fn own_level(c: &Connection, me: &Key) -> Result<()> {
    let now = app_level(c);
    c.execute("DELETE FROM group_level WHERE device=?1 AND level<>?2", params![me, now])?;
    if now == 0 {
        return Ok(());
    }
    let new = keep_level(c, me, now)?;
    own::tell_level(c, me, now, new)
}
/// What every device this person has now takes.
pub(super) fn level(c: &Connection, root: &Key) -> Result<u8> {
    let mut all = u8::MAX;
    for device in own::devices_of(c, root)? {
        let sql = "SELECT level FROM group_level WHERE device=?1";
        all = all.min(c.query_row(sql, [device], |r| r.get(0)).optional()?.unwrap_or(0));
    }
    Ok(if all == u8::MAX { 0 } else { all })
}
/// Another of the person's devices told it of `device`.
pub(super) fn level_from_sibling(c: &Connection, device: &Value, value: &Value) -> Result<()> {
    if let (Ok(device), Some(level)) = (owner::bytes::<32>(device), value.as_u64().filter(|n| *n < 256)) {
        // Of itself each device knows best.
        if Store::read_identity(c)? != Some(device) {
            keep_level(c, &device, level as u8)?;
        }
    }
    Ok(())
}
pub(super) fn forget_level(c: &Connection, device: &str) -> Result<()> {
    Ok(c.execute("DELETE FROM group_level WHERE lower(hex(device))=?1", [device]).map(drop)?)
}

impl Store {
    /// Once per start.
    pub fn start_group_files(&mut self, me: &Key) -> Result<()> {
        self.write(|c| {
            install(c)?;
            if super::installed(c)? && owner::available(c)? {
                install_posts(c)?;
            }
            own_level(c, me)
        })?;
        self.start_group_members()
    }
    /// An app introduced itself; `has`: what it announced. Until one shows files in groups, others send only the words, as
    /// to an earlier app. Whether that was news.
    pub fn group_app(&mut self, has: impl Fn(&str) -> bool) -> Result<bool> {
        // Each says that the app has those before it too.
        let now = match (has("groups.files"), has("groups.members"), has("groups.mention")) {
            (true, true, true) => mentions::TAKES,
            (true, true, false) => members::TAKES,
            (true, false, _) => TAKES,
            _ => 0,
        };
        if now <= app_level(&self.conn) {
            return Ok(false);
        }
        self.write(|c| {
            sync_log::set_state(c, APP, i64::from(now).into())?;
            match Store::read_identity(c)? {
                Some(me) if here(c, "group_level") => own_level(c, &me),
                _ => Ok(()),
            }
        })?;
        Ok(true)
    }
    /// What this person tells friends beside [`Store::group_devices`].
    pub fn group_level(&self) -> Option<u8> {
        let me = own(&self.conn).ok()?;
        level(&self.conn, &me).ok().filter(|level| *level > 0)
    }
    /// A friend said so of all their devices. Whether it was news.
    pub fn friend_group_level(&mut self, conversation: &str, theirs: [u8; 8], now: u8) -> Result<bool> {
        let Ok(root) = friend(&self.conn, conversation) else { return Ok(false) };
        if !here(&self.conn, "group_level") || !own::has_devices(&self.conn, &root, theirs)? || level(&self.conn, &root)? == now {
            return Ok(false);
        }
        self.write(|c| {
            for device in own::devices_of(c, &root)? {
                if keep_level(c, &device, now)? {
                    own::tell_level(c, &device, now, true)?;
                }
            }
            Ok(true)
        })
    }
}

// ---- what is sent ----

/// A file as its author describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub size: u64,
    pub digest: [u8; 32],
    /// Its tree's root (`transfer::tree`, blocks as [`Geometry::for_size`] cuts them), so that parts of it can come
    /// from anybody who has it. None: its author's app was an earlier one.
    pub root: Option<[u8; 32]>,
    pub caption: Option<String>,
    pub duration_ms: Option<u64>,
    pub album: Option<(String, u8)>,
    pub width: u32,
    pub height: u32,
}
impl Media {
    fn json(&self) -> Value {
        let mut all = json!({"id": self.id, "kind": self.kind, "name": self.name, "size": self.size, "digest": hex::encode(self.digest)});
        if let Some(root) = &self.root {
            all["root"] = json!(base64url_encode(root));
        }
        if let Some(caption) = &self.caption {
            all["caption"] = json!(caption);
        }
        if let Some(ms) = self.duration_ms {
            all["ms"] = json!(ms);
        }
        if let Some((id, index)) = &self.album {
            all["album"] = json!([id, index]);
        }
        if self.width > 0 && self.height > 0 {
            all["sides"] = json!([self.width, self.height]);
        }
        all
    }
    fn read(text: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
        let id = |v: &Value| v.as_str().filter(|id| valid_id(id)).map(str::to_owned);
        let name = v["name"].as_str().filter(|n| !n.is_empty() && n.len() <= 255).ok_or(INVALID)?;
        let caption = match &v["caption"] {
            Value::Null => None,
            said => Some(said.as_str().filter(|s| valid_text(s)).ok_or(INVALID)?.to_owned()),
        };
        let side = |at: usize| v["sides"][at].as_u64().map_or(0, |n| n.min(100_000) as u32);
        Ok(Self {
            id: id(&v["id"]).ok_or(INVALID)?,
            kind: v["kind"].as_str().filter(|k| matches!(*k, "photo" | "video" | "voice")).unwrap_or("file").to_owned(),
            name: crate::store::sanitized_file_name(name),
            size: v["size"].as_u64().filter(|n| *n <= transfers::MAX_FILE_SIZE).ok_or(INVALID)?,
            digest: owner::bytes::<32>(&v["digest"])?,
            root: v["root"].as_str().and_then(base64url_decode).and_then(|root| root.try_into().ok()),
            caption,
            duration_ms: v["ms"].as_u64().filter(|ms| *ms < 86_400_000),
            album: id(&v["album"][0]).zip(v["album"][1].as_u64().filter(|n| *n < 10).map(|n| n as u8)),
            width: side(0),
            height: side(1),
        })
    }
    /// Comes to everybody without a tap.
    pub fn by_itself(&self) -> bool {
        matches!(self.kind.as_str(), "photo" | "voice") && self.size <= BY_ITSELF
    }
    /// What stands for it where only words are shown.
    pub fn label(&self) -> &str {
        match self.kind.as_str() {
            "photo" if crate::store::stickers::sides(&self.name).is_some() => "Sticker",
            "photo" => "Photo",
            "video" => "Video",
            "voice" => "Voice message",
            _ => &self.name,
        }
    }
    pub fn words(&self) -> &str {
        self.caption.as_deref().unwrap_or_else(|| self.label())
    }
    /// The post in an earlier app.
    fn line(&self) -> String {
        let label = if self.kind == "file" { format!("File \u{201c}{}\u{201d}", self.name) } else { self.label().to_owned() };
        let said = format!("{label}. {UPDATE}");
        let Some(caption) = &self.caption else { return said };
        let room = 4096 - said.len() - 2;
        let end = caption.char_indices().map(|(at, ch)| at + ch.len_utf8()).take_while(|end| *end <= room).last();
        format!("{}\n\n{said}", &caption[..end.unwrap_or(0)])
    }
}

fn signed_words(gid: &str, mid: &str, named: &Value, media: &str) -> Vec<u8> {
    json!([gid, mid, named, media]).to_string().into_bytes()
}
/// The file of a post that is here.
fn held(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<Option<(String, String)>> {
    if !here(c, "group_files") {
        return Ok(None);
    }
    let sql = "SELECT media,signature FROM group_files WHERE gid=?1 AND sender=?2 AND mid=?3";
    Ok(c.query_row(sql, params![gid, sender, mid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}
/// Whether the message `item` ("h" and its number) of the group's history is a file.
pub(in crate::store) fn is_file(c: &Connection, gid: &str, item: &str) -> bool {
    let sql = "SELECT EXISTS(SELECT 1 FROM group_files f JOIN group_history h USING(gid,sender,mid) WHERE h.gid=?1 AND h.seq=?2)";
    let seq = item.strip_prefix('h').and_then(|seq| seq.parse::<i64>().ok());
    here(c, "group_files") && c.query_row(sql, params![gid, seq], |r| r.get(0)).unwrap_or(false)
}
/// What a row says of a file: the person's own words with it or with its album, else what it is.
pub(super) fn row_words(c: &Connection, gid: &str, sender: &Key, mid: &str, body: &str) -> Result<Option<String>> {
    let Some((text, _)) = held(c, gid, sender, mid)? else { return Ok(None) };
    let Ok(media) = Media::read(&text) else { return Ok(None) };
    if body != media.words() {
        return Ok(None);
    }
    let mut said = media.caption.clone();
    if let (None, Some((id, _))) = (&said, &media.album) {
        let sql = "SELECT f.media FROM group_files f JOIN group_history h USING(gid,sender,mid)
            WHERE f.gid=?1 AND f.sender=?2 AND instr(f.media,?3)>0 AND h.body NOT IN('',char(0))";
        let mut q = c.prepare(sql)?;
        let all = q.query_map(params![gid, sender, id], |r| r.get::<_, String>(0))?;
        said = all.flatten().find_map(|text| Media::read(&text).ok().filter(|m| m.album.as_ref().is_some_and(|a| &a.0 == id))?.caption);
    }
    let words = said.as_deref().and_then(crate::store::quotes::words_with_file).unwrap_or_else(|| media.label());
    Ok(Some(words.to_owned()))
}
/// Keeps what file the post is, and shows it as one: the line for earlier apps stays only as what was signed. False: it
/// was known, or the post is gone. An error: its author did not say so.
fn keep(c: &Connection, gid: &str, sender: &Key, mid: &str, text: &str, signature: &str) -> Result<bool> {
    let Some(post) = owner::event_of(c, gid, sender, mid)? else { return Ok(false) };
    let named = owner::bytes::<32>(&post[4])?;
    let by = if post[8].is_string() { owner::bytes::<32>(&post[8])? } else { named };
    let words = signed_words(gid, mid, &post[4], text);
    if !owner::genuine(c, gid, sender, mid)? || !verify(&owner::bytes::<64>(&json!(signature))?, &words, DOMAIN, &by) {
        return Err(INVALID);
    }
    let media = Media::read(text)?;
    let there = "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3 AND body NOT IN('',char(0)))";
    if !c.query_row(there, params![gid, sender, mid], |r| r.get::<_, bool>(0))? {
        return Ok(false);
    }
    install_posts(c)?;
    let same = "SELECT gid=?2 AND sender=?3 AND mid=?4 FROM group_files WHERE fid=?1";
    match c.query_row(same, params![media.id, gid, sender, mid], |r| r.get(0)).optional()? {
        Some(true) => return Ok(false),
        Some(false) => return Err(INVALID),
        None => {}
    }
    let sql = "INSERT OR IGNORE INTO group_files(gid,sender,mid,fid,media,signature,copy) VALUES(?1,?2,?3,?4,?5,?6,?7)";
    if c.execute(sql, params![gid, sender, mid, media.id, text, signature, copy_id(gid, &media.id)])? == 0 {
        return Ok(false);
    }
    changes::shown_as(c, gid, sender, mid, media.words())?;
    Ok(true)
}
/// `event`, a signed post, for `entry`'s recipient: with its file, when all their devices take files.
pub(super) fn dressed(c: &Connection, entry: &OutboxEntry, event: Vec<u8>) -> Result<Vec<u8>> {
    let post: Value = serde_json::from_slice(&event).map_err(|_| INVALID)?;
    let (gid, mid) = (post[2].as_str().ok_or(INVALID)?, post[3].as_str().ok_or(INVALID)?);
    let author = own::person(c, &owner::bytes::<32>(&post[4])?)?;
    let Some((media, signature)) = held(c, gid, &author, mid)? else { return Ok(event) };
    if level(c, &friend(c, &entry.conversation_id)?)? < TAKES {
        return Ok(event);
    }
    let all = json!([2, "file", gid, post, media, signature]).to_string().into_bytes();
    Ok(if all.len() <= MOST { all } else { event })
}
/// `[2,"file",group,post,media,signature]`: the post itself was taken; what file it is.
pub(super) fn take(c: &Connection, gid: &str, event: &Value) -> Result<()> {
    let (text, signature) = (event[4].as_str().ok_or(INVALID)?, event[5].as_str().ok_or(INVALID)?);
    let mid = event[3][3].as_str().ok_or(INVALID)?;
    let author = own::person(c, &owner::bytes::<32>(&event[3][4])?)?;
    if keep(c, gid, &author, mid, text, signature)? {
        own::post_again(c, gid, &author, mid)?;
        ask_for_all(c, gid, &Media::read(text)?, Some(&author))?;
    }
    Ok(())
}
/// What the person's other devices are told of a post besides.
pub(super) fn tell(c: &Connection, gid: &str, sender: &Key, mid: &str, value: &mut Value) -> Result<()> {
    if let Some((media, signature)) = held(c, gid, sender, mid)? {
        value["file"] = json!([media, signature]);
    }
    Ok(())
}
pub(super) fn from_sibling(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    let (Some(text), Some(signature), Some(mid)) =
        (value["file"][0].as_str(), value["file"][1].as_str(), value["mid"].as_str())
    else {
        return Ok(());
    };
    let Ok(sender) = owner::bytes::<32>(&value["sender"]) else { return Ok(()) };
    match keep(c, gid, &own::person(c, &sender)?, mid, text, signature) {
        Err(StoreError::Invalid(_)) => Ok(()),
        done => done.map(drop),
    }
}

/// The creator passes a small photo or voice message on to everybody who joined, the author sends it to the creator.
fn ask_for_all(c: &Connection, gid: &str, media: &Media, author: Option<&Key>) -> Result<()> {
    if !media.by_itself() {
        return Ok(());
    }
    let (me, creator) = (own(c)?, owner::creator(c, gid)?);
    let now = unix_now();
    if creator == me {
        let count: i64 = c.query_row("SELECT count(*) FROM group_members WHERE gid=?1 AND answer=1", [gid], |r| r.get(0))?;
        if count <= PUSH_TO {
            let sql = "INSERT OR IGNORE INTO group_asks(fid,conv,at) SELECT ?1,conv,?3 FROM group_members
                WHERE gid=?2 AND answer=1 AND conv IS NOT NULL AND (?4 IS NULL OR root<>?4)";
            c.execute(sql, params![media.id, gid, now, author])?;
        }
    } else if author.is_none() {
        let sql = "INSERT OR IGNORE INTO group_asks(fid,conv,at) SELECT ?1,conv,?3 FROM group_members WHERE gid=?2 AND root=?4";
        c.execute(sql, params![media.id, gid, now, creator])?;
    }
    Ok(())
}
/// They are not in the group any more: nothing waits for them, and what goes to them stops ([`Store::gone_group_files`]).
pub(super) fn drop_waiting(c: &Connection, gid: &str, conv: &str) -> Result<()> {
    if here(c, "group_files") {
        let sql = "DELETE FROM group_asks WHERE conv=?2 AND fid IN(SELECT fid FROM group_files WHERE gid=?1)";
        c.execute(sql, [gid, conv])?;
    }
    if here(c, "group_transfers") {
        c.execute("UPDATE group_transfers SET over=1 WHERE gid=?1 AND conv=?2 AND outgoing=1", [gid, conv])?;
    }
    Ok(())
}
/// `[2,"fetch",group,file]` from somebody in the group: it goes to them once it is here. The one to ask for it, when it is
/// not.
pub(super) fn wanted(c: &Connection, gid: &str, conv: &str, fid: &Value) -> Result<Vec<String>> {
    let fid = fid.as_str().filter(|id| valid_id(id)).ok_or(INVALID)?;
    if !here(c, "group_files") {
        return Err(unknown(c));
    }
    let sql = "SELECT sender,path,h.pos FROM group_files JOIN group_history h USING(gid,sender,mid) WHERE gid=?1 AND fid=?2";
    let post: Option<(Key, Option<String>, f64)> =
        c.query_row(sql, [gid, fid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let (sender, path, at) = post.ok_or_else(|| unknown(c))?;
    if !members::covers(c, gid, &friend(c, conv)?, at)? {
        return Err(INVALID);
    }
    let me = own(c)?;
    let there = path.is_some();
    if !there && (sender == me || owner::creator(c, gid)? != me) {
        // Another of the person's devices has it, if any.
        return Err(unknown(c));
    }
    c.execute("INSERT OR IGNORE INTO group_asks(fid,conv,at) VALUES(?1,?2,?3)", params![fid, conv, unix_now()])?;
    if there {
        Ok(vec![])
    } else {
        fetch(c, gid, fid)
    }
}
/// Asks whoever this device has the group's posts from.
fn fetch(c: &Connection, gid: &str, fid: &str) -> Result<Vec<String>> {
    let (me, creator) = (own(c)?, owner::creator(c, gid)?);
    let sender: Key = c.query_row("SELECT sender FROM group_files WHERE gid=?1 AND fid=?2 LIMIT 1", [gid, fid], |r| r.get(0))?;
    let from = if creator == me { sender } else { creator };
    if from == me || level(c, &from)? < TAKES || super::members::over(c, gid, &me)?.is_some() {
        return Err(StoreError::NotFound);
    }
    let sql = "SELECT conv FROM group_members WHERE gid=?1 AND root=?2 AND conv IS NOT NULL";
    let conv: String = c.query_row(sql, params![gid, from], |r| r.get(0)).optional()?.ok_or(StoreError::NotFound)?;
    c.execute("UPDATE group_files SET wanted=?3 WHERE gid=?1 AND fid=?2", params![gid, fid, unix_now()])?;
    let payload = json!([2, "fetch", gid, fid]).to_string().into_bytes();
    let waits = "SELECT EXISTS(SELECT 1 FROM outbox WHERE conversation_id=?1 AND kind=?2 AND payload=?3 AND state IN (0,1,2))";
    if !c.query_row(waits, params![conv, OutboxKind::Group as i64, payload], |r| r.get::<_, bool>(0))? {
        c.execute(
            "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id,payload)
             VALUES(?1,?2,?3,0,?4,?4,?4,?5,?6)",
            params![new_identifier(), conv, OutboxKind::Group as i64, unix_now(), new_identifier(), payload],
        )?;
    }
    Ok(vec![conv])
}

/// A file that goes to somebody now.
pub struct Due {
    pub fid: String,
    pub gid: String,
    pub conversation: String,
    pub path: PathBuf,
    pub name: String,
}
/// A file on its way here, of which this device may know the post.
pub struct Coming {
    pub transfer: String,
    pub fid: String,
    pub at: f64,
    pub what: What,
}
pub enum What {
    /// The post it belongs to is not here yet.
    Early,
    /// It is here by now, was taken back, or is not what the post says.
    Useless,
    /// `wanted`: when the person asked for it on this device, or 0; negative: when they stopped it.
    Awaited { wanted: f64, size: u64 },
}
/// A file of a group that several people can give at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub gid: String,
    pub fid: String,
    /// The ID it is asked by, of friends as of the person's own devices ([`copy_id`]).
    pub copy: String,
    pub name: String,
    pub size: u64,
    pub digest: [u8; 32],
    pub root: [u8; 32],
}
/// What to answer somebody who asks for a file by such an ID.
pub enum Asked {
    /// It is no file of a group.
    Other,
    /// They do not get it from here: they are not in the group, it was taken back, or it is not here.
    No,
    /// `creator`: this person made the group, and passes its files on whatever it costs.
    Yes { file: Shared, path: PathBuf, creator: bool },
}
/// The file of a message, as this device has it.
pub struct Held {
    pub media: Media,
    pub sender: Key,
    pub path: Option<PathBuf>,
    /// When the person or this device asked for it; negative: when the person stopped it.
    pub wanted: f64,
    pub came: f64,
    /// How many of its album there are.
    pub album: i64,
}
/// A file of a group in the app's own folder.
pub struct Stored {
    pub gid: String,
    pub fid: String,
    pub kind: String,
    pub name: String,
    pub path: PathBuf,
    /// The person's own, or somebody still waits for it.
    pub stays: bool,
}
/// Why somebody gets a line in place of a file, or why none can be sent.
pub enum Without {
    Nobody,
    /// The creator passes them on, and has an earlier app.
    Creator(String),
    /// Another of the person's own devices.
    Own,
    Members(Vec<String>),
}
type SharedRow = (String, String, String, String);
fn shared_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SharedRow> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
}
fn read_shared((gid, fid, copy, media): SharedRow) -> Option<Shared> {
    let media = Media::read(&media).ok()?;
    Some(Shared { gid, fid, copy, name: media.name, size: media.size, digest: media.digest, root: media.root? })
}
/// The person's own record of a file of a group, which their other devices can copy it by. Not the ID its author chose.
fn copy_id(gid: &str, fid: &str) -> String {
    hex::encode(&Sha256::digest(format!("SZFriends group file copy v1\0{gid}{fid}"))[..16])
}

impl Store {
    /// Whether this person can send files to the group: whoever passes them on takes them.
    pub fn group_takes_files(&self, gid: &str) -> bool {
        let c = &self.conn;
        let takes = || -> Result<bool> {
            Ok(owner::managed(c, gid)? && here(c, "group_level") && {
                let (me, creator) = (own(c)?, owner::creator(c, gid)?);
                level(c, &me)? >= TAKES && level(c, &creator)? >= TAKES
            })
        };
        takes().unwrap_or(false)
    }
    /// Who cannot get them: the creator knows of everybody, the others only of the creator.
    pub fn group_without_files(&self, gid: &str) -> Without {
        let c = &self.conn;
        let who = || -> Result<Without> {
            if !owner::managed(c, gid)? || !here(c, "group_level") {
                return Ok(Without::Nobody);
            }
            let (me, creator) = (own(c)?, owner::creator(c, gid)?);
            if level(c, &me)? < TAKES {
                return Ok(Without::Own);
            }
            let which = if creator == me { "" } else { "AND m.root=t.owner" };
            let sql = format!(
                "SELECT m.root,{} FROM group_members m JOIN group_threads t USING(gid)
                 JOIN friends f ON f.conversation_id=m.conv WHERE m.gid=?1 AND m.answer=1 {which} ORDER BY 2 LIMIT 500",
                friend_name()
            );
            let mut q = c.prepare(&sql)?;
            let all = q.query_map([gid], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?)))?;
            let mut out = vec![];
            for (root, name) in all.collect::<rusqlite::Result<Vec<(Key, Option<String>)>>>()? {
                if level(c, &root)? < TAKES {
                    out.push(name.unwrap_or_else(|| "Friend".into()));
                }
            }
            Ok(match out.pop() {
                None => Without::Nobody,
                Some(name) if creator != me => Without::Creator(name),
                Some(name) => Without::Members(out.into_iter().chain([name]).collect()),
            })
        };
        who().unwrap_or(Without::Nobody)
    }
    /// A copy of its own for the group, which stays when the original goes: where, and what it is.
    pub fn copy_for_group(&self, source: &Path, name: &str, fid: &str) -> Result<(PathBuf, u64, [u8; 32])> {
        let folder = self.group_file_folder(fid);
        crate::store::transfer_files::ensure_private_directory(&folder)?;
        let path = folder.join(crate::store::transfer_files::name_on_disk(name));
        let missing = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => StoreError::FileMissing,
            _ => StoreError::from(e),
        };
        let (size, digest, _) = crate::store::transfer_files::snapshot(source, &path).map_err(missing)?;
        Ok((path, size, digest))
    }
    pub fn group_file_folder(&self, fid: &str) -> PathBuf {
        self.state_dir().join("received").join("groups").join(fid)
    }
    /// As it is kept: a phone moves the state directory with an update.
    fn kept_path(&self, path: &Path) -> String {
        path.strip_prefix(self.state_dir()).unwrap_or(path).to_string_lossy().into_owned()
    }
    /// What an earlier press of the same button sent: the message, and its file.
    pub fn group_post_sent(&self, gid: &str, token: &str) -> Option<(String, Option<String>)> {
        let c = &self.conn;
        let sql = "SELECT mid FROM group_history WHERE gid=?1 AND token=?2";
        let mid: String = c.query_row(sql, [gid, token], |r| r.get(0)).ok()?;
        let fid = "SELECT fid FROM group_files WHERE gid=?1 AND mid=?2";
        let fid = c.query_row(fid, [gid, &mid], |r| r.get(0)).ok();
        Some((mid, fid))
    }
    pub fn send_group_file(
        &mut self,
        identity: &Identity,
        gid: &str,
        media: &Media,
        path: &Path,
        token: &str,
        chosen: &Value,
    ) -> Result<(String, Vec<String>)> {
        if !self.group_takes_files(gid) {
            return Err(StoreError::Invalid(NEEDS_UPDATE));
        }
        let path = self.kept_path(path);
        self.write(|c| {
            let (mid, targets) = owner::say(c, identity, gid, &media.line(), token, chosen)?;
            let text = media.json().to_string();
            let named = json!(hex::encode(own::name(c)?));
            let signature = hex::encode(identity.sign(&signed_words(gid, &mid, &named, &text), DOMAIN));
            if keep(c, gid, &own(c)?, &mid, &text, &signature)? {
                c.execute("UPDATE group_files SET path=?2 WHERE fid=?1", [&media.id, &path])?;
                ask_for_all(c, gid, media, None)?;
            }
            Ok((mid, targets))
        })
    }
    /// Asks for a file that is not here.
    pub fn fetch_group_file(&mut self, gid: &str, fid: &str) -> Result<Vec<String>> {
        self.write(|c| if here(c, "group_files") { fetch(c, gid, fid) } else { Err(StoreError::NotFound) })
    }
    /// The person wants it here, whoever it comes from; `false`: not any more.
    pub fn want_group_file(&mut self, fid: &str, wanted: bool) -> Result<()> {
        let at = if wanted { unix_now() } else { -unix_now() };
        // Whoever asks for it has not got it, whatever was here once.
        let sql = "UPDATE group_files SET wanted=?2,path=NULL WHERE fid=?1";
        self.write(|c| Ok(c.execute(sql, params![fid, at]).map(drop)?))
    }
    /// Photos and voice messages that should be here by now, and are not even on their way: group and file.
    pub fn overdue_group_files(&self, now: f64) -> Vec<(String, String)> {
        let c = &self.conn;
        if !here(c, "group_files") {
            return vec![];
        }
        let sql = "SELECT f.gid,f.fid,f.media FROM group_files f JOIN group_history h USING(gid,sender,mid)
            WHERE f.path IS NULL AND h.token IS NULL AND h.body NOT IN('',char(0)) AND h.pos>?1 AND h.pos<?2 AND f.wanted BETWEEN 0 AND ?3
              AND NOT EXISTS(SELECT 1 FROM group_transfers t JOIN transfers r ON r.transfer_id=t.transfer
                WHERE t.fid=f.fid AND t.outgoing=0 AND r.state IN(2,4)) LIMIT 20";
        let rows = c.prepare(sql).and_then(|mut q| {
            q.query_map([now - NEW, now - 120.0, now - 86400.0], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        });
        let small = |media: &str| Media::read(media).is_ok_and(|m| m.by_itself());
        rows.unwrap_or_default().into_iter().filter(|(_, _, m)| small(m)).map(|(gid, fid, _)| (gid, fid)).collect()
    }
    /// Files that are here and that somebody waits for. Only to people who take them, and none twice at a time.
    pub fn due_group_files(&self) -> Vec<Due> {
        let state_dir = self.state_dir().to_path_buf();
        let c = &self.conn;
        if !here(c, "group_files") {
            return vec![];
        }
        let due = || -> Result<Vec<Due>> {
            let sql = "SELECT a.fid,f.gid,a.conv,f.path,f.media,m.root,h.pos FROM group_asks a JOIN group_files f ON f.fid=a.fid
                JOIN group_history h USING(gid,sender,mid) JOIN group_members m ON m.gid=f.gid AND m.conv=a.conv
                WHERE f.path IS NOT NULL AND m.answer=1 AND h.body<>char(0) ORDER BY a.at LIMIT 64";
            let mut q = c.prepare(sql)?;
            let rows = q.query_map([], |r| {
                let path = state_dir.join(r.get::<_, String>(3)?);
                let due = Due { fid: r.get(0)?, gid: r.get(1)?, conversation: r.get(2)?, path, name: String::new() };
                Ok((due, r.get::<_, String>(4)?, r.get::<_, Key>(5)?, r.get::<_, f64>(6)?))
            })?;
            let mut out = vec![];
            for (mut one, media, root, at) in rows.collect::<rusqlite::Result<Vec<_>>>()? {
                let covered = members::covers(c, &one.gid, &root, at)?;
                if covered && friend(c, &one.conversation).ok() == Some(root) && level(c, &root)? >= TAKES {
                    one.name = Media::read(&media)?.name;
                    out.push(one);
                }
            }
            Ok(out)
        };
        due().unwrap_or_default()
    }
    /// Takes a snapshot for one person and queues its offer: hidden in their chat with this one. None: the file is gone
    /// here, so they do not wait for it any more.
    pub fn stage_group_file(&mut self, due: &Due) -> Result<Option<String>> {
        let directory = self.state_dir().join("outgoing");
        crate::store::transfer_files::ensure_private_directory(&directory)?;
        let transfer = new_identifier();
        let staged = directory.join(&transfer);
        let going = "SELECT EXISTS(SELECT 1 FROM group_transfers t JOIN transfers r ON r.transfer_id=t.transfer
            WHERE t.fid=?1 AND t.conv=?2 AND t.outgoing=1 AND r.state IN(?3,?4,?5))";
        let (queued, offered) = (TransferState::Queued as i64, TransferState::Offered as i64);
        let states = params![due.fid, due.conversation, queued, offered, TransferState::Sending as i64];
        let going: bool = self.conn.query_row(going, states, |r| r.get(0))?;
        let taken = match going || !due.path.is_file() {
            true => None,
            false => Some(crate::store::transfer_files::snapshot(&due.path, &staged)?),
        };
        let done = self.write(|c| {
            c.execute("DELETE FROM group_asks WHERE fid=?1 AND conv=?2", [&due.fid, &due.conversation])?;
            let Some((size, digest, _)) = &taken else {
                if !going {
                    c.execute("UPDATE group_files SET path=NULL WHERE fid=?1", [&due.fid])?;
                }
                return Ok(None);
            };
            let record = TransferRecord {
                transfer_id: transfer.clone(),
                conversation_id: due.conversation.clone(),
                outgoing: true,
                state: TransferState::Queued,
                file_name: due.name.clone(),
                uniform_type: None,
                size: *size,
                digest: *digest,
                verified_bytes: 0,
                staged_path: Some(staged.clone()),
                received_path: None,
                failure_reason: None,
                source_path: None,
                source_mtime_ns: 0,
            };
            transfers::insert(c, &record, None)?;
            hide(c, &transfer, &due.fid, &due.gid, &due.conversation, true)?;
            c.execute(
                "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id)
                 VALUES(?1,?2,?3,0,?4,?4,?4,?5)",
                params![new_identifier(), due.conversation, OutboxKind::Offer as i64, unix_now(), transfer],
            )?;
            Ok(Some(transfer.clone()))
        });
        if !matches!(done, Ok(Some(_))) {
            let _ = std::fs::remove_file(&staged);
        }
        done
    }
    /// The field that says which group's file an offer brings; None: an ordinary one. Err: it must not go there now.
    pub fn group_file_field(&self, transfer: &str) -> Result<Option<Vec<u8>>> {
        let c = &self.conn;
        if !here(c, "group_transfers") {
            return Ok(None);
        }
        let sql = "SELECT fid,gid,conv,over FROM group_transfers WHERE transfer=?1 AND outgoing=1";
        let row: Option<(String, String, String, bool)> =
            c.query_row(sql, [transfer], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
        let Some((fid, gid, conv, over)) = row else { return Ok(None) };
        if over {
            return Err(StoreError::Stale);
        }
        let root = friend(c, &conv)?;
        let inside = "SELECT EXISTS(SELECT 1 FROM group_members WHERE gid=?1 AND root=?2 AND answer=1)";
        if level(c, &root)? < TAKES || !c.query_row(inside, params![gid, root], |r| r.get::<_, bool>(0))? {
            return Err(StoreError::Stale);
        }
        hex::decode(fid + &gid).map(Some).map_err(|_| INVALID)
    }
    /// An offer for a group came from this friend: as [`Store::record_incoming_offer`], and never shown in their chat.
    #[allow(clippy::too_many_arguments)]
    pub fn record_group_offer(
        &mut self,
        transfer: &str,
        conv: &str,
        name: &str,
        uniform_type: Option<&str>,
        size: u64,
        digest: &[u8; 32],
        field: &[u8],
    ) -> Result<TransferRecord> {
        let field = hex::encode(field);
        let (fid, gid) = field.split_at_checked(32).filter(|(_, gid)| valid_id(gid)).ok_or(INVALID)?;
        if name.is_empty() || name.len() > transfers::MAX_NAME_BYTES || size > transfers::MAX_FILE_SIZE {
            return Err(INVALID);
        }
        self.write(|c| {
            install(c)?;
            friend(c, conv)?;
            let same = transfers::rows(c, "WHERE transfer_id = ?1 COLLATE NOCASE", &[&transfer])?;
            if let Some(old) = same.into_iter().next() {
                let known = "SELECT EXISTS(SELECT 1 FROM group_transfers WHERE transfer=?1 AND outgoing=0)";
                let known: bool = c.query_row(known, [transfer], |r| r.get(0))?;
                let fits = known && old.transfer_id == transfer && old.conversation_id == conv;
                return fits.then_some(old).ok_or(INVALID);
            }
            let sql = "SELECT count(*) FROM transfers WHERE conversation_id=?1 AND outgoing=0 AND state=?2";
            let waiting = params![conv, TransferState::WaitingForYou as i64];
            if c.query_row(sql, waiting, |r| r.get::<_, i64>(0))? >= transfers::MAX_PENDING_OFFERS {
                return Err(INVALID);
            }
            let record = TransferRecord {
                transfer_id: transfer.to_owned(),
                conversation_id: conv.to_owned(),
                outgoing: false,
                state: TransferState::WaitingForYou,
                file_name: crate::store::sanitized_file_name(name),
                uniform_type: uniform_type.map(str::to_owned),
                size,
                digest: *digest,
                verified_bytes: 0,
                staged_path: None,
                received_path: None,
                failure_reason: None,
                source_path: None,
                source_mtime_ns: 0,
            };
            transfers::insert(c, &record, None)?;
            hide(c, transfer, fid, gid, conv, false)?;
            Ok(record)
        })
    }
    pub fn is_group_transfer(&self, transfer: &str) -> bool {
        let sql = "SELECT EXISTS(SELECT 1 FROM group_transfers WHERE transfer=?1)";
        self.conn.query_row(sql, [transfer], |r| r.get(0)).unwrap_or(false)
    }
    /// What waits, arrives or just arrived for a group.
    pub fn coming_group_files(&self) -> Vec<Coming> {
        let c = &self.conn;
        if !here(c, "group_transfers") {
            return vec![];
        }
        let awaited = match here(c, "group_files") {
            true => "EXISTS(SELECT 1 FROM group_files f WHERE f.fid=t.fid AND f.gid=t.gid AND f.path IS NULL)",
            false => "0",
        };
        let coming = || -> Result<Vec<Coming>> {
            let sql = format!(
                "SELECT t.transfer,t.fid,t.gid,t.conv,t.at,r.size,r.digest FROM group_transfers t
                 JOIN transfers r ON r.transfer_id=t.transfer
                 WHERE t.outgoing=0 AND (r.state IN(?1,?2) OR r.state=?3 AND {awaited})"
            );
            use TransferState::{Received, Receiving, WaitingForYou};
            let mut q = c.prepare(&sql)?;
            let states = params![WaitingForYou as i64, Receiving as i64, Received as i64];
            type Row = (String, String, String, String, f64, i64, Vec<u8>);
            let rows = q.query_map(states, |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?;
            let mut out = vec![];
            for (transfer, fid, gid, conv, at, size, digest) in rows.collect::<rusqlite::Result<Vec<Row>>>()? {
                let what = self.what_comes(&fid, &gid, &conv, size as u64, &digest)?;
                out.push(Coming { transfer, fid, at, what });
            }
            Ok(out)
        };
        coming().unwrap_or_default()
    }
    fn what_comes(&self, fid: &str, gid: &str, conv: &str, size: u64, digest: &[u8]) -> Result<What> {
        let c = &self.conn;
        if !here(c, "group_files") {
            return Ok(What::Early);
        }
        // Only from the creator, or to the creator from its author.
        let sql = "SELECT f.media,f.path IS NOT NULL OR h.body=char(0)
                OR h.body='' AND NOT EXISTS(SELECT 1 FROM group_asks a WHERE a.fid=f.fid),f.wanted,
              EXISTS(SELECT 1 FROM group_members m JOIN group_threads g USING(gid)
                WHERE m.gid=f.gid AND m.conv=?3 AND m.root IN(g.owner,f.sender))
            FROM group_files f JOIN group_history h USING(gid,sender,mid) WHERE f.gid=?1 AND f.fid=?2";
        let row: Option<(String, bool, f64, bool)> =
            c.query_row(sql, [gid, fid, conv], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
        let Some((media, over, wanted, theirs)) = row else { return Ok(What::Early) };
        let media = Media::read(&media)?;
        let fits = theirs && media.size == size && media.digest.as_slice() == digest;
        Ok(if over || !fits { What::Useless } else { What::Awaited { wanted, size } })
    }
    /// Files somebody here asked for since `since` that several people can give, and that do not arrive yet; the one
    /// asked for first is first.
    pub fn shared_group_files(&self, since: f64) -> Vec<Shared> {
        let c = &self.conn;
        if !here(c, "group_files") || !here(c, "group_transfers") {
            return vec![];
        }
        let shared = || -> Result<Vec<Shared>> {
            let sql = "SELECT f.gid,f.fid,f.copy,f.media FROM group_files f JOIN group_history h USING(gid,sender,mid)
                WHERE f.path IS NULL AND f.wanted>?1 AND h.body NOT IN('',char(0))
                  AND NOT EXISTS(SELECT 1 FROM group_transfers t JOIN transfers r ON r.transfer_id=t.transfer
                    WHERE t.fid=f.fid AND t.outgoing=0 AND r.state=?2) ORDER BY f.wanted LIMIT 100";
            let mut q = c.prepare(sql)?;
            let rows = q.query_map(params![since, TransferState::Receiving as i64], shared_row)?;
            let me = own(c)?;
            let mut out = vec![];
            for one in rows.collect::<rusqlite::Result<Vec<_>>>()? {
                if let Some(one) = read_shared(one) {
                    if super::members::over(c, &one.gid, &me)?.is_none() {
                        out.push(one);
                    }
                }
            }
            Ok(out)
        };
        shared().unwrap_or_default()
    }
    /// That file, whether anybody asked for it or not: by the ID the group knows it by, or by the one it is asked by.
    pub fn shared_group_file(&self, id: &str) -> Option<Shared> {
        let sql = "SELECT f.gid,f.fid,f.copy,f.media FROM group_files f JOIN group_history h USING(gid,sender,mid)
            WHERE (f.fid=?1 OR f.copy=?1) AND h.body NOT IN('',char(0))";
        here(&self.conn, "group_files").then(|| self.conn.query_row(sql, [id], shared_row).ok()).flatten().and_then(read_shared)
    }
    /// Whether the person waits for it here still, and is in the group. By either ID.
    pub fn group_file_awaited(&self, id: &str) -> bool {
        let c = &self.conn;
        let awaited = || -> Result<bool> {
            let sql = "SELECT f.gid FROM group_files f JOIN group_history h USING(gid,sender,mid)
                WHERE (f.fid=?1 OR f.copy=?1) AND f.path IS NULL AND f.wanted>0 AND h.body NOT IN('',char(0))";
            let gid: Option<String> = c.query_row(sql, [id], |r| r.get(0)).optional()?;
            let Some(gid) = gid else { return Ok(false) };
            Ok(super::members::over(c, &gid, &own(c)?)?.is_none())
        };
        here(c, "group_files") && awaited().unwrap_or(false)
    }
    /// Friends in the group, who may have its files, and its creator, who is `true` and first.
    pub fn group_file_givers(&self, gid: &str) -> Vec<(String, bool)> {
        let c = &self.conn;
        let givers = || -> Result<Vec<(String, bool)>> {
            if !owner::managed(c, gid)? {
                return Ok(vec![]);
            }
            let (me, creator) = (own(c)?, owner::creator(c, gid)?);
            if creator == me {
                let mut q = c.prepare("SELECT conv FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL")?;
                let all = q.query_map([gid], |r| Ok((r.get(0)?, false)))?;
                return Ok(all.collect::<rusqlite::Result<_>>()?);
            }
            let sql = "SELECT conv FROM group_members WHERE gid=?1 AND root=?2 AND conv IS NOT NULL";
            let first: Option<String> = c.query_row(sql, params![gid, creator], |r| r.get(0)).optional()?;
            let others = mentions::friends_here(c, gid)?.into_iter().filter(|conv| Some(conv) != first.as_ref());
            let others: Vec<_> = others.map(|conv| (conv, false)).collect();
            Ok(first.into_iter().map(|conv| (conv, true)).chain(others).collect())
        };
        givers().unwrap_or_default()
    }
    /// Somebody asks for `copy`: they get what they could have from the group's creator, and nobody else hears more
    /// than that it is not here.
    pub fn group_file_asked(&self, copy: &str, conversation: &str) -> Asked {
        let c = &self.conn;
        if !here(c, "group_files") {
            return Asked::Other;
        }
        let known = "SELECT EXISTS(SELECT 1 FROM group_files WHERE copy=?1)";
        if !c.query_row(known, [copy], |r| r.get(0)).unwrap_or(false) {
            return Asked::Other;
        }
        let answer = || -> Result<Option<Asked>> {
            let sql = "SELECT f.path,h.pos FROM group_files f JOIN group_history h USING(gid,sender,mid)
                WHERE f.copy=?1 AND f.path IS NOT NULL AND h.body NOT IN('',char(0))";
            let row: Option<(String, f64)> = c.query_row(sql, [copy], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            let Some((path, at)) = row else { return Ok(None) };
            let Some(file) = self.shared_group_file(copy) else { return Ok(None) };
            let (me, creator, them) = (own(c)?, owner::creator(c, &file.gid)?, friend(c, conversation)?);
            let inside = match creator == me {
                true => members::covers(c, &file.gid, &them, at)?,
                false => creator == them || mentions::is_here(c, &file.gid, &them)?,
            };
            if !inside || own::removed(c)? || super::members::over(c, &file.gid, &me)?.is_some() {
                return Ok(None);
            }
            let path = self.state_dir().join(path);
            Ok(path.is_file().then_some(Asked::Yes { file, path, creator: creator == me }))
        };
        answer().ok().flatten().unwrap_or(Asked::No)
    }
    /// It came whole, in parts from several people: kept where the group's files are.
    pub fn keep_shared_group_file(&mut self, file: &Shared, came: &Path) -> Result<()> {
        let folder = self.group_file_folder(&file.fid);
        self.set_publish_folder(&file.copy, folder);
        let (stored, _) = self.places_for(&file.copy).publish(came, &file.name, &mut |_| Ok(()))?;
        self.group_file_here(&file.fid, Path::new(&stored))
    }
    pub fn group_file_here(&mut self, fid: &str, path: &Path) -> Result<()> {
        let path = self.kept_path(path);
        self.write(|c| Ok(c.execute("UPDATE group_files SET path=?2 WHERE fid=?1", [fid, &path]).map(drop)?))
    }
    /// Files that are here get a record the person's other devices can copy them by, as files in their own chat have.
    /// `all`: once per start, also where the app's folder is another one since.
    pub fn record_group_files(&mut self, all: bool) -> Result<()> {
        if !here(&self.conn, "group_files") || !own::several(&self.conn).unwrap_or(false) {
            return Ok(());
        }
        let sql = "SELECT f.copy,f.media,f.path,t.received_path FROM group_files f
            LEFT JOIN transfers t ON t.transfer_id=f.copy WHERE f.path IS NOT NULL AND (?1 OR t.transfer_id IS NULL)";
        let mut q = self.conn.prepare(sql)?;
        type Row = (String, String, String, Option<String>);
        let rows = q.query_map([all], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let rows = rows.collect::<rusqlite::Result<Vec<Row>>>()?;
        drop(q);
        let mut new = vec![];
        for (copy, media, path, known) in rows {
            let path = self.state_dir().join(path).to_string_lossy().into_owned();
            if known.as_deref() != Some(path.as_str()) {
                new.push((copy, Media::read(&media)?, path));
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        self.write(|c| {
            crate::store::sync_history::ensure_you_conversation(c)?;
            for (copy, media, path) in &new {
                let file = SyncFile {
                    transfer_id: copy.clone(),
                    conversation_id: YOU.to_owned(),
                    item_id: None,
                    outgoing: true,
                    state: TransferState::Delivered as i64,
                    file_name: media.name.clone(),
                    uniform_type: None,
                    size: media.size,
                    digest: media.digest.to_vec(),
                    created_at: unix_now(),
                    holders: vec![],
                };
                sync_files::insert_copied_transfer(c, &file, path)?;
            }
            Ok(())
        })
    }
    /// Files that are not here and that another of the person's devices may have: the file, its record, and whether it
    /// comes now: asked for, or small and new.
    pub fn group_files_elsewhere(&self) -> Vec<(String, String, bool)> {
        let c = &self.conn;
        if !here(c, "group_files") || !own::several(c).unwrap_or(false) {
            return vec![];
        }
        let sql = "SELECT f.fid,f.copy,f.media,f.wanted,h.pos FROM group_files f JOIN group_history h USING(gid,sender,mid)
            WHERE f.path IS NULL AND f.wanted>=0 AND h.body NOT IN('',char(0)) ORDER BY h.pos DESC LIMIT 400";
        type Row = (String, String, String, f64, f64);
        let rows = c.prepare(sql).and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<rusqlite::Result<Vec<Row>>>()
        });
        let one = |(fid, copy, media, wanted, came): Row| {
            let new = came > unix_now() - NEW;
            let now = wanted > 0.0 || new && Media::read(&media).is_ok_and(|m| m.by_itself());
            (fid, copy, now)
        };
        rows.unwrap_or_default().into_iter().map(one).collect()
    }
    /// The files that are here: what the page about storage counts.
    pub fn stored_group_files(&self) -> Vec<Stored> {
        let c = &self.conn;
        let Ok(me) = own(c) else { return vec![] };
        if !here(c, "group_files") {
            return vec![];
        }
        let sql = format!(
            "SELECT f.gid,f.fid,f.media,f.path,f.sender=?1 OR {} FROM group_files f WHERE f.path IS NOT NULL",
            awaited()
        );
        type Row = (String, String, String, String, bool);
        let rows = c.prepare(&sql).and_then(|mut q| {
            q.query_map([me], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<rusqlite::Result<Vec<Row>>>()
        });
        let one = |(gid, fid, media, path, stays): Row| {
            let media = Media::read(&media).ok()?;
            Some(Stored { gid, fid, kind: media.kind, name: media.name, path: self.state_dir().join(path), stays })
        };
        rows.unwrap_or_default().into_iter().filter_map(one).collect()
    }
    /// A group's name and picture, as the list of groups has them.
    pub fn group_card(&self, gid: &str) -> Option<Value> {
        let sql = "SELECT title FROM group_threads WHERE gid=?1";
        let title: String = self.conn.query_row(sql, [gid], |r| r.get(0)).ok()?;
        let mut group = json!({"group_id": gid, "title": title});
        self.describe_group(&mut group).ok()?;
        Some(json!({"title": group["title"], "avatar": group["avatar"]}))
    }
    /// The group and the record of a file.
    pub fn group_file_copy(&self, fid: &str) -> Option<(String, String)> {
        if !here(&self.conn, "group_files") {
            return None;
        }
        let sql = "SELECT gid,copy FROM group_files WHERE fid=?1";
        self.conn.query_row(sql, [fid], |r| Ok((r.get(0)?, r.get(1)?))).ok()
    }
    /// Files of messages that were taken back, or deleted here with nobody waiting for them any more, with what still
    /// brings them somewhere.
    pub fn gone_group_files(&self) -> Vec<(String, Vec<String>)> {
        let c = &self.conn;
        if !here(c, "group_files") {
            return vec![];
        }
        let list = |sql: &str, by: &[&dyn rusqlite::ToSql]| -> Vec<String> {
            let rows = c.prepare(sql).and_then(|mut q| q.query_map(by, |r| r.get(0))?.collect());
            rows.unwrap_or_default()
        };
        let gone = format!(
            "SELECT f.fid FROM group_files f JOIN group_history h USING(gid,sender,mid)
             WHERE h.body=char(0) OR h.body='' AND NOT {}",
            awaited()
        );
        let moving = "SELECT transfer FROM group_transfers JOIN transfers ON transfer_id=transfer
            WHERE fid=?1 AND state IN(0,1,2,3,4)";
        list(&gone, &[]).into_iter().map(|fid| (fid.clone(), list(moving, &[&fid]))).collect()
    }
    /// Files on their way to somebody who is not in the group any more.
    pub fn group_files_for_nobody(&self) -> Vec<String> {
        if !here(&self.conn, "group_transfers") {
            return vec![];
        }
        let sql = "SELECT t.transfer FROM group_transfers t JOIN transfers r ON r.transfer_id=t.transfer
            WHERE t.over=1 AND t.outgoing=1 AND r.state IN(0,1,3)";
        let rows = self.conn.prepare(sql).and_then(|mut q| q.query_map([], |r| r.get(0))?.collect());
        rows.unwrap_or_default()
    }
    /// Nothing is kept of it: the files that are left to delete.
    pub fn forget_group_file(&mut self, fid: &str) -> Result<Vec<PathBuf>> {
        let Some((_, copy)) = self.group_file_copy(fid) else { return Ok(vec![]) };
        self.write(|c| {
            let mut q = c.prepare("SELECT transfer FROM group_transfers WHERE fid=?1")?;
            let mut files = vec![];
            for transfer in q.query_map([fid], |r| r.get::<_, String>(0))?.chain([Ok(copy)]) {
                files.extend(crate::store::changes::forget_file(c, &transfer?)?);
            }
            for table in ["group_transfers", "group_asks", "group_files"] {
                c.execute(&format!("DELETE FROM {table} WHERE fid=?1"), [fid])?;
            }
            Ok(files)
        })
    }
    /// The file of a message in the group's view.
    pub fn group_file_of(&self, gid: &str, history: i64) -> Option<Held> {
        if !here(&self.conn, "group_files") {
            return None;
        }
        let sql = "SELECT f.media,f.path,f.wanted,h.pos,f.sender FROM group_files f JOIN group_history h USING(gid,sender,mid)
            WHERE h.gid=?1 AND h.seq=?2 AND h.body NOT IN('',char(0))";
        type Row = (String, Option<String>, f64, f64, Key);
        let row: rusqlite::Result<Row> = self.conn.query_row(sql, params![gid, history], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        });
        let (media, path, wanted, came, sender) = row.ok()?;
        let media = Media::read(&media).ok()?;
        let path = path.map(|path| self.state_dir().join(path)).filter(|path| path.is_file());
        let album = media.album.as_ref().map_or(0, |(id, _)| {
            let sql = "SELECT count(*) FROM group_files f JOIN group_history h USING(gid,sender,mid)
                WHERE f.gid=?1 AND f.sender=?2 AND instr(f.media,?3)>0 AND h.body NOT IN('',char(0))";
            self.conn.query_row(sql, params![gid, sender, id], |r| r.get(0)).unwrap_or(1)
        });
        Some(Held { media, sender, path, wanted, came, album })
    }
    /// The newest transfer that brings it here, and from whom.
    pub fn group_file_transfer(&self, fid: &str) -> Option<(String, String)> {
        let sql = "SELECT transfer,conv FROM group_transfers WHERE fid=?1 AND outgoing=0 ORDER BY at DESC LIMIT 1";
        self.conn.query_row(sql, [fid], |r| Ok((r.get(0)?, r.get(1)?))).ok()
    }
    /// Who wrote it, as the view names them; empty for the person.
    pub fn group_author(&self, gid: &str, author: &Key) -> Result<String> {
        owner::author_name(&self.conn, gid, &own(&self.conn)?, author)
    }
    /// The newest message there whose words begin with `quoted`, as an answer names it: its handle, who wrote it and
    /// whether the person did.
    pub fn group_quoted(&self, gid: &str, before: i64, fits: impl Fn(&str) -> bool) -> Option<(String, Key)> {
        let sql = "SELECT seq,sender,body FROM group_history WHERE gid=?1 AND seq<>?2 AND body NOT IN('',char(0))
            ORDER BY pos DESC,seq DESC LIMIT 1000";
        let mut q = self.conn.prepare(sql).ok()?;
        let mut rows = q.query(params![gid, before]).ok()?;
        while let Ok(Some(row)) = rows.next() {
            if row.get_ref(2).ok()?.as_str().is_ok_and(&fits) {
                return Some((format!("h{}", row.get::<_, i64>(0).ok()?), row.get(1).ok()?));
            }
        }
        None
    }
}
fn hide(c: &Connection, transfer: &str, fid: &str, gid: &str, conv: &str, outgoing: bool) -> Result<()> {
    let sql = "INSERT OR IGNORE INTO group_transfers(transfer,fid,gid,conv,outgoing,at) VALUES(?1,?2,?3,?4,?5,?6)";
    c.execute(sql, params![transfer, fid, gid, conv, outgoing, unix_now()])?;
    Ok(())
}
