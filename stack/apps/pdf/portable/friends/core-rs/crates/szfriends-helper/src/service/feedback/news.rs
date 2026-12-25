//! What is new in a channel, told like any chat's news (`notifications.rs`): decided once all that a list named is read,
//! so that an edit, a mark or something already taken back is known for what it is. A channel is listened to while the
//! app runs, in front or not; a phone at rest looks now and then.
use super::chat::{chat_id, time_of};
use super::*;
use szfriends_contract::handshake::ClientInfo;
use std::collections::BTreeSet;
use szfriends_core::presentation::PersonFacts;
use szfriends_core::store::devices;

/// More than this at once, or several of which some are old, is one line that counts them.
const ONE_BY_ONE: usize = 5;
const OLD_MS: i64 = 600_000;
/// How long another device's word that the person wrote it may take.
const OWN_WORD: Duration = Duration::from_secs(4);
/// A phone that was woken sleeps again after this, whether the relay answered or not.
const AWAKE: Duration = Duration::from_secs(8);
/// What is told is posted within this.
const SAID: Duration = Duration::from_millis(1500);
/// How often a phone at rest looks by itself.
const LOOK_MS: i64 = 15 * 60_000;

impl State {
    /// An app connected. One that shows channels as chats can open what a notification is about; it need not be there
    /// when the next one comes.
    pub(in crate::service) fn channels_known(&mut self, client: &ClientInfo) {
        if self.feedback.is_on() && !self.feedback.opens && client.capabilities.contains(chat::CHATS) {
            self.feedback.opens = set_meta(&self.store, "opens", 1).is_ok();
        }
    }

    /// Whether this app may tell of channels at all.
    pub(super) fn channels_tell(&self) -> bool {
        self.feedback.opens && self.notify_may_post()
    }

    /// Whether anybody would be told of what is new in it.
    pub(super) fn channel_tells(&self, channel: &str) -> bool {
        self.channels_tell() && !self.channel_muted(channel)
    }

    /// For the host, which wakes this phone for what is new in them.
    pub(in crate::service) fn channel_proofs(&self) -> Vec<String> {
        let device = self.devices.engine.device_key();
        let channels = self.feedback.channels.iter().filter(|c| self.channel_tells(&c.id));
        channels.take(16).map(|c| c.reader.wake_proof(&device)).collect()
    }

    /// A push woke this phone, and does not say what for.
    pub(in crate::service) fn channels_woken(&mut self) {
        self.feedback.woken = Some(Instant::now());
        self.channels_woke();
        self.channels_pump();
    }

    /// Whether the phone it woke still looks into the channels, or is about to tell what it found.
    pub(in crate::service) fn channels_fetching(&self) -> bool {
        self.feedback.told.1.is_some_and(|at| at.elapsed() < SAID)
            || self.feedback.woken.is_some_and(|at| at.elapsed() < AWAKE)
                && !self.mobile_data_off()
                && self.feedback.channels.iter().any(|c| c.looks() && self.channel_tells(&c.id))
    }

    pub(in crate::service) fn channels_told(&self) -> i64 {
        self.feedback.told.0
    }

    /// How long a phone at rest waits before it looks again. A build for a test channel may say, in seconds.
    pub(super) fn channel_look_ms(&self) -> i64 {
        let told = option_env!("SZCHAT_FEEDBACK_LOOK").and_then(|s| s.parse::<i64>().ok()).map(|s| s * 1000);
        told.filter(|_| self.feedback.config.as_ref().is_some_and(|c| c.loopback)).unwrap_or(LOOK_MS)
    }

    pub(super) fn channels_news(&mut self) {
        for at in 0..self.feedback.channels.len() {
            let channel = &self.feedback.channels[at];
            if channel.list.is_some() || !channel.recheck && channel.fresh_at.is_none() || self.channel_wanted(channel).is_some() {
                continue;
            }
            if channel.recheck {
                let id = channel.id.clone();
                self.feedback.channels[at].recheck = false;
                self.channel_news_checked(&id);
            }
            let channel = &self.feedback.channels[at];
            let Some(since) = channel.fresh_at else { continue };
            if since.elapsed() < OWN_WORD && self.channel_unsure(channel) {
                continue;
            }
            self.channel_news(at);
        }
    }

    /// Whether some of it may be the person's own: feedback says nobody's name, and their other device's word that they
    /// wrote it may still be on its way.
    fn channel_unsure(&self, channel: &reader::Channel) -> bool {
        let db = self.store.connection();
        let sql = "SELECT 1 FROM feedback_items WHERE channel=?1 AND id=?2 AND state=1 AND writer IS NULL";
        let unsigned = |id: &String| db.prepare(sql).and_then(|mut q| q.exists([&channel.id, id])).unwrap_or(false);
        let chain = devices::own_chain(db).ok().flatten();
        let several = chain.is_some_and(|c| c.authorized_devices().count() > 1);
        several && channel.fresh.iter().any(unsigned)
    }

    /// All that came to channel `at` is read: tells what of it is news.
    fn channel_news(&mut self, at: usize) {
        self.feedback.channels[at].fresh_at = None;
        let fresh = std::mem::take(&mut self.feedback.channels[at].fresh);
        let channel = self.feedback.channels[at].id.clone();
        let conversation = chat_id(&channel);
        #[cfg(feature = "translate")]
        self.translate_came(fresh.iter().map(|id| (conversation.clone(), id.clone())).collect());
        if fresh.is_empty() || !self.channel_tells(&channel) || self.notify_focused(&conversation) {
            return;
        }
        let builder = self.notification_builder();
        let Ok(news) = self.channel_news_of(&builder, &channel, &fresh) else { return };
        let old = |(_, _, at): &(String, String, i64)| now_ms() - at > OLD_MS;
        let counted = news.len() > ONE_BY_ONE || news.len() > 1 && news.iter().any(old);
        let news: Vec<_> = news.into_iter().map(|(id, text, at)| (id, text, at as f64 / 1000.)).collect();
        if !news.is_empty() {
            self.feedback.told = (self.feedback.told.0 + 1, Some(Instant::now()));
        }
        self.notify_channel(&conversation, news, counted);
    }

    /// The ID, words and time of each that nobody was told of: written by others, unread, and no new version of one that
    /// was here.
    fn channel_news_of(
        &self,
        builder: &szfriends_core::presentation::SnapshotBuilder,
        channel: &str,
        fresh: &HashSet<String>,
    ) -> Result<Vec<(String, String, i64)>> {
        let (_, seen) = self.channel_name(channel)?;
        let marks = self.channel_marks(channel)?;
        let sql = "SELECT i.id FROM feedback_was w JOIN feedback_items i ON i.channel=w.channel AND i.id=w.old
            WHERE w.channel=?1 AND w.now=?2";
        let mut earlier = self.store.connection().prepare(sql).map_err(internal)?;
        let mut news = vec![];
        for (id, item) in self.channel_page(channel, &marks, i64::MAX, fresh.len() + 200, reader::Show::Items)? {
            let shown = item["id"].as_str().unwrap_or_default();
            if !fresh.contains(&id) || item["n"].as_i64().is_none_or(|n| n <= seen) || item["mark"] == true {
                continue;
            }
            let known = |old: &str| old != id && !fresh.contains(old);
            let before = earlier.query_map([channel, &id], |r| r.get::<_, String>(0)).map_err(internal)?;
            if known(shown) || before.flatten().any(|old| known(&old)) {
                continue;
            }
            let line = self.channel_line(builder, channel, &marks, &id, &item);
            if line.facts.outgoing {
                continue;
            }
            let who = if line.sender.is_empty() { builder.linked_feedback() } else { line.sender.clone() };
            news.push((shown.to_owned(), format!("{who}: {}", builder.linked_said(&line)), time_of(&item)));
        }
        Ok(news)
    }

    /// Something in it was read or removed: what was told of an item that is gone goes too. Only once all that a list
    /// named is read: the old version of an edited message can be gone before the new one is here.
    fn channel_news_checked(&mut self, channel: &str) {
        let conversation = chat_id(channel);
        let told: BTreeSet<String> = self.notify_told(&conversation);
        let sql = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state=1 AND (id=?2 OR root=?2)";
        for item in told {
            if reader::count(self.store.connection(), sql, [channel, &item]).is_ok_and(|n| n == 0) {
                self.notify_gone(&conversation, &item);
            }
        }
    }

    /// Whose name a notification of `conversation` has. `None` outside for one that is no channel; inside when nothing
    /// in it waits to be read any more.
    pub(in crate::service) fn channel_named(&self, conversation: &str) -> Option<Option<PersonFacts>> {
        let chat = self.channel_chat(channel_of(conversation)?).ok().filter(|chat| chat.unread > 0);
        Some(chat.map(|chat| szfriends_core::presentation::SnapshotBuilder::linked_person(&chat)))
    }

    /// The answer typed in a notification.
    pub(in crate::service) fn channel_answer(&mut self, conversation: &str, text: &str) -> Answer {
        let channel = channel_of(conversation).ok_or_else(|| error("not_found"))?.to_owned();
        let at = self.channel_at(&json!({"channel_id":channel}))?;
        let content = self.channel_content(&channel, &json!({"text":text.trim()}), "")?;
        let draft = post::Draft { content, picture: None, ours: true, signed: true, edit: None };
        self.channel_write(at, draft, Box::new(|_, kept| {
            if kept.is_err() {
                crate::log!("feedback: an answer from a notification could not be kept");
            }
        }));
        self.channel_read(&json!({"channel_id":channel,"n":i64::MAX}))
    }
}
