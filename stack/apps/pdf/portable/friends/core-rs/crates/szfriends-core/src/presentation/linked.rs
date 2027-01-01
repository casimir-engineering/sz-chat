//! A linked app's conversations and friend requests, drawn by the same code as people's: the row, the conversation
//! and the request card have the ordinary shapes, with what only these have added.

use serde_json::{json, Map, Value};

use super::avatar::Picture;
use super::facts::{
    ItemFacts, ItemKind, PersonFacts, Relation, RouteKind, RouteMethod, SearchHitFacts, TransferState,
};
use super::items::without_final_period;
use super::SnapshotBuilder;
use crate::store::quotes::own_words;

/// [`ItemFacts::event_kind`] of a line about a conversation that says its own text ("Mei added Leo").
pub const NOTICE: &str = "linked_notice";

/// What a photo, video, voice message or sticker without words is called.
pub fn linked_kind(kind: &str) -> Option<String> {
    super::catalog::english().get(format!("linked.said.{kind}").as_str()).map(|said| (*said).to_owned())
}

#[derive(Clone, Debug, Default)]
pub struct LinkedApp {
    pub id: String,
    pub name: String,
    pub source: String,
    pub icon: Option<String>,
    /// How links into the app begin, or empty.
    pub scheme: String,
    /// Its chats are neither translated nor listened to.
    pub no_ai: bool,
}

/// Among an item's actions: `edit_message` with a question first.
pub const RESEND: &str = "edit_message.resend";

#[derive(Clone, Debug, Default)]
pub struct LinkedChat {
    /// What the ordinary calls name it by.
    pub id: String,
    pub app: LinkedApp,
    pub title: String,
    pub picture: Option<String>,
    pub group: bool,
    pub can_send: bool,
    pub features: Vec<String>,
    pub member_count: Option<i64>,
    pub unread: i64,
    pub muted: bool,
    /// Until when, in milliseconds, if that ends by itself.
    pub muted_until: Option<i64>,
    /// As a person's ([`super::PersonFacts`]).
    pub muted_itself: bool,
    /// Until when by that switch alone, if it ends by itself.
    pub muted_itself_until: Option<i64>,
    pub folder_muted: Option<String>,
    pub always_notify: bool,
    pub mentioned: bool,
    /// The emoji one may react with, or "any"; null: the usual ones.
    pub reaction_choices: Value,
    /// How many seconds a message stays that is written here, or 0 for good.
    pub expires_s: i64,
    /// How long after its time an own message can be taken back there, or 0 without a limit.
    pub recall_ms: i64,
    /// Who writes there now, and whether they record a voice message.
    pub writes: Option<(String, bool)>,
    /// A picture that didn't come can be asked for again.
    pub loads: bool,
    /// The newest message's time in milliseconds, or 0.
    pub at: i64,
}

impl LinkedChat {
    /// Whether words between `||` stay covered there: always, unless its connector names styles and not hidden words. One
    /// from before, or an earlier bridge between, names neither.
    pub(super) fn covers(&self) -> bool {
        let has = |feature: &str| self.features.iter().any(|f| f == feature);
        has("hide") || !has("format")
    }
}

#[derive(Clone, Debug, Default)]
pub struct LinkedItem {
    pub facts: ItemFacts,
    pub sender: String,
    pub sender_id: String,
    pub sender_picture: Option<String>,
    /// Fields the item has besides the ordinary ones.
    pub more: Map<String, Value>,
    /// Actions besides the ordinary ones: (name, label).
    pub actions: Vec<(&'static str, String)>,
    /// The linked reply still looks pending, but there is nothing left to cancel.
    pub transfer_cancel_unavailable: bool,
    pub withdrawal_requested: bool,
    pub withdrawal_label: Option<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct LinkedRequest {
    pub id: String,
    pub app: LinkedApp,
    pub name: String,
    pub picture: Option<String>,
    pub text: String,
    pub at: i64,
    pub can_decline: bool,
    pub busy: bool,
    /// The action that failed: `accept` or `decline`, with `_unsure` when it may have worked.
    pub failed: Option<&'static str>,
    pub opened: Option<String>,
}

/// A message that a search found.
#[derive(Clone, Debug)]
pub struct LinkedHit {
    pub chat: LinkedChat,
    pub item_id: String,
    pub sender: String,
    pub text: String,
    pub outgoing: bool,
    pub at: i64,
    /// The words looked for, in lower case.
    pub words: Vec<String>,
}

/// Where `words` stand in `text`, as UTF-16 ranges.
fn matches(text: &str, words: &[String]) -> Vec<(usize, usize)> {
    let folded: Vec<(usize, char)> = text.char_indices().flat_map(|(at, c)| c.to_lowercase().map(move |l| (at, l))).collect();
    let units = |end: usize| text[..end].encode_utf16().count();
    let mut found = Vec::new();
    for word in words {
        let word: Vec<char> = word.chars().collect();
        if word.is_empty() {
            continue;
        }
        for (start, window) in folded.windows(word.len()).enumerate() {
            if window.iter().map(|(_, c)| *c).eq(word.iter().copied()) {
                let from = folded[start].0;
                let to = folded.get(start + word.len()).map_or(text.len(), |(at, _)| *at);
                found.push((units(from), units(to) - units(from)));
            }
        }
    }
    found
}

pub(super) fn picture(path: &Option<String>) -> Picture {
    path.clone().map_or(Picture::Placeholder, |path| Picture::Image { path })
}

pub(super) fn person(id: &str, name: &str, path: &Option<String>, can_send: bool) -> PersonFacts {
    PersonFacts {
        conversation_id: id.to_owned(),
        name: Some(name.to_owned()),
        picture: picture(path),
        relation: if can_send { Relation::Friend } else { Relation::Removed },
        route_kind: RouteKind::None,
        route_method: RouteMethod::None,
        linked: true,
        ..PersonFacts::default()
    }
}

/// `None`: the chat belongs to no app.
pub(super) fn app(app: &LinkedApp) -> Option<Value> {
    (!app.id.is_empty()).then(|| {
        let mut shown = json!({"id": app.id, "name": app.name, "source": app.source, "icon": app.icon});
        if app.no_ai {
            shown["ai"] = json!(false);
        }
        shown
    })
}
fn with_app(mut shown: Value, of: &LinkedApp) -> Value {
    if let Some(app) = app(of) {
        shown["app"] = app;
    }
    shown
}

impl SnapshotBuilder {
    fn linked_writes(&self, chat: &LinkedChat) -> Value {
        let Some((name, recording)) = chat.writes.as_ref().filter(|_| self.audience().has(super::PRESENCE)) else { return Value::Null };
        self.linked_presence(*recording, Some(name.as_str()).filter(|name| chat.group && !name.is_empty()))
    }

    /// The chat as a person, for the words that name one.
    pub fn linked_person(chat: &LinkedChat) -> PersonFacts {
        person(&chat.id, &chat.title, &chat.picture, chat.can_send)
    }

    pub fn linked_avatar(&self, path: &Option<String>, id: &str, name: &str) -> Value {
        self.avatar_for_picture(&picture(path), id, name)
    }

    /// A friend, or someone met, as [`Self::linked_avatar`] and the name in the lists show them.
    pub fn person_card(&self, person: &PersonFacts) -> Value {
        json!({"name": self.title_for_person(person), "self": false, "avatar": self.avatar_for_person(person)})
    }
    pub fn own_card(&self, profile: &super::facts::ProfileFacts) -> Value {
        let name = profile.name.as_deref().map(str::trim).filter(|name| !name.is_empty());
        let shown = name.map_or_else(|| self.strings.display_id(Some(&profile.friends_id)), str::to_owned);
        let avatar = self.avatar_for_picture(&profile.picture, &profile.friends_id, name.unwrap_or(&profile.friends_id));
        json!({"name": shown, "self": true, "avatar": avatar})
    }

    pub fn linked_recalled(&self, own: bool, first: &str) -> String {
        match own {
            true => self.strings.text("linked.recalled.out"),
            false => self.strings.text_with("linked.recalled.in", &[("first", first)]),
        }
    }
    /// Where a name would stand, for what somebody sent to the makers of the app.
    pub fn linked_feedback(&self) -> String {
        self.strings.text("linked.feedback")
    }
    /// Who wrote it gave no name and no Friends ID.
    pub fn linked_no_name(&self) -> String {
        self.strings.text("linked.no_name")
    }
    pub fn linked_recall_label(&self) -> String {
        self.strings.text("linked.recall")
    }
    /// What the store says of a group, in words: a message taken back reads as the same line as in any chat, and a
    /// client that has reactions, edits and taking back gets them the same way.
    pub fn finish_group(&self, group: &mut Value) {
        let Some(group) = group.as_object_mut() else { return };
        if let Some(by) = group.remove("gone_by") {
            let by = by.as_str().unwrap_or("");
            group.insert("preview".into(), json!(self.linked_recalled(by.is_empty(), by)));
        }
        let offered = group.remove("changes") == Some(json!(true)) && self.audience().has("chats.linked");
        let mut features = if offered { vec!["react", "recall", "edit"] } else { vec![] };
        if group.remove("may_change") == Some(json!(true)) {
            features.extend(["rename", "picture"]);
        }
        // An invitation is answered instead.
        if group.get("state").is_some_and(|state| state != "invited") {
            features.push("delete");
        }
        if !features.is_empty() {
            group.insert("features".into(), json!(features));
        }
        for message in group.get_mut("messages").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(message) = message.as_object_mut() else { continue };
            let own = message["outgoing"] == true;
            // Somebody came or went.
            if message.remove("event").is_some() {
                continue;
            }
            if message.remove("gone").is_some() {
                let text = self.linked_recalled(own, message["sender"].as_str().unwrap_or(""));
                message.insert("kind".into(), json!("event"));
                message.insert("label".into(), json!(text));
                message.insert("text".into(), json!(text));
            } else {
                message.insert("kind".into(), json!("message"));
                if offered && own {
                    let edit = Value::Object(self.action("edit_message", self.linked_edit_label(), "link"));
                    message.insert("actions".into(), json!([self.recall_action(false), edit]));
                }
            }
        }
    }

    /// A group's message with a file, drawn as the same file is in any chat. `more`: the fields of its own.
    pub fn group_file(&self, message: &mut Value, facts: &ItemFacts, sender: &str, more: Value) {
        let from = person("", sender, &None, true);
        let mut drawn = self.transfer_item(facts, &from);
        let Some(message) = message.as_object_mut() else { return };
        let mut actions = drawn.remove("actions").and_then(|a| a.as_array().cloned()).unwrap_or_default();
        // Its author's own: taken back like any message, but its words stay.
        if message.get("actions").is_some_and(|a| a.as_array().is_some_and(|a| !a.is_empty())) {
            actions.push(self.recall_action(true));
        }
        message.insert("kind".into(), json!("transfer"));
        message.insert("actions".into(), Value::Array(actions));
        let state = if facts.state() == TransferState::Delivered { json!("sent") } else { drawn["state"].clone() };
        message.insert("transfer_state".into(), state);
        message.insert("transfer_label".into(), drawn["status_label"].clone());
        for name in ["file", "thumbnail", "progress", "meta_label", "time_label", "accessibility_label"] {
            message.insert(name.into(), drawn.remove(name).unwrap_or_default());
        }
        message.extend(more.as_object().cloned().unwrap_or_default());
    }

    /// Delete for everyone, with what to ask first: a file saved elsewhere stays where it is.
    pub(crate) fn recall_action(&self, file: bool) -> Value {
        let body = if file { "recall.confirm.body.file" } else { "recall.confirm.body" };
        let mut action = self.action("recall_message", self.linked_recall_label(), "link");
        let confirm = self.confirm("recall.confirm.title", body, "recall.confirm.button", &[], true);
        action.insert("confirm".into(), confirm);
        Value::Object(action)
    }
    /// Edit where that is taking back and sending anew, with what to ask first.
    fn resend_action(&self) -> Value {
        let mut action = self.action("edit_message", self.linked_edit_label(), "link");
        let confirm = self.confirm("resend.confirm.title", "resend.confirm.body", "resend.confirm.button", &[], false);
        action.insert("confirm".into(), confirm);
        Value::Object(action)
    }
    pub fn linked_edit_label(&self) -> String {
        self.strings.text("linked.edit")
    }

    /// The words that go with a shared link: `open`, `open.failed`, `get`, and what became of asking the app for one.
    pub fn linked_card(&self, what: &str, app: &str) -> String {
        self.strings.text_with(&format!("linked.card.{what}"), &[("app", app)])
    }
    /// A picture that is still on its way, or will not come.
    pub fn linked_coming(&self, what: &str, app: &str) -> String {
        self.strings.text_with(&format!("linked.coming.{what}"), &[("app", app)])
    }
    fn card_said(&self, card: &Value) -> String {
        let title = card["title"].as_str().unwrap_or("");
        match card["kind"].as_str() {
            Some(kind @ ("link" | "place" | "contact")) => {
                self.strings.text_with(&format!("linked.said.card.{kind}"), &[("title", title)])
            }
            _ => title.to_owned(),
        }
    }

    /// What an item says in a line: its words without what it answers, or what kind of file it is.
    pub fn linked_said(&self, item: &LinkedItem) -> String {
        let text = item.facts.text.clone().unwrap_or_default();
        if let Some(card) = item.more.get("card") {
            return card["caption"].as_str().map_or_else(|| self.card_said(card), str::to_owned);
        }
        if item.facts.kind == ItemKind::Transfer {
            if let Some(caption) = item.more.get("caption").and_then(Value::as_str) {
                return caption.to_owned();
            }
            if item.more.contains_key("sticker") {
                return self.strings.text("linked.said.sticker");
            }
            return match item.more.get("media").and_then(Value::as_str) {
                Some(kind @ ("photo" | "video" | "voice")) => self.strings.text(&format!("linked.said.{kind}")),
                _ => item.facts.file_name.clone().unwrap_or_default(),
            };
        }
        match item.more.contains_key("quote") {
            true => text.split_once("\n\n").map_or(text.clone(), |(_, body)| body.to_owned()),
            false => own_words(&text).to_owned(),
        }
    }

    pub fn linked_results(&self, hits: &[LinkedHit], more: bool, now: f64) -> Value {
        let s = &self.strings;
        let results: Vec<Value> = hits
            .iter()
            .filter_map(|hit| {
                let text = own_words(&hit.text);
                let match_ranges = matches(text, &hit.words);
                if match_ranges.is_empty() && text.len() < hit.text.len() {
                    return None; // only the words it answers match
                }
                let sender = if hit.outgoing {
                    s.text("search.sender.you")
                } else if hit.sender.is_empty() {
                    hit.chat.title.clone()
                } else {
                    hit.sender.clone()
                };
                let facts = SearchHitFacts {
                    conversation_id: hit.chat.id.clone(),
                    item_id: hit.item_id.clone(),
                    sent_at: hit.at as f64 / 1000.0,
                    outgoing: hit.outgoing,
                    text: text.to_owned(),
                    match_ranges,
                };
                Some(with_app(json!({
                    "conversation_id": hit.chat.id,
                    "message_id": hit.item_id,
                    "conversation_title": hit.chat.title,
                    "avatar": self.linked_avatar(&hit.chat.picture, &hit.chat.id, &hit.chat.title),
                    "sender_label": sender,
                    "time_label": s.time_label(facts.sent_at, now),
                    "timestamp_ms": hit.at,
                    "excerpt": self.excerpt(&facts, hit.chat.covers()),
                }), &hit.chat.app))
            })
            .collect();
        let empty = results.is_empty().then(|| s.text("search.empty"));
        json!({"results": results, "more": more, "empty_label": empty})
    }

    pub fn linked_row(&self, chat: &LinkedChat, newest: Option<&LinkedItem>, now: f64) -> Value {
        let s = &self.strings;
        let from = match newest {
            Some(item) if chat.group && !item.sender.is_empty() => {
                person(&item.sender_id, &item.sender, &None, true)
            }
            _ => person(&chat.id, &chat.title, &chat.picture, true),
        };
        let notice = newest.filter(|item| item.facts.event_kind.as_deref() == Some(NOTICE));
        let (subtitle, said) = match (notice.and_then(|item| item.facts.text.clone()), newest) {
            (Some(text), _) => (text.clone(), text),
            (None, Some(item)) => {
                let facts = ItemFacts {
                    kind: ItemKind::Message,
                    text: Some(self.linked_said(item)),
                    transfer_id: None,
                    transfer_state: None,
                    ..item.facts.clone()
                };
                let shown = self.preview(Some(&facts), &from, None);
                (shown.visual, shown.spoken)
            }
            (None, None) => {
                let text = s.text("linked.row.no_messages");
                (text.clone(), text)
            }
        };
        let time = if chat.at > 0 { json!(s.time_label(chat.at as f64 / 1000.0, now)) } else { Value::Null };
        let mut spoken = vec![chat.title.clone(), said];
        if chat.unread > 0 {
            spoken.push(s.text("list.spoken.unread"));
        }
        let takes = chat.can_send && chat.features.iter().any(|f| f == "photo" || f == "file") && self.rows_take_files();
        let mut row = json!({
            "conversation_id": chat.id,
            "avatar": self.avatar_for_picture(&picture(&chat.picture), &chat.id, &chat.title),
            "title": chat.title,
            "subtitle": subtitle,
            "time_label": time,
            "timestamp_ms": chat.at,
            "route": self.route_for_kind(RouteKind::None, RouteMethod::None),
            "unread": chat.unread > 0,
            "unread_count": chat.unread,
            "waiting": Value::Null,
            "blocked": false,
            "id_confirmed": false,
            "id_confirmed_label": Value::Null,
            "style": "normal",
            "drop_label": takes.then(|| s.text_with("list.drop", &[("first", &chat.title)])),
            "drop_refusal": Value::Null,
            "accessibility_label": spoken.join(", "),
            "actions": [],
            "group": chat.group,
            "can_send": chat.can_send,
            "muted": chat.muted,
            "muted_until_ms": chat.muted_until,
            "mentioned": chat.mentioned,
        });
        super::folder_mute(&mut row, chat.muted_itself, chat.muted_itself_until, &chat.folder_muted, chat.always_notify);
        // As in the list for people.
        let writes = self.linked_writes(chat);
        if !writes.is_null() {
            row["presence"] = writes;
        }
        if let Some(state) = newest.and_then(|item| super::newest::newest_linked_state(&item.facts)) {
            row["newest_state"] = json!(state);
        }
        with_app(row, &chat.app)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn linked_conversation(
        &self,
        chat: &LinkedChat,
        items: &[LinkedItem],
        has_earlier: bool,
        has_later: bool,
        highlight: Option<&str>,
        waiting_elsewhere: i64,
        now: f64,
    ) -> Value {
        let this = person(&chat.id, &chat.title, &chat.picture, chat.can_send);
        let mut data = self.build_conversation(&this, &[], has_earlier, None, waiting_elsewhere, now);
        let friend = person(&chat.id, &chat.title, &chat.picture, true);
        let senders: Vec<PersonFacts> = items
            .iter()
            .map(|item| match chat.group && !item.sender.is_empty() {
                true => person(&item.sender_id, &item.sender, &None, true),
                false => friend.clone(),
            })
            .collect();
        let index: std::collections::HashMap<&str, usize> =
            items.iter().enumerate().map(|(i, item)| (item.facts.item_id.as_str(), i)).collect();
        let from = |facts: &ItemFacts| index.get(facts.item_id.as_str()).map_or(&friend, |i| &senders[*i]);
        let facts: Vec<&ItemFacts> = items.iter().map(|item| &item.facts).collect();
        let mut rendered = self.items_from(&from, facts, highlight, now);
        for entry in &mut rendered {
            let Some(item) = entry["item_id"].as_str().and_then(|id| index.get(id)).map(|i| &items[*i]) else {
                continue;
            };
            if chat.group && !item.facts.outgoing && entry["kind"] != "event" && !item.sender.is_empty() {
                entry["sender"] = json!(item.sender);
                entry["sender_id"] = json!(item.sender_id);
                entry["sender_avatar"] =
                    self.avatar_for_picture(&picture(&item.sender_picture), &item.sender, &item.sender);
            }
            for (name, value) in &item.more {
                entry[name.as_str()] = value.clone();
            }
            let card = item.more.get("card");
            if card.is_some() || item.more.contains_key("sticker") {
                let said = match card.filter(|card| card["caption"].is_string()) {
                    Some(card) => format!("{}, {}", self.linked_said(item), self.card_said(card)),
                    None => self.linked_said(item),
                };
                let own = item.facts.outgoing;
                entry["accessibility_label"] =
                    if own { json!(said) } else { json!(format!("{}: {said}", from(&item.facts).name.as_deref().unwrap_or(""))) };
            }
            if let Some(key) = item.withdrawal_label {
                let label = self.strings.text(key);
                if item.facts.kind == ItemKind::Transfer {
                    entry["status_label"] = json!(label);
                } else if let Some(status) = entry["status"].as_object_mut() {
                    status.insert("label".into(), json!(label));
                }
                entry["accessibility_label"] = json!(format!("{}, {label}", self.linked_said(item)));
            }
            if let Some(actions) = entry["actions"].as_array_mut() {
                if item.withdrawal_requested {
                    actions.retain(|action| !matches!(action["action"].as_str(), Some("retry_item" | "cancel_message" | "cancel_transfer")));
                }
                if item.transfer_cancel_unavailable {
                    actions.retain(|action| action["action"] != "cancel_transfer");
                }
                actions.extend(
                    item.actions.iter().map(|(name, label)| match *name {
                        "recall_message" => self.recall_action(item.facts.kind == ItemKind::Transfer),
                        RESEND => self.resend_action(),
                        name => Value::Object(self.action(name, label.clone(), "link")),
                    }),
                );
            }
        }
        let shown = rendered.iter().any(|item| item["highlighted"] == true);
        data["highlight_item_id"] = if shown { json!(highlight) } else { Value::Null };
        data["items"] = Value::Array(rendered);
        if has_later {
            data["has_later"] = json!(true);
        }
        data["header"]["details_available"] = json!(false);
        data["header"]["accessibility_label"] = json!(chat.title);
        data["composer"]["note"] = Value::Null;
        if !chat.features.iter().any(|f| f == "photo" || f == "file") {
            data["composer"]["accepts_drops"] = json!(false);
        }
        data["group"] = json!(chat.group);
        data["member_count"] = json!(chat.member_count);
        data["muted"] = json!(chat.muted);
        data["muted_until_ms"] = json!(chat.muted_until);
        super::folder_mute(&mut data, chat.muted_itself, chat.muted_itself_until, &chat.folder_muted, chat.always_notify);
        data["features"] = json!(chat.features);
        if !chat.reaction_choices.is_null() {
            data["reaction_choices"] = chat.reaction_choices.clone();
        }
        data["presence"] = self.linked_writes(chat);
        if chat.expires_s > 0 {
            data["expires_s"] = json!(chat.expires_s);
        }
        with_app(data, &chat.app)
    }

    /// The line on top of a chat whose older messages may be missing.
    pub fn linked_older(&self) -> Value {
        let text = self.strings.text("linked.older");
        json!({"kind":"event","item_id":"older_messages","text":text,"label":text,"time_label":Value::Null,
            "highlighted":false,"accessibility_label":text})
    }

    pub fn linked_request_row(&self, request: &LinkedRequest, now: f64) -> Value {
        let s = &self.strings;
        let subtitle = self.linked_request_error(request).unwrap_or_else(|| self.linked_request_subtitle(request));
        let said = without_final_period(&subtitle);
        let waiting = s.text("list.waiting");
        json!({
            "conversation_id": request.id,
            "avatar": self.avatar_for_picture(&picture(&request.picture), &request.id, &request.name),
            "title": request.name,
            "subtitle": subtitle,
            "time_label": s.time_label(request.at as f64 / 1000.0, now),
            "timestamp_ms": request.at,
            "route": self.route_for_kind(RouteKind::None, RouteMethod::None),
            "unread": false,
            "waiting": {"kind": "request", "label": waiting},
            "request_direction": "incoming",
            "unconfirmed_answer": false,
            "blocked": false,
            "id_confirmed": false,
            "id_confirmed_label": Value::Null,
            "style": "normal",
            "drop_label": Value::Null,
            "drop_refusal": Value::Null,
            "accessibility_label": format!("{}, {said}, {}", request.name, s.text("list.spoken.waiting")),
            "actions": self.linked_request_actions(request),
            "app": app(&request.app),
        })
    }

    pub fn linked_request_subtitle(&self, request: &LinkedRequest) -> String {
        self.strings.text_with("linked.request.subtitle", &[("app", &request.app.name)])
    }

    /// What became of the last Accept or Decline, when the request is still there.
    fn linked_request_error(&self, request: &LinkedRequest) -> Option<String> {
        let key = format!("linked.request.failed.{}", request.failed?);
        Some(self.strings.text_with(&key, &[("app", request.app.name.as_str())]))
    }

    /// Why there is no chat with somebody yet: `failed` or `gone`.
    pub fn linked_start_error(&self, why: &str, app: &str, first: &str) -> String {
        self.strings.text_with(&format!("linked.start.{why}"), &[("app", app), ("first", first)])
    }

    fn linked_request_actions(&self, request: &LinkedRequest) -> Vec<Value> {
        let s = &self.strings;
        if request.busy || request.opened.is_some() {
            return Vec::new();
        }
        let mut actions = vec![Value::Object(self.action("accept_request", s.text("action.accept"), "primary"))];
        if request.can_decline {
            actions.push(Value::Object(self.action("decline_request", s.text("action.decline"), "secondary")));
        }
        actions
    }

    pub fn linked_request_view(&self, request: &LinkedRequest, waiting_elsewhere: i64, now: f64) -> Value {
        let s = &self.strings;
        let this = person(&request.id, &request.name, &request.picture, false);
        let mut data = self.build_conversation(&this, &[], false, None, waiting_elsewhere, now);
        let values = [("app", request.app.name.as_str()), ("first", request.name.as_str())];
        data["header"]["details_available"] = json!(false);
        data["header"]["subtitle"] = Value::Null;
        data["composer"]["visible"] = json!(false);
        data["composer"]["note"] = Value::Null;
        data["app"] = json!(app(&request.app));
        data["open_conversation_id"] = json!(request.opened);
        data["request"] = json!({
            "direction": "incoming",
            "avatar": self.avatar_for_picture(&picture(&request.picture), &request.id, &request.name),
            "title": request.name,
            "subtitle": self.linked_request_subtitle(request),
            "text": request.text,
            "code_prompt": Value::Null,
            "comparison_code": Value::Null,
            "comparison_code_accessibility_label": Value::Null,
            "actions": self.linked_request_actions(request),
            "busy": request.busy,
            "error": self.linked_request_error(request),
            "footnote": s.text_with("linked.request.footnote", &values),
        });
        data
    }

    /// Ordinary rows, newest first, with a linked app's among them by time. Neither list's own order changes.
    pub fn with_linked_rows(&self, rows: Vec<Value>, linked: Vec<Value>) -> Vec<Value> {
        let at = |row: &Value| row["timestamp_ms"].as_i64().unwrap_or(0);
        let mut all = Vec::with_capacity(rows.len() + linked.len());
        let mut linked = linked.into_iter().peekable();
        for row in rows {
            while linked.peek().is_some_and(|next| at(next) > at(&row)) {
                all.extend(linked.next());
            }
            all.push(row);
        }
        all.extend(linked);
        all
    }
}
