//! A channel as a chat like any other: the ordinary calls and views answer for `channel:<id>`, drawn by the code that
//! draws a linked app's groups. What only a channel has comes besides: where feedback was sent from, what is done, and
//! whether more is still on its way.
use super::post::{Draft, Then};
use super::reader::{Show, REPLACED};
use super::*;
use crate::service::plugins::chats;
use crate::service::views::{Subscription, ViewKind};
use std::collections::VecDeque;
use szfriends_core::presentation::{
    ItemFacts, ItemKind, LinkedApp, LinkedChat, LinkedHit, LinkedItem, OutboxState, SnapshotBuilder, TransferState,
    NOTICE,
};
use szfriends_core::store::linked;

/// What the app names to get channels among its chats.
pub(in crate::service) const CHATS: &str = "chats.channels";
const PREFIX: &str = "channel:";
const FEATURES: [&str; 6] = ["react", "send", "photo", "quote", "recall", "edit"];
/// How many presses are remembered, so that one sent twice is one message.
const PRESSES: usize = 100;

pub(in crate::service) fn channel_of(id: &str) -> Option<&str> {
    id.strip_prefix(PREFIX)
}
pub(super) fn chat_id(channel: &str) -> String {
    format!("{PREFIX}{channel}")
}
/// How the person's devices call it among themselves.
fn mute_name(channel: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{}{}", linked::MUTE, &hex(&Sha256::digest(format!("channel\0{channel}").as_bytes()))[..40])
}
pub(super) fn time_of(item: &Value) -> i64 {
    item["received_at_ms"].as_i64().unwrap_or(0)
}

impl State {
    pub(super) fn channel_muted(&self, channel: &str) -> bool {
        self.channel_hush(channel).muted
    }

    fn channel_hush(&self, channel: &str) -> crate::service::folders::mute::Hush {
        self.hush(&chat_id(channel), &mute_name(channel))
    }

    pub(super) fn channel_chat(&self, channel: &str) -> Result<LinkedChat> {
        let (title, seen) = self.channel_name(channel)?;
        let hush = self.channel_hush(channel);
        Ok(LinkedChat {
            id: chat_id(channel),
            app: LinkedApp::default(),
            title,
            group: true,
            can_send: true,
            reaction_choices: json!("any"),
            features: FEATURES.map(str::to_owned).to_vec(),
            unread: self.channel_unread(channel, seen)?,
            muted: hush.muted,
            muted_until: hush.until,
            muted_itself: hush.own,
            muted_itself_until: hush.own_until,
            folder_muted: hush.folder,
            always_notify: hush.always,
            ..LinkedChat::default()
        })
    }

    /// The chat's newest items and whether there are earlier ones; with `highlight` far enough back to have it.
    fn channel_window(
        &self,
        channel: &str,
        marks: &done::Marks,
        mut limit: usize,
        show: Show,
        highlight: Option<&str>,
    ) -> Result<(Vec<(String, Value)>, bool)> {
        let mut items = self.channel_page(channel, marks, i64::MAX, limit, show)?;
        if let Some(wanted) = highlight.filter(|id| items.iter().all(|(_, item)| item["id"] == **id)) {
            let sql = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state IN(1,3) AND coalesce(place,n)>=
                (SELECT coalesce(place,n) FROM feedback_items WHERE channel=?1 AND id=?2)";
            let back = reader::count(self.store.connection(), sql, params![channel, marks.was.now(wanted)])?;
            limit = limit.max(back as usize + limit / 2);
            items = self.channel_page(channel, marks, i64::MAX, limit, show)?;
        }
        let oldest = items.first().and_then(|(_, item)| item["n"].as_i64()).unwrap_or(i64::MAX);
        let earlier = if show == Show::Open {
            // Only what is open too. Behind a full page, what was not fetched yet may be; else it is being fetched.
            let there = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state=0 AND coalesce(place,n)<?2";
            !self.channel_page(channel, marks, oldest, 1, show)?.is_empty()
                || items.len() >= limit && reader::count(self.store.connection(), there, params![channel, oldest])? > 0
        } else {
            self.channel_older(channel, oldest)?
        };
        items.extend(
            self.channel_unsent(channel, marks, show)?
                .into_iter()
                .filter(|(id, item)| show != Show::Open || reader::is_open(item, marks.of(id).is_some())),
        );
        Ok((items, earlier))
    }

    /// An item as the ordinary chat draws it. `id` is the relay's.
    pub(super) fn channel_line(
        &self,
        builder: &SnapshotBuilder,
        channel: &str,
        marks: &done::Marks,
        id: &str,
        item: &Value,
    ) -> LinkedItem {
        let post = item["kind"] == "post";
        let mine = item["mine"] == true || item["author"]["mine"] == true;
        let name = item["author"]["name"].as_str().filter(|name| !name.is_empty());
        let sender = match name.or(item["author"]["friends_id"].as_str()) {
            Some(name) => name.to_owned(),
            None if post => builder.linked_no_name(),
            None => String::new(), // feedback: where it came from says who
        };
        let text = item["text"].as_str().unwrap_or_default();
        let mut facts = ItemFacts {
            item_id: item["id"].as_str().unwrap_or_default().to_owned(),
            conversation_id: Some(chat_id(channel)),
            kind: ItemKind::Message,
            outgoing: mine,
            sent_at: time_of(item) as f64 / 1000.,
            text: Some(text.to_owned()),
            ..ItemFacts::default()
        };
        let sender_id = item["author"]["id"].as_str().unwrap_or(&sender).to_owned();
        let mut more = serde_json::Map::new();
        if item["gone"] == true {
            facts.kind = ItemKind::Event;
            facts.event_kind = Some(NOTICE.to_owned());
            facts.text = Some(builder.linked_recalled(mine, &sender));
            return LinkedItem { facts, sender, sender_id, ..LinkedItem::default() };
        }
        let there = item["state"].is_null() || item["state"] == "sent";
        if mine {
            facts.outbox_state = Some(match item["state"].as_str() {
                Some("sending") => OutboxState::Queued,
                Some("failed") => OutboxState::Failed,
                _ => OutboxState::Delivered,
            });
        }
        if let Some(path) = item["image_path"].as_str() {
            let extension = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("jpg").to_owned();
            facts.kind = ItemKind::Transfer;
            facts.transfer_id = Some(facts.item_id.clone());
            facts.transfer_state = Some(match facts.outbox_state {
                None => TransferState::Received,
                Some(OutboxState::Delivered) => TransferState::Delivered,
                Some(OutboxState::Failed) => TransferState::Failed,
                _ => TransferState::Queued,
            });
            facts.file_name =
                Some(format!("{}.{extension}", szfriends_core::presentation::linked_kind("photo").unwrap_or_default()));
            #[cfg(target_os = "macos")]
            {
                facts.file_type_identifier =
                    facts.file_name.as_deref().and_then(szfriends_helper_sys::macos::media::type_identifier);
            }
            facts.file_extension = Some(extension);
            facts.file_size = std::fs::metadata(path).map_or(0, |file| file.len());
            // Until it is sent there is something to cancel; then it can be opened like any other.
            let kept = if there { &mut facts.local_path } else { &mut facts.sent_from };
            *kept = Some(path.to_owned());
            facts.thumbnail_path = Some(path.to_owned());
            let side = |name: &str| item["image"][name].as_u64().unwrap_or(0) as u32;
            (facts.thumbnail_width, facts.thumbnail_height) = (side("width"), side("height"));
            more.insert("media".into(), json!("photo"));
            more.insert("caption".into(), if text.is_empty() { Value::Null } else { json!(text) });
        }
        if let Some(quoted) = item["quote"]["text"].as_str() {
            let here = item["quote"]["id"].as_str().and_then(|id| self.channel_quote(channel, &marks.was, id, false));
            let said = chats::quoted(quoted);
            let said = if said.is_empty() {
                szfriends_core::presentation::linked_kind("photo").unwrap_or_default()
            } else {
                said
            };
            if facts.kind == ItemKind::Message {
                facts.text = Some(format!("> {said}\n\n{text}"));
            }
            let sender = item["quote"]["name"].as_str().unwrap_or_default();
            more.insert("quote".into(), json!({"text":said,"sender":sender,"item_id":here.map(|h| h["id"].clone())}));
        }
        for name in ["done", "mark", "edited", "author", "reactions"] {
            if !item[name].is_null() {
                more.insert(name.into(), item[name].clone());
            }
        }
        if !post {
            let mut from =
                json!({"app":item["app"],"system":item["system"],"device":item["device"],"screen":item["screen"]});
            if !item["reply_to"].is_null() {
                from["contact"] = item["reply_to"].clone();
            }
            more.insert("feedback".into(), from);
        }
        let mut actions = vec![];
        // Who reads the channel can also remove what people sent to it.
        if there && (mine || !post) {
            actions.push(("recall_message", builder.linked_recall_label()));
        }
        if there && mine && item["mark"].is_null() && self.channel_at_relay(channel, id) {
            actions.push(("edit_message", builder.linked_edit_label()));
        }
        LinkedItem { facts, sender, sender_id, more, actions, ..LinkedItem::default() }
    }

    fn channel_at_relay(&self, channel: &str, id: &str) -> bool {
        let sql = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND id=?2 AND state=1";
        reader::count(self.store.connection(), sql, [channel, id]).unwrap_or(0) > 0
    }

    /// The rows of the person's channels among those of the list.
    pub(in crate::service) fn channels_listed(
        &self,
        builder: &SnapshotBuilder,
        query: &str,
        list: &mut Value,
        now: f64,
    ) {
        let query = query.trim().to_lowercase();
        let row = |channel: &reader::Channel| -> Result<Value> {
            let marks = self.channel_marks(&channel.id)?;
            let newest = match self.channel_unsent(&channel.id, &marks, Show::Chat)?.pop() {
                Some(unsent) => Some(unsent),
                None => self.channel_page(&channel.id, &marks, i64::MAX, 1, Show::Chat)?.pop(),
            };
            let mut chat = self.channel_chat(&channel.id)?;
            chat.at = match &newest {
                Some((_, item)) => time_of(item),
                None => {
                    let sql = "SELECT added FROM feedback_channels WHERE id=?1";
                    reader::count(self.store.connection(), sql, [&channel.id])?
                }
            };
            let newest = newest.map(|(id, item)| self.channel_line(builder, &channel.id, &marks, &id, &item));
            #[cfg(feature = "translate")]
            let newest = newest.map(|mut line| {
                self.translate_linked(Some(&builder.new_message()), &chat.id, &mut line);
                line
            });
            let mut row = builder.linked_row(&chat, newest.as_ref(), now);
            row["channel"] = json!({"id":channel.id,"loading":self.channel_loading(channel)?});
            Ok(row)
        };
        let mut rows: Vec<Value> = self.feedback.channels.iter().filter_map(|channel| row(channel).ok()).collect();
        rows.retain(|row| row["title"].as_str().is_some_and(|title| title.to_lowercase().contains(&query)));
        if rows.is_empty() {
            return;
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row["timestamp_ms"].as_i64()));
        let own = list["rows"].as_array().cloned().unwrap_or_default();
        list["rows"] = Value::Array(builder.with_linked_rows(own, rows));
        list["empty"] = Value::Null;
    }

    /// The open chat; `None` once the person left the channel.
    pub(in crate::service) fn channel_view(
        &self,
        builder: &SnapshotBuilder,
        shown: &Subscription,
        channel: &str,
        elsewhere: i64,
        now: f64,
    ) -> Option<Value> {
        let of = self.feedback.channels.iter().find(|c| c.id == channel)?;
        let chat = self.channel_chat(channel).ok()?;
        let marks = self.channel_marks(channel).ok()?;
        let show = if shown.open { Show::Open } else { Show::Chat };
        let highlight = shown.highlight.as_deref().and_then(|id| self.channel_shown_id(channel, &marks, id));
        let (items, earlier) = self.channel_window(channel, &marks, shown.limit, show, highlight.as_deref()).ok()?;
        let (ids, mut items): (Vec<String>, Vec<Value>) = items.into_iter().unzip();
        self.channel_contacts(&mut items).ok()?;
        let mut last = 0.;
        let lines: Vec<LinkedItem> = ids
            .iter()
            .zip(&items)
            .map(|(id, item)| {
                let mut line = self.channel_line(builder, channel, &marks, id, item);
                // In the relay's order, whatever the clocks say.
                line.facts.sent_at = line.facts.sent_at.max(last + 0.000_01);
                last = line.facts.sent_at;
                line
            })
            .collect();
        let mut view = builder.linked_conversation(&chat, &lines, earlier, false, highlight.as_deref(), elsewhere, now);
        view["channel"] = json!({"id":channel,"can_mark":true,"loading":self.channel_loading(of).ok()?});
        Some(view)
    }

    /// The ID the app knows an item by, from any version's.
    fn channel_shown_id(&self, channel: &str, marks: &done::Marks, id: &str) -> Option<String> {
        let sql = "SELECT coalesce(root,id) FROM feedback_items WHERE channel=?1 AND id=?2 AND state IN(1,3)
            UNION ALL SELECT coalesce(root,id) FROM feedback_posts WHERE channel=?1 AND id=?2 LIMIT 1";
        self.store.connection().query_row(sql, [channel, marks.was.now(id)], |r| r.get(0)).ok()
    }

    /// What is on screen is read, and an open chat's past is fetched as far as it is asked for.
    pub(super) fn channels_shown(&mut self) {
        let mut wanted: Vec<(String, usize, bool)> = vec![];
        for shown in self.clients.values().flat_map(|client| client.subscriptions.values()) {
            if let Some(channel) = shown.conversation_id.as_deref().and_then(channel_of) {
                wanted.push((channel.to_owned(), shown.limit, shown.open));
            }
        }
        for (channel, limit, open) in wanted {
            let Some(at) = self.feedback.channels.iter().position(|c| c.id == channel) else { continue };
            if self.notify_focused(&chat_id(&channel)) {
                let _ = self.channel_seen(&channel);
            }
            let of = &self.feedback.channels[at];
            let Some(floor) = of.floor().filter(|floor| *floor > 0) else { continue };
            if self.channel_loading(of).unwrap_or(true) {
                continue;
            }
            let deeper = || -> Result<bool> {
                let sql = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND state=0 AND n<=?2";
                if reader::count(self.store.connection(), sql, params![channel, floor])? == 0 {
                    return Ok(false);
                }
                let marks = self.channel_marks(&channel)?;
                let show = if open { Show::Open } else { Show::Chat };
                Ok(self.channel_page(&channel, &marks, i64::MAX, limit, show)?.len() < limit)
            };
            if deeper().unwrap_or(false) {
                let _ = self.channel_deeper(at, floor);
            }
        }
    }

    fn channel_seen(&mut self, channel: &str) -> Answer {
        self.channel_read(&json!({"channel_id":channel,"n":i64::MAX}))
    }

    /// Every call that names a channel's chat, or a message on its way in one. Gives `reply` back for any other.
    pub(super) fn channel_call(
        &mut self,
        connection: &Connection,
        kind: &str,
        req: &Value,
        reply: Reply,
    ) -> Option<Reply> {
        let id = req["conversation_id"].as_str().or_else(|| req["params"]["conversation_id"].as_str()).unwrap_or("");
        let client = connection.client();
        let app = client
            .as_ref()
            .is_some_and(|c| super::super::mesh::chat_app(&c.app_id) && c.capabilities.contains(CAPABILITY));
        let refuse = |reply: Reply, e: IntentError| {
            reply.error(e.code, None, Value::Object(e.details));
            None
        };
        let unsent = match kind {
            "retry_item" => req["item_id"].as_str(),
            "cancel_message" => req["message_id"].as_str(),
            "cancel_transfer" => req["transfer_id"].as_str(),
            _ => None,
        };
        if let Some(item) = unsent.filter(|_| app && self.feedback.is_on()) {
            let Some((channel, id)) = self.channel_unsent_named(item) else { return Some(reply) };
            let named = json!({"channel_id":channel,"item":id});
            let done = if kind == "retry_item" { self.channel_retry(&named) } else { self.channel_discard(&named) };
            return match done {
                Ok(done) => {
                    reply.ok(done);
                    None
                }
                Err(_) => refuse(reply, error("stale")),
            };
        }
        let Some(channel) = channel_of(id).map(str::to_owned) else { return Some(reply) };
        if kind.starts_with("translate_") {
            return Some(reply);
        }
        let Some(at) = self.feedback.channels.iter().position(|c| c.id == channel).filter(|_| app) else {
            return refuse(reply, IntentError::field("not_found", "conversation_id"));
        };
        if self.removed_computer() {
            return refuse(reply, error("not_allowed"));
        }
        let version = client.map(|c| c.app_version).unwrap_or_default();
        let item = || req["item_id"].as_str().ok_or_else(|| IntentError::field("not_found", "item_id"));
        if kind == "react" {
            self.channel_react(at, req, &version, reply);
            return None;
        }
        let answer = match kind {
            "send_message" | "send_files" => {
                return match self.channel_drafts(at, kind, req, &version) {
                    Ok((press, drafts)) => {
                        self.channel_send(channel, kind == "send_message", press, drafts, vec![], reply);
                        None
                    }
                    Err(e) => refuse(reply, e),
                };
            }
            "edit_message" => {
                let edit = item().and_then(|item| {
                    let text = req["text"].as_str().ok_or_else(|| field("text"))?;
                    self.channel_edit(at, item, text, &version)
                });
                match edit {
                    Ok(Some(draft)) => {
                        let then: Then = Box::new(|_, kept| match kept {
                            Ok(_) => reply.ok(json!({})),
                            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
                        });
                        self.channel_write(at, draft, then);
                        return None;
                    }
                    Ok(None) => Ok(json!({})),
                    Err(e) => Err(e),
                }
            }
            "recall_message" => item().and_then(|item| self.channel_recall(at, item)).map(|()| json!({})),
            "delete_message_here" => item().and_then(|item| self.channel_hide(&channel, item)),
            "open_conversation" => {
                let _ = self.channel_seen(&channel);
                self.notify_remember(connection.id());
                self.channel_open(connection.id(), id, ViewKind::Conversation, req)
            }
            "subscribe" => match req["view"].as_str() {
                Some("conversation") => self.channel_open(connection.id(), id, ViewKind::Conversation, req),
                Some("conversation_preview") => {
                    self.channel_open(connection.id(), id, ViewKind::ConversationPreview, req)
                }
                _ => Err(error("unavailable")),
            },
            "set_focus" => {
                self.notify_set_focus(connection.id(), Some(id.to_owned()));
                self.channel_seen(&channel)
            }
            "mark_read" => self.channel_seen(&channel),
            "set_muted" => self.mute_chat(id, &mute_name(&channel), req).map(|()| json!({})),
            "search_messages" => self.channel_search(connection.id(), &channel, req),
            _ => Err(error("unavailable")),
        };
        match answer {
            Ok(data) => {
                reply.ok(data);
                None
            }
            Err(e) => refuse(reply, e),
        }
    }

    fn channel_open(&mut self, client: u64, id: &str, view: ViewKind, req: &Value) -> Answer {
        let of = |name: &str| if req[name].is_null() { &req["params"][name] } else { &req[name] }.clone();
        let mut shown = Subscription::new(view, Some(id.to_owned()));
        shown.highlight = of("message_id").as_str().map(str::to_owned);
        shown.open = of("open") == true;
        let subscription = self.subscribe(client, shown).ok_or_else(|| error("internal"))?;
        self.channels_shown();
        Ok(json!({"subscription":subscription,"conversation_id":id}))
    }

    /// The channel and the relay's ID of an own message that has not arrived, by the ID the app knows.
    fn channel_unsent_named(&self, item: &str) -> Option<(String, String)> {
        let sql = "SELECT channel,id FROM feedback_posts WHERE id=?1 OR root=?1 ORDER BY made DESC LIMIT 1";
        self.store.connection().query_row(sql, [item], |r| Ok((r.get(0)?, r.get(1)?))).ok()
    }

    /// Only on this device: a message, or one that was never sent.
    fn channel_hide(&mut self, channel: &str, item: &str) -> Answer {
        let db = self.store.connection();
        let id = change::now_of(db, channel, item)?;
        let sql = "SELECT count(*) FROM feedback_posts WHERE channel=?1 AND id=?2 AND state IN(0,2)";
        if reader::count(db, sql, [channel, &id])? > 0 {
            return self.channel_discard(&json!({"channel_id":channel,"item":id}));
        }
        let sql = "SELECT count(*) FROM feedback_items WHERE channel=?1 AND id=?2 AND state IN(1,3)";
        if reader::count(db, sql, [channel, &id])? == 0 {
            return Err(IntentError::field("not_found", "item_id"));
        }
        self.channel_empty(channel, &id, REPLACED);
        self.feedback_changed();
        Ok(json!({}))
    }

    /// The messages that a press sends: the words go with the first photo, or alone.
    fn channel_drafts(&self, at: usize, kind: &str, req: &Value, version: &str) -> Result<(String, VecDeque<Draft>)> {
        let press = req["client_token"].as_str().filter(|t| (16..=64).contains(&t.encode_utf16().count()));
        let press = press.ok_or_else(|| field("client_token"))?.to_owned();
        let key = if kind == "send_files" { "files" } else { "attachments" };
        let files = match req.get(key) {
            None | Some(Value::Null) if kind == "send_message" => vec![],
            files => szfriends_core::intents::content_files(files, key, 100)?,
        };
        let text = if kind == "send_message" { req["text"].as_str().unwrap_or("").trim() } else { "" };
        let channel = &self.feedback.channels[at];
        if channel.posts.held_back() + files.len().max(1) > send::WAITING_MAX {
            return Err(error("busy"));
        }
        let mut drafts = VecDeque::new();
        let mut draft = |text: &str, quote: &Value, picture: Option<PathBuf>| -> Result<()> {
            let said = json!({"text":text,"quote_item":quote,"image_path":picture});
            let content =
                self.channel_content(&channel.id, &said, version).map_err(|e| match e.details.get("field") {
                    Some(name) if name == "quote_item" => IntentError::field("not_found", "quote_item_id"),
                    _ => e,
                })?;
            let picture = picture.map(|path| (path, false));
            drafts.push_back(Draft { content, picture, ours: false, signed: true, edit: None });
            Ok(())
        };
        for (index, file) in files.iter().enumerate() {
            // Looked at before any is sent: all of them go, or none.
            let path = PathBuf::from(&file.path);
            let about = std::fs::metadata(&path).ok().filter(|about| about.is_file());
            let about = about.ok_or_else(|| IntentError::field("not_found", "path"))?;
            if about.len() > (seal::PLAIN_MAX - 64 * 1024) as u64 {
                return Err(error("too_large"));
            }
            std::fs::read(&path).ok().and_then(|bytes| picture::read(&bytes)).ok_or_else(|| field(key))?;
            let first = index == 0;
            draft(if first { text } else { "" }, if first { &req["quote_item_id"] } else { &Value::Null }, Some(path))?;
        }
        if files.is_empty() {
            draft(text, &req["quote_item_id"], None)?;
        }
        Ok((press, drafts))
    }

    /// One after the other, so that they arrive in this order; answered once all are safe on disk.
    fn channel_send(
        &mut self,
        channel: String,
        message: bool,
        press: String,
        mut left: VecDeque<Draft>,
        mut sent: Vec<String>,
        reply: Reply,
    ) {
        if sent.is_empty() {
            if let Some((_, before)) = self.feedback.pressed.iter().find(|(known, _)| *known == press) {
                return reply.ok(before.clone());
            }
        }
        let photo = left.front().is_some_and(|draft| draft.picture.is_some());
        let at = self.feedback.channels.iter().position(|c| c.id == channel);
        let (Some(draft), Some(at)) = (left.pop_front(), at) else {
            return reply.error("not_found", None, json!({}));
        };
        self.channel_write(
            at,
            draft,
            Box::new(move |state, kept| {
                match kept {
                    Ok(item) => sent.push(item),
                    Err(e) => return reply.error(e.code, None, Value::Object(e.details)),
                }
                if !left.is_empty() {
                    return state.channel_send(channel, message, press, left, sent, reply);
                }
                let words = if photo { "" } else { &sent[0] };
                let photos = if photo { &sent[..] } else { &[] };
                let mut answer = json!({"transfer_ids":photos});
                if message {
                    answer["message_id"] = json!(words);
                }
                state.feedback.pressed.push_back((press, answer.clone()));
                if state.feedback.pressed.len() > PRESSES {
                    state.feedback.pressed.pop_front();
                }
                // Who writes has read what is above.
                let _ = state.channel_seen(&channel);
                reply.ok(answer);
            }),
        );
    }

    /// Among what is on this device.
    fn channel_search(&self, client: u64, channel: &str, req: &Value) -> Answer {
        let audience = self.clients.get(&client).map(|c| c.audience.clone()).unwrap_or_default();
        let builder = SnapshotBuilder::new(audience, szfriends_core::presentation::AnimalSet::bundled().cloned());
        let query = req["query"].as_str().unwrap_or("").trim().to_lowercase();
        let words: Vec<String> = query.split_whitespace().take(8).map(str::to_owned).collect();
        let limit = req["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
        let offset = req["offset"].as_u64().unwrap_or(0) as usize;
        let (mut hits, mut more) = (vec![], false);
        if !words.is_empty() {
            let chat = self.channel_chat(channel)?;
            let marks = self.channel_marks(channel)?;
            let mut found = self.channel_page(channel, &marks, i64::MAX, usize::MAX, Show::Items)?;
            let small: Vec<&str> = words.iter().map(String::as_str).collect();
            let again = self.translated_items(client, Some(&chat.id), &small);
            let again = |item: &Value| again.get(item["id"].as_str().unwrap_or_default()).map(|one| one.text.clone());
            found.retain(|(_, item)| {
                let text = item["text"].as_str().unwrap_or_default().to_lowercase();
                words.iter().all(|word| text.contains(word)) || again(item).is_some()
            });
            more = found.len() > offset + limit;
            for (id, item) in found.iter().rev().skip(offset).take(limit) {
                let line = self.channel_line(&builder, channel, &marks, id, item);
                hits.push(LinkedHit {
                    chat: chat.clone(),
                    item_id: line.facts.item_id,
                    sender: line.sender,
                    text: again(item).unwrap_or_else(|| item["text"].as_str().unwrap_or_default().to_owned()),
                    outgoing: line.facts.outgoing,
                    at: time_of(item),
                    words: words.clone(),
                });
            }
        }
        let mut results = builder.linked_results(&hits, more, unix_now());
        if more {
            results["next_offset"] = json!(offset + limit);
        }
        Ok(results)
    }
}
