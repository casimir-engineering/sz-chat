//! Writing in a channel whose reader key is here. A post is sealed and signed as the person taps Send; the same bytes
//! go out until the relay has them. Until the channel's list names it, it is shown from its own table, under the id
//! the relay will give it, so it never appears twice. A post is somebody's only when both its signatures hold; what
//! does not hold is feedback, whatever it says.
use super::done::{text_of, Marks, VISIBLE};
use super::reader::{ask, count, pictures, unpack, Content};
use super::seal::{Opened, Reader};
use super::*;
use rusqlite::{Connection as Db, Row};
use szfriends_core::identity::chain::DeviceState;
use szfriends_core::store::{devices, Relation};
use szfriends_online::host::attestation::{Attestation, Verdict};
use szfriends_online::host::https::{Answer as Http11, Call};
use szfriends_online::host::list::HostList;

const NAME_MAX: usize = 40;
const QUOTE_MAX: usize = 200;
const SENDING: i64 = 0;
const SENT: i64 = 1;
/// The relay will never take it.
pub(super) const FAILED: i64 = 2;
/// While a phone app rests, a try wakes a phone that is otherwise silent.
const REST_PAUSE: Duration = Duration::from_secs(600);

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
    fails: u32,
    at: Option<Instant>,
    /// The relay answered, so `at` stands: a new network does not change that.
    held: bool,
}

impl Sending {
    pub fn load(store: &Store, channel: &str) -> Self {
        let sql = "SELECT sum(state=0),max(made) FROM feedback_posts WHERE channel=?1";
        let read = |r: &Row| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?));
        let (waiting, last) = store.connection().query_row(sql, [channel], read).unwrap_or_default();
        Self { waiting: waiting.unwrap_or(0) as usize, last: last.unwrap_or(0), ..Self::default() }
    }
    pub fn woke(&mut self) {
        if !self.held {
            (self.fails, self.at) = (0, None);
        }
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

fn key_of(post: &Value) -> Option<[u8; 32]> {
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
        "INSERT INTO feedback_items(channel,id,n,received,state,text,info,image,writer,done,about)
        SELECT channel,id,?3,?4,1,text,info,image,?5,done,about FROM feedback_posts WHERE channel=?1 AND id=?2
        ON CONFLICT DO NOTHING",
        params![channel, id, n, received, writer],
    )?;
    db.execute("DELETE FROM feedback_posts WHERE channel=?1 AND id=?2", [channel, id])?;
    Ok(())
}

/// Posts the relay had before `began`, which a whole list asked for then did not name.
pub(super) fn sent_before(db: &Db, channel: &str, began: i64) -> rusqlite::Result<Vec<String>> {
    let mut read = db.prepare("SELECT id FROM feedback_posts WHERE channel=?1 AND state=1 AND sent<?2")?;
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
        if !rows.iter().any(|(id, state)| *state != SENT && name.to_str() == Some(id)) {
            remove(&entry.path());
        }
    }
    for (id, _) in rows.iter().filter(|(id, state)| *state == SENDING && !path(store, id).is_file()) {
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
        let mut author = json!({"name":post["name"],"mine":mine});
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

    /// The text of an item of this channel that is here, and its writer's name if it is a post.
    fn channel_quote(&self, channel: &str, id: &str) -> Option<Value> {
        let sql = "SELECT text,info,done FROM feedback_items WHERE channel=?1 AND id=?2 AND state=1
            UNION ALL SELECT text,info,done FROM feedback_posts WHERE channel=?1 AND id=?2 LIMIT 1";
        let row = |r: &Row| Ok((text_of(r.get(2)?, r.get(0)?), r.get::<_, String>(1)?));
        let (text, info) = self.store.connection().query_row(sql, [channel, id], row).ok()?;
        let info: Value = serde_json::from_str(&info).ok()?;
        let mut quote = json!({"id":id,"text":quoted_text(&text)});
        if let Some(name) = info["post"]["name"].as_str().filter(|name| !name.is_empty()) {
            quote["name"] = json!(name);
        }
        Some(quote)
    }

    /// An item as the app gets it, without its place, from a row of id, time, text, info, picture, something of the
    /// caller's, and whether it is a mark that says done.
    pub(super) fn channel_entry(&self, channel: &str, marks: &Marks, row: &Row) -> Result<Value> {
        let id: String = row.get(0).map_err(internal)?;
        let mark: Option<bool> = row.get(6).map_err(internal)?;
        let received: i64 = row.get(1).map_err(internal)?;
        let info: String = row.get(3).map_err(internal)?;
        let mut item: Value = serde_json::from_str(&info).map_err(internal)?;
        let post = item.as_object_mut().and_then(|item| item.remove("post"));
        item["kind"] = json!(if post.is_some() { "post" } else { "feedback" });
        let text: String = row.get(2).map_err(internal)?;
        if mark.is_some() {
            // Its words lose the sign once another mark counts.
            let about = post.as_ref().and_then(|post| post["quote"]["id"].as_str()).unwrap_or_default();
            let counts = marks.get(about).is_some_and(|counting| counting.id == id);
            item["text"] = json!(if counts || text.is_empty() { text_of(mark, text) } else { text });
            item["mark"] = json!(true);
        } else {
            item["text"] = json!(text);
            if let Some(done) = self.channel_done_of(marks, &id) {
                item["done"] = done;
            }
        }
        item["id"] = json!(id);
        item["received_at_ms"] = json!(received);
        if let Some(image) = row.get::<_, Option<String>>(4).map_err(internal)? {
            item["image_path"] = json!(pictures(&self.store, channel).join(image));
        }
        if let Some(post) = post {
            item["author"] = self.channel_author(&post, received);
            if item["author"]["mine"] == true {
                item["state"] = json!("sent");
            }
            if let Some(id) = post["quote"]["id"].as_str() {
                // What it really says, where that is known here.
                item["quote"] = self.channel_quote(channel, id).unwrap_or_else(|| post["quote"].clone());
            }
        }
        Ok(item)
    }

    /// Own posts the channel's list has not named yet, oldest first.
    pub(super) fn channel_unsent(&self, channel: &str, marks: &Marks) -> Result<Vec<Value>> {
        // One that failed is shown in any case: the person decides what becomes of it.
        let sql = format!(
            "SELECT id,made,text,info,image,state,done FROM feedback_posts
            WHERE channel=?1 AND (state={FAILED} OR {VISIBLE}) ORDER BY made"
        );
        let mut read = self.store.connection().prepare(&sql).map_err(internal)?;
        let mut rows = read.query([channel]).map_err(internal)?;
        let mut items = vec![];
        while let Some(row) = rows.next().map_err(internal)? {
            let mut item = self.channel_entry(channel, marks, row)?;
            item["state"] = json!(match row.get(5).map_err(internal)? {
                SENDING => "sending",
                SENT => "sent",
                _ => "failed",
            });
            if item["state"] == "failed" && item["mark"] == true {
                item["text"] = json!(text_of(row.get(6).map_err(internal)?, row.get(2).map_err(internal)?));
            }
            items.push(item);
        }
        Ok(items)
    }

    /// The newest item in short, for the list of chats.
    pub(super) fn channel_latest(&self, channel: &str) -> Result<Option<Value>> {
        let marks = self.channel_marks(channel)?;
        let newest = |sql: &str, numbered: bool| -> Result<Option<Value>> {
            let mut read = self.store.connection().prepare(sql).map_err(internal)?;
            let mut rows = read.query([channel]).map_err(internal)?;
            let Some(row) = rows.next().map_err(internal)? else { return Ok(None) };
            let item = self.channel_entry(channel, &marks, row)?;
            let mut latest = json!({"text":cut(item["text"].as_str().unwrap_or_default(), 320),
                "timestamp_ms":item["received_at_ms"],"image":!item["image_path"].is_null()});
            if numbered {
                latest["n"] = json!(row.get::<_, i64>(5).map_err(internal)?);
            }
            if !item["author"].is_null() {
                latest["author"] = item["author"].clone();
            }
            Ok(Some(latest))
        };
        let item = newest(
            &format!(
                "SELECT id,received,text,info,image,n,done FROM feedback_items WHERE channel=?1 AND state=1 AND {VISIBLE}
                ORDER BY n DESC LIMIT 1"
            ),
            true,
        )?;
        let post = newest(
            &format!(
                "SELECT id,made,text,info,image,state,done FROM feedback_posts
                WHERE channel=?1 AND (state={FAILED} OR {VISIBLE}) ORDER BY made DESC LIMIT 1"
            ),
            false,
        )?;
        let time = |latest: &Option<Value>| latest.as_ref().and_then(|l| l["timestamp_ms"].as_i64());
        Ok(if time(&post) > time(&item) { post } else { item })
    }

    pub(super) fn posts_counted(&mut self, at: usize) {
        let channel = &mut self.feedback.channels[at];
        let sql = "SELECT count(*) FROM feedback_posts WHERE channel=?1 AND state=0";
        channel.posts.waiting = count(self.store.connection(), sql, [&channel.id]).unwrap_or(0) as usize;
    }

    /// The post's content without its proof.
    pub(super) fn channel_content(&self, channel: &str, req: &Value, version: &str) -> Result<Value> {
        let mut content = send::content(req, version)?;
        let sql = "SELECT name FROM profile WHERE id=1";
        let name = self.store.connection().query_row(sql, [], |r| r.get::<_, Option<String>>(0)).optional();
        let name = cut(&short(&json!(name.map_err(internal)?.flatten())), NAME_MAX);
        let mut post = json!({"name":name,"friends_id":"","key":b64::encode_url(&self.identity.public_key())});
        let shown = self.attestation_for_our_answer().and_then(|a| serde_json::from_slice::<Value>(&a).ok());
        if let Some(shown) = shown {
            post["friends_id"] = shown["friends_id"].clone();
            post["attestation"] = shown;
        }
        post["quote"] = match &req["quote_item"] {
            Value::Null => Value::Null,
            id => {
                let quote = id.as_str().and_then(|id| self.channel_quote(channel, id));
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
        let refuse = |reply: Reply, e: IntentError| reply.error(e.code, None, Value::Object(e.details));
        let read = self.channel_at(req).and_then(|at| {
            let id = self.feedback.channels[at].id.clone();
            Ok((at, self.channel_content(&id, req, version)?, send::picture_named(req)?))
        });
        match read {
            Ok((at, content, picture)) => self.channel_write(at, content, picture, reply),
            Err(e) => refuse(reply, e),
        }
    }

    /// Seals and signs what is written in the channel and answers with its id once it is safe on disk.
    pub(super) fn channel_write(&mut self, at: usize, content: Value, picture: Option<(PathBuf, bool)>, reply: Reply) {
        let refuse = |reply: Reply, e: IntentError| reply.error(e.code, None, Value::Object(e.details));
        let Ok(identity) = szfriends_core::identity::Identity::from_secret_item(&self.identity.secret_item()) else {
            return refuse(reply, error("internal"));
        };
        let channel = &mut self.feedback.channels[at];
        if channel.posts.waiting + channel.posts.sealing >= send::WAITING_MAX {
            return refuse(reply, error("busy"));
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
            let taken = picture.as_ref().map(|(path, _)| path.clone());
            let by = |json: &[u8], picture: &[u8]| seal::seal_post(&reader, &identity, json, picture);
            let sealed = send::seal(content, picture, &by, &out).and_then(|(item, bytes)| {
                // Shown here as everyone else will see it.
                let content = unpack(&reader, hosts.as_ref(), &item, &bytes, made, &pictures);
                let content = content.filter(|c| c.writer.is_some()).ok_or_else(|| {
                    remove(&out.join(&item));
                    error("internal")
                })?;
                Ok((item, content))
            });
            let back = move |state: &mut State| state.channel_sealed(&id, made, sealed, taken, reply);
            let _ = input.send(Input::Deferred(Box::new(back)));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    fn channel_sealed(
        &mut self,
        channel: &str,
        made: i64,
        sealed: Result<(String, Content)>,
        picture: Option<PathBuf>,
        reply: Reply,
    ) {
        let at = self.feedback.channels.iter().position(|c| c.id == channel);
        if let Some(at) = at {
            self.feedback.channels[at].posts.sealing -= 1;
        }
        let kept = sealed.and_then(|(id, content)| {
            let sql = "INSERT INTO feedback_posts(channel,id,made,text,info,image,done,about)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8)";
            let (done, about) = content.mark.map(|m| (m.done, m.about)).unzip();
            let row = params![channel, id, made, content.text, content.info.to_string(), content.image, done, about];
            match at.map(|_| self.store.connection().execute(sql, row)) {
                Some(Ok(_)) => Ok(id),
                failed => {
                    remove(&path(&self.store, &id));
                    if let Some(image) = content.image {
                        remove(&pictures(&self.store, channel).join(image));
                    }
                    // Left meanwhile, or the disk is full.
                    Err(error(if failed.is_none() { "not_found" } else { "internal" }))
                }
            }
        });
        match (kept, at) {
            (Ok(id), Some(at)) => {
                if let Some(picture) = picture {
                    remove(&picture);
                }
                self.posts_counted(at);
                self.feedback_changed();
                reply.ok(json!({"item":id}));
                self.posts_pump();
            }
            (Err(e), _) => reply.error(e.code, None, Value::Object(e.details)),
            _ => reply.error("internal", None, json!({})),
        }
    }

    pub(super) fn posts_pump(&mut self) {
        if self.feedback.channels.iter().all(|c| c.posts.waiting == 0) || self.mobile_data_off() {
            return;
        }
        for at in 0..self.feedback.channels.len() {
            let posts = &self.feedback.channels[at].posts;
            if posts.waiting > 0 && posts.run.is_none() && posts.at.is_none_or(|at| at <= Instant::now()) {
                self.post_send(at);
            }
        }
    }

    fn post_send(&mut self, at: usize) {
        let serial = self.feedback.next_serial();
        let channel = &mut self.feedback.channels[at];
        let db = self.store.connection();
        let sql = "UPDATE feedback_posts SET tried=1 WHERE channel=?1 AND id=(SELECT id FROM feedback_posts
            WHERE channel=?1 AND state=0 ORDER BY made LIMIT 1) RETURNING id";
        let Ok(id) = db.query_row(sql, [&channel.id], |r| r.get::<_, String>(0)) else {
            channel.posts.waiting = 0;
            return;
        };
        let Some((mut http, cancel)) = client(&channel.host) else { return };
        channel.posts.run = Some(Running::new(serial, cancel, 300));
        channel.posts.current = id.clone();
        let (reader, skew, input) = (channel.reader.clone(), channel.skew, self.input.clone());
        let (channel, file) = (channel.id.clone(), path(&self.store, &id));
        let work = move || {
            let answer = std::fs::read(file).and_then(|item| {
                // An older relay does not look at the proof and counts it as feedback.
                let proof = reader.authorization("POST", "/v1/feedback", now_ms() + skew);
                http.call(&Call {
                    method: "POST",
                    path: "/v1/feedback",
                    authorization: Some(&proof),
                    body: Some(&item),
                    wait: Duration::from_secs(30),
                    max: 4096,
                })
            });
            let back = move |state: &mut State| {
                let carried =
                    |c: &reader::Channel| c.id == channel && c.posts.run.as_ref().is_some_and(|r| r.serial == serial);
                if let Some(at) = state.feedback.channels.iter().position(carried) {
                    state.post_answered(at, &id, answer);
                }
            };
            let _ = input.send(Input::Deferred(Box::new(back)));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    fn post_answered(&mut self, at: usize, id: &str, answer: std::io::Result<Http11>) {
        let gone = !path(&self.store, id).is_file();
        let rest = if self.at_rest() { REST_PAUSE } else { Duration::ZERO };
        let channel = &mut self.feedback.channels[at];
        let posts = &mut channel.posts;
        posts.run = None;
        posts.held = false;
        let (status, wait) = answer.map_or((0, None), |a| (a.status, a.retry_after));
        let state = match status {
            200 => SENT,
            // The relay will never take it.
            400 | 413 => FAILED,
            _ if gone => FAILED,
            _ => {
                posts.fails += 1;
                let asked = told_to_wait(status, wait, posts.fails);
                posts.held = asked.is_some();
                posts.at = Some(Instant::now() + asked.unwrap_or_default().max(pause(posts.fails)).max(rest));
                crate::log!("feedback: a post is not sent yet (answer {status}), {} waiting", posts.waiting);
                return;
            }
        };
        (posts.fails, posts.at) = (0, None);
        // The list may have named it already: then its row is gone.
        let sql = "UPDATE feedback_posts SET state=?3,sent=?4 WHERE channel=?1 AND id=?2";
        let saved = self.store.connection().execute(sql, params![channel.id, id, state, now_ms()]);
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
    }

    /// A post's state here; an error for one that is not, or no longer.
    fn post_state(&self, req: &Value) -> Result<(usize, String, i64)> {
        let at = self.channel_at(req)?;
        let id = req["item"].as_str().ok_or_else(|| field("item"))?;
        let sql = "SELECT state FROM feedback_posts WHERE channel=?1 AND id=?2";
        let args = [&self.feedback.channels[at].id[..], id];
        let state = self.store.connection().query_row(sql, args, |r| r.get(0)).optional().map_err(internal)?;
        Ok((at, id.to_owned(), state.ok_or_else(|| error("not_found"))?))
    }

    pub(super) fn channel_retry(&mut self, req: &Value) -> Answer {
        let (at, id, state) = self.post_state(req)?;
        if state != SENT {
            let sql = "UPDATE feedback_posts SET state=0 WHERE channel=?1 AND id=?2";
            let channel = &mut self.feedback.channels[at];
            self.store.connection().execute(sql, [&channel.id, &id]).map_err(internal)?;
            // The person asked, whatever the relay said before.
            (channel.posts.fails, channel.posts.at, channel.posts.held) = (0, None, false);
            self.posts_counted(at);
            self.feedback_changed();
            self.posts_pump();
        }
        Ok(json!({}))
    }

    pub(super) fn channel_discard(&mut self, req: &Value) -> Answer {
        let (at, id, state) = self.post_state(req)?;
        if state == SENT {
            return Err(error("not_found"));
        }
        let channel = &mut self.feedback.channels[at];
        if channel.posts.run.is_some() && channel.posts.current == id {
            channel.posts.run = None;
        }
        let sql = "SELECT tried FROM feedback_posts WHERE channel=?1 AND id=?2";
        let tried = count(self.store.connection(), sql, [&channel.id, &id])? > 0;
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
