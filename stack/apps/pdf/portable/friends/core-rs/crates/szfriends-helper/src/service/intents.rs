//! What each intent does (`SZFriendsIntentRouter*.m`). The fields are read and checked by `szfriends-core`'s
//! intents in the helper's order; this answers them from the store, the outbox and the sessions, with one reply per
//! intent and the snapshots reflecting it sent first.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{json, Value};
use szfriends_core::intents::{admit, error_message, parse, Admission, Intent, IntentError, IntentState};
use szfriends_core::presentation::Strings;
use szfriends_core::store::{
    new_identifier, unix_now, Direction, Item, ItemKind, OutboxEntry, OutboxKind, OutboxState, Relation,
};
use szfriends_identity::friends_id::WordList;

use super::again::worded;
use super::views::{Subscription, ViewKind};
use super::State;
use crate::server::{Connection, Reply};

/// Intents whose areas have not come over yet: refused as unavailable rather than pretended. Links come with online
/// (the helper announces `links` only then); without it they stay here.
const NOT_YET: &[&str] = &[
    #[cfg(not(feature = "online"))]
    "receive_link",
    #[cfg(not(feature = "online"))]
    "make_download_link",
    #[cfg(not(feature = "online"))]
    "revoke_link",
];

struct Context<'a> {
    state: &'a State,
    client: u64,
    capabilities: BTreeSet<String>,
}

impl IntentState for Context<'_> {
    fn relation(&self, conversation_id: &str) -> Option<Relation> {
        self.state.store.person_with_conversation(conversation_id).ok().flatten().map(|p| p.relation)
    }

    fn mention_target(&self, conversation_id: &str) -> Option<(Option<String>, String, [u8; 32])> {
        let person = self.state.store.person_with_conversation(conversation_id).ok().flatten()?;
        Some((person.name, person.friends_id?, person.identity_key?))
    }

    fn subscription_view(&self, subscription: &str) -> Option<String> {
        let client = self.state.clients.get(&self.client)?;
        client.subscriptions.get(subscription).map(|s| s.view.name().to_owned())
    }

    fn word_list(&self) -> Option<&WordList> {
        WordList::bundled()
    }

    fn client_capabilities(&self) -> &BTreeSet<String> {
        &self.capabilities
    }

    fn sent_before(&self, conversation_id: &str, client_token: &str) -> Result<bool, IntentError> {
        self.state.store.has_direct_send(conversation_id, client_token).map_err(|error| match error {
            szfriends_core::store::StoreError::Stale => IntentError::new("stale"),
            _ => IntentError::new("internal"),
        })
    }
}

pub(crate) type Answer = Result<Value, IntentError>;

/// Two answers to one search as one.
fn join_results(mut first: Value, second: Value) -> Value {
    if let (Some(all), Some(more)) = (first["results"].as_array_mut(), second["results"].as_array()) {
        all.extend(more.iter().cloned());
        if !all.is_empty() {
            first["empty_label"] = Value::Null;
        }
    }
    if second["more"] == true {
        first["more"] = json!(true);
    }
    first
}

fn refused(code: &'static str) -> Answer {
    Err(IntentError::new(code))
}

impl State {
    /// A devices intent's outcome as a reply; the views are brought up to date either way.
    fn device_intent(&mut self, act: impl FnOnce(&mut Self) -> Result<(), &'static str>) -> Answer {
        let outcome = act(self);
        self.pump_sync();
        // An approval answers a code through the host from now on; a new code or request goes out at once.
        #[cfg(feature = "online")]
        self.offer_join_online();
        self.changed();
        outcome.map(|()| json!({})).map_err(IntentError::new)
    }

    pub fn intent(&mut self, connection: &Connection, frame: &Value, reply: Reply) {
        let client = connection.id();
        let Some(audience) = self.clients.get(&client).map(|c| c.audience.clone()) else {
            return reply.error("not_ready", None, json!({}));
        };
        let kind = frame["type"].as_str().unwrap_or_default().to_owned();
        if super::bitchat::INTENTS.contains(&kind.as_str()) {
            if frame["assistant"] == true || !connection.client().as_ref().is_some_and(super::bitchat::allows) {
                return reply.error("not_allowed", None, json!({}));
            }
            let closing = kind == "bitchat_leave" || (kind == "bitchat_foreground" && frame["active"] == false);
            if !closing {
                let blocked = if self.removed_computer() {
                    Some("not_allowed")
                } else if self.calls.using_media() {
                    Some("busy")
                } else if self.phone_in_background() {
                    Some("not_active")
                } else {
                    None
                };
                if let Some(code) = blocked {
                    self.bitchat.stop();
                    self.bitchat.invalidate(client, frame);
                    return reply.error(code, None, json!({}));
                }
            }
            return match self.bitchat.handle(client, &kind, frame) {
                Ok(data) => reply.ok(data),
                Err(code) => reply.error(code, None, json!({})),
            };
        }
        if kind == "set_active" && connection.client().as_ref().is_some_and(super::bitchat::allows) {
            if let Some(active) = frame["active"].as_bool() {
                self.bitchat.app_activity(client, active);
            }
        }
        if super::tags::INTENTS.contains(&kind.as_str()) {
            if self.removed_computer()
                || frame["assistant"] == true || frame["agent"] == true
                || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id))
            {
                return reply.error("not_allowed", None, json!({}));
            }
            return match super::tags::handle(self.store.connection(), &kind, frame) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, Value::Object(e.details)),
            };
        }
        // An Undo there puts folders back as they were, with all their chats.
        let asks = frame["assistant"] == true && kind != "chat_folders_apply";
        if asks && super::plugins::chats::names_one_without_ai(self.store.connection(), frame) {
            return reply.error("not_allowed", None, json!({}));
        }
        // The person is there and does something others are to hear of, or came back to see what is new.
        let came = kind == "set_active" && frame["active"] == true && !self.is_in_front(client);
        if came || matches!(kind.as_str(), "send_message" | "send_files" | "open_conversation" | "call_start" | "call_accept") {
            self.ask_lines();
        }
        if kind == "send_sticker" || super::stickers::CALLS.contains(&kind.as_str()) {
            if self.removed_computer() || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id)) {
                return reply.error("not_allowed", None, json!({}));
            }
            let answer = match kind.as_str() {
                "send_sticker" => match super::stickers::to_send(self, frame) {
                    Ok(send) => return self.intent(connection, &send, reply),
                    refused => refused,
                },
                _ => super::stickers::answer(self, client, &kind, frame),
            };
            return match answer {
                Ok(data) => reply.ok(data),
                Err(e) => {
                    let message = error_message(&e, &Strings::new(audience));
                    reply.error(e.code, message.as_deref(), Value::Object(e.details))
                }
            };
        }
        #[cfg(feature = "feedback")]
        let Some(reply) = self.feedback_intent(connection, &kind, frame, reply) else {
            return;
        };
        #[cfg(feature = "translate")]
        let Some(reply) = self.translate_intent(connection, &kind, frame, reply) else {
            return;
        };
        #[cfg(feature = "feedback")]
        if kind == "push_refresh" {
            self.feedback_woke();
        }
        #[cfg(feature="online")]
        if matches!(kind.as_str(), "push_register" | "push_refresh" | "push_unregister" | "push_key" | "push_rest" | "push_mutes" | "push_reader") {
            return self.push_intent(connection, frame, reply);
        }
        if kind.starts_with("plugin_") {
            if self.removed_computer() || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id)) {
                return reply.error("not_allowed", None, json!({}));
            }
            return match super::plugins::handle(self, &kind, frame, &Strings::new(audience)) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, json!({})),
            };
        }
        if kind == "set_folder_picture" {
            if self.removed_computer() || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id)) {
                return reply.error("not_allowed", None, json!({}));
            }
            return match super::folders::carry::set_picture(self, frame) {
                Ok(done) => reply.ok(done),
                Err(e) => {
                    let message = error_message(&e, &Strings::new(audience));
                    reply.error(e.code, message.as_deref(), Value::Object(e.details))
                }
            };
        }
        if kind == "set_folder_muted" {
            if self.removed_computer() || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id)) {
                return reply.error("not_allowed", None, json!({}));
            }
            return match super::folders::mute::set(self, frame) {
                Ok(done) => reply.ok(done),
                Err(e) => {
                    let message = error_message(&e, &Strings::new(audience));
                    reply.error(e.code, message.as_deref(), Value::Object(e.details))
                }
            };
        }
        if matches!(kind.as_str(), "chat_folders" | "chat_folders_apply" | "chat_folders_undo" | "assistant_prepare" | "assistant_plan" | "assistant_agents" | "assistant_agent_save" | "assistant_agent_delete") {
            if self.removed_computer() || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id)) {
                return reply.error("not_allowed", None, json!({}));
            }
            return match super::folders::handle(self, &kind, frame) {
                Ok(snapshot) => reply.ok(snapshot),
                Err(e) if matches!(e.code, "folder_loop" | "name_taken" | "not_found") => {
                    let message = error_message(&e, &Strings::new(audience));
                    reply.error(e.code, message.as_deref(), Value::Object(e.details))
                }
                Err(e) => reply.error(e.code, None, json!({})),
            };
        }
        if matches!(kind.as_str(), "set_auto_files" | "set_privacy" | "set_typing" | "set_active" | "seen") {
            let answer = match kind.as_str() {
                "set_auto_files" => self.set_auto_files(frame),
                _ => self.presence_intent(client, &kind, frame),
            };
            return match answer {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, Value::Object(e.details)),
            };
        }
        if matches!(kind.as_str(), "set_mesh" | "relay_bitchat" | "message_info" | "mark_group_read") {
            let allowed = connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id));
            if !allowed { return reply.error("not_allowed", None, json!({})); }
            return match self.mesh_intent(&kind, frame) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, json!({})),
            };
        }
        if kind == "name_readings" {
            return reply.ok(json!({"readings": szfriends_core::presentation::names::READINGS}));
        }
        if kind.starts_with("import_") {
            return match super::plugins::importing::intent(self, client, &kind, frame) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, Value::Object(e.details)),
            };
        }
        let adds = kind == "subscribe" && frame["view"] == "add_contact";
        if adds || matches!(kind.as_str(), "find_contact" | "add_contact") {
            return match super::plugins::adding::intent(self, client, &kind, frame) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, Value::Object(e.details)),
            };
        }
        if matches!(kind.as_str(), "scan_contact" | "scan_answer" | "compare_answer" | "compare_again") {
            if self.removed_computer() || !connection.client().is_some_and(|c| super::mesh::chat_app(&c.app_id)) {
                return reply.error("not_allowed", None, json!({}));
            }
            return match self.compare_intent(audience, &kind, frame) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, Value::Object(e.details)),
            };
        }
        if kind.starts_with("call_") {
            let answer = if self.removed_computer() || !audience.capabilities.contains("calls.direct") {
                refused("not_allowed")
            } else {
                self.call_command(client, &kind, frame)
            };
            return match answer {
                Ok(v) => reply.ok(v),
                Err(error) => reply.error(error.code, None, json!({})),
            };
        }
        if let Some(answer) = self.group_member_intent(client, &kind, frame) {
            return match answer {
                Ok(data) => reply.ok(data),
                Err((code, message)) => reply.error(code, Some(&message), json!({})),
            };
        }
        let about_group = self.group_file_intent(client, &kind, frame);
        if let Some(answer) = about_group.or_else(|| super::plugins::chats::intent(self, client, &kind, frame)) {
            return match answer {
                Ok(data) => reply.ok(data),
                Err(e) => {
                    let message = error_message(&e, &Strings::new(audience));
                    reply.error(e.code, message.as_deref(), Value::Object(e.details))
                }
            };
        }
        let linked = audience.has(super::plugins::chats::CAPABILITY);
        self.thumbnails.supplied = ["files", "attachments"]
            .iter()
            .filter_map(|key| frame[*key].as_array())
            .flatten()
            .filter_map(|file| Some((file["path"].as_str()?.into(), file["preview"].as_str()?.into())))
            .collect();
        self.connects.quoting = frame["quote_item_id"].as_str().filter(|_| kind == "send_message").map(str::to_owned);
        if kind == "search_messages" && linked && frame["app_id"].is_string() {
            return match super::plugins::chats::search_all(self, client, frame) {
                Ok(data) => reply.ok(data),
                Err(e) => reply.error(e.code, None, json!({})),
            };
        }
        if kind == "load_earlier" && linked {
            let id = frame["subscription"].as_str().unwrap_or_default().to_owned();
            let list = self.clients.get(&client).and_then(|c| c.subscriptions.get(&id)).is_some_and(|s| s.view == ViewKind::List);
            if list {
                let _ = self.with_subscription(client, &id, |s| s.limit += super::facts::PAGE);
                return reply.ok(json!({}));
            }
        }
        let gate = Admission {
            has_store: true,
            has_identity: true,
            devices: true,
            links: self.capabilities.iter().any(|c| c == "links"),
            removed_computer: self.removed_computer(),
            received_folder: self.capabilities.iter().any(|c| c == "received.folder"),
            files_again: self.capabilities.iter().any(|c| c == "files.again"),
            notifications: self.capabilities.iter().any(|c| c == "notifications"),
            shares: self.capabilities.iter().any(|c| c == "folders.share"),
            test_home: self.notify.test_home,
            ..Admission::default()
        };
        let parsed = admit(&kind, gate).and_then(|()| {
            let context = Context { state: self, client, capabilities: audience.capabilities.clone() };
            parse(frame, &context)
        });
        // A search of all chats has two sources, the chats and the linked apps': each fills half of every page, so that a
        // page is as long as asked and the next one starts where both ended.
        let both = kind == "search_messages" && linked && frame["conversation_id"].is_null() && frame["group_id"].is_null();
        let (mut parsed, mut more, mut next) = (parsed, frame.clone(), None);
        if let Ok(Intent::SearchMessages { include_groups: true, offset, limit, .. }) = &mut parsed {
            if both && *limit > 1 && super::plugins::chats::any_linked(self) {
                next = Some(*offset + *limit / 2 * 2);
                (*offset, *limit) = (*offset / 2, *limit / 2);
                (more["offset"], more["limit"]) = (json!(*offset), json!(*limit));
            }
        }
        let answer = match parsed {
            Ok(Intent::DismissNotificationsBanner) => {
                self.notify_dismiss_ask();
                Ok(json!({}))
            }
            Ok(_) if NOT_YET.contains(&kind.as_str()) => refused("unavailable"),
            #[cfg(feature = "online")]
            Ok(Intent::MakeDownloadLink { file, expires_days }) => {
                // Answered once the file has been read, off this thread.
                return self.make_download_link(file, expires_days, audience, reply);
            }
            #[cfg(feature = "online")]
            Ok(Intent::RevokeLink { link_id }) => self.revoke_link(&link_id),
            #[cfg(feature = "online")]
            Ok(Intent::ReceiveLink {
                link: szfriends_core::intents::LinkPayload::Download { link_id, secret },
                ..
            }) => {
                // Answered once the sender's metadata arrived, or with why not.
                return self.receive_link(link_id, secret, audience, reply);
            }
            // ADR 0029: answered once the friend's device answers, or with why not.
            Ok(intent @ (Intent::BrowseShared { .. } | Intent::StatShared { .. } | Intent::CopyShared { .. })) => {
                return self.shares_ask(intent, audience, reply);
            }
            Ok(Intent::SetSharedFolders { conversation_id, folders }) => {
                self.set_shared_folders(&conversation_id, folders)
            }
            Ok(Intent::ListSharedFolders) => Ok(self.list_shared_folders()),
            Ok(Intent::OpenLink { payload, link }) => self.open_link(&payload, &link, audience.clone()),
            Ok(Intent::AddFromLink { link, .. }) => self.add_from_link(&link, audience.clone()),
            Ok(Intent::AddFromMention { friends_id, identity_key, name }) => {
                self.add_from_mention(&friends_id, identity_key, &name, &Strings::new(audience.clone()), None)
            }
            Ok(intent) => self.act(client, intent),
            Err(error) => Err(error),
        };
        let answer = match answer {
            // The linked apps' messages, by the same page. Without them "nothing found" could be untrue.
            Ok(result) if both => super::plugins::chats::search_all(self, client, &more).map(|found| {
                let mut all = join_results(result, found);
                if let Some(next) = next.filter(|_| all["more"] == true) {
                    all["next_offset"] = json!(next);
                }
                all
            }),
            answer => answer,
        };
        match answer {
            Ok(result) => reply.ok(result),
            Err(error) => {
                let message = error_message(&error, &Strings::new(audience));
                reply.error(error.code, message.as_deref(), Value::Object(error.details))
            }
        }
    }

    pub(super) fn act(&mut self, client: u64, intent: Intent) -> Answer {
        match intent {
            Intent::Ping | Intent::Disable => Ok(json!({})),
            Intent::ApproveJoin { join_id } => self.device_intent(|s| s.approve_join(&join_id)),
            Intent::DenyJoin { join_id } => self.device_intent(|s| s.deny_join(&join_id)),
            Intent::JoinProfile { friends_id } => self.device_intent(|s| s.start_joining(&friends_id)),
            Intent::EnterJoinCode { code } => self.device_intent(|s| s.enter_join_code(&code)),
            Intent::CancelJoin => self.device_intent(|s| {
                s.cancel_joining();
                Ok(())
            }),
            Intent::RevokeDevice { device_id } => self.device_intent(|s| s.revoke_device(&device_id)),
            Intent::RenameDevice { name } => self.device_intent(|s| s.rename_device(&name)),
            Intent::FetchFromDevice { transfer_id } => {
                self.device_intent(|s| s.fetch_from_device(&transfer_id)).map_err(|e| worded(e, "fetch"))
            }
            Intent::CopyFromDevices { device_id, stop } => {
                self.device_intent(|s| s.copy_from_devices(device_id.as_deref(), stop)).map_err(|e| worded(e, "device"))
            }
            Intent::FetchFromFriend { transfer_id } => {
                let asked = self.device_intent(|s| s.fetch_from_friend(&transfer_id)).map_err(|e| worded(e, "again"))?;
                self.taken_with_a_tap(client, &transfer_id);
                Ok(asked)
            }
            // ADR 0019: the answer to the boost's question; a question already gone is stale.
            Intent::BoostTransfer { transfer_id } => self.answer_boost(&transfer_id, true),
            Intent::SkipBoost { transfer_id } => self.answer_boost(&transfer_id, false),
            Intent::ResetFriendLink => self.reset_friend_link(),
            // A reset replaces the service, so whoever runs it answers before it gets here (`reset.rs`).
            Intent::ResetFriends => refused("unavailable"),
            Intent::DeleteHistory { conversation_id } => {
                let id = conversation_id.as_deref();
                match id.and_then(|id| id.strip_prefix("group:")) {
                    Some(gid) => self.delete_group_history(gid),
                    None => self.delete_history(id),
                }
                .map_err(|e| match e {
                    "not_found" => IntentError::field(e, "conversation_id"),
                    e => IntentError::new(e),
                })?;
                Ok(json!({}))
            }
            Intent::Activate => {
                self.activate_nearby();
                self.notify_remember(client);
                self.changed();
                Ok(json!({}))
            }
            Intent::SetFocus { conversation_id } => {
                self.notify_set_focus(client, conversation_id);
                // A friend who is away is looked for more often while their chat is in front.
                self.reach_online();
                Ok(json!({}))
            }
            Intent::SetNotifications { enabled, preview, background, mobile_data } => {
                self.notify_set_prefs(enabled, preview, background, mobile_data);
                Ok(json!({}))
            }
            Intent::AllowNotifications => {
                self.notify_ask();
                Ok(json!({}))
            }
            Intent::TestNotificationResponse { key, reply_text } => {
                let response = match reply_text {
                    Some(text) => crate::notify::Response::Reply { key, text },
                    None => crate::notify::Response::Open { key },
                };
                self.notification_response(response).map_err(|code| match code {
                    "not_found" => IntentError::field("not_found", "key"),
                    code => IntentError::new(code),
                })
            }
            Intent::AcceptRequest { conversation_id } => self.accept_request(&conversation_id),
            Intent::DeclineRequest { conversation_id } => self.decline_request(&conversation_id),
            Intent::CancelRequest { conversation_id } => self.cancel_request(&conversation_id),
            Intent::SendRequest { nearby_id } => self.send_request(&nearby_id),
            Intent::AddById { friends_id } => {
                let audience = self.clients.get(&client).map(|c| c.audience.clone()).unwrap_or_default();
                self.add_by_id(&friends_id, &Strings::new(audience))
            }
            Intent::Block { conversation_id } => self.block(&conversation_id),
            Intent::Unblock { conversation_id } => self.unblock(&conversation_id),
            Intent::RemoveFriend { conversation_id, delete_history } => {
                self.remove_friend(&conversation_id, delete_history)
            }
            Intent::MarkVerified { conversation_id, comparison_code } => {
                self.mark_verified(&conversation_id, comparison_code.as_deref())
            }
            Intent::StartVisibility => {
                let deadline = self.start_visibility();
                Ok(json!({"deadline": szfriends_core::presentation::time::rfc3339(deadline)}))
            }
            Intent::StopVisibility => {
                self.stop_visibility();
                Ok(json!({}))
            }
            Intent::Subscribe { view, conversation_id, anchor, .. } => {
                let name = match view {
                    szfriends_core::intents::View::GroupConversation => "group_conversation".to_owned(),
                    szfriends_core::intents::View::ConversationPreview => "conversation_preview".to_owned(),
                    szfriends_core::intents::View::MyCode => "my_code".to_owned(),
                    _ => format!("{view:?}").to_lowercase(),
                };
                let view = ViewKind::from_name(&name).ok_or(IntentError::new("unavailable"))?;
                if view == ViewKind::GroupConversation && self.store.group_window(conversation_id.as_deref().unwrap_or_default(), super::facts::PAGE, anchor.as_deref()).is_err() {
                    return refused("not_found");
                }
                if view == ViewKind::Received && !self.capabilities.iter().any(|c| c == "received.folder") {
                    return Err(IntentError::field("invalid_field", "view"));
                }
                if matches!(view, ViewKind::Details | ViewKind::ConversationPreview | ViewKind::Compare)
                    && self
                        .store
                        .person_with_conversation(conversation_id.as_deref().unwrap_or_default())
                        .ok()
                        .flatten()
                        .is_none()
                {
                    return refused("not_found");
                }
                match (view, &conversation_id) {
                    (ViewKind::MyCode, _) => self.open_code(),
                    (ViewKind::Compare, Some(conversation)) => self.open_words(conversation),
                    _ => {}
                }
                let mut sub = Subscription::new(view, conversation_id);
                sub.highlight = anchor;
                let id = self.subscribe(client, sub).ok_or(IntentError::new("internal"))?;
                Ok(json!({"subscription": id}))
            }
            Intent::Unsubscribe { subscription } => {
                let removed = self.clients.get_mut(&client).and_then(|c| c.subscriptions.remove(&subscription));
                removed.map(|_| json!({})).ok_or(IntentError::field("not_found", "subscription"))
            }
            Intent::SetFilter { subscription, query } => {
                self.with_subscription(client, &subscription, |s| s.query = query)?;
                Ok(json!({}))
            }
            Intent::LoadEarlier { subscription } => {
                self.with_subscription(client, &subscription, |s| s.limit += super::facts::PAGE)?;
                Ok(json!({}))
            }
            Intent::OpenConversation { conversation_id, message_id } => {
                let _ = self
                    .store
                    .connection()
                    .execute("UPDATE friends SET unread_count = 0 WHERE conversation_id = ?1", [&conversation_id]);
                self.shown_by(client, &conversation_id);
                self.notify_read(&conversation_id);
                self.notify_remember(client);
                let mut subscription = Subscription::new(ViewKind::Conversation, Some(conversation_id.clone()));
                subscription.highlight = message_id;
                self.changed();
                let id = self.subscribe(client, subscription).ok_or(IntentError::new("internal"))?;
                if self.clients.get(&client).is_some_and(|c| c.audience.capabilities.contains("calls.direct")) {
                    self.schedule_reconsider_after(0.0);
                    self.reach_online();
                }
                Ok(json!({"subscription": id, "conversation_id": conversation_id}))
            }
            Intent::CreateGroup { title, conversation_ids, client_token, owner } => {
                self.create_group(title, conversation_ids, client_token, owner)
            }
            Intent::GroupMembers { group_id, offset } => self.group_members(group_id, offset),
            Intent::AnswerGroup { group_id, accept } => self.answer_group(group_id, accept),
            Intent::ChangeGroup { group_id, title, picture } => self.set_group(&group_id, title, picture),
            Intent::SendGroupMessage { group_id, text, mentions, client_token } => {
                self.send_group_message(group_id, text, client_token, &mentions)
            }
            Intent::SendMessage { conversation_id, text, client_token, attachments, .. } => {
                self.friend(&conversation_id)?;
                if attachments.is_empty() {
                    return self.send_text(&conversation_id, text, client_token);
                }
                let sent = self.queue_whole(&conversation_id, &client_token, |state, staged| {
                    state.queue_with_files(&conversation_id, text, client_token.clone(), &attachments, staged)
                })?;
                self.after_send(&conversation_id);
                Ok(sent)
            }
            Intent::SendFiles { conversation_id, files, client_token, .. } => {
                self.friend(&conversation_id)?;
                let sent = self.queue_whole(&conversation_id, &client_token, |state, staged| {
                    let base = unix_now();
                    state.offer_files(&conversation_id, &files, Some(client_token.clone()), staged)?;
                    if !staged.is_empty() && state.captions_go(&conversation_id) {
                        state.together(&conversation_id, staged, base, None);
                    }
                    Ok(json!({"transfer_ids": staged}))
                })?;
                self.after_send(&conversation_id);
                Ok(sent)
            }
            Intent::Resend { conversation_id, client_token, message } => {
                let reply = self.store.direct_send_reply(&conversation_id, &client_token)
                    .map_err(|_| IntentError::new("internal"))?;
                if let Some(reply) = reply {
                    let sent: Value = serde_json::from_str(&reply).map_err(|_| IntentError::new("internal"))?;
                    if message != sent.get("message_id").is_some() {
                        return refused("stale");
                    }
                    if !sent["transfer_ids"].is_array() {
                        return refused("internal");
                    }
                    return Ok(sent);
                }
                let entries = self.store.direct_send_entries(&conversation_id, &client_token)
                    .map_err(|_| IntentError::new("internal"))?;
                if entries.is_empty() || (!message && entries.iter().any(|entry| entry.kind == OutboxKind::Message)) {
                    return refused("stale");
                }
                let ids = |kind: OutboxKind| -> Vec<String> {
                    entries.iter().filter(|e| e.kind == kind).filter_map(|e| e.item_id.clone()).collect()
                };
                Ok(if message {
                    // A message with files only has no message entry; its first offer carries the token.
                    let message_id = ids(OutboxKind::Message).into_iter().next().unwrap_or_default();
                    let transfers = if message_id.is_empty() { ids(OutboxKind::Offer) } else { Vec::new() };
                    json!({"message_id": message_id, "transfer_ids": transfers})
                } else {
                    json!({"transfer_ids": ids(OutboxKind::Offer)})
                })
            }
            Intent::AcceptOffer { transfer_id } => {
                if self.accept_offer_aside(&transfer_id) {
                    self.taken_with_a_tap(client, &transfer_id);
                    Ok(json!({}))
                } else {
                    refused("stale")
                }
            }
            Intent::DeclineOffer { transfer_id } => {
                // Declined here although it reached another of our computers: this one answers for the profile.
                if matches!(self.store.transfer(&transfer_id), Ok(None)) {
                    let _ = self.store.adopt_synced_offer(&transfer_id);
                }
                self.accepting.remove(&transfer_id);
                let record = self.store.decline_transfer(&transfer_id).map_err(|_| IntentError::new("stale"))?;
                self.queue_answer(
                    &record.conversation_id,
                    json!({"frame": "offer_reply", "transfer_id": transfer_id, "accept": false}),
                );
                self.changed();
                Ok(json!({}))
            }
            Intent::CancelTransfer { transfer_id } => {
                // Get again or Get on a file whose bytes are not here: the copy stops (again.rs, device_files.rs).
                if self.cancel_again(&transfer_id) || self.cancel_fetch_from_device(&transfer_id) {
                    return Ok(json!({}));
                }
                if self.accepting.remove(&transfer_id) {
                    self.changed(); // not taken yet: it waits for an answer again
                    return Ok(json!({}));
                }
                let record = self.store.cancel_transfer(&transfer_id).map_err(|_| IntentError::new("stale"))?;
                for session in self.sessions.map.values_mut() {
                    session.senders.remove(&transfer_id);
                    session.receivers.remove(&transfer_id);
                    session.block_senders.remove(&transfer_id);
                    session.block_receivers.remove(&transfer_id);
                }
                self.queue_answer(&record.conversation_id, json!({"frame": "cancel", "transfer_id": transfer_id}));
                self.changed();
                Ok(json!({}))
            }
            Intent::CancelMessage { message_id } => {
                let conversation =
                    self.conversation_of_item(&message_id).ok_or(IntentError::field("not_found", "message_id"))?;
                self.store.cancel_message(&message_id, &conversation).map_err(|_| IntentError::new("stale"))?;
                self.changed();
                Ok(json!({}))
            }
            Intent::SetName { name } => {
                if !self.set_own_name(name.as_deref().unwrap_or_default()) {
                    return refused("internal");
                }
                // Friends and requests connected now hear the new name at once.
                self.profile_changed();
                Ok(json!({}))
            }
            Intent::SetAutoAccept { conversation_id, enabled } => {
                let mut person = self.friend(&conversation_id)?;
                person.auto_accept = enabled;
                self.files_switched(&person, enabled);
                self.store.save_person(&person).map_err(|_| IntentError::new("internal"))?;
                self.changed();
                Ok(json!({}))
            }
            Intent::SetReceivedFolder { path } => {
                use szfriends_core::intents::Wording;
                use szfriends_core::store::FolderRefusal;
                match self.store.set_received_folder(&path) {
                    Ok(()) => {}
                    Err(FolderRefusal::NotAbsolute) => return Err(IntentError::field("invalid_field", "path")),
                    Err(FolderRefusal::Missing) => {
                        let mut error = IntentError::new("file_missing").worded(Wording::ReceivedFolder);
                        error.details.insert("path".into(), json!(path));
                        return Err(error);
                    }
                    Err(FolderRefusal::NotAllowed) => {
                        return Err(IntentError::new("not_allowed").worded(Wording::ReceivedFolder))
                    }
                }
                self.changed();
                Ok(json!({}))
            }
            Intent::SearchMessages { query, conversation_id, group_id, include_groups, offset, limit } => {
                let scope = szfriends_core::store::HistoryScope {
                    conversation: conversation_id.as_deref(), group: group_id.as_deref(), include_groups, offset, translated: &[],
                };
                self.search(client, &query, scope, limit)
            }
            Intent::SetPicture { picture } => self.set_picture(&picture),
            Intent::AcceptKeyChange { conversation_id, comparison_code } => {
                self.accept_key_change(&conversation_id, comparison_code.as_deref())
            }
            Intent::RetryItem { item_id } => self.retry_item(&item_id),
            Intent::DismissBanner => self.dismiss_id_changed(),
            _ => refused("unavailable"),
        }
    }

    fn with_subscription(
        &mut self,
        client: u64,
        id: &str,
        change: impl FnOnce(&mut Subscription),
    ) -> Result<(), IntentError> {
        let subscription = self.clients.get_mut(&client).and_then(|c| c.subscriptions.get_mut(id));
        let subscription = subscription.ok_or(IntentError::field("not_found", "subscription"))?;
        change(subscription);
        self.changed();
        Ok(())
    }

    /// A friend messages and files may go to.
    /// Test builds' `send <friend> <path>` (`crate::netsim::control`): offers one file as the Send button does, so a
    /// check on a phone needs no file picker. The friend is a conversation id or identity key (hex), or a prefix of
    /// either, or their name; it must name exactly one friend.
    /// Test builds' commands from `crate::netsim::control`: what a person does with the app's buttons.
    #[cfg(feature = "netsim")]
    pub(super) fn netsim_service(&mut self, verb: &str, rest: &str) -> Result<String, String> {
        let failed = |e: IntentError| format!("{verb}: {e:?}");
        match verb {
            "send" => {
                let (who, path) = rest.split_once(char::is_whitespace).ok_or("send <friend> <path>")?;
                let person = self.netsim_person(who, Relation::Friend)?;
                // `random:<size>` (10MB, 500kB, or bytes): a file of random bytes made here, as a phone has no file
                // the app may read that a script could put there; staging copies it, so it goes again at once.
                let path = path.trim();
                let made = match path.strip_prefix("random:") {
                    Some(size) => Some(self.netsim_random_file(size)?),
                    None => None,
                };
                let source = made.clone().unwrap_or_else(|| Path::new(path).to_path_buf());
                let _ = self.store.begin_batch();
                let offered = self.offer_file(&person.conversation_id, &source, None, Some(new_identifier()));
                self.end_store_batch();
                if let Some(made) = made {
                    let _ = std::fs::remove_file(made);
                }
                let transfer = offered.map_err(failed)?;
                self.after_send(&person.conversation_id);
                Ok(format!("sending {transfer}"))
            }
            "nearby" => Ok(self
                .nearby_people()
                .iter()
                .map(|p| {
                    let name = p.name.as_deref().unwrap_or("?");
                    let id = p.nearby_id.as_deref().or(p.conversation_id.as_deref()).unwrap_or("?");
                    format!("{name} ({:?}, {id})", p.relation)
                })
                .collect::<Vec<_>>()
                .join("; ")),
            "request" => {
                let who = rest.to_lowercase();
                let found = self.nearby_people().into_iter().find(|p| {
                    p.nearby_id.is_some()
                        && (p.name.as_deref().is_some_and(|n| n.to_lowercase() == who)
                            || p.friends_id.as_deref().is_some_and(|f| f.to_lowercase() == who))
                });
                let nearby_id = found.and_then(|p| p.nearby_id).ok_or(format!("request: nobody nearby is {rest:?}"))?;
                self.send_request(&nearby_id).map_err(failed)?;
                Ok(format!("asked {rest}"))
            }
            "accept" => {
                let person = self.netsim_person(rest, Relation::IncomingRequest)?;
                self.accept_request(&person.conversation_id).map_err(failed)?;
                Ok(format!("accepted {}", person.name.as_deref().unwrap_or(rest)))
            }
            _ => {
                let frame: Value = serde_json::from_str(rest).map_err(|e| format!("intent: not JSON: {e}"))?;
                let context = Context { state: self, client: 0, capabilities: BTreeSet::new() };
                let intent = parse(&frame, &context).map_err(failed)?;
                self.act(0, intent).map(|answer| answer.to_string()).map_err(failed)
            }
        }
    }

    /// `<state dir>/netsim-<size>.bin`, `size` random bytes (`10MB`, `500kB` or a number).
    #[cfg(feature = "netsim")]
    fn netsim_random_file(&self, size: &str) -> Result<std::path::PathBuf, String> {
        let (number, unit) = size.split_at(size.find(|c: char| !c.is_ascii_digit()).unwrap_or(size.len()));
        let bytes = number.parse::<usize>().map_err(|_| format!("send: not a size: {size:?}"))?
            * match unit {
                "" | "B" => 1,
                "kB" | "KB" => 1_000,
                "MB" => 1_000_000,
                _ => return Err(format!("send: not a size: {size:?} (B, kB, MB)")),
            };
        let mut data = vec![0u8; bytes];
        for chunk in data.chunks_mut(1 << 16) {
            szfriends_crypto::random_bytes(chunk);
        }
        let path = self.store.state_dir().join(format!("netsim-{size}.bin"));
        std::fs::write(&path, data).map_err(|e| format!("send: {e}"))?;
        Ok(path)
    }

    /// The one person with `relation` whom `who` names: a conversation id or identity key (hex), or a prefix of
    /// either, or their name.
    #[cfg(feature = "netsim")]
    fn netsim_person(&self, who: &str, relation: Relation) -> Result<szfriends_core::store::Person, String> {
        let who = who.trim().to_lowercase();
        let named = |p: &szfriends_core::store::Person| {
            p.conversation_id.starts_with(&who)
                || p.identity_key.is_some_and(|k| super::hex(&k).starts_with(&who))
                || p.name.as_deref().is_some_and(|n| n.to_lowercase() == who)
        };
        let mut matches: Vec<_> = self.store.people_with_relation(relation).into_iter().filter(named).collect();
        match matches.len() {
            1 => Ok(matches.remove(0)),
            n => Err(format!("{n} people ({relation:?}) match {who:?}")),
        }
    }

    fn friend(&self, conversation_id: &str) -> Result<szfriends_core::store::Person, IntentError> {
        match self.store.person_with_conversation(conversation_id).ok().flatten() {
            Some(person) if person.relation == Relation::Friend => Ok(person),
            Some(_) => Err(IntentError::new("not_friends")),
            None => Err(IntentError::field("not_found", "conversation_id")),
        }
    }

    /// A message with files, queued for the caller to deliver: the words go with the first file, or after them all.
    fn queue_with_files(
        &mut self,
        conversation_id: &str,
        text: String,
        client_token: String,
        files: &[szfriends_core::intents::FileRef],
        staged: &mut Vec<String>,
    ) -> Answer {
        // Files attached with nothing typed are only the files, as send_files sends them: an empty message
        // would reach the friend as an empty bubble above them. message_id is then "" (PROTOCOL.md § Files).
        let base = unix_now();
        let caption = self.as_caption(conversation_id, &text).map(str::to_owned);
        let files_only = text.is_empty() || caption.is_some();
        self.offer_files(conversation_id, files, files_only.then(|| client_token.clone()), staged)?;
        if self.captions_go(conversation_id) {
            let quoted = caption.is_some().then(|| self.connects.quoting.take()).flatten();
            self.together(conversation_id, staged, base, caption.as_deref().map(|c| (c, quoted)));
        }
        let mut sent = json!({"message_id": ""});
        if !files_only {
            sent = self.queue_text(conversation_id, text, client_token)?;
        }
        sent["transfer_ids"] = json!(staged);
        Ok(sent)
    }

    /// The files of one press of Send, in their order; `staged` gets their transfer ids. The token is on the first
    /// offer: a retry of this press finds it (PROTOCOL.md § Intents).
    fn offer_files(
        &mut self,
        conversation_id: &str,
        files: &[szfriends_core::intents::FileRef],
        mut token: Option<String>,
        staged: &mut Vec<String>,
    ) -> Result<(), IntentError> {
        for file in files {
            let path = Path::new(&file.path);
            self.offer_file_tracked(conversation_id, path, file.display_name.as_deref(), token.take(), Some(&mut *staged))?;
        }
        Ok(())
    }

    /// All that one press of Send queues, or nothing: one store batch and one flush (ADR 0018 § 9.3), for the caller to
    /// deliver. Half of it would go without its words, and pressing Send again would find it already sent. `queue`
    /// names the files it staged as it goes.
    fn queue_whole(
        &mut self,
        conversation: &str,
        client_token: &str,
        queue: impl FnOnce(&mut Self, &mut Vec<String>) -> Answer,
    ) -> Answer {
        let quoting = self.connects.quoting.clone();
        let mut staged = Vec::new();
        let _ = self.store.begin_batch();
        let queued = match self.store.begin_part() {
            Ok(()) => {
                let queued = queue(self, &mut staged).and_then(|sent| {
                    self.store.keep_direct_send_reply(conversation, client_token, &sent.to_string())
                        .map_err(|_| IntentError::new("internal"))?;
                    Ok(sent)
                });
                let ended = self.store.end_part(queued.is_err().then_some(&staged[..]));
                queued.and_then(|sent| ended.map(|()| sent).map_err(|_| IntentError::new("internal")))
            }
            Err(_) => Err(IntentError::new("internal")),
        };
        if !self.end_store_batch() {
            self.connects.quoting = quoting;
            self.store.discard_uncommitted_outgoing(&staged);
            return refused("internal");
        }
        if queued.is_err() {
            self.connects.quoting = quoting;
        }
        queued
    }

    /// Stages one file and queues its offer; the transfer id. The caller delivers it, once all that goes with it is
    /// there.
    pub(super) fn offer_file(
        &mut self,
        conversation_id: &str,
        path: &Path,
        name: Option<&str>,
        token: Option<String>,
    ) -> Result<String, IntentError> {
        self.offer_file_tracked(conversation_id, path, name, token, None)
    }

    fn offer_file_tracked(
        &mut self,
        conversation_id: &str,
        path: &Path,
        name: Option<&str>,
        token: Option<String>,
        staged: Option<&mut Vec<String>>,
    ) -> Result<String, IntentError> {
        let record = self.store.stage_outgoing_file(path, name, conversation_id).map_err(|error| match error {
            szfriends_core::store::StoreError::FileMissing => IntentError::field("not_found", "path"),
            _ => IntentError::new("not_a_file"),
        })?;
        // A batch owns the snapshot even if its outbox write fails next.
        if let Some(staged) = staged {
            staged.push(record.transfer_id.clone());
        }
        let entry = outbox_entry(conversation_id, OutboxKind::Offer, Some(record.transfer_id.clone()), token);
        self.store.enqueue(&entry, None).map_err(|_| IntentError::new("internal"))?;
        // Its preview follows the offer once drawn (thumbnails.rs).
        self.make_thumbnail(&record.transfer_id);
        Ok(record.transfer_id)
    }

    /// A message to a friend, as send_message sends one (and a reply from a notification): queued, then delivered
    /// when a route is up.
    pub(crate) fn send_text(&mut self, conversation_id: &str, text: String, client_token: String) -> Answer {
        let sent = self.queue_text(conversation_id, text, client_token)?;
        self.after_send(conversation_id);
        Ok(sent)
    }

    /// As [`Self::send_text`], for the caller to deliver.
    pub(super) fn queue_text(&mut self, conversation_id: &str, text: String, client_token: String) -> Answer {
        self.queue_text_with(conversation_id, text, client_token, None)
    }

    pub(super) fn queue_linked_withdrawal(
        &mut self, conversation_id: &str, text: String, client_token: String, original: &str,
    ) -> Answer {
        self.queue_text_with(conversation_id, text, client_token, Some(original))
    }

    fn queue_text_with(
        &mut self, conversation_id: &str, text: String, client_token: String, withdrawal: Option<&str>,
    ) -> Answer {
        self.friend(conversation_id)?;
        let text = szfriends_core::store::apart::with_rule(self.store.connection(), conversation_id, text);
        let message_id = new_identifier();
        let now = unix_now();
        let item = Item {
            item_id: message_id.clone(),
            conversation_id: conversation_id.to_owned(),
            kind: ItemKind::Message,
            direction: Direction::Outgoing,
            text: Some(text),
            transfer_id: None,
            sent_at: now,
            received_at: now,
            via_assistant: false,
        };
        let entry = outbox_entry(conversation_id, OutboxKind::Message, Some(message_id.clone()), Some(client_token));
        if let Some(original) = withdrawal {
            self.store.enqueue_linked_withdrawal(&entry, &item, original).map_err(|error| match error {
                szfriends_core::store::StoreError::Stale => IntentError::new("stale"),
                _ => IntentError::new("internal"),
            })?;
        } else {
            self.store.enqueue(&entry, Some(&item)).map_err(|_| IntentError::new("internal"))?;
            if let Some(quoted) = self.connects.quoting.take() {
                let _ = szfriends_core::store::quotes::set(self.store.connection(), &message_id, &quoted);
            }
        }
        Ok(json!({"message_id": message_id, "transfer_ids": []}))
    }

    pub(super) fn after_send(&mut self, conversation_id: &str) {
        self.writes_in(conversation_id, 0);
        self.changed();
        self.deliver_to(conversation_id);
    }

    fn conversation_of_item(&self, item_id: &str) -> Option<String> {
        self.store
            .connection()
            .query_row("SELECT conversation_id FROM messages WHERE item_id = ?1", [item_id], |r| r.get(0))
            .ok()
    }
}

fn outbox_entry(
    conversation_id: &str,
    kind: OutboxKind,
    item_id: Option<String>,
    token: Option<String>,
) -> OutboxEntry {
    OutboxEntry {
        entry_id: new_identifier(),
        conversation_id: conversation_id.to_owned(),
        kind,
        state: OutboxState::Queued,
        created_at: unix_now(),
        queued_at: unix_now(),
        attempts: 0,
        item_id,
        client_token: token,
        failure_reason: None,
        payload: None,
    }
}
