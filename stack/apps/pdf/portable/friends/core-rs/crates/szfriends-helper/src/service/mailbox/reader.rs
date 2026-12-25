//! What an iPhone's notification extension gets from the app (`push_reader`), to say who wrote and what while the app is
//! closed: the key that opens this device's mailbox items, and who writes here. The extension never opens the store or
//! the identity, and can send and acknowledge nothing (`szfriends-reader`).
use super::*;
use base64::Engine as _;
use rusqlite::{Connection, Row};
use szfriends_core::store::groups::friend_name;
use szfriends_reader::{Book, Device, Group, LinkedApp, LinkedChat};

/// The newest of a linked app with very many. The others still have the name that comes with a message.
const LINKED: usize = 4000;

/// All rows that can be read, or none where the tables of a part this profile never used are missing.
fn rows<T>(c: &Connection, sql: &str, read: impl FnMut(&Row) -> rusqlite::Result<T>) -> Vec<T> {
    c.prepare(sql).and_then(|mut q| Ok(q.query_map([], read)?.filter_map(Result::ok).collect())).unwrap_or_default()
}

impl State {
    pub(super) fn reader(&self) -> Option<Value> {
        let device = self.identity.public_key();
        let conn = self.store.connection();
        if self.removed_computer() || devices::is_revoked_device(conn, &device).ok()? {
            return None;
        }
        let root = devices::root_for_device(conn, &device).ok()?.unwrap_or(device);
        let key = crypto::reading_key(&self.identity);
        Some(json!({"key": STANDARD.encode(&key[..]), "device": hex::encode(device), "root": hex::encode(root),
            "url": self.mailbox.mail_url.as_ref().filter(|_| self.mailbox.wake_mail), "book": self.book(&root)}))
    }

    fn book(&self, me: &Key) -> Book {
        let conn = self.store.connection();
        let names: HashMap<String, String> =
            rows(conn, &format!("SELECT f.conversation_id,{} FROM friends f", friend_name()), |r| {
                Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))
            })
            .into_iter()
            .collect();
        let friends = self.store.people_by_latest_interaction().unwrap_or_default();
        let people = friends.iter().filter_map(|person| {
            let root = person.identity_key?;
            let name = names.get(&person.conversation_id).filter(|name| !name.is_empty())?;
            let devices = roster(&self.store, &root)?.into_iter().map(|device| {
                let key = keys::known(&self.store, person, &device);
                let kept = key.and_then(|key| self.store.mailbox_key(&device, &key).ok());
                Device { device, key, signs: kept.is_some_and(|k| k.signs_since.is_some()) }
            });
            Some(szfriends_reader::Person {
                root,
                chat: person.conversation_id.clone(),
                name: name.clone(),
                auto_accept: person.auto_accept,
                devices: devices.collect(),
            })
        });
        let mut from: HashMap<String, Vec<String>> = HashMap::new();
        let mut mine = HashSet::new();
        for (gid, member, chat) in rows(conn, "SELECT gid,root,conv FROM group_members WHERE answer=1", |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Key>(1)?, r.get::<_, Option<String>>(2)?))
        }) {
            if member == *me {
                mine.insert(gid);
            } else if let Some(chat) = chat {
                from.entry(gid).or_default().push(chat);
            }
        }
        let owned: HashSet<String> = rows(conn, "SELECT gid FROM group_distribution", |r| r.get(0)).into_iter().collect();
        let groups = rows(conn, "SELECT gid,title,owner FROM group_threads", |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Key>(2)?))
        });
        let groups = groups.into_iter().filter(|(id, _, _)| mine.contains(id)).filter_map(|(id, title, owner)| {
            let (owned, mine) = (owned.contains(&id), devices::root_for_device(conn, &owner).ok()?.unwrap_or(owner) == *me);
            let mut from = from.remove(&id)?;
            if owned && !mine {
                // Only its owner's items bring its messages.
                let chat = friends.iter().find(|p| p.identity_key == Some(owner))?.conversation_id.clone();
                from.retain(|member| *member == chat);
            }
            Some(Group { from, owned, mine: owned && mine, id, title })
        });
        let linked = format!(
            "SELECT t.app,t.thread,t.title,t.replyable FROM szp_threads t JOIN szp_apps a USING(app)
             WHERE a.linked=1 AND t.outgoing=0 ORDER BY t.ts DESC LIMIT {LINKED}"
        );
        Book {
            preview: self.notify.prefs.preview,
            own: devices::devices_of_root(conn, me).unwrap_or_default().into_iter().map(|d| d.device_key).collect(),
            people: people.collect(),
            groups: groups.collect(),
            apps: rows(conn, "SELECT app,name,peer FROM szp_apps WHERE linked=1", |r| {
                Ok(LinkedApp { id: r.get(0)?, name: r.get(1)?, peer: r.get(2)? })
            }),
            linked: rows(conn, &linked, |r| {
                let (app, thread): (String, String) = (r.get(0)?, r.get(1)?);
                Ok(LinkedChat { chat: format!("app:{app}:{thread}"), title: r.get(2)?, reply: r.get(3)? })
            }),
        }
    }
}
