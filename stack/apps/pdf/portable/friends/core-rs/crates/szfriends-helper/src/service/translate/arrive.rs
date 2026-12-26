//! Messages of translated chats are translated as they come in, whether or not anybody looks, so that they are read
//! translated from the first moment: in the chat, in the list and in the notification. For a few seconds after it came
//! a message is shown without its words, which would only be replaced in front of the reader; then with the original.
use super::*;
use crate::service::views::Subscription;
use std::collections::BTreeMap;
use szfriends_core::presentation::{Audience, ItemFacts, ItemKind, LinkedItem, PersonFacts, SnapshotBuilder};

/// Said by an app that takes work it did not ask for: its list's `translate_work` goes up, and it asks `translate_next`.
pub(super) const CAPABILITY: &str = "translate.arrive";
/// How long the list, the chat and the notification wait for a translation once an engine has it.
const HOLD: Duration = Duration::from_secs(5);
/// The same from when the message came, with its time in the queue.
pub(crate) const LONGEST: Duration = Duration::from_secs(8);
/// How long one is taken to need until the last two are known.
const USUAL: Duration = Duration::from_millis(1500);
/// The newest of each chat that came at once; the others when they are on screen.
const MOST: usize = 40;
/// What was written longer ago is history, or came after a long time without a connection.
const FRESH: f64 = 86_400.0;

#[derive(Default)]
pub(super) struct Arrivals {
    /// The newest rows looked at, once there was a first look.
    seen: Option<(i64, i64)>,
    version: Option<u64>,
    /// How the app that shows the chats is spoken to: its words are the ones to translate.
    audience: Option<Audience>,
    at: HashMap<Key, Came>,
    /// How long the last two pieces of work took.
    took: [Option<Duration>; 2],
    /// Goes up with work for the app.
    pub work: u64,
    /// Messages of a linked app that may still say itself what they mean, and until when.
    pub later: Vec<(Instant, Key)>,
}

/// When a message came, and when an engine got it.
struct Came {
    at: Instant,
    began: Option<Instant>,
}

impl Came {
    fn holds(&self) -> bool {
        self.at.elapsed() < LONGEST && self.began.is_none_or(|at| at.elapsed() < HOLD)
    }
}

impl Arrivals {
    pub fn holds(&mut self, key: &Key) {
        self.at.entry(key.clone()).or_insert(Came { at: Instant::now(), began: None });
    }

    pub fn began(&mut self, pieces: &[Piece]) {
        for piece in pieces {
            if let Some(came) = self.at.get_mut(&piece.key) {
                came.began = Some(Instant::now());
            }
        }
    }

    /// What failed at once says nothing about how long a translation takes.
    pub fn ended(&mut self, took: Duration, worked: bool) {
        if worked || took >= HOLD {
            self.took = [self.took[1], Some(took)];
        }
    }

    /// Whether a translation with `before` others to do first can be there in time. One slow one alone says little: it
    /// may have been long, or the first over a new connection.
    fn in_time(&self, before: usize) -> bool {
        let [one, other] = self.took.map(|took| took.unwrap_or(USUAL));
        let each = one.min(other);
        each < HOLD && each * (before as u32 + 1) < LONGEST
    }
}

/// What stands for a message where only a line of it shows.
pub(crate) enum Line {
    Original,
    Waiting,
    Translated(String),
}

impl State {
    /// After every input, before notifications: what came in since is put in the queue.
    pub(crate) fn translate_pass(&mut self) {
        if self.translate.rest_at.get().is_some_and(|at| at <= unix_now()) {
            self.translate.rest_at.set(None);
            self.changed();
        }
        let before = self.translate.arrivals.at.len();
        self.translate.arrivals.at.retain(|_, came| came.holds());
        if before != self.translate.arrivals.at.len() {
            self.changed();
        }
        let waited = self.translate_waited();
        if !waited.is_empty() {
            self.translate_queue(waited.clone());
            // What nobody is asked for now is shown as it is, without waiting any longer.
            let idle: Vec<Key> = waited.into_iter().filter(|key| !self.translate.waits(key)).collect();
            idle.iter().for_each(|key| drop(self.translate.arrivals.at.remove(key)));
            self.changed();
        }
        if self.translate.settings.is_none() || self.translate.arrivals.version == Some(self.store.version()) {
            return;
        }
        self.translate.arrivals.version = Some(self.store.version());
        let newest = |sql| self.store.connection().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        let now = (
            newest("SELECT coalesce(max(seq),0) FROM messages"),
            newest("SELECT coalesce(max(seq),0) FROM group_history"),
        );
        let Some(seen) = self.translate.arrivals.seen.replace(now) else { return };
        if self.translate.settings.as_ref().is_some_and(|s| s.on) && (now.0 > seen.0 || now.1 > seen.1) {
            self.translate_came(self.translate_new(seen));
        }
    }

    /// The chats and items that came after `seen`, the newest first, without history.
    fn translate_new(&self, seen: (i64, i64)) -> Vec<Key> {
        let since = (unix_now() - FRESH).max(self.joined_at());
        let c = self.store.connection();
        let sql = "SELECT seq,conversation_id,item_id,coalesce(body,'') FROM messages WHERE seq>?1 AND direction=0
            AND kind IN(0,1) AND cancelled=0 AND sent_at>=?2 ORDER BY seq DESC LIMIT 500";
        let rows = c.prepare(sql).and_then(|mut q| {
            q.query_map(params![seen.0, since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<Vec<(i64, String, String, String)>>>()
        });
        let rows = rows.unwrap_or_default();
        let linked =
            rows.iter().any(|(.., body)| body.contains("\nSZP2 {")) && crate::service::plugins::sync(c).is_ok();
        let mut new: Vec<Key> = rows
            .into_iter()
            .filter_map(|(seq, chat, item, body)| match linked && body.contains("\nSZP2 {") {
                true => chats::arrived(self, seq, &chat, &body),
                false => Some((chat, item)),
            })
            .collect();
        let sql = "SELECT gid,'h'||seq FROM group_history WHERE seq>?1 AND sent>=?2 AND body NOT IN('',char(0))
            ORDER BY seq DESC LIMIT 200";
        let rows = c.prepare(sql).and_then(|mut q| {
            q.query_map(params![seen.1, since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<Key>>>()
        });
        new.extend(rows.unwrap_or_default()); // no table: nobody made a group yet
        new
    }

    /// Queues what of `new` is in chats that are translated.
    pub(in crate::service) fn translate_came(&mut self, new: Vec<Key>) {
        let Some(settings) = self.translate.settings.clone().filter(|s| s.on) else { return };
        let new = if self.translate_there(&settings) { self.translate_waits_for_app(&settings, new) } else { new };
        self.translate_queue(new);
    }

    /// Whether an engine can be asked now, as far as is known.
    fn translate_there(&self, settings: &Settings) -> bool {
        let there = match settings.engine {
            Some(Engine::Relay) => self.translate.relay.is_some() && !self.mobile_data_off(),
            engine => self
                .clients
                .values()
                .any(|c| c.audience.has(CAPABILITY) && (engine != Some(Engine::Device) || c.audience.has(DEVICE))),
        };
        there && self.translate.pause.is_none_or(|at| at <= Instant::now())
    }

    fn translate_queue(&mut self, new: Vec<Key>) {
        let Some(settings) = self.translate.settings.clone().filter(|s| s.on) else { return };
        let mut chats: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (chat, item) in new {
            let items = chats.entry(chat).or_default();
            if items.len() < MOST {
                items.push(item);
            }
        }
        chats.retain(|chat, _| settings.covers(&self.store, chat).is_on());
        if chats.is_empty() {
            return;
        }
        let relay = settings.engine == Some(Engine::Relay);
        let together = if settings.engine == Some(Engine::OpenRouter) { TOGETHER.0 } else { 1 };
        let there = self.translate_there(&settings);
        if self.translate.pause.is_some_and(|at| at <= Instant::now()) {
            self.translate.pause = None;
            self.translate.failed.clear();
        }
        let app = self.clients.values().find(|c| c.is_chat_app() && c.audience.has(SECOND));
        if let Some(audience) = app.map(|c| c.audience.clone()) {
            self.translate.arrivals.audience = Some(audience);
        }
        let Some(audience) = self.translate.arrivals.audience.clone() else { return };
        if !there || install(&self.store).is_err() {
            return;
        }
        let world = self.world();
        let mut builder = SnapshotBuilder::new(audience, szfriends_core::presentation::AnimalSet::bundled().cloned());
        builder.devices = world.devices.clone();
        let mut queued = false;
        for (chat, items) in chats {
            let group = is_group(&self.store, &chat);
            // As a glance at the chat: nothing in it is loaded or read by this.
            let view = if group { ViewKind::GroupConversation } else { ViewKind::ConversationPreview };
            let glance = Subscription { limit: items.len() * 2 + 10, ..Subscription::new(view, Some(chat.clone())) };
            let Some(mut data) = self.render(&builder, &glance, &world) else { continue };
            self.translate_shown(&chat, true, &mut data);
            let items = items.iter().map(String::as_str).collect();
            for piece in self.translate_found(&chat, group, &data, &items, false).into_iter().rev() {
                if self.translate.waits(&piece.key) {
                    continue;
                }
                let queue = &mut self.translate.queue;
                let at = queue.iter().rposition(|p| p.asked || p.arrived).map_or(0, |n| n + 1);
                let before = (at + usize::from(self.translate.out.is_some())) / together;
                // Else the original is shown at once, and the translation when it is there.
                if self.translate.arrivals.in_time(before) {
                    self.translate.arrivals.holds(&piece.key);
                }
                queue.insert(at, Piece { arrived: true, ..piece });
                queued = true;
            }
        }
        if !queued {
            return;
        }
        if relay {
            self.translate_next(false);
        } else {
            self.translate.arrivals.work += 1;
        }
        self.changed();
    }

    /// Whether the translation of a message that has just come is still on its way.
    pub(in crate::service) fn translate_holds(&self, chat: &str, item: &str) -> bool {
        let key = (chat.to_owned(), item.to_owned());
        self.translate.arrivals.at.get(&key).is_some_and(Came::holds) && self.translate.waits(&key)
    }

    /// Nothing waits for its translation any longer: the app may stop now.
    pub(in crate::service) fn translate_holds_nothing(&mut self) {
        self.translate.arrivals.at.clear();
        self.changed();
    }

    /// Whether an engine is at work, which ends if the app stops.
    pub(in crate::service) fn translate_moves(&self) -> bool {
        !self.translate.arrivals.later.is_empty() || self.translate.out.as_ref().is_some_and(|out| out.until > Instant::now())
    }

    /// What a line in the list or a notification says for a message somebody else wrote.
    pub(in crate::service) fn translate_line(&self, chat: &str, item: &str) -> Line {
        if self.translate_holds(chat, item) {
            return Line::Waiting;
        }
        self.translate_ready(chat, item).map_or(Line::Original, Line::Translated)
    }

    /// The words of a message in the reader's language, without what it quotes. Not where a number may be wrong: the chat
    /// shows both texts then, and one line has room for the original only.
    pub(in crate::service) fn translate_ready(&self, chat: &str, item: &str) -> Option<String> {
        self.translate_kept(chat, item).or_else(|| self.translate_given_line(chat, item))
    }

    pub(super) fn translate_kept(&self, chat: &str, item: &str) -> Option<String> {
        let settings = self.translate.settings.as_ref().filter(|s| s.engine.is_some())?;
        let c = self.store.connection();
        let sql = "SELECT text,EXISTS(SELECT 1 FROM translate_asked a WHERE a.chat=d.chat AND a.item=d.item),language
            FROM translate_done d WHERE chat=?1 AND item=?2 AND target=?3 AND doubtful=0";
        let found =
            c.query_row(sql, [chat, item, &settings.to], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?)));
        let (text, asked, from) = found.optional().ok().flatten()?;
        // What is Chinese for the most part has its characters; of the others the words are looked at.
        let left = || {
            settings.chinese == Some(true)
                && !text::same(&from, "zh")
                && search::said(&self.store, chat, item).iter().all(|said| settings.leaves(said))
        };
        let shown = asked || settings.covers(&self.store, chat).has(&self.store, chat, item) && !left();
        shown.then(|| own_words(&text).to_owned())
    }

    /// The same for a message of a linked app or a channel. `waiting` stands for one that is on its way.
    pub(in crate::service) fn translate_linked(&self, waiting: Option<&str>, chat: &str, item: &mut LinkedItem) {
        if item.facts.outgoing || !matches!(item.facts.kind, ItemKind::Message | ItemKind::Transfer) {
            return;
        }
        let held = waiting.filter(|_| self.translate_holds(chat, &item.facts.item_id)).map(str::to_owned);
        let Some(text) = held.or_else(|| self.translate_ready(chat, &item.facts.item_id)) else { return };
        if item.facts.kind == ItemKind::Transfer {
            item.more.insert("caption".into(), json!(text));
        } else {
            item.more.remove("quote");
            item.facts.text = Some(text);
        }
    }

    /// Tells an app that takes work on its own that there is some.
    pub(in crate::service) fn translate_work(&self, app: &Audience, list: &mut Value) {
        if app.has(CAPABILITY) {
            list["translate_work"] = json!(self.translate.arrivals.work);
        }
    }

    /// The list's lines about people's newest messages.
    pub(in crate::service) fn translate_previews(
        &self,
        builder: &SnapshotBuilder,
        people: &[PersonFacts],
        previews: &mut HashMap<String, ItemFacts>,
    ) {
        if !builder.audience().has(SECOND) || !self.translate.settings.as_ref().is_some_and(|s| s.engine.is_some()) {
            return;
        }
        for person in people {
            let newest = [&person.last_preview_item_id, &person.last_message_item_id].into_iter().flatten();
            for id in newest.collect::<HashSet<_>>() {
                let Some(item) = previews.get_mut(id).filter(|item| !item.outgoing) else { continue };
                let words = match item.kind {
                    ItemKind::Message => &mut item.text,
                    ItemKind::Transfer => &mut item.said,
                    ItemKind::Event => continue,
                };
                match self.translate_line(&person.conversation_id, id) {
                    Line::Original => {}
                    Line::Waiting => *words = Some(builder.new_message()),
                    Line::Translated(text) => *words = Some(text),
                }
            }
        }
    }

    /// The line about a group's newest message.
    pub(in crate::service) fn translate_group_row(&self, builder: &SnapshotBuilder, group: &mut Value) {
        let (Some(gid), Some(item)) = (group["group_id"].as_str(), group["latest_history_id"].as_str()) else { return };
        if !builder.audience().has(SECOND) {
            return;
        }
        match self.translate_line(gid, item) {
            Line::Original => {}
            Line::Waiting => group["preview"] = json!(builder.new_message()),
            Line::Translated(text) => group["preview"] = json!(text),
        }
    }
}
