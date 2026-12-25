//! Who a group's views mean by an id: `you`, a friend's conversation, or `member-…` for another guest of a creator's group.
use super::*;

#[derive(Debug)]
pub struct GroupPerson {
    /// Of a guest who has written nothing: a hash in its place, which is nobody's key.
    pub key: Key,
    pub own: bool,
    /// What the group's view calls a guest who wrote; a friend goes by their own name.
    pub guest: Option<String>,
}

impl Store {
    pub fn group_person(&self, gid: &str, who: &str) -> Result<Option<GroupPerson>> {
        let c = &self.conn;
        if !installed(c)? {
            return Ok(None);
        }
        let known = "SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1)";
        if !c.query_row(known, [gid], |r| r.get::<_, bool>(0))? {
            return Ok(None);
        }
        let me = own(c)?;
        if who == "you" {
            return Ok(Some(GroupPerson { key: me, own: true, guest: None }));
        }
        if !who.starts_with("member-") {
            let member = "SELECT root FROM group_members WHERE gid=?1 AND conv=?2";
            let key: Option<Key> = c.query_row(member, params![gid, who], |r| r.get(0)).optional()?;
            return Ok(key.map(|key| GroupPerson { key, own: key == me, guest: None }));
        }
        if !owner::managed(c, gid)? {
            return Ok(None);
        }
        let authors: Vec<Key> = c
            .prepare("SELECT DISTINCT sender FROM group_posts WHERE gid=?1")?
            .query_map([gid], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = authors.into_iter().filter(|key| *key != me && guest_name(gid, key, "").1 == who);
        let (Some(key), None) = (found.next(), found.next()) else {
            let guest = mentions::guest(c, gid, who)?;
            return Ok(guest.map(|(key, name)| GroupPerson { key, own: false, guest: Some(name) }));
        };
        let alias = "SELECT p.alias FROM group_posts p JOIN group_history h USING(gid,sender,mid)
            WHERE p.gid=?1 AND p.sender=?2 ORDER BY h.seq DESC LIMIT 1";
        let alias: Option<String> = c.query_row(alias, params![gid, key], |r| r.get(0)).optional()?;
        let guest = Some(guest_name(gid, &key, alias.as_deref().unwrap_or("Member")).0);
        Ok(Some(GroupPerson { key, own: false, guest }))
    }
}
