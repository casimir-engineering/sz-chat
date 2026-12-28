//! System notifications in the service (ADR 0017, PROTOCOL.md § Notifications): what notifies is decided once, when
//! an item is first committed to this device's store, and a [`Notifier`] posts it (toasts, freedesktop, a phone's
//! native code, or the test home's sink).
//!
//! Every pass after an input reads what the store gained since the last one: friends' messages and file offers
//! (`messages.seq` past the last row seen), files accepted automatically once they arrive, requests and acceptances
//! (people's relations against the last ones seen) and computers asking to join. Nothing in the store when the
//! service started is ever seen. The never-rules apply at that moment: the You conversation, outgoing items, blocked
//! people, a conversation a focused window shows, items that came by sync already read or older than ten minutes or
//! from before this device joined, and anything while Notifications is off or the system refuses. Messages in one
//! conversation within one second make one notification for the newest; files offered together make one.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use szfriends_core::presentation::{
    Audience, MentionDirectory, NotificationFacts, PeopleNotice, PersonFacts, SnapshotBuilder,
};
use szfriends_core::store::captions;
use szfriends_core::store::changes::{Change, What};
use szfriends_core::store::quotes::{own_words, words_with_file};
use szfriends_core::store::sync_log::YOU;
use szfriends_core::store::{unix_now, Relation, Store, TransferState};

use super::plugins::{adding, chats, importing, needs};
use super::views::ViewKind;
use super::State;
use crate::notify::prefs::{Prefs, Target};
use crate::notify::{Notifier, Open, Permission, Reply, Request, Response};

/// Messages committed within this many seconds in one conversation post once, for the newest.
pub const BURST_SECONDS: f64 = 1.0;
/// A friend's item that came by sync from another of the person's devices notifies only while this fresh.
pub const SYNC_FRESH_SECONDS: f64 = 600.0;
/// Requests kept for clicks and replies.
const POSTED_KEPT: usize = 256;
/// The thread computers asking to join share.
const JOIN_THREAD: &str = "join";

/// A missed call from longer ago gets its line in the chat, and no notification.
const CALL_IS_NEWS: f64 = 7.0 * 86_400.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BurstKind {
    Messages,
    Offers,
    Received,
    /// Calls of a friend that rang on none of the person's devices. The text is "video" or empty.
    Calls,
}

#[derive(Clone, Debug)]
struct Entry {
    /// The item's id (messages) or the transfer's (files).
    id: String,
    /// The message's text or the file's name.
    text: String,
    sent_at: f64,
}

#[derive(Clone, Debug)]
struct Burst {
    conversation: String,
    kind: BurstKind,
    first_at: f64,
    entries: Vec<Entry>,
    /// Several are told by their number, not one by one.
    counted: bool,
}

/// Group, title, message, words, time, sender and row.
type GroupPost = (String, String, String, String, f64, String, i64);

/// A notification as it was posted, and what it is about.
struct Posted {
    request: Request,
    burst: Option<Burst>,
    /// Not withdrawn since.
    standing: bool,
}

/// What the service keeps for notifications between inputs.
pub struct NotifyArea {
    pub notifier: Option<Arc<dyn Notifier>>,
    pub prefs: Prefs,
    pub target: Target,
    /// A test home: the sink posts, and `test_notification_response` is taken.
    pub test_home: bool,
    /// The conversation each connection's focused window shows.
    focus: HashMap<u64, String>,
    last_seq: i64,
    /// The newest row of `group_history` looked at.
    last_group: i64,
    /// The store's version when its new items were last looked at: nothing new can be there while it stays.
    scanned: Option<u64>,
    relations: HashMap<String, Relation>,
    join_ids: HashSet<String>,
    /// Files accepted automatically, notified once they arrive: transfer id to (conversation, sent at).
    awaiting: HashMap<String, Awaited>,
    bursts: Vec<Burst>,
    /// Posts of groups whose translation is on its way.
    posts: Vec<GroupPost>,
    posted: VecDeque<Posted>,
    /// Threads with delivered notifications, and whether their conversation was seen unread since.
    delivered: HashMap<String, bool>,
    /// The newest missed call told in a conversation, and when it came.
    missed: HashMap<String, (String, f64)>,
    requests: u64,
}

impl std::fmt::Debug for NotifyArea {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotifyArea").field("prefs", &self.prefs).field("target", &self.target).finish()
    }
}

impl NotifyArea {
    /// Everything already in the store counts as seen.
    pub fn new(store: &Store, test_home: bool, notifier: Option<Arc<dyn Notifier>>) -> Self {
        let conn = store.connection();
        let last_seq = conn.query_row("SELECT coalesce(max(seq), 0) FROM messages", [], |r| r.get(0)).unwrap_or(0);
        Self {
            notifier,
            prefs: Prefs::load(store.state_dir()),
            target: Target::load(store.state_dir()),
            test_home,
            focus: HashMap::new(),
            last_seq,
            last_group: newest_group_post(store),
            scanned: None,
            relations: relations(store),
            join_ids: HashSet::new(),
            awaiting: HashMap::new(),
            bursts: Vec::new(),
            posts: Vec::new(),
            posted: VecDeque::new(),
            delivered: HashMap::new(),
            missed: HashMap::new(),
            requests: 0,
        }
    }

    pub fn permission(&self) -> Permission {
        self.notifier.as_ref().map_or(Permission::NotNeeded, |n| n.permission())
    }

    /// Whether anything may be posted now: a notifier, Notifications on, and the system allowing it.
    fn may_post(&self) -> bool {
        self.notifier.is_some() && self.prefs.enabled && self.permission().allows_posting()
    }

    pub fn disconnected(&mut self, connection: u64) {
        self.focus.remove(&connection);
    }

    fn post(&mut self, request: Request) {
        self.post_about(request, None);
    }

    fn post_about(&mut self, request: Request, burst: Option<Burst>) {
        let Some(notifier) = &self.notifier else { return };
        notifier.post(&request);
        self.delivered.insert(request.thread.clone(), false);
        self.posted.push_back(Posted { request, burst, standing: true });
        while self.posted.len() > POSTED_KEPT {
            self.posted.pop_front();
        }
    }

    fn withdraw(&mut self, thread: &str) {
        self.posted.iter_mut().filter(|p| p.request.thread == thread).for_each(|p| p.standing = false);
        self.missed.remove(thread);
        if self.delivered.remove(thread).is_some() {
            if let Some(notifier) = &self.notifier {
                notifier.withdraw(thread);
            }
        }
    }

    fn find(&self, key: &str) -> Option<Request> {
        self.posted.iter().rev().find(|p| p.request.key == key).map(|p| p.request.clone())
    }
}

/// A channel's chat (`feedback/chat.rs`).
fn is_channel(conversation: &str) -> bool {
    conversation.starts_with("channel:")
}

fn newest_group_post(store: &Store) -> i64 {
    let newest = "SELECT coalesce(max(seq),0) FROM group_history";
    store.connection().query_row(newest, [], |r| r.get(0)).unwrap_or(0) // no table: nobody made a group yet
}

fn relations(store: &Store) -> HashMap<String, Relation> {
    store
        .people_by_latest_interaction()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.conversation_id, p.relation))
        .collect()
}

/// One new row of `messages`, as the pass reads it.
struct NewItem {
    conversation: String,
    item_id: String,
    kind: i64,
    incoming: bool,
    body: Option<String>,
    event_kind: Option<String>,
    sent_at: f64,
    received_at: f64,
    by_sync: bool,
    transfer_id: Option<String>,
    transfer: Option<Transfer>,
}

/// A file that is news once it is here, or once its record says what became of it.
#[derive(Clone)]
struct Awaited {
    conversation: String,
    sent_at: f64,
    /// It came to another of the person's devices: when, and its item.
    synced: Option<(f64, String)>,
}

struct Transfer {
    id: String,
    state: i64,
    automatic: bool,
    name: String,
}

impl State {
    // Only interactive chat clients consume group alerts. Capture the sequence
    // immediately before an authenticated frame commits. Duplicate frames,
    // rejected posts and history already present at launch produce no alert.
    pub(super) fn group_notice_cursor(&self) -> Option<i64> {
        if !self.clients.values().any(|c| c.audience.has("szchat.notifications")) || !self.notify.may_post() {
            return None;
        }
        self.store.connection().query_row("SELECT coalesce(max(seq),0) FROM group_history", [], |r| r.get(0)).ok()
    }

    pub(super) fn notify_new_group_post(&mut self, cursor: i64) {
        // A frame commits at most one post. Owner-routed posts carry their
        // author's signed alias, which need not be a local contact.
        self.notify.last_group = newest_group_post(&self.store);
        self.notify_group_posts("h.seq>?1", cursor, 0.0, 1);
    }

    /// Posts of groups that came from another of the person's devices: that one may be the only one they reached.
    fn notify_synced_group_posts(&mut self, now: f64) {
        let last = std::mem::replace(&mut self.notify.last_group, newest_group_post(&self.store));
        if last < self.notify.last_group && self.notify.may_post() {
            let since = (now - SYNC_FRESH_SECONDS).max(self.joined_at());
            self.notify_group_posts("h.seq>?1 AND h.sent>=?2", last, since, 20);
        }
        // Read on another device, up to the last, or taken back.
        let row = |p: &Posted| -> Option<i64> {
            p.request.key.strip_prefix(&p.request.thread)?.split(':').nth(1)?.parse().ok()
        };
        let standing = self.notify.posted.iter().filter(|p| p.standing && p.request.kind == "group");
        let rows: Vec<(&Posted, i64)> = standing.filter_map(|p| Some((p, row(p)?))).collect();
        let waits: HashSet<&str> = rows
            .iter()
            .filter(|(_, row)| self.store.group_post_waits(*row))
            .map(|(p, _)| p.request.thread.as_str())
            .collect();
        let over = |p: &Posted, row: i64| {
            !waits.contains(p.request.thread.as_str()) || self.store.group_post_gone(row)
        };
        let gone: Vec<(String, String)> = rows
            .iter()
            .filter(|(p, row)| over(p, *row))
            .map(|(p, _)| (p.request.thread.clone(), p.request.key.clone()))
            .collect();
        for (thread, key) in gone {
            self.notify_gone(&thread, &key);
        }
    }

    fn notify_group_posts(&mut self, which: &str, after: i64, since: f64, most: i64) {
        let sql = format!("SELECT h.gid,t.title,h.mid,h.body,h.sent,coalesce({},p.alias,'Member'),h.seq
             FROM group_history h JOIN group_threads t ON t.gid=h.gid
             LEFT JOIN group_posts p ON p.gid=h.gid AND p.mid=h.mid AND p.sender=h.sender
             LEFT JOIN group_members m ON m.gid=h.gid AND m.root=h.sender
             LEFT JOIN friends f ON f.conversation_id=m.conv AND f.identity_pk=h.sender
             WHERE {which} AND ?2=?2 AND h.token IS NULL AND h.body NOT IN('',char(0)) ORDER BY h.seq DESC LIMIT ?3",
             szfriends_core::store::groups::friend_name());
        let rows = self.store.connection().prepare(&sql).and_then(|mut q| {
            q.query_map(rusqlite::params![after, since, most], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?
            .collect::<rusqlite::Result<Vec<GroupPost>>>()
        });
        #[cfg(feature = "translate")]
        self.translate_pass();
        for post in rows.unwrap_or_default().into_iter().rev() {
            self.notify_group_post(post);
        }
    }

    fn notify_group_post(&mut self, post: GroupPost) {
        #[cfg(feature = "translate")]
        let post = {
            use super::translate::Line;
            let mut post = post;
            match self.translate_line(&post.0, &format!("h{}", post.6)) {
                Line::Original => {}
                // It waits a moment, and is looked at again after every input.
                Line::Waiting => return self.notify.posts.push(post),
                Line::Translated(text) => post.3 = text,
            }
            post
        };
        let (id, title, mid, mut text, sent, sender, seq) = post;
        if words_with_file(&text).is_none() {
            // A file that answers without a word of its own.
            if let Some(file) = self.store.group_file_of(&id, seq) {
                text = file.media.label().to_owned();
            }
        }
        let thread = format!("group:{id}");
        // Somebody who mentions the person reaches them in a muted group too.
        let quiet = self.notify_focused(&thread) || self.group_muted(&id) && !self.store.group_post_mentions(seq);
        if quiet || !self.notify.may_post() || !self.store.group_post_waits(seq) {
            return;
        }
        let body = if self.notify.prefs.preview {
            format!("{sender}: {}", own_words(&text).trim().chars().take(256).collect::<String>())
        } else {
            "New message".to_string()
        };
        self.notify.post(Request {
            key: format!("{thread}:{seq}:{mid}"), kind: "group", channel: "messages",
            conversation_id: None, thread, title, body,
            time: szfriends_core::presentation::time::rfc3339(sent),
            reply: None, open: self.notify_open(None), needs_you: None, import: None, sender_id: None,
        });
    }

    /// After every input: what the store gained is decided now, and bursts whose second is up are posted.
    pub(crate) fn notify_pass(&mut self, dirty: bool) {
        let now = unix_now();
        let fresh = self.notify.scanned != Some(self.store.version());
        let (items, links) = if fresh { self.notify_scan_items(now) } else { (false, HashMap::new()) };
        if fresh {
            self.notify_check_awaiting(now);
            self.notify.scanned = Some(self.store.version());
        }
        if fresh {
            self.notify_synced_group_posts(now);
        }
        if dirty || items {
            self.notify_linked_requests();
            self.notify_accepted();
            self.notify_needs_you(now);
            self.notify_import(now);
            self.notify_scan_people(now, &links);
            self.notify_scan_joins(now);
            self.notify_withdraw_read();
        }
        for post in std::mem::take(&mut self.notify.posts) {
            self.notify_group_post(post);
        }
        self.notify_flush(now, false);
    }

    fn own_device_key(&self) -> [u8; 32] {
        self.devices.engine.device_key()
    }

    /// When this device joined the profile: history from before it was copied, never news.
    pub(super) fn joined_at(&self) -> f64 {
        self.store
            .connection()
            .query_row(
                "SELECT added_at FROM chain_devices WHERE device_pk = ?1",
                [self.own_device_key().to_vec()],
                |r| r.get::<_, f64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(0.0)
    }

    /// Whether a client said that its window in front shows this conversation.
    pub(crate) fn notify_in_front(&self, conversation: &str) -> bool {
        self.notify.focus.values().any(|c| c == conversation)
    }

    /// The same, in an app that can't say what of it was on the screen.
    pub(super) fn notify_in_front_whole(&self, conversation: &str) -> bool {
        let whole = |id: &u64| self.clients.get(id).is_none_or(|c| !c.audience.has(szfriends_core::presentation::SEEN));
        self.notify.focus.iter().any(|(id, c)| c == conversation && whole(id)) || self.notify_open_in_older(conversation)
    }

    /// A conversation a focused window shows: one a client named with `set_focus`, or one an older client (without
    /// `notifications.focus`) holds open.
    pub(crate) fn notify_focused(&self, conversation: &str) -> bool {
        self.notify_in_front(conversation) || self.notify_open_in_older(conversation)
    }
    fn notify_open_in_older(&self, conversation: &str) -> bool {
        self.clients.values().any(|client| {
            !client.audience.has("notifications.focus")
                && client
                    .subscriptions
                    .values()
                    .any(|s| s.view == ViewKind::Conversation && s.conversation_id.as_deref() == Some(conversation))
        })
    }

    /// The never-rules every friend's item passes: who sent it, where it came from, whether the person looks at it.
    fn notify_admits(&self, conversation: &str, now: f64, synced: Option<(f64, f64, &str)>) -> bool {
        if conversation == YOU || !self.notify.may_post() || self.notify_focused(conversation) {
            return false;
        }
        let friend = self.store.person_with_conversation(conversation).ok().flatten();
        if !friend.is_some_and(|p| p.relation == Relation::Friend && !chats::person_muted(self, &p)) {
            return false;
        }
        if super::plugins::silent(self, conversation) {
            return false;
        }
        if let Some((sent_at, received_at, item_id)) = synced {
            let read =
                szfriends_core::sync::read_marker_covers(self.store.connection(), conversation, received_at, item_id);
            if read || now - sent_at > SYNC_FRESH_SECONDS || sent_at < self.joined_at() {
                return false;
            }
        }
        true
    }

    /// New rows of `messages`; whether there were any, and the friend links they record by conversation.
    fn notify_scan_items(&mut self, now: f64) -> (bool, HashMap<String, PeopleNotice>) {
        let me = self.own_device_key().to_vec();
        let rows: Vec<(i64, NewItem)> = {
            let conn = self.store.connection();
            let Ok(mut statement) = conn.prepare(
                "SELECT m.seq, m.conversation_id, m.item_id, m.kind, m.direction, m.body, m.event_kind, m.sent_at, \
                 m.received_at, EXISTS (SELECT 1 FROM sync_origins o WHERE o.conversation_id = m.conversation_id \
                 AND o.item_id = m.item_id AND o.author <> ?2), t.state, t.accepted_automatically, t.file_name, \
                 m.transfer_id \
                 FROM messages m LEFT JOIN transfers t ON t.transfer_id = m.transfer_id AND m.kind = 1 \
                 WHERE m.seq > ?1 ORDER BY m.seq LIMIT 500",
            ) else {
                return (false, HashMap::new());
            };
            let mapped = statement.query_map(rusqlite::params![self.notify.last_seq, me], |r| {
                let state: Option<i64> = r.get(10)?;
                let transfer = match state {
                    Some(state) => {
                        Some(Transfer { state, automatic: r.get::<_, i64>(11)? != 0, name: r.get(12)?, id: r.get(13)? })
                    }
                    None => None,
                };
                Ok((
                    r.get::<_, i64>(0)?,
                    NewItem {
                        conversation: r.get(1)?,
                        item_id: r.get(2)?,
                        kind: r.get(3)?,
                        incoming: r.get::<_, i64>(4)? == 0,
                        body: r.get(5)?,
                        event_kind: r.get(6)?,
                        sent_at: r.get(7)?,
                        received_at: r.get(8)?,
                        by_sync: r.get(9)?,
                        transfer_id: r.get(13)?,
                        transfer,
                    },
                ))
            });
            match mapped {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(_) => Vec::new(),
            }
        };
        let mut links = HashMap::new();
        let any = !rows.is_empty();
        // What arrives in the chat in front of the person is read, whether or not they have other devices.
        let mut arrived: Vec<&String> =
            rows.iter().filter(|(_, item)| item.incoming && item.kind != 2).map(|(_, item)| &item.conversation).collect();
        arrived.sort();
        arrived.dedup();
        let read: Vec<String> = arrived.into_iter().filter(|c| self.notify_focused(c)).cloned().collect();
        for conversation in read {
            let sql = "UPDATE friends SET unread_count = 0 WHERE conversation_id = ?1 AND unread_count > 0";
            if self.store.connection().execute(sql, [&conversation]).is_ok_and(|n| n > 0) {
                self.shown_in_front(&conversation);
                self.changed();
            }
        }
        let marked = |item: &NewItem| item.body.as_deref().is_some_and(|body| body.contains("\nSZP2 {"));
        let linked = rows.iter().any(|(_, item)| marked(item))
            && super::plugins::sync(self.store.connection()).is_ok();
        let words = linked.then(|| self.notification_builder());
        for (seq, item) in rows {
            self.notify.last_seq = self.notify.last_seq.max(seq);
            use szfriends_core::presentation::facts::event;
            if item.kind == 2 && !item.by_sync {
                match item.event_kind.as_deref() {
                    Some(event::ADDED_THROUGH_OUR_LINK) => _ = links.insert(item.conversation.clone(), PeopleNotice::LinkUsed),
                    Some(event::ADDED_THROUGH_THEIR_LINK) => {
                        _ = links.insert(item.conversation.clone(), PeopleNotice::LinkAdded)
                    }
                    _ => {}
                }
            }
            if item.kind == 2 {
                if item.incoming && item.event_kind.as_deref() == Some(szfriends_core::store::calls::EVENT) {
                    let synced = item.by_sync.then_some((item.sent_at, item.received_at, item.item_id.as_str()));
                    let unheard = self.store.unheard_call(&item.conversation, &item.item_id);
                    let recent = now - item.sent_at < CALL_IS_NEWS;
                    if let Some(video) = unheard.filter(|_| recent && self.notify_admits(&item.conversation, now, synced)) {
                        let text = if video { "video" } else { "" }.to_owned();
                        let entry = Entry { id: item.item_id.clone(), text, sent_at: item.sent_at };
                        self.notify.missed.insert(item.conversation.clone(), (item.item_id.clone(), item.received_at));
                        self.notify_add(&item.conversation, BurstKind::Calls, entry, now);
                    }
                }
                continue;
            }
            if !item.incoming {
                continue; // the person's own, from here or another of their devices
            }
            if item.kind == 0 && item.body.as_deref().is_some_and(szfriends_core::store::linked::is_quiet) {
                if let Some((chat, gone)) = item.body.as_deref().and_then(|b| chats::taken_back(self, &item.conversation, b)) {
                    self.notify.bursts.iter_mut().for_each(|b| b.entries.retain(|e| e.id != gone));
                    self.notify.bursts.retain(|b| !b.entries.is_empty());
                    self.notify_gone(&chat, &gone);
                }
                continue;
            }
            let synced = item.by_sync.then_some((item.sent_at, item.received_at, item.item_id.as_str()));
            // A linked app's message is news of its own chat, never of the contact that carries it.
            if item.transfer.is_some() && !item.by_sync && chats::carries(self, &item.conversation) {
                continue;
            }
            if let Some(words) = words.as_ref().filter(|_| marked(&item)) {
                if let Some(note) = chats::note(self, words, seq) {
                    let old = item.by_sync && (now - item.sent_at > SYNC_FRESH_SECONDS || item.sent_at < self.joined_at());
                    if !note.quiet && !old && self.notify.may_post() && !self.notify_focused(&note.conversation) {
                        let entry = Entry { id: item.item_id.clone(), text: note.text, sent_at: item.sent_at };
                        self.notify_add(&note.conversation, BurstKind::Messages, entry, now);
                    }
                    continue;
                }
                if chats::carries(self, &item.conversation) {
                    continue;
                }
            }
            match (item.kind, &item.transfer) {
                (0, _) if self.notify_admits(&item.conversation, now, synced) => {
                    let text = item.body.clone().unwrap_or_default();
                    let entry = Entry { id: item.item_id.clone(), text, sent_at: item.sent_at };
                    self.notify_add(&item.conversation, BurstKind::Messages, entry, now);
                }
                (1, Some(transfer)) => {
                    if transfer.state == TransferState::WaitingForYou as i64 {
                        if self.notify_admits(&item.conversation, now, synced) {
                            let entry =
                                Entry { id: transfer.id.clone(), text: transfer.name.clone(), sent_at: item.sent_at };
                            self.notify_add(&item.conversation, BurstKind::Offers, entry, now);
                        }
                    } else if transfer.automatic && !item.by_sync {
                        // Accepted by itself: news once it is here, not before.
                        let awaited =
                            Awaited { conversation: item.conversation.clone(), sent_at: item.sent_at, synced: None };
                        self.notify.awaiting.insert(transfer.id.clone(), awaited);
                        self.notify_check_awaiting(now);
                    }
                }
                // Sent to another of the person's devices, which has the file; its record may come after this item.
                (1, None) if item.by_sync && self.notify_admits(&item.conversation, now, synced) => {
                    if let Some(transfer) = item.transfer_id {
                        let synced = Some((item.received_at, item.item_id));
                        let awaited = Awaited { conversation: item.conversation, sent_at: item.sent_at, synced };
                        self.notify.awaiting.insert(transfer, awaited);
                    }
                }
                _ => {}
            }
        }
        (any, links)
    }

    /// Files accepted automatically that finished arriving since the last pass, and files offered to or received by
    /// another of the person's devices.
    fn notify_check_awaiting(&mut self, now: f64) {
        for (transfer, awaited) in self.notify.awaiting.clone() {
            let conn = self.store.connection();
            let sql = "SELECT state, file_name FROM transfers WHERE transfer_id = ?1";
            let here: Option<(i64, String)> =
                conn.query_row(sql, [&transfer], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten();
            let elsewhere = here.is_none() && awaited.synced.is_some();
            let row = match here {
                None if elsewhere => {
                    let file = szfriends_core::store::sync_files::sync_file(conn, &transfer).ok().flatten();
                    file.map(|file| (file.state, file.file_name))
                }
                here => here,
            };
            let (waiting, receiving) = (TransferState::WaitingForYou as i64, TransferState::Receiving as i64);
            let (kind, name) = match row {
                Some((state, name)) if state == TransferState::Received as i64 => (BurstKind::Received, name),
                Some((state, name)) if state == waiting && elsewhere => (BurstKind::Offers, name),
                Some((state, _)) if state == receiving || state == waiting => continue,
                None if elsewhere && now - awaited.sent_at <= SYNC_FRESH_SECONDS => continue,
                _ => {
                    self.notify.awaiting.remove(&transfer);
                    continue;
                }
            };
            self.notify.awaiting.remove(&transfer);
            let synced = awaited.synced.as_ref().map(|(at, item)| (awaited.sent_at, *at, item.as_str()));
            if self.notify_admits(&awaited.conversation, now, synced) {
                let entry = Entry { id: transfer, text: name, sent_at: awaited.sent_at };
                self.notify_add(&awaited.conversation, kind, entry, now);
            }
        }
    }

    /// A friend changed a message: what still waits to be shown says it as it is now, and one shown goes if they took
    /// it back. Nothing new is posted.
    pub(crate) fn notify_revised(&mut self, conversation: &str, change: &Change) {
        let gone = change.what == What::Recall;
        if change.what == What::React {
            return;
        }
        for burst in self.notify.bursts.iter_mut().filter(|b| b.conversation == conversation) {
            if gone {
                burst.entries.retain(|e| e.id != change.item);
            }
            // A file's words are looked up when it is shown.
            let others = burst.kind != BurstKind::Messages;
            for entry in burst.entries.iter_mut().filter(|e| e.id == change.item && !others) {
                entry.text.clone_from(&change.text);
            }
        }
        self.notify.bursts.retain(|b| !b.entries.is_empty());
        if gone {
            self.notify_gone(conversation, &change.item);
        }
    }

    /// What was said of `item` goes, and nothing else that conversation's notifications say.
    pub(super) fn notify_gone(&mut self, conversation: &str, item: &str) {
        for burst in self.notify.bursts.iter_mut().filter(|b| b.conversation == conversation) {
            burst.entries.retain(|e| e.id != item);
        }
        self.notify.bursts.retain(|b| !b.entries.is_empty());
        let about = |p: &Posted| {
            // A group's messages are posted one by one, each named by its own key.
            let named = p.burst.as_ref().map_or(p.request.key == item, |b| b.entries.iter().any(|e| e.id == item));
            p.standing && p.request.thread == conversation && named
        };
        if !self.notify.posted.iter().any(about) {
            return;
        }
        let builder = self.notification_builder();
        let facts = self.notify_named(conversation);
        let mut posted = std::mem::take(&mut self.notify.posted);
        let mut keys = Vec::new();
        for shown in posted.iter_mut().filter(|p| about(p)) {
            let Some(burst) = shown.burst.as_mut() else {
                keys.push(shown.request.key.clone());
                shown.standing = false;
                continue;
            };
            burst.entries.retain(|e| e.id != item);
            // One notification for several: it says the others from now on.
            let rest = facts.as_ref().and_then(|facts| self.burst_request(&builder, facts, burst));
            keys.push(shown.request.key.clone());
            shown.standing = rest.is_some();
            shown.request = rest.unwrap_or_else(|| shown.request.clone());
        }
        self.notify.posted = posted;
        let left: Vec<Request> = {
            let standing = self.notify.posted.iter().filter(|p| p.standing && p.request.thread == conversation);
            standing.map(|p| p.request.clone()).collect()
        };
        if left.is_empty() {
            self.notify.withdraw(conversation);
        } else if let Some(notifier) = &self.notify.notifier {
            notifier.withdraw_some(conversation, &keys, &left);
        }
    }

    /// Whose notifications these are, or `None` when there is nothing to say of them any more.
    fn notify_named(&self, conversation: &str) -> Option<PersonFacts> {
        #[cfg(feature = "feedback")]
        if let Some(named) = self.channel_named(conversation) {
            return named;
        }
        if chats::is_linked(conversation) {
            // Read on another device meanwhile, or no longer linked.
            return chats::named(self, conversation).filter(|_| chats::waits(self, conversation)).map(|(facts, _)| facts);
        }
        self.store.person_with_conversation(conversation).ok().flatten().map(|person| self.person_facts(&person))
    }

    /// Whether something in a linked app's chat or a channel still waits to be read.
    fn chat_waits(&self, conversation: &str) -> bool {
        #[cfg(feature = "feedback")]
        if let Some(named) = self.channel_named(conversation) {
            return named.is_some();
        }
        chats::waits(self, conversation)
    }

    /// What is new in a channel: ID, words and time of each.
    #[cfg(feature = "feedback")]
    pub(super) fn notify_channel(&mut self, conversation: &str, news: Vec<(String, String, f64)>, counted: bool) {
        for (id, text, sent_at) in news {
            self.notify_add(conversation, BurstKind::Messages, Entry { id, text, sent_at }, unix_now());
        }
        for burst in self.notify.bursts.iter_mut().filter(|b| b.conversation == conversation) {
            burst.counted |= counted;
        }
    }

    /// The items of `conversation` that a notification says, or is about to.
    #[cfg(feature = "feedback")]
    pub(super) fn notify_told(&self, conversation: &str) -> std::collections::BTreeSet<String> {
        let posted = self.notify.posted.iter().filter(|p| p.standing).filter_map(|p| p.burst.as_ref());
        let of = posted.chain(&self.notify.bursts).filter(|b| b.conversation == conversation);
        of.flat_map(|b| b.entries.iter().map(|e| e.id.clone())).collect()
    }

    /// Whether anything may be posted on this device now.
    #[cfg(feature = "feedback")]
    pub(super) fn notify_may_post(&self) -> bool {
        self.notify.may_post()
    }

    fn notify_add(&mut self, conversation: &str, kind: BurstKind, entry: Entry, now: f64) {
        let bursts = &mut self.notify.bursts;
        match bursts.iter_mut().find(|b| b.conversation == conversation && b.kind == kind) {
            Some(burst) => burst.entries.push(entry),
            None => {
                bursts.push(Burst { conversation: conversation.to_owned(), kind, first_at: now, entries: vec![entry], counted: false })
            }
        }
    }

    /// Posts the bursts whose second is up (all of them with `all`).
    pub(crate) fn notify_flush(&mut self, now: f64, all: bool) {
        let due = |b: &Burst| all || now - b.first_at >= BURST_SECONDS && !self.notify_waits(b, now);
        if !self.notify.bursts.iter().any(due) {
            return;
        }
        let (due, kept): (Vec<Burst>, Vec<Burst>) =
            self.notify.bursts.iter().cloned().partition(due);
        self.notify.bursts = kept;
        let builder = self.notification_builder();
        #[cfg_attr(not(feature = "translate"), allow(unused_mut))]
        for mut burst in due {
            #[cfg(feature = "translate")]
            self.notify_in_yours(&builder, &mut burst);
            // Read meanwhile, or opened in a window: nothing to say any more.
            if self.notify_focused(&burst.conversation) || !self.notify.may_post() {
                continue;
            }
            let Some(facts) = self.notify_named(&burst.conversation) else { continue };
            if burst.kind == BurstKind::Messages && self.notify.prefs.preview && burst.entries.len() > 1 && !burst.counted
                && self.clients.values().any(|c| c.audience.has("szchat.notifications"))
            {
                // Supply the conversation history for MessagingStyle. The UI
                // groups these entries into one alert per conversation.
                for entry in burst.entries.into_iter().rev().take(10).rev() {
                    let one = Burst { conversation: burst.conversation.clone(), kind: burst.kind,
                                      first_at: burst.first_at, entries: vec![entry], counted: false };
                    if let Some(request) = self.burst_request(&builder, &facts, &one) {
                        self.notify.post_about(request, Some(one));
                    }
                }
            } else if let Some(request) = self.burst_request(&builder, &facts, &burst) {
                self.notify.post_about(request, Some(burst));
            }
        }
    }

    /// Says at once what waits for something, as it is: the app may stop after this.
    pub(in crate::service) fn notify_now(&mut self) {
        self.notify_pass(true);
        #[cfg(feature = "translate")]
        self.translate_holds_nothing();
        for post in std::mem::take(&mut self.notify.posts) {
            self.notify_group_post(post);
        }
        self.notify_flush(unix_now(), true);
    }

    /// In a phone app that the system may stop at any moment, the person is told of what came before its sender hears that
    /// it arrived: once it is confirmed nobody sends a push for it, and an app that was stopped within the second a
    /// notification waits for more said nothing at all (28 December 2026). Android keeps the app running.
    pub(in crate::service) fn tell_first(&mut self) {
        // What an open batch holds is not kept yet: whoever ends it comes here.
        if cfg!(target_os = "android") || !self.phone_in_background() || self.store.in_batch() {
            return;
        }
        if self.notify.scanned == Some(self.store.version()) && !self.notify_holds() {
            return;
        }
        self.notify_pass(false);
        if self.notify_holds() {
            #[cfg(feature = "translate")]
            self.translate_holds_nothing();
            for post in std::mem::take(&mut self.notify.posts) {
                self.notify_group_post(post);
            }
            self.notify_flush(unix_now(), true);
        }
    }

    /// Whether the system took what `tell_first` told: else nothing it is about is confirmed, and its sender's push says
    /// it. A call keeps the app running, and nothing waits then.
    pub(in crate::service) fn told(&self) -> bool {
        const ANSWERS: std::time::Duration = std::time::Duration::from_secs(2);
        let Some(notifier) = &self.notify.notifier else { return true };
        !self.phone_in_background() || self.calls.using_media() || notifier.taken(ANSWERS)
    }

    /// Something is about to be said, and only this app running can still say it.
    pub(in crate::service) fn notify_holds(&self) -> bool {
        !self.notify.bursts.is_empty() || !self.notify.posts.is_empty()
    }

    /// Whether something in it is about to be there in the reader's language. Never for longer than a few seconds.
    #[cfg(feature = "translate")]
    fn notify_waits(&self, burst: &Burst, now: f64) -> bool {
        now - burst.first_at < super::translate::HOLD.as_secs_f64()
            && burst.kind == BurstKind::Messages
            && burst.entries.iter().any(|e| self.translate_holds(&burst.conversation, &e.id))
    }
    #[cfg(not(feature = "translate"))]
    fn notify_waits(&self, _: &Burst, _: f64) -> bool {
        false
    }

    /// Messages say what they say in the reader's language, where their chat is translated.
    #[cfg(feature = "translate")]
    fn notify_in_yours(&self, builder: &SnapshotBuilder, burst: &mut Burst) {
        let chat = &burst.conversation;
        for entry in burst.entries.iter_mut().filter(|_| burst.kind == BurstKind::Messages) {
            let Some(text) = self.translate_ready(chat, &entry.id) else { continue };
            entry.text = if chats::is_linked(chat) {
                let sql = "SELECT seq FROM messages WHERE item_id=?1";
                let seq = self.store.connection().query_row(sql, [&entry.id], |r| r.get(0)).ok();
                seq.and_then(|seq| chats::note(self, builder, seq)).map_or(text, |note| note.text)
            } else if is_channel(chat) {
                // Who wrote it stands before the words.
                entry.text.split_once(": ").map_or(text.clone(), |(who, _)| format!("{who}: {text}"))
            } else {
                text
            };
        }
    }

    fn burst_request(&self, builder: &SnapshotBuilder, person: &PersonFacts, burst: &Burst) -> Option<Request> {
        let newest = burst.entries.last()?;
        let preview = self.notify.prefs.preview && !(burst.counted && burst.entries.len() > 1);
        let conversation = burst.conversation.clone();
        let (key, kind, channel, words, reply) = match burst.kind {
            BurstKind::Messages => {
                let texts: Vec<&str> = burst.entries.iter().map(|e| super::plugins::display_text(&e.text)).collect();
                let direct = match chats::is_linked(&conversation) || is_channel(&conversation) {
                    true => person.relation == Relation::Friend,
                    false => burst.entries.iter().zip(&texts).all(|(e, text)| e.text.len() == text.len()),
                };
                let reply = builder.notify_reply(person);
                (
                    format!("message:{}", newest.id),
                    "message",
                    "messages",
                    builder.notify_messages(person, &texts, preview),
                    direct.then_some(Reply { label: reply.label, placeholder: reply.placeholder, send: reply.send }),
                )
            }
            BurstKind::Calls => {
                // The kind every app knows, with `event` beside it. Nothing to answer: they are called back from the chat.
                let video: Vec<bool> = burst.entries.iter().map(|e| !e.text.is_empty()).collect();
                let words = builder.notify_missed_calls(person, &video);
                (format!("missed_call:{}", newest.id), "message", "messages", words, None)
            }
            BurstKind::Offers | BurstKind::Received => {
                let names: Vec<&str> = burst.entries.iter().map(|e| e.text.as_str()).collect();
                let received = burst.kind == BurstKind::Received;
                let conn = self.store.connection();
                let words = burst.entries.iter().find_map(|e| captions::of(conn, &e.id).caption);
                let words = words.filter(|words| words_with_file(words).is_some());
                (
                    format!("file:{}", burst.entries[0].id),
                    "file",
                    "files",
                    match words.filter(|_| preview) {
                        Some(words) => builder.notify_captioned(person, &words),
                        None => {
                            let media = self.auto_files_known() && preview;
                            let media = media.then(|| builder.notify_media(person, &names)).flatten();
                            media.unwrap_or_else(|| builder.notify_files(person, &names, received, preview))
                        }
                    },
                    None,
                )
            }
        };
        let named = burst.kind == BurstKind::Messages && preview && chats::is_linked(&conversation);
        let sender_id = named.then(|| chats::writer(self, &newest.id)).flatten();
        Some(Request {
            key,
            kind,
            channel,
            conversation_id: Some(conversation.clone()),
            thread: conversation.clone(),
            title: words.title,
            body: words.body,
            time: szfriends_core::presentation::time::rfc3339(newest.sent_at),
            reply,
            open: self.notify_open(Some(&conversation)),
            needs_you: None, import: None,
            sender_id,
        })
    }

    fn notify_open(&self, conversation: Option<&str>) -> Open {
        let target = &self.notify.target;
        Open { url: target.url(conversation), app_id: target.app_id.clone(), app_path: target.app_path.clone() }
    }

    /// The words notifications are built from: this helper's catalog, mentions shown as the list shows them.
    pub(super) fn notification_builder(&mut self) -> SnapshotBuilder {
        let audience = Audience {
            app_name: self.notify.target.app_name.clone(),
            one_app: super::mesh::chat_app(&self.notify.target.app_id),
            capabilities: ["mentions".to_owned()].into_iter().collect(),
            helper_capabilities: self.capabilities.iter().cloned().collect(),
            time_zone: super::local_time_zone(),
            ..Audience::default()
        };
        let mut builder = SnapshotBuilder::new(audience, szfriends_core::presentation::AnimalSet::bundled().cloned());
        let (people, profile) = (self.people_facts(), self.profile_facts());
        builder.mention_directory = Some(MentionDirectory::new(&people, &profile));
        builder
    }

    /// Requests and acceptances: people whose relation changed since the last pass.
    fn notify_scan_people(&mut self, now: f64, links: &HashMap<String, PeopleNotice>) {
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        let before = std::mem::take(&mut self.notify.relations);
        self.notify.relations = people.iter().map(|p| (p.conversation_id.clone(), p.relation)).collect();
        // Answered here or on another of the person's devices, or gone: its notification says something old. Also one
        // from before a restart, which nothing here remembers.
        for (conversation, _) in before.iter().filter(|(_, was)| **was == Relation::IncomingRequest) {
            if self.notify.relations.get(conversation) != Some(&Relation::IncomingRequest) {
                self.notify.delivered.insert(conversation.clone(), false);
                self.notify.withdraw(conversation);
            }
        }
        let mut notices = Vec::new();
        for person in &people {
            let was = before.get(&person.conversation_id).copied();
            if was == Some(person.relation) {
                continue;
            }
            let notice = match (was, person.relation) {
                (_, Relation::Friend) if links.contains_key(&person.conversation_id) => links[&person.conversation_id],
                (Some(Relation::OutgoingRequest), Relation::Friend) if self.connects.carries(&person.conversation_id) => {
                    continue
                }
                (Some(Relation::OutgoingRequest), Relation::Friend) => PeopleNotice::Accepted,
                (_, Relation::IncomingRequest) => {
                    // A request this device heard of late (from another of the person's devices) is old news.
                    let since = person.request_since.or(person.request_at).unwrap_or(now);
                    if now - since > SYNC_FRESH_SECONDS {
                        continue;
                    }
                    PeopleNotice::Request
                }
                _ => continue,
            };
            notices.push((person.clone(), notice));
        }
        if notices.is_empty() {
            return;
        }
        let builder = self.notification_builder();
        for (person, notice) in notices {
            let conversation = person.conversation_id.clone();
            if conversation == YOU || !self.notify.may_post() || self.notify_focused(&conversation) {
                continue;
            }
            let facts = self.person_facts(&person);
            let words = builder.notify_people(&facts, notice);
            let (key, kind) = match notice {
                PeopleNotice::LinkUsed | PeopleNotice::LinkAdded => (format!("link:{conversation}"), "link"),
                PeopleNotice::Request | PeopleNotice::Accepted => {
                    self.notify.requests += 1;
                    (format!("request:{conversation}:{}", self.notify.requests), "request")
                }
            };
            let request = Request {
                key,
                kind,
                channel: "requests",
                conversation_id: Some(conversation.clone()),
                thread: conversation.clone(),
                title: words.title,
                body: words.body,
                time: szfriends_core::presentation::time::rfc3339(now),
                reply: None,
                open: self.notify_open(Some(&conversation)),
                needs_you: None, import: None,
                sender_id: None,
            };
            self.notify.post(request);
        }
    }

    /// People who ask to become a contact in a linked app.
    fn notify_linked_requests(&mut self) {
        let requests = chats::new_requests(self);
        if requests.is_empty() || !self.notify.may_post() {
            return;
        }
        let builder = self.notification_builder();
        for request in requests {
            if self.notify_focused(&request.id) {
                continue;
            }
            self.notify.requests += 1;
            let post = Request {
                key: format!("{}:{}", request.id, self.notify.requests),
                kind: "request",
                channel: "requests",
                conversation_id: Some(request.id.clone()),
                thread: request.id.clone(),
                title: request.name.clone(),
                body: builder.linked_request_subtitle(&request),
                time: szfriends_core::presentation::time::rfc3339(request.at as f64 / 1000.0),
                reply: None,
                open: self.notify_open(Some(&request.id)),
                needs_you: None, import: None,
                sender_id: None,
            };
            self.notify.post(post);
        }
    }

    /// People in a linked app who accepted the person's request.
    fn notify_accepted(&mut self) {
        let accepted = adding::accepted(self);
        if accepted.is_empty() || !self.notify.may_post() {
            return;
        }
        let builder = self.notification_builder();
        for request in accepted {
            let thread = request.opened.clone().unwrap_or_else(|| request.id.clone());
            self.notify.post(Request {
                key: format!("{}{}", adding::ACCEPTED, request.id),
                kind: "request",
                channel: "requests",
                conversation_id: request.opened.clone(),
                thread,
                title: request.name.clone(),
                body: builder.accepted_line(&request.app.name),
                time: szfriends_core::presentation::time::rfc3339(request.at as f64 / 1000.0),
                reply: None,
                open: self.notify_open(request.opened.as_deref()),
                needs_you: None, import: None,
                sender_id: None,
            });
        }
    }

    /// Linked apps that can't go on without the person: each request once, and once more for each reminder. Muted or not.
    fn notify_needs_you(&mut self, now: f64) {
        let (new, old) = needs::news(self, self.notify.may_post());
        for thread in old {
            // Also one from before a restart, which nothing here remembers.
            self.notify.delivered.insert(thread.clone(), false);
            self.notify.withdraw(&thread);
        }
        for row in new {
            let text = |key: &str| row[key].as_str().unwrap_or("").to_owned();
            let thread = format!("{}{}", needs::THREAD, text("app_id"));
            if let Some(chat) = row["chat"].as_str() {
                self.notify.withdraw(chat);
            }
            self.notify.post(Request {
                key: format!("{thread}:{}:{}", text("id"), row["reminder"]),
                kind: "needs_you",
                channel: "messages",
                conversation_id: row["chat"].as_str().map(str::to_owned),
                thread,
                title: text("title"),
                body: text("text"),
                time: szfriends_core::presentation::time::rfc3339(now),
                reply: None,
                open: self.notify_open(row["chat"].as_str()),
                needs_you: Some(row), import: None,
                sender_id: None,
            });
        }
    }

    /// Older messages that a linked app takes from the person's phone: where somebody has to do something, and the end.
    fn notify_import(&mut self, now: f64) {
        importing::settle(self);
        let (new, old) = importing::news(self, self.notify.may_post(), "en");
        for thread in old {
            self.notify.delivered.insert(thread.clone(), false);
            self.notify.withdraw(&thread);
        }
        if new.is_empty() {
            return;
        }
        let builder = self.notification_builder();
        for (news, row) in new {
            let words = builder.notify_import(&news);
            let thread = format!("{}{}", importing::THREAD, row["app_id"].as_str().unwrap_or(""));
            self.notify.post(Request {
                key: format!("{thread}:{}", news.key),
                kind: "history_import",
                channel: "messages",
                conversation_id: None,
                thread,
                title: words.title,
                body: words.body,
                time: szfriends_core::presentation::time::rfc3339(now),
                reply: None,
                open: self.notify_open(None),
                needs_you: None, import: Some(row),
                sender_id: None,
            });
        }
    }

    /// Computers and phones that asked to join since the last pass.
    fn notify_scan_joins(&mut self, now: f64) {
        let requests = self.join_request_facts(now);
        let ids: HashSet<String> = requests.iter().map(|r| r.join_id.clone()).collect();
        let new: Vec<_> = requests.into_iter().filter(|r| !self.notify.join_ids.contains(&r.join_id)).collect();
        self.notify.join_ids = ids;
        if self.notify.join_ids.is_empty() {
            self.notify.withdraw(JOIN_THREAD);
        }
        if new.is_empty() || !self.notify.may_post() {
            return;
        }
        let builder = self.notification_builder();
        for join in new {
            let words = builder.notify_join(&join.device_name);
            let request = Request {
                key: format!("join:{}", join.join_id),
                kind: "join",
                channel: "requests",
                conversation_id: None,
                thread: JOIN_THREAD.to_owned(),
                title: words.title,
                body: words.body,
                time: szfriends_core::presentation::time::rfc3339(join.received_at),
                reply: None,
                open: self.notify_open(None),
                needs_you: None, import: None,
                sender_id: None,
            };
            self.notify.post(request);
        }
    }

    /// A conversation read here or on another device: its notifications are withdrawn.
    fn notify_withdraw_read(&mut self) {
        let threads: Vec<(String, bool)> = self
            .notify
            .delivered
            .iter()
            .filter(|(t, _)| t.as_str() != JOIN_THREAD && !t.starts_with(needs::THREAD) && !t.starts_with(importing::THREAD))
            .map(|(t, s)| (t.clone(), *s))
            .collect();
        for (thread, seen_unread) in threads {
            if chats::is_linked(&thread) || is_channel(&thread) {
                if !self.chat_waits(&thread) {
                    self.notify.withdraw(&thread);
                }
                continue;
            }
            let unread: i64 = match thread.strip_prefix("group:") {
                Some(gid) => self.store.group_unread(gid),
                None => self
                    .store
                    .connection()
                    .query_row("SELECT unread_count FROM friends WHERE conversation_id = ?1", [&thread], |r| r.get(0))
                    .unwrap_or(0),
            };
            if unread > 0 {
                self.notify.delivered.insert(thread, true);
            } else if seen_unread || self.missed_call_is_old(&thread) {
                self.notify.withdraw(&thread);
            }
        }
    }

    /// The notification of a missed call: whether another of the person's devices answered or declined it after all, or
    /// they read something later there. A call counts as nothing unread, which would say so.
    fn missed_call_is_old(&self, conversation: &str) -> bool {
        self.notify.missed.get(conversation).is_some_and(|(item, received_at)| {
            let conn = self.store.connection();
            self.store.unheard_call(conversation, item).is_none()
                || szfriends_core::sync::read_marker_covers(conn, conversation, *received_at, item)
        })
    }

    /// The person opened a conversation: its notifications go.
    pub(crate) fn notify_read(&mut self, conversation: &str) {
        self.notify.bursts.retain(|b| b.conversation != conversation);
        self.notify.withdraw(conversation);
    }

    /// The app a click opens: the last client that used Friends, when it says its URL scheme.
    pub(crate) fn notify_remember(&mut self, client: u64) {
        let Some(connection) = self.clients.get(&client).map(|c| c.connection.clone()) else { return };
        let Some(info) = connection.client() else { return };
        let Some(scheme) = info.url_scheme else { return };
        let target = Target {
            url_scheme: scheme,
            app_id: info.app_id,
            app_name: info.app_name,
            app_path: connection.peer().executable.as_ref().map(|p| p.to_string_lossy().into_owned()),
        };
        if target != self.notify.target {
            target.save(self.store.state_dir());
            self.notify.target = target;
        }
    }

    pub(crate) fn notify_set_focus(&mut self, client: u64, conversation: Option<String>) {
        match conversation {
            Some(conversation) => {
                self.notify.focus.insert(client, conversation.clone());
                self.notify_remember(client);
                // Looking at it now: what is on screen needs no banner.
                self.notify_read(&conversation);
            }
            None => _ = self.notify.focus.remove(&client),
        }
    }

    pub(crate) fn notify_set_prefs(
        &mut self,
        enabled: Option<bool>,
        preview: Option<bool>,
        background: Option<bool>,
        mobile_data: Option<bool>,
    ) {
        let redact = preview == Some(false) && self.notify.prefs.preview;
        let prefs = &mut self.notify.prefs;
        let mobile_data_before = prefs.mobile_data;
        prefs.enabled = enabled.unwrap_or(prefs.enabled);
        prefs.preview = preview.unwrap_or(prefs.preview);
        prefs.background = background.unwrap_or(prefs.background);
        prefs.mobile_data = mobile_data.unwrap_or(prefs.mobile_data);
        prefs.save(self.store.state_dir());
        if !self.notify.prefs.enabled || redact {
            for thread in self.notify.delivered.keys().cloned().collect::<Vec<_>>() {
                self.notify.withdraw(&thread);
            }
            self.notify.bursts.clear();
        }
        if self.notify.prefs.mobile_data != mobile_data_before {
            self.mobile_data_switched();
        }
        self.changed();
    }

    pub(crate) fn notify_dismiss_ask(&mut self) {
        self.notify.prefs.ask_dismissed = true;
        self.notify.prefs.save(self.store.state_dir());
        self.changed();
    }

    pub(crate) fn notify_ask(&mut self) {
        if let Some(notifier) = &self.notify.notifier {
            notifier.ask();
        }
        self.changed();
    }

    /// This device's notifications for Settings and the ask card.
    pub(crate) fn notification_facts(&self) -> NotificationFacts {
        let prefs = self.notify.prefs;
        NotificationFacts {
            enabled: prefs.enabled,
            preview: prefs.preview,
            background: prefs.background,
            mobile_data: crate::nearby::cellular::switch_shown().then_some(prefs.mobile_data),
            permission: self.notify.permission().into(),
            ios: cfg!(target_os = "ios"),
            windows: cfg!(windows),
            ask_dismissed: prefs.ask_dismissed,
            activated: self.store.nearby_permissions_requested(),
        }
    }

    /// A phone's host (or a test) puts its own notifier in place.
    pub(crate) fn install_notifier(&mut self, notifier: Arc<dyn Notifier>) {
        let apart = cfg!(target_os = "ios");
        self.notify.notifier = Some(if apart { crate::notify::Apart::new(notifier) } else { notifier });
        self.changed();
    }

    /// A click or a reply on a notification posted here. Open: the platform's own routing does the rest (Linux and
    /// the sink open the URL through the notifier). Reply: sent in that conversation as `send_message` would, and the
    /// conversation is read.
    pub(crate) fn notification_response(&mut self, response: Response) -> Result<Value, &'static str> {
        let request = self.notify.find(response.key()).ok_or("not_found")?;
        match response {
            Response::Open { .. } => {
                if let Some(notifier) = &self.notify.notifier {
                    notifier.open(&request.open);
                }
                Ok(json!({}))
            }
            Response::Reply { text, .. } => {
                let conversation = request.conversation_id.filter(|_| request.reply.is_some()).ok_or("not_allowed")?;
                #[cfg(feature = "feedback")]
                if is_channel(&conversation) {
                    return self.channel_answer(&conversation, &text).map_err(|e| e.code);
                }
                if chats::is_linked(&conversation) {
                    return chats::answer(self, &conversation, &text).map_err(|e| e.code);
                }
                let mut token = [0u8; 16];
                szfriends_crypto::random_bytes(&mut token);
                let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
                let sent = self.send_text(&conversation, text, token).map_err(|e| e.code)?;
                let _ = self
                    .store
                    .connection()
                    .execute("UPDATE friends SET unread_count = 0 WHERE conversation_id = ?1", [&conversation]);
                self.read_all(&conversation);
                self.notify_read(&conversation);
                self.changed();
                Ok(sent)
            }
        }
    }
}
