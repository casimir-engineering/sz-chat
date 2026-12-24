//! Conversations and files on several computers (`SZFriendsSnapshotBuilder+Devices.m` § Conversations, § Files): the
//! You conversation's header and composer, a removed computer's read-only composer, You messages reaching every
//! computer, files another computer holds, and You files copying to the others.

use serde_json::{json, Map, Value};

use super::devices::YOU_ID;
use super::facts::{ItemFacts, ItemKind, PersonFacts};
use super::SnapshotBuilder;

pub(crate) fn percent_of(fraction: f64) -> i64 {
    ((fraction * 100.0).floor() as i64).clamp(0, 100)
}

impl SnapshotBuilder {
    pub(crate) fn is_you(&self, person: &PersonFacts) -> bool {
        person.conversation_id == YOU_ID
    }

    /// A conversation with what several computers change; without devices facts, as it is.
    pub(crate) fn conversation_with_devices(&self, conversation: Value, person: &PersonFacts) -> Value {
        let Some(facts) = &self.devices else { return conversation };
        let mut result = match conversation {
            Value::Object(map) => map,
            other => return other,
        };
        let s = &self.strings;
        let mut composer = match result.remove("composer") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if self.is_you(person) {
            let others = |key: &str, values: &[(&str, &str)]| self.you_others_text(facts, key, values);
            // How the other computers are connected, drawn after the subtitle as on the You row (ADR 0027 § 4).
            let (route, spoken_route) = self.you_route(facts);
            let mut spoken = others("you.header.accessibility", &[]);
            if let Some(said) = spoken_route {
                spoken = format!("{spoken}, {said}");
            }
            result.insert(
                "header".into(),
                json!({
                    "title": s.text("you.title"),
                    "subtitle": others("you.header.subtitle", &[]),
                    "route": route,
                    "avatar": self.own_avatar_for_you(person),
                    "details_available": false,
                    "accessibility_label": spoken,
                }),
            );
            result.insert("request".into(), Value::Null);
            composer.insert("placeholder".into(), json!(s.text("you.composer.placeholder")));
            // The note shows only while something here has not reached every computer yet.
            let waiting = result.get("items").and_then(Value::as_array).is_some_and(|items| {
                items.iter().any(|item| {
                    let message = item["status"]["state"] == "queued";
                    let file = item["kind"] == "transfer" && (item["state"] == "queued" || item["state"] == "sending");
                    item["direction"] == "out" && (message || file)
                })
            });
            let note = waiting.then(|| others("you.composer.note.waiting", &[("apps", &s.apps())]));
            composer.insert("note".into(), json!(note));
        }
        if facts.removed {
            // Chats stay readable; nothing is sent from here any more.
            composer.insert("visible".into(), json!(false));
            composer.insert("enabled".into(), json!(false));
            composer.insert("accepts_drops".into(), json!(false));
        }
        result.insert("composer".into(), Value::Object(composer));
        Value::Object(result)
    }

    /// An outgoing You message's status, or None when the conversation is not You.
    pub(crate) fn you_status(&self, item: &ItemFacts, person: &PersonFacts) -> Option<Value> {
        let facts = self.devices.as_ref()?;
        if !self.is_you(person) || !item.outgoing || item.kind != ItemKind::Message {
            return None;
        }
        let state = if facts.you_items_everywhere.contains(&item.item_id) { "delivered" } else { "queued" };
        Some(json!({"state": state, "label": self.you_others_text(facts, &format!("you.status.{state}"), &[])}))
    }

    pub(crate) fn copy_progress(&self, fraction: f64) -> Value {
        let percent = percent_of(fraction);
        let label = self.strings.text_with("transfer.progress.copying", &[("percent", &percent.to_string())]);
        json!({"fraction": percent as f64 / 100.0, "determinate": true, "accessibility_label": label})
    }

    /// You's words about the person's other computers: `key` with ".one" and the name of the only other one, else
    /// ".phone" on a phone (which calls them all devices), ".phones" once one of them is a phone or tablet, or `key`.
    pub(crate) fn you_others_key(&self, facts: &super::DevicesFacts, key: &str) -> (String, String) {
        let mut others = facts.computers.iter().filter(|c| !c.this_computer);
        if let (Some(only), None) = (others.next(), others.next()) {
            return (format!("{key}.one"), only.name.clone());
        }
        let phones = facts.computers.iter().any(|c| super::join_offer::phone_system_key(&c.system).is_some());
        let key = match (self.on_phone(), phones) {
            (true, _) => format!("{key}.phone"),
            (false, true) => format!("{key}.phones"),
            (false, false) => key.to_owned(),
        };
        (key, String::new())
    }

    /// `key` as [`Self::you_others_key`] picks it, with the other one's name as {device}.
    pub(crate) fn you_others_text(&self, facts: &super::DevicesFacts, key: &str, values: &[(&str, &str)]) -> String {
        let (key, device) = self.you_others_key(facts, key);
        let mut values = values.to_vec();
        values.push(("device", &device));
        self.strings.text_with(&key, &values)
    }

    /// A transfer item as several computers show it: a file on another computer, being fetched, or a You file copying.
    pub(crate) fn transfer_with_devices(
        &self,
        mut transfer: Map<String, Value>,
        item: &ItemFacts,
        person: &PersonFacts,
    ) -> Map<String, Value> {
        let Some(facts) = &self.devices else { return transfer };
        let s = &self.strings;
        let transfer_id = transfer.get("transfer_id").and_then(Value::as_str).unwrap_or("").to_owned();
        let file = facts.files.get(&transfer_id);
        let you = self.is_you(person) && item.outgoing;
        if file.is_none() && !you {
            return transfer;
        }
        let info = transfer.get("file").cloned().unwrap_or(Value::Null);
        let field = |key: &str| info[key].as_str().unwrap_or("").to_owned();
        // "{sender} sent" says "You sent" for the person's own file (one of theirs copying from another computer).
        let sender = if item.outgoing { s.text("you.title") } else { self.title_for_person(person) };
        let (name, kind, size) = (field("name"), field("kind_label"), field("size_label"));
        // The computer that has it, or for a You file here, where its words say it goes.
        let you_key = |key: &str| self.you_others_key(facts, key);
        let device = match file {
            Some(file) => file.device_name.clone(),
            None => you_key("you.transfer.status.delivered").1,
        };
        let apps = s.apps();
        let fraction = match file {
            Some(file) => file.fraction,
            None => facts.you_copying.get(&transfer_id).copied().unwrap_or(0.0),
        };
        let percent = percent_of(fraction).to_string();
        let values = [
            ("sender", sender.as_str()),
            ("file", name.as_str()),
            ("kind", kind.as_str()),
            ("size", size.as_str()),
            ("device", device.as_str()),
            ("apps", apps.as_str()),
            ("percent", percent.as_str()),
        ];
        let mut spoken_key = if item.outgoing { "devices.spoken.transfer.out" } else { "devices.spoken.transfer.in" };
        let mut progress = Value::Null;
        let mut actions = json!([self.action("cancel_transfer", s.text("static.cancel"), "link")]);
        let mut route = None;
        let mut note = None;
        let state = transfer.get("state").cloned().unwrap_or(Value::Null);
        let (state, status) = match file {
            // Here, changed since it was sent: it opens here, and the line says what changed rather than where else it is.
            _ if you && item.changed_since_sent && !file.is_some_and(|f| f.fetching) => {
                actions = transfer.get("actions").cloned().unwrap_or(json!([]));
                ("delivered", s.text("you.transfer.status.changed"))
            }
            // Not heard of for weeks: it may be erased or gone, so nothing is offered until it connects again.
            Some(file) if !file.fetching && file.away => {
                actions = json!([]);
                let last = s.time_label(file.last_seen_at.unwrap_or(facts.now), facts.now);
                let values = [("device", device.as_str()), ("last", last.as_str())];
                ("on_device", s.text_with("transfer.status.on_device.away", &values))
            }
            Some(file) if !file.fetching => {
                actions = json!([self.action("fetch_from_device", s.text("transfer.action.fetch"), "primary")]);
                ("on_device", s.text_with("transfer.status.on_device", &values))
            }
            Some(file) if file.holder_connected => {
                progress = self.copy_progress(fraction);
                spoken_key = "devices.spoken.transfer.fetching";
                // The route it comes by, as a friend's conversation header shows it, and on a slow route the time it
                // takes when one can be told (as a friend's transfer says it; no rate is measured for these copies).
                route = self.route_for_live_method(file.route);
                if s.estimate_bytes_per_second(0.0, file.route) > 0.0 {
                    let size = info["size_bytes"].as_u64().unwrap_or(0);
                    let remaining = size - size.min((fraction.clamp(0.0, 1.0) * size as f64) as u64);
                    note = s.transfer_estimate(remaining, 0.0, file.route);
                }
                ("fetching", s.text_with("transfer.status.fetching", &values))
            }
            Some(_) => {
                let key = if s.reaches_online() {
                    "transfer.status.fetch_waiting.online"
                } else {
                    "transfer.status.fetch_waiting"
                };
                ("fetching", s.text_with(key, &values))
            }
            // A You file that will not go keeps its own words.
            None if state == "failed" || state == "cancelled" => return transfer,
            None if facts.you_copying.contains_key(&transfer_id) => {
                progress = self.copy_progress(fraction);
                spoken_key = "you.transfer.spoken.sending";
                ("sending", s.text_with(&you_key("you.transfer.status.sending").0, &values))
            }
            None if facts.you_items_everywhere.contains(&item.item_id)
                || facts.you_items_listed.contains(&item.item_id) =>
            {
                // Every other computer lists it; each downloads it only when the person asks there (Download here).
                let held = facts.you_items_everywhere.contains(&item.item_id);
                // Nothing left to stop: Open and Show where the copy is here, else nothing.
                let here = item.local_path.as_deref().is_some_and(|p| !p.is_empty());
                actions = if here { transfer.get("actions").cloned().unwrap_or(json!([])) } else { json!([]) };
                let key = if held { "you.transfer.status.delivered" } else { "you.transfer.status.listed" };
                ("delivered", s.text_with(&you_key(key).0, &values))
            }
            None => {
                spoken_key = "you.transfer.spoken.queued";
                ("queued", s.text_with(&you_key("you.transfer.status.queued").0, &values))
            }
        };
        let spoken_key =
            if spoken_key == "you.transfer.spoken.sending" { you_key(spoken_key).0 } else { spoken_key.to_owned() };
        // Said inside a sentence, except where the template makes it a sentence of its own; the template ends it.
        let said = if spoken_key == "you.transfer.spoken.queued" { status.clone() } else { s.spoken_fragment(&status) };
        let said = said.strip_suffix('.').unwrap_or(&said).to_owned();
        let mut spoken_values = values.to_vec();
        spoken_values.push(("status", &said));
        transfer.insert("state".into(), json!(state));
        transfer.insert("status_label".into(), json!(status));
        transfer.insert("progress".into(), progress);
        transfer.insert("route_note".into(), json!(note));
        if let Some(route) = route {
            transfer.insert("route".into(), route);
        }
        transfer.insert("actions".into(), actions);
        transfer.insert("accessibility_label".into(), json!(s.text_with(&spoken_key, &spoken_values)));
        transfer
    }
}
