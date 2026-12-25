//! Which items make a closed phone say "New message". The sender marks a new message, file, group message or somebody
//! asking to write; receipts, changes, imports and records stay unmarked and wake silently.
//!
//! The mark is also how a muted chat stays silent without the host learning which it is. Both sides can make a chat's key
//! from the sender's presence secret, which its friends have and the host does not. A mark is the item's random ID under
//! that key, so it looks random and differs for every item. The person's devices give the host the keys of their
//! muted chats only: it recognizes those chats' items and nothing else.
use super::*;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use szfriends_core::store::{calls, linked, sync_log};

const MAX: usize = 512;

fn code(key: &[u8], parts: &[&[u8]]) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any length");
    parts.iter().for_each(|part| mac.update(part));
    hex::encode(&mac.finalize().into_bytes()[..16])
}

/// The key of `chat` between who holds `secret` and `reader`. `chat` is empty for the two people's own.
fn chat_key(secret: &Key, reader: &Key, chat: &str) -> String {
    code(secret, &[b"SZFriends quiet v1\n", reader, chat.as_bytes()])
}

/// The chat a linked app's message is in, as [`State::quiet_keys`] names it too.
fn linked_chat(body: &str) -> Option<String> {
    let raw: Value = serde_json::from_str(body.rsplit_once("\nSZP2 ")?.1).ok()?;
    Some(format!("{}\0{}", raw["source"].as_str()?, raw["thread_id"].as_str().unwrap_or("")))
}

impl State {
    /// The person muted or unmuted a chat, and may close the app right after: the host hears it now, not with the next
    /// round.
    pub(in crate::service) fn mutes_changed(&mut self) {
        let mut mail = std::mem::take(&mut self.mailbox);
        if mail.takes_mail() {
            mail.quiet_seen = None;
            mail.tell_quiet(self);
            #[cfg(feature = "feedback")]
            mail.tell_channels(self);
        }
        self.mailbox = mail;
        self.mailbox_step(None);
    }

    /// The mark for item `id` to `reader`, or none when it is no news.
    pub(super) fn news_mark(&self, entry: &OutboxEntry, reader: &Key, id: &Value) -> Option<String> {
        let conn = self.store.connection();
        let body = |more: &str, item: &str| -> Option<String> {
            let sql = format!("SELECT body FROM messages WHERE conversation_id=?1 AND direction=1 AND {more} LIMIT 1");
            conn.query_row(&sql, [&entry.conversation_id, item], |r| r.get(0)).ok()
        };
        let chat = match entry.kind {
            OutboxKind::Message => {
                let body = body("item_id=?2", entry.item_id.as_deref()?)?;
                if !linked::is_news(&body) {
                    return None;
                }
                linked_chat(&body).unwrap_or_default()
            }
            // What a linked app's sender sends as a file belongs to a message that was announced itself.
            OutboxKind::Offer => {
                if self.store.is_group_transfer(entry.item_id.as_deref()?) {
                    return None;
                }
                if body("?2='' AND instr(coalesce(body,''),char(10)||'SZP2 {')>0", "").is_some() {
                    return None;
                }
                String::new()
            }
            OutboxKind::Group => {
                let event: Value = serde_json::from_slice(entry.payload.as_deref()?).ok()?;
                // "post": a message of a group its owner passes on, in the queue; members get it as "text".
                if event[1] != "text" && event[1] != "post" {
                    return None;
                }
                // One that mentions the reader is under a key nobody mutes: it looks like any other to the host.
                let kind = if self.store.group_entry_mentions(entry) { "mention" } else { "group" };
                format!("{kind}\0{}", event[2].as_str()?)
            }
            // A call that never rang there is news as a message is.
            OutboxKind::Change => {
                calls::Unanswered::queued(entry).filter(|call| !call.rang)?;
                String::new()
            }
            _ => return None,
        };
        let key = hex::decode(chat_key(&self.store.own_presence_secret()?, reader, &chat)).ok()?;
        Some(code(&key, &[&hex::decode(id.as_str()?).ok()?]))
    }

    /// The keys of the muted chats, and when the last one was muted or unmuted, on whichever device.
    pub(super) fn quiet_keys(&self) -> Option<Value> {
        let me = self.devices.engine.root_key(&self.store).unwrap_or_else(|| self.identity.public_key());
        let marks = sync_log::states_with_prefix(self.store.connection(), linked::MUTE).ok()?;
        let at = marks.iter().filter_map(|(_, at)| match at {
            rusqlite::types::Value::Integer(at) => Some(*at),
            _ => None,
        });
        // One more than the last mark: a device of the person's that does not know of muted folders tells a shorter list
        // with that time, and it must not take this one's place. Always, for the host takes nothing older than it has,
        // and a muted folder can be deleted without a mark.
        let at = at.max().map_or(0, |at| at.saturating_add(1));
        // The host takes so many: first what the person muted itself, then the chats of muted folders with the newest
        // messages.
        let mut chats = crate::service::plugins::chats::muted_chats(self);
        chats.sort_by_key(|chat| std::cmp::Reverse((chat.own, chat.last)));
        let keyed = chats.into_iter().filter_map(|chat| {
            let secret = self.store.person_with_conversation(&chat.conversation).ok()??.presence_secret?;
            Some((chat_key(&secret, &me, &chat.chat), chat.until))
        });
        let mut quiet: Vec<(String, i64)> = keyed.take(MAX).collect();
        // One key twice: the longer mute, and 0 is for good.
        quiet.sort_by_key(|(key, until)| (key.clone(), std::cmp::Reverse(if *until == 0 { i64::MAX } else { *until })));
        quiet.dedup_by(|a, b| a.0 == b.0);
        let (keys, ends): (Vec<_>, Vec<_>) = quiet.into_iter().unzip();
        // `ends`: until when each is muted, or 0. The host wakes the phones again by itself then; an older one passes
        // over it. Always there: a list without it is an older device's, and the host keeps the ends it knew.
        Some(json!({"type":"mailbox_wake_quiet","at":at,"keys":keys,"ends":ends}))
    }
}

impl Mailbox {
    /// Tells the host the muted chats when they differ from what it last took from this device.
    pub(super) fn tell_quiet(&mut self, state: &State) {
        let version = state.store.version();
        if !self.wake_alert || self.quiet_seen == Some(version) {
            return;
        }
        self.quiet_seen = Some(version);
        let Some(request) = state.quiet_keys() else { return };
        let told = fs::read_to_string(self.quiet_file()).unwrap_or_default();
        // Never muted anything, on any device. An empty list after that still has to replace the one the host has.
        if request["at"] != 0 && told != digest(&request) {
            self.queue.retain(|job| !matches!(job, Job::Request(r) if r["type"] == request["type"]));
            self.queue.push_front(Job::Request(request));
        }
    }

    /// The host refused it, or did not get it.
    pub(super) fn quiet_failed(&mut self) {
        self.quiet_seen = None;
    }

    /// What was muted or unmuted is on its way to the host.
    pub(super) fn telling_mutes(&self) -> bool {
        let of_mutes = |r: &Value| matches!(r["type"].as_str(), Some("mailbox_wake_quiet" | "mailbox_wake_channel"));
        self.window.pending.iter().any(of_mutes)
            || self.queue.iter().any(|job| matches!(job, Job::Request(r) if of_mutes(r)))
    }

    /// The host knows the muted chats as they are now.
    pub(super) fn knows_mutes(&self) -> bool {
        self.takes_mail() && (self.quiet_seen.is_some() || !self.wake_alert) && !self.telling_mutes()
    }

    pub(super) fn quiet_told(&self, request: &Value) {
        let _ = fs::write(self.quiet_file(), digest(request));
    }

    /// The phone registers anew: the host may be another one, or have lost what it knew.
    pub(super) fn forget_quiet(&mut self) {
        let _ = fs::remove_file(self.quiet_file());
        self.quiet_seen = None;
    }

    fn quiet_file(&self) -> PathBuf {
        self.dir.join("quiet")
    }
}

fn digest(request: &Value) -> String {
    hex::encode(Sha256::digest(format!("{}{}{}", request["at"], request["keys"], request["ends"])))
}
