//! Taking back and editing (sz-messenger/feedback/PROTOCOL.md § Taking back and editing). The relay removes an item for
//! anyone who holds the channel's key; a post without words then tells the others why. An edit is a new item that names
//! what it replaces and takes its place here: the item keeps its first ID towards the app, and whatever marked or quoted
//! an earlier version is about the newest one.
use super::reader::{ask, forget, pictures, Content, GONE, REPLACED, SHOWN, TAKEN_BACK};
use super::*;
use rusqlite::{Connection as Db, Row};
use std::collections::HashMap;
use szfriends_core::store::linked;
use szfriends_online::host::https::{Answer as Http11, Call};

/// How many earlier versions an edit names.
const EARLIER_MAX: usize = 20;
/// What is left of an item that is gone waits this long for the edit that takes its place.
const REMEMBERED_MS: i64 = 30 * 86_400_000;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS feedback_was(channel TEXT NOT NULL REFERENCES feedback_channels(id) ON DELETE CASCADE,
 old TEXT NOT NULL,now TEXT NOT NULL,PRIMARY KEY(channel,old));
CREATE INDEX IF NOT EXISTS feedback_now ON feedback_was(channel,now);
CREATE TABLE IF NOT EXISTS feedback_drops(channel TEXT NOT NULL REFERENCES feedback_channels(id) ON DELETE CASCADE,
 id TEXT NOT NULL,next TEXT,note INTEGER NOT NULL,PRIMARY KEY(channel,id));";

pub(super) fn relay_id(id: &Value) -> Option<&str> {
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    id.as_str().filter(|id| id.len() == 32 && id.bytes().all(hex))
}

/// The earlier versions an item says it replaces.
pub(super) fn replaced(content: &Value) -> Vec<String> {
    let all = content["replaces"].as_array().into_iter().flatten();
    all.filter_map(relay_id).take(EARLIER_MAX).map(str::to_owned).collect()
}

/// Of a post that only tells: the item that is gone, and whether an edit takes its place.
pub(super) fn told_gone(content: &Value) -> Option<(String, bool)> {
    let post = &content["post"];
    Some((relay_id(&post["gone"])?.to_owned(), !post["by"].is_null()))
}

/// Which item stands for an earlier one that is not shown any more.
#[derive(Default)]
pub(super) struct Was(HashMap<String, String>);

impl Was {
    pub fn load(db: &Db, channel: &str) -> Result<Self> {
        let sql = "SELECT old,now FROM feedback_was w WHERE channel=?1 AND NOT EXISTS(SELECT 1 FROM feedback_items i
            WHERE i.channel=w.channel AND i.id=w.old AND i.state IN(0,1,3))";
        let mut read = db.prepare(sql).map_err(internal)?;
        let all = read.query_map([channel], |r| Ok((r.get(0)?, r.get(1)?))).map_err(internal)?;
        Ok(Self(all.collect::<rusqlite::Result<_>>().map_err(internal)?))
    }
    pub fn now<'a>(&'a self, id: &'a str) -> &'a str {
        let mut id = id;
        for _ in 0..=EARLIER_MAX {
            match self.0.get(id) {
                Some(next) => id = next,
                None => break,
            }
        }
        id
    }
}

/// The version of an item that is here now, by any of its IDs.
pub(super) fn now_of(db: &Db, channel: &str, id: &str) -> Result<String> {
    Ok(Was::load(db, channel)?.now(id).to_owned())
}

/// A message on its way that takes an earlier one's place.
pub(super) struct Edit {
    pub old: String,
    place: i64,
    root: String,
    since: i64,
}

impl Edit {
    /// Its place among the rows: the old one waits unseen until this one arrived, and is removed at the relay then.
    pub fn keep(&self, db: &Db, channel: &str, id: &str, signed: bool) -> rusqlite::Result<bool> {
        let sql = "UPDATE feedback_items SET state=?3 WHERE channel=?1 AND id=?2 AND state=?4";
        if db.execute(sql, params![channel, self.old, REPLACED, SHOWN])? == 0 {
            return Ok(false);
        }
        let sql = "UPDATE feedback_posts SET place=?3,root=?4,since=?5,signed=?6 WHERE channel=?1 AND id=?2";
        db.execute(sql, params![channel, id, self.place, self.root, self.since, signed])?;
        db.execute("INSERT OR REPLACE INTO feedback_was(channel,old,now) VALUES(?1,?2,?3)", [channel, &self.old, id])?;
        let sql = "INSERT OR REPLACE INTO feedback_drops(channel,id,next,note) VALUES(?1,?2,?3,?4)";
        db.execute(sql, params![channel, self.old, id, signed])?;
        Ok(true)
    }
}

/// An edit that will not go out: what it would have replaced is shown again.
pub(super) fn undo_edit(db: &Db, channel: &str, id: &str) -> rusqlite::Result<()> {
    let sql = "UPDATE feedback_items SET state=?3 WHERE channel=?1 AND state=?4
        AND id IN(SELECT id FROM feedback_drops WHERE channel=?1 AND next=?2)";
    db.execute(sql, params![channel, id, SHOWN, REPLACED])?;
    db.execute("DELETE FROM feedback_drops WHERE channel=?1 AND next=?2", [channel, id])?;
    db.execute("DELETE FROM feedback_was WHERE channel=?1 AND now=?2", [channel, id])?;
    Ok(())
}

/// A kept item, as far as a change of it goes.
struct Held {
    state: i64,
    writer: Option<[u8; 32]>,
    received: i64,
    place: i64,
    root: Option<String>,
    since: i64,
    text: String,
    info: Value,
    image: Option<String>,
    mark: bool,
}

fn held(db: &Db, channel: &str, id: &str) -> Option<Held> {
    let sql = "SELECT state,writer,received,coalesce(place,n),root,coalesce(since,received),text,info,image,
        done IS NOT NULL FROM feedback_items WHERE channel=?1 AND id=?2";
    let row = |r: &Row| {
        Ok(Held {
            state: r.get(0)?,
            writer: r.get(1)?,
            received: r.get(2)?,
            place: r.get(3)?,
            root: r.get(4)?,
            since: r.get(5)?,
            text: r.get(6)?,
            info: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
            image: r.get(8)?,
            mark: r.get(9)?,
        })
    };
    db.query_row(sql, [channel, id], row).ok()
}

impl State {
    /// Whether the person wrote it, from any of their devices.
    fn held_mine(&self, id: &str, held: &Held) -> bool {
        match &held.writer {
            Some(key) => self.channel_mine(key, held.received),
            None => linked::is_own_feedback(self.store.connection(), id),
        }
    }

    /// `state`, and nothing left of what it said but who wrote it.
    pub(super) fn channel_empty(&self, channel: &str, id: &str, state: i64) {
        let db = self.store.connection();
        let Some(held) = held(db, channel, id) else { return };
        let info = match held.info["post"]["key"].is_string() {
            true => json!({"post":{"key":held.info["post"]["key"],"name":held.info["post"]["name"],
                "friends_id":held.info["post"]["friends_id"]}}),
            false => json!({}),
        };
        let sql = "UPDATE feedback_items SET state=?3,text='',info=?4,image=NULL,done=NULL,about=NULL
            WHERE channel=?1 AND id=?2";
        if db.execute(sql, params![channel, id, state, info.to_string()]).is_ok() {
            if let Some(image) = held.image {
                remove(&pictures(&self.store, channel).join(image));
            }
        }
    }

    /// The relay has this item no more.
    pub(super) fn channel_lost(&self, channel: &str, id: &str, n: i64) {
        let db = self.store.connection();
        let Some(held) = held(db, channel, id) else { return };
        match held.state {
            SHOWN => {
                let replaced = db
                    .prepare("SELECT 1 FROM feedback_was WHERE channel=?1 AND old=?2")
                    .and_then(|mut q| q.exists([channel, id]))
                    .unwrap_or(false);
                // Nothing is told of feedback: that would show whose it was. Its writer's own devices know.
                let own = held.writer.is_none() && !replaced && self.held_mine(id, &held);
                self.channel_empty(channel, id, if own { TAKEN_BACK } else { GONE });
                self.channel_joined(channel, id);
            }
            TAKEN_BACK => {}
            GONE if now_ms() - held.received < REMEMBERED_MS => {}
            _ => forget(&self.store, channel, n),
        }
    }

    /// `item` has just been read: what it replaces, what replaces it, and what it says is gone.
    pub(super) fn channel_changes(&self, channel: &str, item: &str, content: &Content) {
        let db = self.store.connection();
        for old in content.replaces.iter().filter(|old| *old != item) {
            let sql = "INSERT OR IGNORE INTO feedback_was(channel,old,now) VALUES(?1,?2,?3)";
            let _ = db.execute(sql, [channel, old, item]);
        }
        self.channel_join(channel, item);
        self.channel_joined(channel, item);
        let Some((gone, replaced)) = &content.gone else { return };
        // A list that was read first already missed it.
        let Some(old) = held(db, channel, gone).filter(|old| matches!(old.state, SHOWN | GONE)) else { return };
        let writer = content.writer;
        let id_of = |info: &Value| info["post"]["friends_id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned);
        let same = writer.is_some()
            && old.writer.is_some()
            && (self.same_person((writer, i64::MAX), (old.writer, old.received))
                || id_of(&content.info).is_some_and(|id| id_of(&old.info) == Some(id)));
        self.channel_empty(channel, gone, if same && !replaced { TAKEN_BACK } else { GONE });
        self.channel_joined(channel, gone);
    }

    fn same_person(&self, (a, at): (Option<[u8; 32]>, i64), (b, then): (Option<[u8; 32]>, i64)) -> bool {
        a == b || matches!((a, b), (Some(a), Some(b)) if self.channel_mine(&a, at) && self.channel_mine(&b, then))
    }

    /// The edit that names `old`, if it is here, takes its place.
    fn channel_joined(&self, channel: &str, old: &str) {
        let sql = "SELECT now FROM feedback_was WHERE channel=?1 AND old=?2";
        if let Ok(edit) = self.store.connection().query_row(sql, [channel, old], |r| r.get::<_, String>(0)) {
            self.channel_join(channel, &edit);
        }
    }

    /// `edit` takes the place of what it replaces, as far as that is its writer's: anybody can write feedback that names
    /// an item, so it counts only once that item is gone.
    fn channel_join(&self, channel: &str, edit: &str) {
        let db = self.store.connection();
        let Some(new) = held(db, channel, edit).filter(|new| new.state == SHOWN) else { return };
        let olds = db.prepare("SELECT old FROM feedback_was WHERE channel=?1 AND now=?2").and_then(|mut q| {
            q.query_map([channel, edit], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()
        });
        for id in olds.unwrap_or_default() {
            let Some(old) = held(db, channel, &id) else { continue };
            let allowed = match (old.state, new.writer) {
                (GONE, _) => true,
                (SHOWN, Some(_)) => {
                    self.same_person((new.writer, new.received), (old.writer, old.received)) && old.writer.is_some()
                }
                (SHOWN | TAKEN_BACK, None) => {
                    old.writer.is_none() && self.held_mine(&id, &old) && self.held_mine(edit, &new)
                }
                _ => false,
            };
            if !allowed {
                continue;
            }
            let sql = "UPDATE feedback_items SET since=CASE WHEN ?3<coalesce(place,n) THEN ?5 ELSE since END,
                root=CASE WHEN ?3<coalesce(place,n) THEN ?4 ELSE root END,place=min(coalesce(place,n),?3)
                WHERE channel=?1 AND id=?2";
            let root = old.root.as_ref().unwrap_or(&id);
            if db.execute(sql, params![channel, edit, old.place, root, old.since]).is_ok() {
                self.channel_empty(channel, &id, REPLACED);
            }
        }
    }

    /// Whether the person can still change `id`, and whether to say who wrote what goes.
    pub(super) fn channel_recall(&mut self, at: usize, item: &str) -> Result<()> {
        let channel = self.feedback.channels[at].id.clone();
        let db = self.store.connection();
        let id = now_of(db, &channel, item)?;
        let note = if let Some(held) = held(db, &channel, &id).filter(|h| h.state == SHOWN) {
            let mine = self.held_mine(&id, &held);
            if held.writer.is_some() && !mine {
                return Err(error("not_allowed"));
            }
            // Feedback of others goes without a word.
            self.channel_empty(&channel, &id, if mine { TAKEN_BACK } else { GONE });
            held.writer.is_some()
        } else {
            // At the relay, but its list has not named it yet.
            let sql = "UPDATE feedback_posts SET state=?3,text='',done=NULL,about=NULL
                WHERE channel=?1 AND id=?2 AND state=1 RETURNING signed,image";
            let row = |r: &Row| Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?));
            let taken = db.query_row(sql, params![channel, id, TAKEN_BACK], row).optional().map_err(internal)?;
            let (signed, image) = taken.ok_or_else(|| error("stale"))?;
            db.execute("UPDATE feedback_posts SET image=NULL WHERE channel=?1 AND id=?2", [&channel, &id])
                .map_err(internal)?;
            if let Some(image) = image {
                remove(&pictures(&self.store, &channel).join(image));
            }
            signed
        };
        let sql = "INSERT OR REPLACE INTO feedback_drops(channel,id,note) VALUES(?1,?2,?3)";
        self.store.connection().execute(sql, params![channel, id, note]).map_err(internal)?;
        self.feedback_changed();
        self.drops_hurry();
        Ok(())
    }

    /// The new version of an own message that is at the relay, ready to be sealed. `None`: nothing changed.
    pub(super) fn channel_edit(&self, at: usize, item: &str, text: &str, version: &str) -> Result<Option<post::Draft>> {
        let channel = &self.feedback.channels[at].id;
        let db = self.store.connection();
        let id = now_of(db, channel, item)?;
        let old = held(db, channel, &id).filter(|h| h.state == SHOWN && !h.mark).ok_or_else(|| error("stale"))?;
        if !self.held_mine(&id, &old) {
            return Err(error("not_allowed"));
        }
        let text = text.trim();
        if text == old.text {
            return Ok(None);
        }
        let picture = old
            .image
            .as_ref()
            .map(|image| (pictures(&self.store, channel).join(image), old.info["image"]["hidden"] == true));
        let said = json!({"text":text,"image_path":picture.as_ref().map(|(path, _)| path)});
        let mut content = if old.writer.is_some() {
            self.channel_content(channel, &said, version)?
        } else {
            send::content(&said, version)?
        };
        if old.writer.is_some() {
            if old.info["post"]["quote"].is_object() {
                content["post"]["quote"] = old.info["post"]["quote"].clone();
            }
        } else {
            for name in ["app", "system", "device", "screen", "language", "sent_at_ms", "reply_to"] {
                if !old.info[name].is_null() {
                    content[name] = old.info[name].clone();
                }
            }
        }
        let mut earlier = vec![id.clone()];
        while earlier.len() < EARLIER_MAX {
            let sql = "SELECT old FROM feedback_was WHERE channel=?1 AND now=?2 LIMIT 1";
            let before = db.query_row(sql, [channel, earlier.last().expect("one")], |r| r.get::<_, String>(0));
            match before.optional().map_err(internal)?.filter(|id| !earlier.contains(id)) {
                Some(before) => earlier.push(before),
                None => break,
            }
        }
        earlier.reverse();
        content["replaces"] = json!(earlier);
        Ok(Some(post::Draft {
            content,
            picture,
            ours: true,
            signed: old.writer.is_some(),
            edit: Some(Edit {
                root: old.root.unwrap_or_else(|| id.clone()),
                old: id,
                place: old.place,
                since: old.since,
            }),
        }))
    }

    pub(super) fn drops_hurry(&mut self) {
        if !self.feedback.drops_held {
            (self.feedback.drops_fails, self.feedback.drops_at) = (0, None);
        }
        self.drops_pump();
    }

    /// Removes at the relay what the person took back, or edited once the new version is there, and tells the others.
    pub(super) fn drops_pump(&mut self) {
        let feedback = &self.feedback;
        if feedback.drops.is_some() || feedback.drops_at.is_some_and(|at| at > Instant::now()) || self.mobile_data_off()
        {
            return;
        }
        let sql = "SELECT channel,id,next,note FROM feedback_drops d WHERE next IS NULL OR NOT EXISTS(
            SELECT 1 FROM feedback_posts p WHERE p.channel=d.channel AND p.id=d.next AND p.state IN(0,2)) ORDER BY rowid LIMIT 1";
        let row = |r: &Row| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, bool>(3)?))
        };
        let Ok((channel, id, next, note)) = self.store.connection().query_row(sql, [], row) else { return };
        let Some(at) = self.feedback.channels.iter().position(|c| c.id == channel) else { return };
        let note: Option<Result<_>> = note.then(|| {
            let mut content = send::stamped("", "", &Value::Null);
            content["post"] = self.channel_writer()?;
            content["post"]["quote"] = json!({"id":id,"text":""});
            content["post"]["gone"] = json!(id);
            if let Some(next) = &next {
                content["post"]["by"] = json!(next);
            }
            Ok((serde_json::to_vec(&content).map_err(internal)?, self.identity_again()?))
        });
        let Ok(note) = note.transpose() else { return };
        let serial = self.feedback.next_serial();
        let of = &self.feedback.channels[at];
        let Some((mut http, cancel)) = client(&of.host) else { return };
        let (reader, mut skew, input) = (of.reader.clone(), of.skew, self.input.clone());
        self.feedback.drops = Some(Running::new(serial, cancel, 120));
        let work = move || {
            // The others hear why before it is gone, so that its line does not vanish first. A failure of one does not
            // hold up the other; each gives its answer and how long to wait.
            let failed = |answer: std::io::Result<Http11>| answer.map_or((0, None), |a| (a.status, a.retry_after));
            let mut tell = |json: &[u8], identity: &szfriends_core::identity::Identity| {
                let Some(item) = seal::seal_post(&reader, identity, json, &[]) else { return Ok(()) };
                let proof = reader.authorization("POST", "/v1/feedback", now_ms() + skew);
                let answer = http.call(&Call {
                    method: "POST",
                    path: "/v1/feedback",
                    authorization: Some(&proof),
                    body: Some(&item),
                    wait: Duration::from_secs(30),
                    max: 4096,
                });
                match answer {
                    Ok(answer) if matches!(answer.status, 200 | 400 | 413) => Ok(()),
                    answer => Err(failed(answer)),
                }
            };
            let told = note.as_ref().map_or(Ok(()), |(json, identity)| tell(json, identity));
            let removed = match ask(&mut http, &reader, &mut skew, "DELETE", &format!("/v1/feedback/{id}"), 15, 4096) {
                Ok(answer) if matches!(answer.status, 200 | 204) => Ok(()),
                answer => Err(failed(answer)),
            };
            let back = move |state: &mut State| {
                if state.feedback.drops.as_ref().is_none_or(|run| run.serial != serial) {
                    return;
                }
                if let Some(run) = state.feedback.drops.take() {
                    run.finish();
                }
                // One that is gone is asked for again without harm; a second note would only be another item.
                let sql = match (told, removed) {
                    (Ok(()), Ok(())) => Some("DELETE FROM feedback_drops WHERE channel=?1 AND id=?2"),
                    (Ok(()), _) => Some("UPDATE feedback_drops SET note=0 WHERE channel=?1 AND id=?2"),
                    _ => None,
                };
                let saved = sql.map_or(Ok(0), |sql| state.store.connection().execute(sql, [&channel, &id]));
                let feedback = &mut state.feedback;
                (feedback.drops_held, feedback.drops_at) = (false, None);
                if let Err((status, retry_after)) = told.and(removed) {
                    feedback.drops_fails += 1;
                    let asked = told_to_wait(status, retry_after, feedback.drops_fails);
                    feedback.drops_held = asked.is_some();
                    feedback.drops_at =
                        Some(Instant::now() + asked.unwrap_or_default().max(pause(feedback.drops_fails)));
                    crate::log!("feedback: a message is not taken back yet (answer {status})");
                } else if saved.is_err() {
                    feedback.drops_at = Some(Instant::now() + pause(1));
                } else {
                    feedback.drops_fails = 0;
                    state.drops_pump();
                }
            };
            let _ = input.send(Input::Deferred(Box::new(back)));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }
}
