//! A group's title and picture. Its creator sets them, on any of their devices, and tells everybody who joined over
//! their own connection, as the invitation came; nobody passes them on. The newest by its time holds. An app that does
//! not know them is not told: it is once it says that it takes groups with several devices (`own.rs`).
use super::*;

const TITLE: &str = "title";
const PICTURE: &str = "picture";
/// The title the group was created with, once it has another.
const FIRST: &str = "first";
pub const PICTURE_MAX: usize = 48 * 1024;

/// A picture that came, to be checked and drawn anew before anything shows it.
pub struct NewPicture {
    pub gid: String,
    pub at: i64,
    pub jpeg: Vec<u8>,
    by: By,
    /// Another device of the person had it, and told the rest.
    own: bool,
}

/// The device that said it, and when it came.
#[derive(Clone, Copy)]
struct By {
    device: Key,
    came: f64,
}
impl By {
    fn me(c: &Connection) -> Result<Self> {
        Ok(Self { device: Store::read_identity(c)?.ok_or(StoreError::IdentityMismatch)?, came: unix_now() })
    }
}
/// As the person's other devices are told.
fn title_value(title: &str, at: i64, by: &By) -> Value {
    json!({ "title": title, "at": at, "by": hex::encode(by.device), "came": by.came })
}

fn install(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_about(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, what TEXT NOT NULL, at INTEGER NOT NULL,
           value BLOB NOT NULL, PRIMARY KEY(gid,what));
         CREATE TABLE IF NOT EXISTS group_about_by(
           gid TEXT NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, what TEXT NOT NULL, device BLOB NOT NULL,
           at INTEGER NOT NULL, came REAL NOT NULL, value BLOB NOT NULL, PRIMARY KEY(gid,what,device));
         CREATE TABLE IF NOT EXISTS group_picture_new(
           gid TEXT PRIMARY KEY NOT NULL REFERENCES group_threads(gid) ON DELETE CASCADE, at INTEGER NOT NULL,
           value BLOB NOT NULL, own INTEGER NOT NULL, device BLOB NOT NULL, came REAL NOT NULL);",
    )?;
    Ok(())
}
fn installed(c: &Connection) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_picture_new')";
    Ok(c.query_row(sql, [], |r| r.get(0))?)
}
fn held(c: &Connection, gid: &str, what: &str) -> Result<Option<(i64, Vec<u8>)>> {
    if !installed(c)? {
        return Ok(None);
    }
    let sql = "SELECT at,value FROM group_about WHERE gid=?1 AND what=?2";
    Ok(c.query_row(sql, [gid, what], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}
/// Whether it was news.
fn keep(c: &Connection, gid: &str, what: &str, at: i64, value: &[u8], by: &By) -> Result<bool> {
    install(c)?;
    // Said after it was removed, as is known by now.
    if creator(c, gid)? != own(c)? && own::gone_since(c, &by.device)?.is_some_and(|gone| by.came >= gone) {
        return Ok(false);
    }
    let sql = "INSERT INTO group_about_by(gid,what,device,at,came,value) VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT DO UPDATE SET at=excluded.at,came=excluded.came,value=excluded.value WHERE excluded.at>=at";
    c.execute(sql, params![gid, what, by.device, at, by.came, value])?;
    if what == TITLE {
        let first =
            "INSERT OR IGNORE INTO group_about SELECT gid,?2,0,CAST(title AS BLOB) FROM group_threads WHERE gid=?1";
        c.execute(first, [gid, FIRST])?;
    }
    let sql = "INSERT INTO group_about(gid,what,at,value) VALUES(?1,?2,?3,?4)
        ON CONFLICT DO UPDATE SET at=excluded.at,value=excluded.value WHERE excluded.at>=at";
    let news = c.execute(sql, params![gid, what, at, value])? > 0;
    if news && what == TITLE {
        let title = std::str::from_utf8(value).map_err(|_| INVALID)?;
        c.execute("UPDATE group_threads SET title=?2 WHERE gid=?1", [gid, title])?;
    }
    Ok(news)
}
fn next(c: &Connection, gid: &str, what: &str) -> Result<i64> {
    Ok(own::next(held(c, gid, what)?.map_or(0, |(at, _)| at), false))
}
fn creator(c: &Connection, gid: &str) -> Result<Key> {
    c.query_row("SELECT owner FROM group_threads WHERE gid=?1", [gid], |r| r.get(0))
        .optional()?
        .ok_or(StoreError::NotFound)
}
/// Whether this person may change them: the creator, on a device that is theirs.
pub(super) fn may(c: &Connection, gid: &str) -> Result<bool> {
    Ok(!own::removed(c)? && creator(c, gid)? == own(c)?)
}

/// A device of the creator's was removed, and may have told the members something else.
pub(super) fn tell_again(c: &Connection, gid: &str) -> Result<Vec<String>> {
    if !may(c, gid)? {
        return Ok(vec![]);
    }
    let title: String = c.query_row("SELECT title FROM group_threads WHERE gid=?1", [gid], |r| r.get(0))?;
    let (at, _) = held(c, gid, TITLE)?.unwrap_or_default();
    let (at, by) = (own::next(at, true), By::me(c)?);
    keep(c, gid, TITLE, at, title.as_bytes(), &by)?;
    own::about(c, gid, Some(&title_value(&title, at, &by)))?;
    // One that is not here may be on its way from another of the person's devices.
    if let Some((at, jpeg)) = held(c, gid, PICTURE)? {
        keep(c, gid, PICTURE, own::next(at, true), &jpeg, &by)?;
        own::about(c, gid, None)?;
    }
    tell(c, gid, None)
}
/// A removed device told of it: as it was before.
pub(super) fn forget(c: &Connection, gid: &str, title: bool) -> Result<()> {
    if !installed(c)? {
        return Ok(());
    }
    if title {
        let sql = "UPDATE group_threads AS t SET title=(SELECT CAST(value AS TEXT) FROM group_about WHERE gid=t.gid AND what=?2)
            WHERE gid=?1 AND EXISTS(SELECT 1 FROM group_about WHERE gid=?1 AND what=?2)";
        c.execute(sql, [gid, FIRST])?;
    } else {
        c.execute("DELETE FROM group_picture_new WHERE gid=?1", [gid])?;
    }
    for table in ["group_about", "group_about_by"] {
        let sql = format!("DELETE FROM {table} WHERE gid=?1 AND what=?2");
        c.execute(&sql, [gid, if title { TITLE } else { PICTURE }])?;
    }
    Ok(())
}
/// The creator's list says whom they removed: what one of those said after that goes, and what was before holds again.
pub(super) fn drop_gone(c: &Connection, root: &Key) -> Result<()> {
    if !installed(c)? {
        return Ok(());
    }
    let late =
        "device IN(SELECT device_pk FROM chain_devices WHERE root_pk=?1 AND state<>1 AND came>=coalesce(revoked_at,0))
        AND gid IN(SELECT gid FROM group_threads WHERE owner=?1)";
    c.execute(&format!("DELETE FROM group_picture_new WHERE {late}"), [root])?;
    let mut q = c.prepare(&format!("SELECT gid,what FROM group_about_by WHERE {late} GROUP BY gid,what"))?;
    let all =
        q.query_map([root], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    c.execute(&format!("DELETE FROM group_about_by WHERE {late}"), [root])?;
    for (gid, what) in all {
        let sql = "SELECT at,value,device,came FROM group_about_by WHERE gid=?1 AND what=?2 ORDER BY at DESC";
        let mut q = c.prepare(sql)?;
        let left = q.query_map([&gid, &what], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, By { device: r.get(2)?, came: r.get(3)? }))
        })?;
        let left = left.collect::<rusqlite::Result<Vec<_>>>()?;
        forget(c, &gid, what == TITLE)?;
        for (at, value, by) in &left {
            keep(c, &gid, &what, *at, value, by)?;
        }
        // The person's other devices may only have heard what is gone now.
        match left.first() {
            Some((at, value, by)) if what == TITLE => {
                own::about(c, &gid, Some(&title_value(&String::from_utf8_lossy(value), *at, by)))?
            }
            Some(_) => own::about(c, &gid, None)?,
            None => {}
        }
    }
    Ok(())
}
/// To `one` who joined, or to all of them.
pub(super) fn tell(c: &Connection, gid: &str, one: Option<&Key>) -> Result<Vec<String>> {
    if !may(c, gid)? {
        return Ok(vec![]);
    }
    let kind = if owner::managed(c, gid)? { 2 } else { 1 };
    let mut events = vec![];
    if let Some((at, title)) = held(c, gid, TITLE)? {
        events.push(json!([kind, TITLE, gid, at, String::from_utf8_lossy(&title)]));
    }
    if let Some((at, jpeg)) = held(c, gid, PICTURE)? {
        let mut parts = own::parts(&jpeg);
        if parts.is_empty() {
            parts.push([json!(""), json!(0), json!(0), json!("")]);
        }
        events.extend(parts.iter().map(|[id, n, of, part]| json!([kind, PICTURE, gid, at, id, n, of, part])));
    }
    if events.is_empty() {
        return Ok(vec![]);
    }
    let mut q = c.prepare("SELECT root,conv FROM group_members WHERE gid=?1 AND answer=1 AND conv IS NOT NULL")?;
    let joined =
        q.query_map([gid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(Key, String)>>>()?;
    let mut to = vec![];
    for (root, conv) in joined {
        if one.is_none_or(|one| *one == root) && own::able(c, &root)? {
            to.extend(events.iter().map(|event| (root, conv.clone(), event.clone())));
        }
    }
    own::send(c, to.into_iter())
}
/// The same for every group this person created, to a friend whose app was updated.
pub(super) fn tell_friend(c: &Connection, friend: &Key) -> Result<Vec<String>> {
    if !installed(c)? {
        return Ok(vec![]);
    }
    let mut q = c.prepare("SELECT DISTINCT gid FROM group_about")?;
    let mut targets = vec![];
    for gid in q.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        targets.extend(tell(c, &gid, Some(friend))?);
    }
    Ok(targets)
}
/// Whether `event` is one of these; who may send it is for the caller to know.
pub(super) fn is(event: &Value) -> bool {
    matches!(event[1].as_str(), Some(TITLE | PICTURE))
}
/// From the creator, on their device `from`. What was replaced since counts for nothing.
pub(super) fn receive(c: &Connection, gid: &str, from: &Key, event: &Value) -> Result<()> {
    let by = By { device: *from, came: unix_now() };
    let at = own::soon(event[3].as_i64().filter(|at| *at > 0).ok_or(INVALID)?);
    match (event[1].as_str(), event.as_array().map_or(0, Vec::len)) {
        (Some(TITLE), 5) => {
            let title = event[4].as_str().filter(|t| valid_title(t)).ok_or(INVALID)?;
            if keep(c, gid, TITLE, at, title.as_bytes(), &by)? {
                own::about(c, gid, Some(&title_value(title, at, &by)))?;
            }
            Ok(())
        }
        (Some(PICTURE), 8) => {
            if held(c, gid, PICTURE)?.is_some_and(|(before, _)| before > at) {
                return Ok(());
            }
            let parts = &event.as_array().ok_or(INVALID)?[4..];
            let jpeg = if parts[0] == "" {
                Some(vec![])
            } else {
                own::gather(c, &format!("groups.picture.{gid}.{}", hex::encode(from)), parts)?
            };
            match jpeg {
                Some(jpeg) if jpeg.len() > PICTURE_MAX => Err(INVALID),
                Some(jpeg) => arrived(c, gid, at, &jpeg, &by, false),
                None => Ok(()),
            }
        }
        _ => Err(INVALID),
    }
}
fn arrived(c: &Connection, gid: &str, at: i64, jpeg: &[u8], by: &By, own: bool) -> Result<()> {
    install(c)?;
    let sql = "INSERT INTO group_picture_new(gid,at,value,own,device,came) VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT DO UPDATE SET at=excluded.at,value=excluded.value,own=excluded.own,device=excluded.device,came=excluded.came
        WHERE excluded.at>=at";
    c.execute(sql, params![gid, at, jpeg, own, by.device, by.came])?;
    Ok(())
}

// ---- the person's other devices ----

/// Eight bytes of time, when it came in as many, the device that said it, then the picture; nothing after them: removed.
pub(super) fn picture_value(c: &Connection, gid: &str) -> Result<Option<Vec<u8>>> {
    if !installed(c)? {
        return Ok(None);
    }
    let sql = "SELECT at,came,device,value FROM group_about_by JOIN group_about USING(gid,what,at,value) WHERE gid=?1 AND what=?2";
    let told = |r: &rusqlite::Row| {
        let (at, came, device, jpeg): (i64, f64, Key, Vec<u8>) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        Ok([at.to_be_bytes().as_slice(), &came.to_be_bytes(), &device, &jpeg].concat())
    };
    Ok(c.query_row(sql, [gid, PICTURE], told).optional()?)
}
pub(super) fn picture_from_sibling(c: &Connection, gid: &str, value: &[u8]) -> Result<()> {
    let Some((at, rest)) = value.split_first_chunk::<8>() else { return Ok(()) };
    let Some((came, rest)) = rest.split_first_chunk::<8>() else { return Ok(()) };
    let Some((device, jpeg)) = rest.split_first_chunk::<32>().filter(|(_, jpeg)| jpeg.len() <= PICTURE_MAX) else {
        return Ok(());
    };
    let by = By { device: *device, came: f64::from_be_bytes(*came).min(unix_now()) };
    let at = own::soon_own(c, gid, i64::from_be_bytes(*at))?;
    // An older one counts too, once the newer turns out to be a removed device's.
    install(c)?;
    let known = "SELECT EXISTS(SELECT 1 FROM group_about_by WHERE gid=?1 AND what=?2 AND device=?3 AND at>=?4)";
    if c.query_row(known, params![gid, PICTURE, device, at], |r| r.get(0))? {
        return Ok(());
    }
    arrived(c, gid, at, jpeg, &by, true)
}
pub(super) fn title_from_sibling(c: &Connection, gid: &str, value: &Value) -> Result<()> {
    if let (Some(title), Some(at)) = (value["title"].as_str().filter(|t| valid_title(t)), value["at"].as_i64()) {
        let (Ok(device), Some(came)) = (owner::bytes::<32>(&value["by"]), value["came"].as_f64()) else {
            return Ok(());
        };
        let at = own::soon_own(c, gid, at)?;
        keep(c, gid, TITLE, at, title.as_bytes(), &By { device, came: came.min(unix_now()) })?;
    }
    Ok(())
}

impl Store {
    /// The person changes a group they created: its title, its picture (`Some(None)`: none any more), or both.
    pub fn change_group(
        &mut self,
        gid: &str,
        title: Option<&str>,
        picture: Option<Option<&[u8]>>,
    ) -> Result<Vec<String>> {
        if title.is_some_and(|t| !valid_title(t)) || picture.flatten().is_some_and(|p| p.len() > PICTURE_MAX) {
            return Err(INVALID);
        }
        if !super::installed(&self.conn)? {
            return Err(StoreError::NotFound);
        }
        let before = held(&self.conn, gid, PICTURE)?.filter(|_| picture.is_some());
        let targets = self.write(|c| {
            if !may(c, gid)? {
                return Err(INVALID);
            }
            let by = By::me(c)?;
            if let Some(title) = title {
                let at = next(c, gid, TITLE)?;
                keep(c, gid, TITLE, at, title.as_bytes(), &by)?;
                own::about(c, gid, Some(&title_value(title, at, &by)))?;
            }
            if let Some(picture) = picture {
                keep(c, gid, PICTURE, next(c, gid, PICTURE)?, picture.unwrap_or_default(), &by)?;
                own::about(c, gid, None)?;
            }
            tell(c, gid, None)
        })?;
        self.forget_picture_file(before)?;
        Ok(targets)
    }
    /// Pictures that came and wait to be checked ([`Store::keep_group_picture`]).
    pub fn new_group_pictures(&self) -> Result<Vec<NewPicture>> {
        if !installed(&self.conn)? {
            return Ok(vec![]);
        }
        let mut q = self.conn.prepare("SELECT gid,at,value,own,device,came FROM group_picture_new")?;
        let all = q.query_map([], |r| {
            let by = By { device: r.get(4)?, came: r.get(5)? };
            Ok(NewPicture { gid: r.get(0)?, at: r.get(1)?, jpeg: r.get(2)?, own: r.get(3)?, by })
        })?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }
    /// `jpeg`: what `new` looks like drawn anew, empty where the creator took it away. None: it is no picture, and the
    /// one before stays.
    pub fn keep_group_picture(&mut self, new: &NewPicture, jpeg: Option<&[u8]>) -> Result<()> {
        let before = held(&self.conn, &new.gid, PICTURE)?;
        self.keep_picture(new, jpeg)?;
        self.forget_picture_file(before)
    }
    /// The file of a picture that was replaced goes, unless somebody still has the same.
    fn forget_picture_file(&self, before: Option<(i64, Vec<u8>)>) -> Result<()> {
        let Some((_, jpeg)) = before.filter(|(_, jpeg)| !jpeg.is_empty()) else { return Ok(()) };
        let name = format!("{}.jpg", hex::encode(Sha256::digest(&jpeg)));
        let used = "SELECT EXISTS(SELECT 1 FROM group_about WHERE what=?1 AND value=?2)
            OR EXISTS(SELECT 1 FROM group_about_by WHERE what=?1 AND value=?2)
            OR EXISTS(SELECT 1 FROM friends WHERE picture_path LIKE '%'||?3) OR EXISTS(SELECT 1 FROM profile WHERE picture_path LIKE '%'||?3)
            OR EXISTS(SELECT 1 FROM meta WHERE instr(CAST(value AS TEXT),?3)>0)";
        if !self.conn.query_row(used, params![PICTURE, jpeg, name], |r| r.get::<_, bool>(0))? {
            let _ = std::fs::remove_file(self.picture_directory().join(name));
        }
        Ok(())
    }
    fn keep_picture(&mut self, new: &NewPicture, jpeg: Option<&[u8]>) -> Result<()> {
        self.write(|c| {
            c.execute("DELETE FROM group_picture_new WHERE gid=?1 AND at=?2", params![new.gid, new.at])?;
            if let Some(jpeg) = jpeg {
                if keep(c, &new.gid, PICTURE, new.at, jpeg, &new.by)? && !new.own {
                    own::about(c, &new.gid, None)?;
                }
            }
            Ok(())
        })
    }
    /// What a view says of them: the picture, and whether the person may change it and the title.
    pub(super) fn describe_group(&self, group: &mut Value) -> Result<()> {
        let c = &self.conn;
        let Some(gid) = group["group_id"].as_str().map(str::to_owned) else { return Ok(()) };
        if let Some((_, jpeg)) = held(c, &gid, PICTURE)?.filter(|(_, jpeg)| !jpeg.is_empty()) {
            let file = self.picture_directory().join(format!("{}.jpg", hex::encode(Sha256::digest(&jpeg))));
            group["avatar"] =
                json!({ "kind": "image", "path": std::path::absolute(&file).unwrap_or(file).to_string_lossy() });
        }
        group["mentioned"] = json!(mentions::waits(c, &gid)?);
        if may(c, &gid)? {
            group["may_change"] = json!(true);
        }
        // An invitation still waits for its answer.
        if group["state"] != "invited" && own::chat_deleted(c, &gid)? {
            group["chat_deleted"] = json!(true);
        }
        Ok(())
    }
}
