//! Reading channels whose reader key is here, from a scanned link or from the owner's grant. One call at a time per
//! channel, on a thread of its own: the list, then the items it named (newest first), then, only while the app is in
//! front, a long poll. Out of front a channel is asked once at each wake-up the phone or computer has anyway.
use super::done::{self, VISIBLE};
use super::seal::{Link, Reader};
use super::*;
use rusqlite::Connection as Db;
use szfriends_core::store::{linked, Relation};
use szfriends_online::host::https::{Answer as Http11, Call};
use szfriends_online::host::list::HostList;

const PAGE: usize = 100;
/// How many items of a channel's past are fetched before anyone scrolls up to them, and at a time then.
const RECENT: i64 = 100;
/// A full list is compared with what is here, to drop what others deleted, at most this often.
const SWEEP: Duration = Duration::from_secs(600);
const GRANT_AGAIN: Duration = Duration::from_secs(3600);
const CHANNELS_MAX: usize = 32;

const PENDING: i64 = 0;
pub(super) const SHOWN: i64 = 1;
/// Not for this key, damaged, or not an item: anyone can send bytes. Or a post that only tells of a change.
const UNREADABLE: i64 = 2;
/// Its writer took it back: a line says so.
pub(super) const TAKEN_BACK: i64 = 3;
/// Not at the relay any more. An edit may still come for its place.
pub(super) const GONE: i64 = 4;
/// Another one stands in its place, or the person deleted it here.
pub(super) const REPLACED: i64 = 5;

/// Which items a page has.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Show {
    Items,
    /// What is not done yet.
    Open,
    /// Items, and the lines that say that one was taken back.
    Chat,
}

pub(super) struct Listing {
    /// When it was asked for, in ms.
    began: i64,
    after: i64,
    /// Of a full list: where it began and what it named so far.
    full: Option<(i64, HashSet<i64>)>,
}

pub(super) struct Channel {
    pub id: String,
    pub host: String,
    pub reader: Reader,
    /// What is written here and not at the relay yet.
    pub posts: post::Sending,
    /// The relay's newest number here.
    after: i64,
    /// Items above it are fetched; none before the first full list.
    floor: Option<i64>,
    run: Option<Running>,
    pub polling: bool,
    http: Option<(Http, Cancel)>,
    /// The relay's clock less ours, in ms.
    pub skew: i64,
    pub list: Option<Listing>,
    swept: Option<Instant>,
    /// The relay's number for what it removed so far; an older relay has none.
    removed: Option<i64>,
    /// Asked once more though the app is not in front.
    pub once: bool,
    /// Listed since the last look at what is news (`news.rs`).
    pub fresh: HashSet<String>,
    /// Since when `fresh` has any.
    pub fresh_at: Option<Instant>,
    /// Something in it was read or removed since what was told of it was last compared with what is here.
    pub recheck: bool,
    /// When it was last asked for, in ms.
    asked: i64,
    fails: u32,
    at: Option<Instant>,
    /// The relay answered, so `at` stands: a new network or the app coming to the front does not change that.
    held: bool,
}

impl Channel {
    fn new(id: String, host: String, reader: Reader, after: i64, floor: Option<i64>) -> Self {
        Self {
            id,
            host,
            reader,
            posts: Default::default(),
            after,
            floor,
            run: None,
            polling: false,
            http: None,
            skew: 0,
            list: None,
            swept: None,
            removed: None,
            once: false,
            fresh: HashSet::new(),
            fresh_at: None,
            recheck: false,
            asked: 0,
            fails: 0,
            at: None,
            held: false,
        }
    }
    pub fn floor(&self) -> Option<i64> {
        self.floor
    }
    /// There is more to fetch, or to tell, and nothing keeps it from that.
    pub fn looks(&self) -> bool {
        (self.once || self.fresh_at.is_some()) && self.at.is_none_or(|at| at <= Instant::now())
    }
    pub fn end_if_late(&self, now: Instant) {
        for run in [&self.run, &self.posts.run].into_iter().flatten().filter(|r| r.until <= now) {
            run.cancel.cancel();
        }
    }
    /// What changed since; everything, once in a while.
    pub fn ask(&mut self) {
        let full = self.swept.is_none_or(|at| at.elapsed() >= SWEEP);
        let from = self.floor.unwrap_or(0);
        self.list = Some(if full {
            Listing { began: now_ms(), after: from, full: Some((from, HashSet::new())) }
        } else {
            Listing { began: now_ms(), after: self.after, full: None }
        });
        self.hurry();
    }
    fn hurry(&mut self) {
        if !self.held {
            (self.fails, self.at) = (0, None);
        }
    }
    fn failed(&mut self, status: u16, retry_after: Option<u64>) {
        self.fails += 1;
        let told = told_to_wait(status, retry_after);
        self.held = told.is_some();
        self.at = Some(Instant::now() + told.unwrap_or_default().max(pause(self.fails)));
        self.once = false;
        self.http = None;
    }
}

enum Job {
    List(i64),
    /// Its number, id and when the relay had it.
    Get(i64, String, i64),
    Wait(i64),
}

/// What an item holds for a reader, its picture already in a file.
pub(super) struct Content {
    pub text: String,
    pub info: Value,
    pub image: Option<String>,
    /// The device that wrote it, for a post.
    pub writer: Option<[u8; 32]>,
    /// It is a mark: the text is then only its words.
    pub mark: Option<done::Mark>,
    /// The earlier versions it says it takes the place of.
    pub replaces: Vec<String>,
    /// It only tells that this item is gone, and whether for an edit.
    pub gone: Option<(String, bool)>,
}

impl Content {
    pub(super) fn about(&self) -> Option<&str> {
        if self.info["post"]["reactions"].is_object() { Some("react") }
        else { self.mark.as_ref().map(|m| m.about.as_str()) }
    }
}

enum Done {
    Answer(Http11),
    Item(Option<Content>),
}

/// One call with its proof, and once more by the relay's clock when ours is why it was refused.
pub(super) fn ask(http: &mut Http, reader: &Reader, skew: &mut i64, method: &str, path: &str, wait: u64, max: usize) -> std::io::Result<Http11> {
    let mut again = true;
    loop {
        let now = now_ms() + *skew;
        let answer = http.call(&Call {
            method,
            path,
            authorization: Some(&reader.authorization(method, path, now)),
            body: None,
            wait: Duration::from_secs(wait),
            max,
        })?;
        match answer.date.map(|d| d * 1000) {
            Some(date) if answer.status == 404 && again && (date - now).abs() > 60_000 => {
                *skew = date - now_ms();
                again = false;
            }
            _ => return Ok(answer),
        }
    }
}

/// Reads one sealed item, there since `received` (ms), and puts its picture in `folder`. `hosts` tells whose Friends ID
/// a post's is.
pub(super) fn unpack(
    reader: &Reader,
    hosts: Option<&HostList>,
    id: &str,
    item: &[u8],
    received: i64,
    folder: &Path,
) -> Option<Content> {
    if seal::item_id(item) != id {
        return None;
    }
    let opened = seal::open_item(&reader.key, item)?;
    let post = post::proven(reader, hosts, item, &opened, received);
    let seal::Opened { content, picture: bytes, .. } = opened;
    let mut text = clean(content["text"].as_str().unwrap_or_default(), true);
    if let Some((end, _)) = text.char_indices().nth(8000) {
        text.truncate(end);
    }
    let app = &content["app"];
    let mut info = json!({"app":{"platform":short(&app["platform"]),"version":short(&app["version"]),
        "build":short(&app["build"])},"system":short(&content["system"]),"device":short(&content["device"]),
        "screen":short(&content["screen"]),"language":short(&content["language"]),
        "sent_at_ms":content["sent_at_ms"].as_i64().unwrap_or(0)});
    let writer = post.map(|(writer, about)| {
        info["post"] = about;
        writer
    });
    let friends_id = content["reply_to"]["friends_id"].as_str().and_then(|id| {
        szfriends_identity::friends_id::WordList::bundled()?.normalized_id(id)
    });
    if let Some(friends_id) = friends_id {
        info["reply_to"] = json!({"friends_id":friends_id,"name":short(&content["reply_to"]["name"])});
    }
    let mut image = None;
    if let Some(picture) = picture::read(&bytes).filter(|p| content["image"]["type"] == p.mime) {
        let name = format!("{id}.{}", picture.extension);
        std::fs::create_dir_all(folder).ok()?;
        std::fs::write(folder.join(&name), &bytes).ok()?;
        info["image"] = json!({"width":picture.width,"height":picture.height,
            "hidden":content["image"]["hidden"] == true});
        image = Some(name);
    }
    let empty = text.trim().is_empty() && image.is_none();
    let gone = writer.filter(|_| empty).and_then(|_| change::told_gone(&content));
    if empty && gone.is_none() && !(writer.is_some() && bytes.is_empty() && super::reaction::read(&content, &mut info)) {
        return None;
    }
    let replaces = change::replaced(&content);
    if writer.is_some() && !replaces.is_empty() {
        info["edited"] = json!(true);
    }
    let mut read = Content { text, info, image, writer, mark: None, replaces, gone };
    if read.writer.is_some() {
        done::read(&mut read, &content["post"]["done"]);
    }
    Some(read)
}

pub(super) fn load(store: &Store) -> Option<Vec<Channel>> {
    let mut read = store.connection().prepare("SELECT id,host,key,after,floor FROM feedback_channels ORDER BY added").ok()?;
    let rows = read.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, [u8; 32]>(2)?, r.get(3)?, r.get(4)?))
    });
    let rows = rows.ok()?.flatten();
    let channels = rows.map(|(id, host, key, after, floor)| {
        let mut channel = Channel::new(id, host, Reader::new(key.into()), after, floor);
        channel.posts = post::Sending::load(store, &channel.id);
        channel
    });
    Some(channels.collect())
}

pub(super) fn pictures(store: &Store, channel: &str) -> PathBuf {
    folder(store).join("in").join(channel)
}

pub(super) fn forget(store: &Store, channel: &str, n: i64) {
    let db = store.connection();
    let image = db.query_row("SELECT image FROM feedback_items WHERE channel=?1 AND n=?2", params![channel, n], |r| {
        r.get::<_, Option<String>>(0)
    });
    if db.execute("DELETE FROM feedback_items WHERE channel=?1 AND n=?2", params![channel, n]).is_ok() {
        if let Ok(Some(image)) = image {
            remove(&pictures(store, channel).join(image));
        }
    }
}

fn forget_item(store: &Store, channel: &str, id: &str) {
    let sql = "SELECT n FROM feedback_items WHERE channel=?1 AND id=?2";
    if let Ok(n) = store.connection().query_row(sql, params![channel, id], |r| r.get(0)) {
        forget(store, channel, n);
    }
    post::forget(store, channel, id);
}

/// The items a list names, the number to go on from, and the relay's for what it removed.
type Listed = (Vec<(i64, String, i64)>, i64, Option<i64>);
fn listed(body: &[u8]) -> Option<Listed> {
    let body: Value = serde_json::from_slice(body).ok()?;
    let mut items = vec![];
    for item in body["items"].as_array()?.iter().take(PAGE) {
        let id = item["id"].as_str().filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))?;
        items.push((item["n"].as_i64().filter(|n| *n > 0)?, id.to_owned(), item["received_at_ms"].as_i64()?));
    }
    Some((items, body["next"].as_i64()?, body["removed"].as_i64()))
}

pub(super) fn count(db: &Db, sql: &str, args: impl rusqlite::Params) -> Result<i64> {
    db.query_row(sql, args, |r| r.get(0)).map_err(internal)
}

pub(super) fn channel_id(link: &Link) -> String {
    use sha2::{Digest, Sha256};
    let public = Reader::new(zeroize::Zeroizing::new(*link.key)).channel();
    hex(&Sha256::digest([link.host.as_bytes(), b"\n", &public].concat())[..16])
}

/// Whether the filter "Open" shows it. Without a mark: what people sent, and what a member wrote of their own accord,
/// neither answers nor what agents tell. Whatever was `marked` and is not done any more.
pub(super) fn is_open(item: &Value, marked: bool) -> bool {
    let own_accord = item["quote"].is_null() && item["app"]["platform"] != "agent";
    item["mark"].is_null() && item["done"].is_null() && (marked || item["kind"] == "feedback" || own_accord)
}

impl State {
    /// `channel_id`: a frame's `id` is the request's own.
    pub(super) fn channel_at(&self, req: &Value) -> Result<usize> {
        let id = req["channel_id"].as_str().ok_or_else(|| field("channel_id"))?;
        self.feedback.channels.iter().position(|c| c.id == id).ok_or_else(|| error("not_found"))
    }

    pub(super) fn channel_add(&mut self, req: &Value) -> Answer {
        let loopback = self.feedback.config.as_ref().is_some_and(|c| c.loopback);
        let link = req["link"].as_str().and_then(|l| seal::parse_link(l, loopback)).ok_or_else(|| field("link"))?;
        let answer = self.channel_take(link)?;
        self.channels_pump();
        Ok(answer)
    }

    pub(super) fn channel_take(&mut self, link: Link) -> Answer {
        let id = channel_id(&link);
        let reader = Reader::new(link.key);
        let public = reader.channel();
        if !self.feedback.channels.iter().any(|c| c.id == id) {
            if self.feedback.channels.len() >= CHANNELS_MAX {
                return Err(error("busy"));
            }
            let sql = "INSERT INTO feedback_channels(id,name,host,key,added) VALUES(?1,?2,?3,?4,?5)";
            let args = params![id, link.name, link.host, &reader.key[..], now_ms()];
            self.store.connection().execute(sql, args).map_err(internal)?;
            let mut channel = Channel::new(id.clone(), link.host, reader, 0, None);
            channel.ask();
            channel.once = true;
            self.feedback.channels.push(channel);
            if self.feedback.config.as_ref().is_some_and(|c| c.key == public) {
                set_meta(&self.store, "left", 0)?;
            }
            self.feedback_changed();
        }
        Ok(json!({"id":id}))
    }

    pub(super) fn channel_remove(&mut self, req: &Value) -> Answer {
        let at = self.channel_at(req)?;
        let id = self.feedback.channels[at].id.clone();
        let sealed = post::ids(&self.store, &id);
        self.feedback_goes_on(&id);
        self.store.connection().execute("DELETE FROM feedback_channels WHERE id=?1", [&id]).map_err(internal)?;
        sealed.iter().for_each(|post| remove(&post::path(&self.store, post)));
        let channel = self.feedback.channels.remove(at);
        let _ = std::fs::remove_dir_all(pictures(&self.store, &id));
        super::carry::gone(&self.store, &id);
        if self.feedback.config.as_ref().is_some_and(|c| c.key == channel.reader.channel()) {
            // The owner's grant does not bring it back; the link does.
            set_meta(&self.store, "left", 1)?;
        }
        self.feedback_changed();
        Ok(json!({}))
    }

    pub(super) fn channels(&self) -> Answer {
        let mut channels = vec![];
        for channel in &self.feedback.channels {
            let (name, seen) = self.channel_name(&channel.id)?;
            channels.push(json!({"id":channel.id,"name":name,"unread":self.channel_unread(&channel.id, seen)?,
                "latest":self.channel_latest(&channel.id)?,"can_post":true,"can_mark":true,
                "loading":self.channel_loading(channel)?}));
        }
        Ok(json!({"channels":channels}))
    }

    /// Its name, and how far it was read.
    pub(super) fn channel_name(&self, channel: &str) -> Result<(String, i64)> {
        let sql = "SELECT name,seen FROM feedback_channels WHERE id=?1";
        self.store.connection().query_row(sql, [channel], |r| Ok((r.get(0)?, r.get(1)?))).map_err(internal)
    }

    pub(super) fn channel_unread(&self, channel: &str, seen: i64) -> Result<i64> {
        // A message with new words stands where it was, and does not count again.
        let sql = format!(
            "SELECT writer,CASE WHEN writer IS NULL THEN id END,count(*),max(received) FROM feedback_items
            WHERE channel=?1 AND state=1 AND coalesce(place,n)>?2 AND {VISIBLE} GROUP BY 1,2"
        );
        let db = self.store.connection();
        let mut read = db.prepare(&sql).map_err(internal)?;
        let mut rows = read.query(params![channel, seen]).map_err(internal)?;
        let mut unread = 0;
        while let Some(r) = rows.next().map_err(internal)? {
            let (writer, item): (Option<[u8; 32]>, Option<String>) = (r.get(0).map_err(internal)?, r.get(1).map_err(internal)?);
            let mine = match (writer, item) {
                (Some(key), _) => self.channel_mine(&key, r.get(3).unwrap_or(0)),
                (None, Some(item)) => linked::is_own_feedback(db, &item),
                _ => false,
            };
            if !mine {
                unread += r.get::<_, i64>(2).map_err(internal)?;
            }
        }
        Ok(unread)
    }

    pub(super) fn channel_loading(&self, channel: &Channel) -> Result<bool> {
        let Some(floor) = channel.floor else { return Ok(true) };
        let sql = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state=0 AND n>?2";
        Ok(count(self.store.connection(), sql, params![channel.id, floor])? > 0)
    }

    /// Whether there are items below `place` that somebody could see, here or at the relay.
    pub(super) fn channel_older(&self, channel: &str, place: i64) -> Result<bool> {
        let sql = format!(
            "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state IN(0,1) AND coalesce(place,n)<?2 AND {VISIBLE}"
        );
        Ok(count(self.store.connection(), &sql, params![channel, place])? > 0)
    }

    pub(super) fn channel_items(&mut self, req: &Value) -> Answer {
        let at = self.channel_at(req)?;
        let before = match &req["before"] {
            Value::Null => i64::MAX,
            n => n.as_i64().filter(|n| *n >= 0).map(|n| if n == 0 { i64::MAX } else { n }).ok_or_else(|| field("before"))?,
        };
        let limit = req["limit"].as_i64().unwrap_or(50).clamp(1, 100) as usize;
        let only_open = req["open"].as_bool().unwrap_or(false);
        let id = self.feedback.channels[at].id.clone();
        let marks = self.channel_marks(&id)?;
        let show = if only_open { Show::Open } else { Show::Items };
        let mut items = self.channel_page(&id, &marks, before, limit, show)?;
        let filled = items.len() == limit;
        let oldest = items.first().map_or(before, |(_, item)| item["n"].as_i64().unwrap_or(before));
        if before == i64::MAX && !only_open {
            items.extend(self.channel_unsent(&id, &marks, show)?);
        }
        let mut items: Vec<Value> = items.into_iter().map(|(_, item)| item).collect();
        self.channel_contacts(&mut items)?;
        let db = self.store.connection();
        // What lies further back is fetched as someone gets there.
        let floor = self.feedback.channels[at].floor;
        if only_open {
            // Nobody can scroll to what a filter has not found yet, so the past is fetched until the page is full.
            let deeper = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state=0 AND n<=?2";
            let further = !filled && count(db, deeper, params![id, floor.unwrap_or(0)])? > 0;
            let loading = self.channel_loading(&self.feedback.channels[at])?;
            if let Some(floor) = floor.filter(|_| further && !loading) {
                self.channel_deeper(at, floor)?;
            }
            return Ok(json!({"items":items,"more":filled,"loading":loading || further}));
        }
        let more = self.channel_older(&id, oldest)?;
        let reached = format!(
            "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state=1 AND coalesce(place,n)<?2
            AND coalesce(place,n)>?3 AND {VISIBLE}"
        );
        if let Some(floor) = floor.filter(|f| *f > 0) {
            if more && count(db, &reached, params![id, oldest, floor])? == 0 {
                self.channel_deeper(at, floor)?;
            }
        }
        let loading = self.channel_loading(&self.feedback.channels[at])?;
        Ok(json!({"items":items,"more":more,"loading":loading}))
    }

    /// Adds the chat with those who said they can be answered and are friends.
    pub(super) fn channel_contacts(&self, items: &mut [Value]) -> Result<()> {
        if items.iter().all(|item| item["reply_to"].is_null()) {
            return Ok(());
        }
        let mut friends = self.store.people_by_latest_interaction().map_err(internal)?;
        friends.retain(|p| p.relation == Relation::Friend && !p.key_change_pending);
        for item in items {
            let Some(writer) = item["reply_to"]["friends_id"].as_str() else { continue };
            // A friend's ID may be only what their profile says: a confirmed one wins, and two claims open nothing.
            let theirs: Vec<_> = friends.iter().filter(|p| p.friends_id.as_deref() == Some(writer)).collect();
            let confirmed = theirs.iter().find(|p| p.friends_id_confirmed);
            if let Some(friend) = confirmed.or(theirs.first().filter(|_| theirs.len() == 1)) {
                item["reply_to"]["conversation_id"] = json!(friend.conversation_id);
            }
        }
        Ok(())
    }

    /// Lowers the floor by a page.
    pub(super) fn channel_deeper(&mut self, at: usize, floor: i64) -> Result<()> {
        let channel = &mut self.feedback.channels[at];
        let sql = "SELECT coalesce(min(n),1)-1 FROM (SELECT n FROM feedback_items WHERE channel=?1 AND n<=?2
            ORDER BY n DESC LIMIT ?3)";
        let floor = count(self.store.connection(), sql, params![channel.id, floor, RECENT])?;
        self.store
            .connection()
            .execute("UPDATE feedback_channels SET floor=?2 WHERE id=?1", params![channel.id, floor])
            .map_err(internal)?;
        channel.floor = Some(floor);
        if channel.polling {
            // It goes on where it was, after the items.
            channel.run = None;
            channel.polling = false;
        }
        channel.once = true;
        self.channels_pump();
        Ok(())
    }

    pub(super) fn channel_read(&mut self, req: &Value) -> Answer {
        let at = self.channel_at(req)?;
        let n = req["n"].as_i64().ok_or_else(|| field("n"))?;
        let channel = &self.feedback.channels[at];
        let sql = "UPDATE feedback_channels SET seen=?2 WHERE id=?1 AND seen<?2";
        let n = n.min(channel.after);
        if self.store.connection().execute(sql, params![channel.id, n]).map_err(internal)? > 0 {
            self.feedback_changed();
        }
        Ok(json!({}))
    }

    pub(super) fn channel_delete(&mut self, req: &Value, reply: Reply) {
        let found = self.channel_at(req).and_then(|at| {
            let channel = &self.feedback.channels[at];
            let item = req["item"].as_str().ok_or_else(|| field("item"))?;
            let item = change::now_of(self.store.connection(), &channel.id, item)?;
            let sql = "SELECT (SELECT count(*) FROM feedback_items WHERE channel=?1 AND id=?2)
                +(SELECT count(*) FROM feedback_posts WHERE channel=?1 AND id=?2 AND state IN(1,3))";
            if count(self.store.connection(), sql, params![channel.id, item])? == 0 {
                return Err(error("not_found"));
            }
            let (http, _) = client(&channel.host).ok_or_else(|| error("internal"))?;
            Ok((channel.id.clone(), item, http, channel.reader.clone(), channel.skew))
        });
        let (id, item, mut http, reader, mut skew) = match found {
            Ok(found) => found,
            Err(e) => return reply.error(e.code, None, Value::Object(e.details)),
        };
        let input = self.input.clone();
        let work = move || {
            let answer = ask(&mut http, &reader, &mut skew, "DELETE", &format!("/v1/feedback/{item}"), 15, 4096);
            let _ = input.send(Input::Deferred(Box::new(move |state| match answer {
                Ok(answer) if matches!(answer.status, 200 | 204) => {
                    forget_item(&state.store, &id, &item);
                    state.feedback_changed();
                    reply.ok(json!({}));
                }
                _ => reply.error("unavailable", None, json!({})),
            })));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    /// The app came to the front, or left it. A closed connection has left it.
    pub(super) fn channels_watch(&mut self, client: u64, req: &Value) -> Answer {
        if req["on"].as_bool().ok_or_else(|| field("on"))? {
            if self.feedback.watching.insert(client) && self.feedback.watching.len() == 1 {
                for channel in &mut self.feedback.channels {
                    if channel.polling {
                        // The connection it waits on may be dead.
                        channel.run = None;
                        channel.polling = false;
                    }
                    channel.ask();
                }
                self.feedback_grant();
                self.feedback_hurry();
            }
        } else {
            self.channels_unwatch(client);
        }
        self.channels_pump();
        Ok(json!({}))
    }

    pub(in crate::service) fn channels_unwatch(&mut self, client: u64) {
        if self.feedback.watching.remove(&client) {
            self.channels_pump();
        }
    }

    pub(super) fn channels_woke(&mut self) {
        for channel in &mut self.feedback.channels {
            if channel.polling {
                // The connection it waits on may be dead.
                channel.run = None;
                channel.polling = false;
            }
            if channel.list.is_none() {
                channel.ask();
            }
            channel.hurry();
            channel.once = true;
        }
    }

    pub(super) fn channels_pump(&mut self) {
        if self.feedback.channels.is_empty() || self.mobile_data_off() {
            return;
        }
        let front = !self.feedback.watching.is_empty();
        for at in 0..self.feedback.channels.len() {
            let hears = !front && self.channels_tell() && !self.at_rest();
            let watched = front || hears;
            let look = !watched
                && self.channel_tells(&self.feedback.channels[at].id)
                && now_ms() - self.feedback.channels[at].asked >= self.channel_look_ms();
            let channel = &mut self.feedback.channels[at];
            if !watched && channel.polling {
                channel.run = None;
                channel.polling = false;
            }
            // One that nobody asked for since the start, or not for long.
            if (hears && channel.swept.is_none() || look) && channel.at.is_none_or(|at| at <= Instant::now()) {
                if channel.list.is_none() {
                    channel.ask();
                }
                channel.once = true;
            }
            let channel = &self.feedback.channels[at];
            if channel.run.is_some() || channel.at.is_some_and(|at| at > Instant::now()) {
                continue;
            }
            if !watched && !channel.once {
                self.feedback.channels[at].http = None;
                continue;
            }
            let job = if let Some(list) = &channel.list {
                Job::List(list.after)
            } else if let Some((n, id, received)) = self.channel_wanted(channel) {
                Job::Get(n, id, received)
            } else if watched {
                let channel = &mut self.feedback.channels[at];
                channel.once = false;
                Job::Wait(channel.after)
            } else {
                let channel = &mut self.feedback.channels[at];
                (channel.once, channel.http) = (false, None);
                continue;
            };
            self.channel_run(at, job);
        }
        self.channels_news();
    }

    pub(super) fn channel_wanted(&self, channel: &Channel) -> Option<(i64, String, i64)> {
        let sql = "SELECT n,id,received FROM feedback_items WHERE channel=?1 AND state=?2 AND n>?3 ORDER BY n DESC LIMIT 1";
        self.store
            .connection()
            .query_row(sql, params![channel.id, PENDING, channel.floor?], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()
            .ok()
            .flatten()
    }

    fn channel_run(&mut self, at: usize, job: Job) {
        let serial = self.feedback.next_serial();
        let pictures = pictures(&self.store, &self.feedback.channels[at].id);
        let hosts = if matches!(job, Job::Get(..)) { self.online.as_ref().map(|o| o.list.clone()) } else { None };
        let channel = &mut self.feedback.channels[at];
        let kept = channel.http.take().filter(|(_, cancel)| !cancel.is_cancelled());
        let Some((mut http, cancel)) = kept.or_else(|| client(&channel.host)) else { return };
        channel.run = Some(Running::new(serial, cancel.clone(), 180));
        channel.polling = matches!(job, Job::Wait(_));
        channel.asked = now_ms();
        let (id, reader, mut skew, input) = (channel.id.clone(), channel.reader.clone(), channel.skew, self.input.clone());
        // Answered at once when something was removed.
        let removed = channel.removed.map(|n| format!("&removed={n}")).unwrap_or_default();
        let work = move || {
            let (path, wait, max) = match &job {
                Job::List(after) => (format!("/v1/feedback?after={after}&limit={PAGE}"), 20, 256 * 1024),
                Job::Get(_, id, _) => (format!("/v1/feedback/{id}"), 20, seal::ITEM_MAX),
                Job::Wait(after) => (format!("/v1/feedback/wait?after={after}{removed}"), 65, 256 * 1024),
            };
            let began = Instant::now();
            let done = ask(&mut http, &reader, &mut skew, "GET", &path, wait, max).map(|answer| match &job {
                Job::Get(_, id, received) if answer.status == 200 => {
                    Done::Item(unpack(&reader, hosts.as_ref(), id, &answer.body, *received, &pictures))
                }
                _ => Done::Answer(answer),
            });
            let back = move |state: &mut State| {
                let found = state.feedback.channels.iter().position(|c| {
                    c.id == id && c.run.as_ref().is_some_and(|r| r.serial == serial)
                });
                let Some(at) = found else {
                    // Left or restarted meanwhile. A picture written for a channel that is gone goes too.
                    if !state.feedback.channels.iter().any(|c| c.id == id) {
                        let _ = std::fs::remove_dir_all(&pictures);
                    }
                    return;
                };
                let channel = &mut state.feedback.channels[at];
                (channel.skew, channel.polling) = (skew, false);
                if let Some(run) = channel.run.take() {
                    run.finish();
                }
                channel.http = Some((http, cancel));
                state.channel_answered(at, job, done, began.elapsed());
                state.channels_pump();
            };
            let _ = input.send(Input::Deferred(Box::new(back)));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    fn channel_answered(&mut self, at: usize, job: Job, done: std::io::Result<Done>, took: Duration) {
        let status = match &done {
            Ok(Done::Item(_)) => 200,
            Ok(Done::Answer(a)) => a.status,
            Err(_) => 0,
        };
        let done = match (done, &job) {
            (Ok(Done::Answer(_)), Job::Get(n, ..)) if status == 404 => {
                // Deleted since it was listed.
                forget(&self.store, &self.feedback.channels[at].id, *n);
                self.feedback.stale = true;
                return;
            }
            (Ok(done), _) if status == 200 => done,
            (done, _) => {
                let asked = done.ok().and_then(|d| match d {
                    Done::Answer(a) => a.retry_after,
                    Done::Item(_) => None,
                });
                self.feedback.channels[at].failed(status, asked);
                crate::log!("feedback: a channel could not be read (answer {status})");
                return;
            }
        };
        self.feedback.channels[at].held = false;
        match (done, job) {
            (Done::Item(content), Job::Get(n, id, _)) => self.channel_item(at, n, &id, content),
            // The list was started again meanwhile.
            (_, Job::List(after)) if self.feedback.channels[at].list.as_ref().is_none_or(|l| l.after != after) => {}
            (Done::Answer(answer), Job::List(after) | Job::Wait(after)) => {
                let Some((items, next, removed)) = listed(&answer.body) else {
                    return self.feedback.channels[at].failed(0, None);
                };
                let known = std::mem::replace(&mut self.feedback.channels[at].removed, removed);
                let fewer = known.is_some() && removed.is_some() && known != removed;
                if items.is_empty() && !fewer && self.feedback.channels[at].list.is_none() && took < Duration::from_secs(5) {
                    // An empty wait that did not wait: not asked again at once.
                    return self.feedback.channels[at].failed(0, None);
                }
                if self.channel_listed(at, after, items, next).is_err() {
                    self.feedback.channels[at].failed(0, None);
                }
                if fewer {
                    // Everything is listed again, to see what is missing.
                    let channel = &mut self.feedback.channels[at];
                    channel.swept = None;
                    channel.ask();
                    channel.once = true;
                }
            }
            _ => {}
        }
    }

    fn channel_item(&mut self, at: usize, n: i64, id: &str, content: Option<Content>) {
        let channel = &mut self.feedback.channels[at];
        channel.fails = 0;
        let db = self.store.connection();
        let saved = match &content {
            Some(c) => db.execute(
                "UPDATE feedback_items SET state=?3,text=?4,info=?5,image=?6,writer=?7,done=?8,about=?9
                WHERE channel=?1 AND id=?2",
                params![
                    channel.id,
                    id,
                    if c.gone.is_some() { UNREADABLE } else { SHOWN },
                    c.text,
                    c.info.to_string(),
                    c.image,
                    c.writer,
                    c.mark.as_ref().map(|m| m.done),
                    c.about()
                ],
            ),
            None => db.execute(
                "UPDATE feedback_items SET state=?3 WHERE channel=?1 AND id=?2",
                params![channel.id, id, UNREADABLE],
            ),
        };
        if saved.is_err() {
            channel.failed(0, None);
            crate::log!("feedback: item {n} could not be kept");
        } else if let Some(content) = &content {
            let channel = self.feedback.channels[at].id.clone();
            self.channel_changes(&channel, id, content);
            self.feedback.channels[at].recheck = true;
        }
        self.feedback.stale = true;
    }

    fn channel_listed(&mut self, at: usize, after: i64, items: Vec<(i64, String, i64)>, next: i64) -> Result<()> {
        let channel = &mut self.feedback.channels[at];
        let db = self.store.connection();
        let tx = db.unchecked_transaction().map_err(internal)?;
        let ours = self.identity.public_key();
        let posts = post::ids_in(&tx, &channel.id).map_err(internal)?;
        let arrived: Vec<&String> = items.iter().map(|i| &i.1).filter(|id| posts.contains(*id)).collect();
        for (n, id, received) in &items {
            // None of what the first list names is news.
            if channel.floor.is_some() && *n > channel.after && !arrived.contains(&id) {
                channel.fresh.insert(id.clone());
                channel.fresh_at.get_or_insert_with(Instant::now);
            }
            if arrived.contains(&id) {
                // Written here: the relay's number and time, and what is shown already stays as it is.
                post::arrived(&tx, &channel.id, id, *n, *received, &ours).map_err(internal)?;
            }
            tx.execute(
                "INSERT INTO feedback_items(channel,id,n,received) VALUES(?1,?2,?3,?4) ON CONFLICT DO NOTHING",
                params![channel.id, id, n, received],
            )
            .map_err(internal)?;
        }
        let newest = channel.after.max(next).max(items.iter().map(|i| i.0).max().unwrap_or(0));
        let more = items.len() >= PAGE && next > after;
        let mut gone = vec![];
        let mut lost = vec![];
        let mut floor = channel.floor;
        if let Some(list) = channel.list.as_mut() {
            if let Some((_, seen)) = list.full.as_mut() {
                seen.extend(items.iter().map(|i| i.0));
            }
            list.after = next;
            if !more {
                if let Some((from, seen)) = &list.full {
                    let mut read = tx.prepare("SELECT n,id FROM feedback_items WHERE channel=?1 AND n>?2").map_err(internal)?;
                    let row = |r: &rusqlite::Row| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?));
                    let here = read.query_map(params![channel.id, from], row).map_err(internal)?;
                    gone = here.flatten().filter(|(n, _)| !seen.contains(n)).collect();
                }
                lost = post::sent_before(&tx, &channel.id, list.began).map_err(internal)?;
                if floor.is_none() {
                    // The first list: the newest are fetched now, and none of what was here before counts as unread.
                    let sql = "SELECT coalesce(min(n),1)-1 FROM (SELECT n FROM feedback_items WHERE channel=?1
                        ORDER BY n DESC LIMIT ?2)";
                    let first = count(&tx, sql, params![channel.id, RECENT])?;
                    tx.execute("UPDATE feedback_channels SET floor=?2,seen=CASE WHEN seen>0 THEN seen ELSE ?3 END WHERE id=?1", params![channel.id, first, newest])
                        .map_err(internal)?;
                    floor = Some(first);
                }
            }
        }
        // Until the list is whole the next one starts from the same place again.
        let keep = channel.list.is_none() || !more;
        if keep {
            tx.execute("UPDATE feedback_channels SET after=?2 WHERE id=?1", params![channel.id, newest]).map_err(internal)?;
        }
        tx.commit().map_err(internal)?;
        channel.fails = 0;
        if keep {
            channel.after = newest;
            channel.floor = floor;
            if channel.list.take().is_some_and(|l| l.full.is_some()) {
                channel.swept = Some(Instant::now());
            }
            self.feedback.stale = true;
        }
        for id in &arrived {
            remove(&post::path(&self.store, id));
        }
        let id = self.feedback.channels[at].id.clone();
        if !gone.is_empty() {
            for (n, item) in gone {
                self.channel_lost(&id, &item, n);
            }
            self.feedback.channels[at].recheck = true;
        }
        for post in &lost {
            // Sent, and somebody deleted it before it was listed here.
            post::forget(&self.store, &id, post);
        }
        if !arrived.is_empty() || !lost.is_empty() {
            self.posts_counted(at);
            self.feedback.stale = true;
        }
        Ok(())
    }

    /// Whether the owner made this account a reader: asked as the app comes to the front, at most once an hour.
    fn feedback_grant(&mut self) {
        let Some(config) = &self.feedback.config else { return };
        let have = self.feedback.channels.iter().any(|c| c.reader.channel() == config.key);
        if have
            || self.feedback.grant.is_some()
            || self.feedback.grant_at.is_some_and(|at| at.elapsed() < GRANT_AGAIN)
            || meta(&self.store, "left") == Some(1)
            || self.mobile_data_off()
        {
            return;
        }
        let Some((mut http, cancel)) = client(&config.host) else { return };
        let Ok(identity) = szfriends_core::identity::Identity::from_secret_item(&self.identity.secret_item()) else {
            return;
        };
        let serial = self.feedback.next_serial();
        self.feedback.grant = Some(Running::new(serial, cancel, 60));
        self.feedback.grant_at = Some(Instant::now());
        let input = self.input.clone();
        let work = move || {
            let mut call = |ms: i64| {
                http.call(&Call {
                    method: "GET",
                    path: seal::GRANT_PATH,
                    authorization: Some(&seal::grant_authorization(&identity, ms)),
                    body: None,
                    wait: Duration::from_secs(20),
                    max: 16 * 1024,
                })
            };
            let mut answer = call(now_ms());
            // Refused by our clock: once more by the relay's.
            let date = answer.as_ref().ok().filter(|a| a.status == 404).and_then(|a| a.date).map(|d| d * 1000);
            if let Some(date) = date.filter(|d| (d - now_ms()).abs() > 60_000) {
                answer = call(date);
            }
            let reached = answer.as_ref().is_ok_and(|a| matches!(a.status, 200 | 404));
            let link = answer.ok().filter(|a| a.status == 200).and_then(|a| {
                let body: Value = serde_json::from_slice(&a.body).ok()?;
                let sealed = b64::decode_url(body["grant"].as_str()?, 0)?;
                let link = seal::open_grant(&identity, &sealed)?;
                seal::parse_link(std::str::from_utf8(&link).ok()?, true)
            });
            let back = move |state: &mut State| {
                state.feedback.grant = None;
                if !reached {
                    state.feedback.grant_at = None;
                }
                let ours = |c: &Config, l: &Link| c.host == l.host && c.key == Reader::new(l.key.clone()).channel();
                let link = link.filter(|l| state.feedback.config.as_ref().is_some_and(|c| ours(c, l)));
                if let Some(link) = link {
                    let _ = state.channel_take(link);
                    state.channels_pump();
                }
            };
            let _ = input.send(Input::Deferred(Box::new(back)));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }
}
