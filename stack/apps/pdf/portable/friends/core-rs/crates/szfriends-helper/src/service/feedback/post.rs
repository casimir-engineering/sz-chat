//! Writing in a channel whose reader key is here. A post is sealed and signed as the person taps Send; the same bytes
//! go out until the relay has them. Until the channel's list names it, it is shown from its own table, under the id
//! the relay will give it, so it never appears twice. A post is somebody's only when both its signatures hold; what
//! does not hold is feedback, whatever it says.
use super::done::{text_of, Marks, VISIBLE};
use super::reader::{ask, count, pictures, unpack, Content, Show, TAKEN_BACK};
use super::seal::{Opened, Reader};
use super::*;
use rusqlite::{Connection as Db, Row};
use szfriends_core::identity::chain::DeviceState;
use szfriends_core::store::{devices, linked, Relation};
use szfriends_online::host::attestation::{Attestation, Verdict};
use szfriends_online::host::https::Call;
use szfriends_online::host::list::HostList;

const NAME_MAX: usize = 40;
const QUOTE_MAX: usize = 200;
const SENDING: i64 = 0;
const SENT: i64 = 1;
/// The relay will never take it.
pub(super) const FAILED: i64 = 2;

/// What a channel's own posts are waiting for.
#[derive(Default)]
pub(super) struct Sending {
    waiting: usize,
    /// Being sealed: they count, but are not on disk yet.
    sealing: usize,
    /// When the last one was written, in ms: the next is later.
    last: i64,
    pub run: Option<Running>,
    /// The post it carries.
    current: String,
    pub pace: Pace,
}

impl Sending {
    pub fn load(store: &Store, channel: &str) -> Self {
        let sql = "SELECT sum(state=0),max(made) FROM feedback_posts WHERE channel=?1";
        let read = |r: &Row| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?));
        let (waiting, last) = store.connection().query_row(sql, [channel], read).unwrap_or_default();
        Self { waiting: waiting.unwrap_or(0) as usize, last: last.unwrap_or(0), ..Self::default() }
    }
    /// How many are not at the relay yet.
    pub fn held_back(&self) -> usize {
        self.waiting + self.sealing
    }
}

pub(super) fn path(store: &Store, id: &str) -> PathBuf {
    folder(store).join("posts").join(id)
}

fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn quoted_text(text: &str) -> String {
    cut(clean(text, true).trim(), QUOTE_MAX)
}

pub(super) fn key_of(post: &Value) -> Option<[u8; 32]> {
    b64::decode_url(post["key"].as_str()?, 32)?.try_into().ok()
}

/// The device that wrote an item and what it says of itself, its Friends ID only when the host confirms it. `None`:
/// not a post.
pub(super) fn proven(
    reader: &Reader,
    hosts: Option<&HostList>,
    item: &[u8],
    opened: &Opened,
    received: i64,
) -> Option<([u8; 32], Value)> {
    let post = &opened.content["post"];
    let key = key_of(post)?;
    if !seal::is_post(reader, item, opened, &key) {
        return None;
    }
    let mut about = json!({"name":cut(&short(&post["name"]), NAME_MAX),"key":post["key"]});
    let claimed = post["friends_id"].as_str().unwrap_or_default();
    if !claimed.is_empty() {
        let shown = Attestation::from_value(&post["attestation"])?;
        if shown.friends_id != claimed || shown.identity_key != key {
            return None;
        }
        match hosts.map(|list| shown.check(list, claimed, &key, received as f64 / 1000.)) {
            Some(Verdict::Valid) => about["friends_id"] = json!(claimed),
            // It cannot be told whose ID it is: a post without one.
            None | Some(Verdict::UnknownHost | Verdict::Expired) => {}
            Some(_) => return None,
        }
    }
    let quote = &post["quote"];
    if let Some(id) = quote["id"].as_str().filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())) {
        about["quote"] = json!({"id":id,"text":quoted_text(quote["text"].as_str().unwrap_or_default())});
        let name = cut(&short(&quote["name"]), NAME_MAX);
        if !name.is_empty() {
            about["quote"]["name"] = json!(name);
        }
    }
    Some((key, about))
}

/// Something to seal and send.
pub(super) struct Draft {
    pub content: Value,
    /// The picture's file and whether it is covered.
    pub picture: Option<(PathBuf, bool)>,
    /// The file is this program's or the app's own copy for this: it goes once the message is kept.
    pub ours: bool,
    /// A post. Feedback goes without a name, also when it is sent again with other words.
    pub signed: bool,
    pub edit: Option<change::Edit>,
}

/// What happens once a message is safe on disk, with its ID.
pub(super) type Then = Box<dyn FnOnce(&mut State, Result<String>) + Send>;

pub(super) fn answer(reply: Reply) -> Then {
    Box::new(|_, kept| match kept {
        Ok(item) => reply.ok(json!({"item":item})),
        Err(e) => reply.error(e.code, None, Value::Object(e.details)),
    })
}

/// A row of `feedback_posts` as `channel_entry` reads it.
const POST_ROW: &str = "id,made,text,info,image,place,done,coalesce(since,made),coalesce(root,id),1,state";

pub(super) fn strings(db: &Db, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Vec<String>> {
    db.prepare(sql)?.query_map(args, |r| r.get(0))?.collect()
}

pub(super) fn ids_in(db: &Db, channel: &str) -> rusqlite::Result<HashSet<String>> {
    let mut read = db.prepare("SELECT id FROM feedback_posts WHERE channel=?1")?;
    let ids = read.query_map([channel], |r| r.get(0))?.collect();
    ids
}

pub(super) fn ids(store: &Store, channel: &str) -> HashSet<String> {
    ids_in(store.connection(), channel).unwrap_or_default()
}

/// The relay's list names a post written here: it takes its place among the items.
pub(super) fn arrived(
    db: &Db,
    channel: &str,
    id: &str,
    n: i64,
    received: i64,
    writer: &[u8; 32],
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO feedback_items(channel,id,n,received,state,text,info,image,writer,done,about,place,root,since)
        SELECT channel,id,?3,?4,CASE state WHEN 3 THEN 3 ELSE 1 END,text,info,image,CASE signed WHEN 0 THEN NULL ELSE ?5 END,
        done,about,place,root,since FROM feedback_posts WHERE channel=?1 AND id=?2 ON CONFLICT DO NOTHING",
        params![channel, id, n, received, writer],
    )?;
    db.execute("DELETE FROM feedback_posts WHERE channel=?1 AND id=?2", [channel, id])?;
    Ok(())
}

/// Posts the relay had before `began`, which a whole list asked for then did not name.
pub(super) fn sent_before(db: &Db, channel: &str, began: i64) -> rusqlite::Result<Vec<String>> {
    let mut read = db.prepare("SELECT id FROM feedback_posts WHERE channel=?1 AND state IN(1,3) AND sent<?2")?;
    let ids = read.query_map(params![channel, began], |r| r.get(0))?.collect();
    ids
}

/// Removes a post that is not among the items yet, with its picture and its sealed bytes.
pub(super) fn forget(store: &Store, channel: &str, id: &str) {
    let db = store.connection();
    let sql = "DELETE FROM feedback_posts WHERE channel=?1 AND id=?2 RETURNING image";
    if let Ok(image) = db.query_row(sql, [channel, id], |r| r.get::<_, Option<String>>(0)) {
        remove(&path(store, id));
        if let Some(image) = image {
            remove(&pictures(store, channel).join(image));
        }
    }
}

/// Files and rows that a stop left without each other. A post whose bytes are gone cannot be sent.
pub(super) fn tidy(store: &Store) {
    let db = store.connection();
    let rows = || -> rusqlite::Result<Vec<(String, i64)>> {
        db.prepare("SELECT id,state FROM feedback_posts")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
    };
    let Ok(rows) = rows() else { return };
    for entry in std::fs::read_dir(folder(store).join("posts")).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if !rows.iter().any(|(id, state)| matches!(*state, SENDING | FAILED) && name.to_str() == Some(id)) {
            remove(&entry.path());
        }
    }
    for (id, _) in rows.iter().filter(|(id, state)| *state == SENDING && missing_payload(&path(store, id))) {
        let _ = db.execute("UPDATE feedback_posts SET state=?2 WHERE id=?1", params![id, FAILED]);
    }
}

impl State {
    /// Whether this person wrote something that arrived at `received` with the device `key`.
    pub(super) fn channel_mine(&self, key: &[u8; 32], received: i64) -> bool {
        if *key == self.identity.public_key() {
            return true;
        }
        let chain = devices::own_chain(self.store.connection()).ok().flatten();
        chain.as_ref().and_then(|c| c.device(key)).is_some_and(|d| match d.state {
            DeviceState::Authorized => true,
            // What it wrote before it was removed.
            DeviceState::Revoked => d.revoked_at.is_some_and(|at| (received as f64) < at * 1000.),
            DeviceState::Void => false,
        })
    }

    pub(super) fn channel_author(&self, post: &Value, received: i64) -> Value {
        let key = key_of(post);
        let mine = key.is_some_and(|k| self.channel_mine(&k, received));
        let mut author = json!({"id":post["key"],"name":post["name"],"mine":mine});
        let friends_id = if mine {
            let sql = "SELECT friends_id FROM profile WHERE id=1";
            self.store.connection().query_row(sql, [], |r| r.get::<_, Option<String>>(0)).ok().flatten()
        } else {
            // A friend's other devices show no proof of their own, but their friends know them.
            let friend = key.and_then(|k| self.store.person_with_identity_key(&k).ok().flatten());
            let known =
                friend.filter(|p| p.relation == Relation::Friend && !p.key_change_pending && p.friends_id_confirmed);
            post["friends_id"].as_str().map(str::to_owned).or(known.and_then(|p| p.friends_id))
        };
        if let Some(friends_id) = friends_id {
            author["friends_id"] = json!(friends_id);
        }
        author
    }

    /// The text of an item of this channel that is here, and its writer's name if it is a post. Its ID is the one the
    /// app knows, or for the others (`now`) the one the relay has.
    pub(super) fn channel_quote(&self, channel: &str, was: &change::Was, id: &str, now: bool) -> Option<Value> {
        let sql = "SELECT text,info,done,coalesce(root,id) FROM feedback_items WHERE channel=?1 AND id=?2 AND state=1
            UNION ALL SELECT text,info,done,coalesce(root,id) FROM feedback_posts WHERE channel=?1 AND id=?2 AND state<>3
            LIMIT 1";
        let id = was.now(id);
        let row = |r: &Row| Ok((text_of(r.get(2)?, r.get(0)?), r.get::<_, String>(1)?, r.get::<_, String>(3)?));
        let (text, info, shown) = self.store.connection().query_row(sql, [channel, id], row).ok()?;
        let info: Value = serde_json::from_str(&info).ok()?;
        let mut quote = json!({"id":if now { id } else { &shown },"text":quoted_text(&text)});
        if let Some(name) = info["post"]["name"].as_str().filter(|name| !name.is_empty()) {
            quote["name"] = json!(name);
        }
        Some(quote)
    }

    /// An item as the app gets it, without its place, and the ID the relay has for it. The row: ID, time, text, info,
    /// picture, place, whether it is a mark that says done, the time and ID to show, and its state as an item and as a
    /// post (`None` for one that is not).
    pub(super) fn channel_entry(&self, channel: &str, marks: &Marks, row: &Row) -> Result<(String, Value)> {
        let id: String = row.get(0).map_err(internal)?;
        let mark: Option<bool> = row.get(6).map_err(internal)?;
        let received: i64 = row.get(1).map_err(internal)?;
        let info: String = row.get(3).map_err(internal)?;
        let shown: String = row.get(8).map_err(internal)?;
        let (state, sending): (i64, Option<i64>) = (row.get(9).map_err(internal)?, row.get(10).map_err(internal)?);
        let mut item: Value = serde_json::from_str(&info).map_err(internal)?;
        let post = item.as_object_mut().and_then(|item| item.remove("post"));
        item["kind"] = json!(if post.is_some() { "post" } else { "feedback" });
        let text: String = row.get(2).map_err(internal)?;
        if state == TAKEN_BACK || sending == Some(TAKEN_BACK) {
            item["gone"] = json!(true);
        } else if mark.is_some() {
            // Its words lose the sign once another mark counts.
            let about = post.as_ref().and_then(|post| post["quote"]["id"].as_str()).unwrap_or_default();
            let counts = sending == Some(FAILED) || marks.of(about).is_some_and(|counting| counting.id == id);
            item["text"] = json!(if counts || text.is_empty() { text_of(mark, text) } else { text });
            item["mark"] = json!(true);
        } else {
            item["text"] = json!(text);
            if let Some(reactions) = marks.reactions.get(marks.was.now(&id)) {
                item["reactions"] = reactions.clone();
            }
            if let Some(done) = self.channel_done_of(marks, &id) {
                item["done"] = done;
            }
        }
        if shown != id {
            item["edited"] = json!(true);
        }
        item["id"] = json!(shown);
        item["received_at_ms"] = json!(row.get::<_, i64>(7).map_err(internal)?);
        if let Some(image) = row.get::<_, Option<String>>(4).map_err(internal)? {
            item["image_path"] = json!(pictures(&self.store, channel).join(image));
        }
        match post {
            Some(post) => {
                item["author"] = self.channel_author(&post, received);
                if item["author"]["mine"] == true {
                    item["state"] = json!("sent");
                }
                if let Some(id) = post["quote"]["id"].as_str() {
                    // What it really says, where that is known here.
                    let here = self.channel_quote(channel, &marks.was, id, false);
                    item["quote"] = here.unwrap_or_else(|| post["quote"].clone());
                }
            }
            None if sending.is_some() || linked::is_own_feedback(self.store.connection(), &id) => {
                item["mine"] = json!(true);
                item["state"] = json!("sent");
            }
            None => {}
        }
        if let Some(sending) = sending {
            item["state"] = json!(match sending {
                SENDING => "sending",
                FAILED => "failed",
                _ => "sent",
            });
        }
        Ok((id, item))
    }

    /// The newest `limit` items below the place `before`, oldest first; only what is open, or also the lines that say
    /// that something was taken back. An own message that is on its way as an edit stands where the first one did.
    pub(super) fn channel_page(
        &self,
        channel: &str,
        marks: &Marks,
        before: i64,
        limit: usize,
        show: Show,
    ) -> Result<Vec<(String, Value)>> {
        let sql = format!(
            "SELECT id,received,text,info,image,coalesce(place,n) AS at,done,coalesce(since,received),coalesce(root,id),
            state,NULL FROM feedback_items WHERE channel=?1 AND (state=1 OR (state=3 AND ?4)) AND at<?2 AND at>?3 AND {VISIBLE}
            UNION ALL SELECT {POST_ROW} FROM feedback_posts WHERE channel=?1 AND place<?2 AND place>?3
            AND (state<>3 OR ?4) AND {VISIBLE} ORDER BY 6 DESC"
        );
        let floor = self.feedback.channels.iter().find(|c| c.id == channel).and_then(|c| c.floor()).unwrap_or(0);
        let mut read = self.store.connection().prepare(&sql).map_err(internal)?;
        let mut rows = read.query(params![channel, before, floor, show == Show::Chat]).map_err(internal)?;
        let mut items = vec![];
        while items.len() < limit {
            let Some(row) = rows.next().map_err(internal)? else { break };
            let (id, mut item) = self.channel_entry(channel, marks, row)?;
            if show == Show::Open && !reader::is_open(&item, marks.of(&id).is_some()) {
                continue;
            }
            item["n"] = json!(row.get::<_, i64>(5).map_err(internal)?);
            items.push((id, item));
        }
        items.reverse();
        Ok(items)
    }

    /// Own posts the channel's list has not named yet, oldest first.
    pub(super) fn channel_unsent(&self, channel: &str, marks: &Marks, show: Show) -> Result<Vec<(String, Value)>> {
        // One that failed is shown in any case: the person decides what becomes of it.
        let sql = format!(
            "SELECT {POST_ROW} FROM feedback_posts WHERE channel=?1 AND place IS NULL AND (state={FAILED} OR {VISIBLE}) AND about IS NOT 'react'
            AND (state<>3 OR ?2) ORDER BY made"
        );
        let mut read = self.store.connection().prepare(&sql).map_err(internal)?;
        let mut rows = read.query(params![channel, show == Show::Chat]).map_err(internal)?;
        let mut items = vec![];
        while let Some(row) = rows.next().map_err(internal)? {
            items.push(self.channel_entry(channel, marks, row)?);
        }
        Ok(items)
    }

    /// The newest item in short, for the list of chats.
    pub(super) fn channel_latest(&self, channel: &str) -> Result<Option<Value>> {
        let marks = self.channel_marks(channel)?;
        let item = self.channel_page(channel, &marks, i64::MAX, 1, Show::Items)?.pop();
        let post = self.channel_unsent(channel, &marks, Show::Items)?.pop();
        let time = |item: &Option<(String, Value)>| item.as_ref().and_then(|(_, i)| i["received_at_ms"].as_i64());
        let newest = if time(&post) > time(&item) { post } else { item };
        Ok(newest.map(|(_, item)| {
            let mut latest = json!({"text":cut(item["text"].as_str().unwrap_or_default(), 320),
                "timestamp_ms":item["received_at_ms"],"image":!item["image_path"].is_null()});
            for name in ["n", "author"] {
                if !item[name].is_null() {
                    latest[name] = item[name].clone();
                }
            }
            latest
        }))
    }

    pub(super) fn posts_counted(&mut self, at: usize) {
        let channel = &mut self.feedback.channels[at];
        let sql = "SELECT count(*) FROM feedback_posts WHERE channel=?1 AND state=0";
        channel.posts.waiting = count(self.store.connection(), sql, [&channel.id]).unwrap_or(0) as usize;
    }

    pub(super) fn identity_again(&self) -> Result<szfriends_core::identity::Identity> {
        szfriends_core::identity::Identity::from_secret_item(&self.identity.secret_item()).map_err(internal)
    }

    /// What a post says of who wrote it.
    pub(super) fn channel_writer(&self) -> Result<Value> {
        let sql = "SELECT name FROM profile WHERE id=1";
        let name = self.store.connection().query_row(sql, [], |r| r.get::<_, Option<String>>(0)).optional();
        let name = cut(&short(&json!(name.map_err(internal)?.flatten())), NAME_MAX);
        let mut post = json!({"name":name,"friends_id":"","key":b64::encode_url(&self.identity.public_key())});
        let shown = self.attestation_for_our_answer().and_then(|a| serde_json::from_slice::<Value>(&a).ok());
        if let Some(shown) = shown {
            post["friends_id"] = shown["friends_id"].clone();
            post["attestation"] = shown;
        }
        Ok(post)
    }

    /// The post's content without its proof.
    pub(super) fn channel_content(&self, channel: &str, req: &Value, version: &str) -> Result<Value> {
        let mut content = send::content(req, version)?;
        let mut post = self.channel_writer()?;
        post["quote"] = match &req["quote_item"] {
            Value::Null => Value::Null,
            id => {
                let was = change::Was::load(self.store.connection(), channel)?;
                let quote = id.as_str().and_then(|id| self.channel_quote(channel, &was, id, true));
                quote.ok_or_else(|| field("quote_item"))?
            }
        };
        if post["quote"].is_null() {
            post.as_object_mut().and_then(|post| post.remove("quote"));
        }
        content["post"] = post;
        Ok(content)
    }

    pub(super) fn channel_post(&mut self, req: &Value, version: &str, reply: Reply) {
        let read = self.channel_at(req).and_then(|at| {
            let content = self.channel_content(&self.feedback.channels[at].id, req, version)?;
            Ok((at, Draft { content, picture: send::picture_named(req)?, ours: true, signed: true, edit: None }))
        });
        match read {
            Ok((at, draft)) => self.channel_write(at, draft, answer(reply)),
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
    }

    /// Seals and signs what is written in the channel; `then` hears its ID once it is safe on disk.
    pub(super) fn channel_write(&mut self, at: usize, draft: Draft, then: Then) {
        let identity = match self.identity_again() {
            Ok(identity) => identity,
            Err(e) => return then(self, Err(e)),
        };
        let channel = &mut self.feedback.channels[at];
        if channel.posts.waiting + channel.posts.sealing >= send::WAITING_MAX {
            return then(self, Err(error("busy")));
        }
        channel.posts.sealing += 1;
        let id = channel.id.clone();
        let made = now_ms().max(channel.posts.last + 1);
        channel.posts.last = made;
        let reader = channel.reader.clone();
        let hosts = self.online.as_ref().map(|o| o.list.clone());
        let (input, out, pictures) =
            (self.input.clone(), folder(&self.store).join("posts"), pictures(&self.store, &id));
        let work = move || {
            let Draft { content, picture, ours, signed, edit } = draft;
            let taken = picture.as_ref().filter(|_| ours && edit.is_none()).map(|(path, _)| path.clone());
            let by = |json: &[u8], picture: &[u8]| match signed {
                true => seal::seal_post(&reader, &identity, json, picture),
                false => seal::seal_item(&reader.channel(), json, picture),
            };
            let sealed = send::seal(content, picture, &by, &out).and_then(|(item, bytes)| {
                // Shown here as everyone else will see it.
                let content = unpack(&reader, hosts.as_ref(), &item, &bytes, made, &pictures);
                let content = content.filter(|c| c.writer.is_some() == signed).ok_or_else(|| {
                    remove(&out.join(&item));
                    error("internal")
                })?;
                Ok((item, content))
            });
            let feedback = !signed && edit.is_none();
            let back = Box::new(move |state: &mut State| state.channel_sealed(&id, made, sealed, taken, edit, then));
            let _ = input.send(if feedback { Input::FeedbackSaved(back) } else { Input::Deferred(back) });
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    fn channel_sealed(
        &mut self,
        channel: &str,
        made: i64,
        sealed: Result<(String, Content)>,
        picture: Option<PathBuf>,
        edit: Option<change::Edit>,
        then: Then,
    ) {
        let at = self.feedback.channels.iter().position(|c| c.id == channel);
        if let Some(at) = at {
            self.feedback.channels[at].posts.sealing -= 1;
        }
        let kept = sealed.and_then(|(id, content)| {
            let done = content.mark.as_ref().map(|m| m.done);
            let about = content.about();
            let keep = || -> rusqlite::Result<bool> {
                let tx = self.store.connection().unchecked_transaction()?;
                let sql = "INSERT INTO feedback_posts(channel,id,made,text,info,image,done,about,signed)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)";
                let signed = content.writer.is_some();
                let info = content.info.to_string();
                tx.execute(sql, params![channel, id, made, content.text, info, content.image, done, about, signed])?;
                if !edit.as_ref().map_or(Ok(true), |edit| edit.keep(&tx, channel, &id, signed))? {
                    return Ok(false); // taken back or edited meanwhile
                }
                if !signed {
                    let _ = linked::note_own_feedback(&tx, &id);
                }
                tx.commit()?;
                Ok(true)
            };
            match at.map(|_| keep()) {
                Some(Ok(true)) => Ok(id),
                failed => {
                    remove(&path(&self.store, &id));
                    if let Some(image) = content.image {
                        remove(&pictures(&self.store, channel).join(image));
                    }
                    // Left meanwhile, or the disk is full.
                    Err(error(match failed {
                        None => "not_found",
                        Some(Ok(_)) => "stale",
                        Some(Err(_)) => "internal",
                    }))
                }
            }
        });
        if let (Ok(_), Some(at)) = (&kept, at) {
            if let Some(picture) = picture {
                remove(&picture);
            }
            self.posts_counted(at);
            self.schedule_sync_capture();
            self.feedback_changed();
        }
        then(self, kept);
        self.posts_pump();
    }

    pub(super) fn posts_pump(&mut self) {
        if self.feedback.channels.iter().all(|c| c.posts.waiting == 0) || self.mobile_data_off() {
            return;
        }
        for at in 0..self.feedback.channels.len() {
            let posts = &self.feedback.channels[at].posts;
            if posts.waiting > 0 && posts.run.is_none() && posts.pace.is_due() {
                self.post_send(at);
            }
        }
    }

    fn post_send(&mut self, at: usize) {
        let serial = self.feedback.next_serial();
        let channel = &mut self.feedback.channels[at];
        let db = self.store.connection();
        let waiting = "SELECT id FROM feedback_posts WHERE channel=?1 AND state=0 ORDER BY made";
        let Ok(Some(id)) = strings(db, waiting, [&channel.id]).map(|ids| channel.posts.pace.next(ids)) else {
            channel.posts.waiting = 0;
            return;
        };
        let sql = "UPDATE feedback_posts SET tried=1 WHERE channel=?1 AND id=?2 RETURNING signed";
        let Ok(signed) = db.query_row(sql, [&channel.id, &id], |r| r.get::<_, bool>(0)) else { return };
        let Some((mut http, cancel)) = client(&channel.host) else { return };
        channel.posts.run = Some(Running::new(serial, cancel, 300));
        channel.posts.current = id.clone();
        let (reader, skew, input) = (channel.reader.clone(), channel.skew, self.input.clone());
        let (channel, file) = (channel.id.clone(), path(&self.store, &id));
        let work = move || {
            let payload = std::fs::read(file);
            let unreadable = payload.is_err();
            let answer = payload.and_then(|item| {
                // An older relay does not look at the proof and counts it as feedback.
                let proof = reader.authorization("POST", "/v1/feedback", now_ms() + skew);
                http.call(&Call {
                    method: "POST",
                    path: "/v1/feedback",
                    authorization: Some(&proof),
                    body: Some(&item),
                    wait: answer_wait(item.len()),
                    max: 4096,
                })
            });
            let tried = tried(&http, answer);
            let back = move |state: &mut State| {
                let carried =
                    |c: &reader::Channel| c.id == channel && c.posts.run.as_ref().is_some_and(|r| r.serial == serial);
                if let Some(at) = state.feedback.channels.iter().position(carried) {
                    if tried.0 == 200 && !signed {
                        let _ = set_meta(&state.store, "last_sent", now_ms());
                    }
                    state.post_answered(at, &id, tried, unreadable);
                }
            };
            let _ = input.send(Input::Deferred(Box::new(back)));
        };
        if std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).is_err() {
            let rests = self.at_rest();
            let posts = &mut self.feedback.channels[at].posts;
            posts.run = None;
            posts.pace.failed("", (0, None, false), rests);
        }
    }

    fn post_answered(&mut self, at: usize, id: &str, tried: Tried, unreadable: bool) {
        let gone = missing_payload(&path(&self.store, id));
        let rests = self.at_rest();
        let channel = &mut self.feedback.channels[at];
        let posts = &mut channel.posts;
        posts.run = None;
        let status = tried.0;
        let state = match status {
            200 => SENT,
            // The relay will never take it.
            400 | 413 => FAILED,
            _ if gone => FAILED,
            _ => {
                posts.pace.upload_failed(id, tried, rests, unreadable);
                crate::log!("feedback: a post is not sent yet (answer {status}), {} waiting", posts.waiting);
                return;
            }
        };
        posts.pace.went(id);
        // The list may have named it already: then its row is gone.
        let sql = "UPDATE feedback_posts SET state=?3,sent=?4 WHERE channel=?1 AND id=?2 AND state<>3";
        let saved = self.store.connection().execute(sql, params![channel.id, id, state, now_ms()]);
        if state == FAILED && saved.is_ok() {
            // No failed message bubble for a reaction. Revert to the last delivered choice.
            let sql = "DELETE FROM feedback_posts WHERE channel=?1 AND id=?2 AND about='react' AND state=?3";
            if self.store.connection().execute(sql, params![channel.id, id, FAILED]) == Ok(1) {
                remove(&path(&self.store, id));
            }
        }
        if state == SENT {
            if saved.is_ok() {
                remove(&path(&self.store, id));
            }
            // Its place among the others: an open wait hears of it by itself.
            if channel.list.is_none() && !channel.polling {
                channel.ask();
            }
            channel.once = true;
        }
        crate::log!("feedback: a post was {} (answer {status})", if state == SENT { "sent" } else { "refused" });
        self.posts_counted(at);
        self.feedback_changed();
        self.posts_pump();
        self.channels_pump();
        self.drops_pump(); // what it replaces can go now
    }

    /// A post's state here; an error for one that is not, or no longer.
    fn post_state(&self, req: &Value) -> Result<(usize, String, i64)> {
        let at = self.channel_at(req)?;
        let id = req["item"].as_str().ok_or_else(|| field("item"))?;
        let sql = "SELECT state FROM feedback_posts WHERE channel=?1 AND id=?2";
        let db = self.store.connection();
        let id = change::now_of(db, &self.feedback.channels[at].id, id)?;
        let args = [&self.feedback.channels[at].id[..], &id];
        let state = db.query_row(sql, args, |r| r.get(0)).optional().map_err(internal)?;
        Ok((at, id, state.ok_or_else(|| error("not_found"))?))
    }

    pub(super) fn channel_retry(&mut self, req: &Value) -> Answer {
        let (at, id, state) = self.post_state(req)?;
        if matches!(state, SENDING | FAILED) {
            let sql = "UPDATE feedback_posts SET state=0 WHERE channel=?1 AND id=?2";
            let channel = &mut self.feedback.channels[at];
            self.store.connection().execute(sql, [&channel.id, &id]).map_err(internal)?;
            // The person asked, whatever the relay said before.
            channel.posts.pace = Pace::default();
            self.posts_counted(at);
            self.feedback_changed();
            self.posts_pump();
        }
        Ok(json!({}))
    }

    pub(super) fn channel_discard(&mut self, req: &Value) -> Answer {
        let (at, id, state) = self.post_state(req)?;
        if !matches!(state, SENDING | FAILED) {
            return Err(error("not_found"));
        }
        let channel = &mut self.feedback.channels[at];
        if channel.posts.run.is_some() && channel.posts.current == id {
            channel.posts.run = None;
        }
        let sql = "SELECT tried FROM feedback_posts WHERE channel=?1 AND id=?2";
        let tried = count(self.store.connection(), sql, [&channel.id, &id])? > 0;
        change::undo_edit(self.store.connection(), &channel.id, &id).map_err(internal)?;
        forget(&self.store, &channel.id, &id);
        if let Some((mut http, _)) = client(&channel.host).filter(|_| tried && state == SENDING) {
            // An answer may have been lost on its way: then the relay has it. If this does not get through either, it
            // comes back with the list and can be deleted there.
            let (reader, mut skew) = (channel.reader.clone(), channel.skew);
            let work = move || {
                let _ = ask(&mut http, &reader, &mut skew, "DELETE", &format!("/v1/feedback/{id}"), 15, 4096);
            };
            std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
        }
        self.posts_counted(at);
        self.feedback_changed();
        self.posts_pump();
        Ok(json!({}))
    }
}
