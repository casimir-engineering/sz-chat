//! Transfer items (`transferItem:` and its helpers in `SZFriendsSnapshotBuilder+Items.m`): one file offer and its
//! whole life. Estimates appear only on slow routes, where the person may prefer to wait for a faster one.

use serde_json::{json, Map, Value};

use super::facts::{failure, BoostDevice, BoostStage, ItemFacts, PersonFacts, Relation, StaysOnline, TransferState};
use super::items::without_final_period;
use super::mentions::{key_string, mention_name};
use super::strings::path_extension;
use super::SnapshotBuilder;
use crate::store::SavedPlace;

pub(crate) fn transfer_state_name(state: TransferState) -> &'static str {
    match state {
        TransferState::Queued => "queued",
        TransferState::Offered => "offered",
        TransferState::WaitingForYou => "waiting_for_you",
        TransferState::Sending => "sending",
        TransferState::Receiving => "receiving",
        TransferState::Delivered => "delivered",
        TransferState::Received => "received",
        TransferState::Declined => "declined",
        TransferState::Cancelled => "cancelled",
        TransferState::Failed => "failed",
    }
}

fn non_empty(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !t.is_empty())
}

/// It is a download that failed, not something the person tried to send.
pub(super) fn not_downloaded(item: &ItemFacts) -> bool {
    matches!(item.failure_reason.as_deref(), Some(failure::GONE | failure::TOO_BIG | failure::NOT_FETCHED))
}

impl SnapshotBuilder {
    /// Open (for a format this app opens; `*` among the formats is every one, a phone app that opens any file with the
    /// app the phone has for it), Locate on a phone that shows files (`files.locate`) and Show in Finder (a phone's
    /// Share…), for a file that is on this computer.
    fn file_actions(&self, item: &ItemFacts) -> Vec<Value> {
        let s = &self.strings;
        let mut actions = Vec::new();
        let extension = non_empty(item.file_extension.as_deref())
            .map(str::to_owned)
            .unwrap_or_else(|| path_extension(item.file_name.as_deref().unwrap_or("")))
            .to_lowercase();
        let formats = &self.audience().open_formats;
        if formats.contains("*") || formats.contains(&extension) {
            let mut open = self.action("open_file", s.text("action.open"), "link");
            open.insert("path".into(), json!(item.local_path));
            actions.push(Value::Object(open));
        }
        // Isolated clients render received files in process. No external share or reveal.
        if self.audience().has("files.private") {
            return actions;
        }
        // A phone app that shows files (`files.locate`): Locate, the file among the person's files, before Share….
        if self.on_phone() && self.audience().has("files.locate") {
            let mut locate = self.action("locate_file", s.text("action.locate"), "link");
            locate.insert("path".into(), json!(item.local_path));
            actions.push(Value::Object(locate));
        }
        let mut show = self.action("show_file", self.show_file_label(), "link");
        show.insert("path".into(), json!(item.local_path));
        actions.push(Value::Object(show));
        actions
    }

    /// ADR 0019: the question is shown only by views that declared `transfers.boost`, which know its two actions.
    pub(crate) fn asks_boost(&self, item: &ItemFacts) -> bool {
        item.boost.stage == BoostStage::Asking && self.audience().has("transfers.boost")
    }

    /// The Wi-Fi Direct boost's words for the transfer's note (ADR 0019 § 3 and § 4), or `None` to keep the usual note.
    fn boost_note(&self, item: &ItemFacts, first: &str) -> Option<String> {
        let s = &self.strings;
        let boost = &item.boost;
        // A computer is a computer, never "Mac", in words every app shares (the catalog's rule).
        let device = s.text(match boost.device {
            BoostDevice::Phone => "transfer.boost.device.phone",
            BoostDevice::Mac | BoostDevice::Computer => "transfer.boost.device.computer",
        });
        let network = match boost.network.as_deref().filter(|n| !n.is_empty()) {
            Some(name) => s.text_with("transfer.boost.network", &[("name", name)]),
            None => s.text("transfer.boost.your_wifi"),
        };
        let values = [("first", first), ("device", device.as_str()), ("network", network.as_str())];
        match boost.stage {
            BoostStage::None => None,
            BoostStage::Asking if self.asks_boost(item) => {
                let slow = s.duration_label(boost.bluetooth_seconds);
                let fast = s.duration_label(boost.direct_seconds);
                let mut with_times = values.to_vec();
                with_times.extend([("slow", slow.as_str()), ("fast", fast.as_str())]);
                // A phone on mobile data is the only device the owner's rule lets leave its Wi-Fi (ADR 0022).
                let key = match boost.stays_online {
                    Some(StaysOnline::Mobile) => "transfer.boost.ask.mobile",
                    _ => "transfer.boost.ask",
                };
                let text = s.text_with(key, &with_times);
                Some(if boost.system_asks_too {
                    s.text_with("transfer.boost.ask.join", &[("text", &text)])
                } else {
                    text
                })
            }
            BoostStage::Asking => None,
            BoostStage::Connecting => Some(s.text_with("transfer.boost.connecting", &values)),
            BoostStage::Direct => Some(match (boost.leaves_wifi, boost.stays_online) {
                (false, _) => s.text("transfer.boost.direct"),
                (true, Some(StaysOnline::Mobile)) => s.text_with("transfer.boost.direct.mobile", &values),
                (true, Some(StaysOnline::Ethernet)) => s.text_with("transfer.boost.direct.ethernet", &values),
                (true, None) => s.text_with("transfer.boost.direct.away", &values),
            }),
            BoostStage::Rejoining => Some(s.text_with("transfer.boost.rejoining", &values)),
            BoostStage::RejoinFailed => {
                let place = s.text(if boost.device == BoostDevice::Mac {
                    "transfer.boost.place.menu"
                } else {
                    "transfer.boost.place.computer"
                });
                let mut with_place = values.to_vec();
                with_place.push(("place", place.as_str()));
                Some(s.text_with("transfer.boost.rejoin_failed", &with_place))
            }
        }
    }

    fn transfer_actions(&self, item: &ItemFacts, person: &PersonFacts) -> Vec<Value> {
        let s = &self.strings;
        // A file this person sent from another of their computers, copied here: here to open, nothing to send.
        if item.outgoing && non_empty(item.local_path.as_deref()).is_some() {
            return self.file_actions(item);
        }
        let mut actions = Vec::new();
        match item.state() {
            TransferState::WaitingForYou if person.linked => {
                actions.push(Value::Object(self.action("accept_offer", s.text("linked.transfer.get"), "primary")));
            }
            TransferState::Failed if person.linked && not_downloaded(item) => {
                if item.failure_reason.as_deref() == Some(failure::NOT_FETCHED) {
                    actions.push(Value::Object(self.action("accept_offer", s.text("action.try_again"), "link")));
                }
            }
            TransferState::WaitingForYou => {
                actions.push(Value::Object(self.action("accept_offer", s.text("action.accept"), "primary")));
                actions.push(Value::Object(self.action("decline_offer", s.text("action.decline"), "secondary")));
            }
            TransferState::Queued | TransferState::Offered | TransferState::Sending | TransferState::Receiving => {
                if self.asks_boost(item) {
                    actions.push(Value::Object(self.action("boost_transfer", s.text("transfer.boost.go"), "primary")));
                    actions.push(Value::Object(self.action(
                        "skip_boost",
                        s.text("transfer.boost.not_now"),
                        "secondary",
                    )));
                }
                if !item.mailbox_commit_possible {
                    actions.push(Value::Object(self.action("cancel_transfer", s.text("static.cancel"), "link")));
                }
            }
            TransferState::Received if non_empty(item.local_path.as_deref()).is_some() => {
                actions.extend(self.file_actions(item));
            }
            TransferState::Failed => {
                // An incoming file can be fetched again only when its bytes arrived damaged.
                let retry = item.outgoing || item.failure_reason.as_deref() == Some(failure::DIGEST_MISMATCH);
                if retry && self.can_retry(item.failure_reason.as_deref(), person) {
                    actions.push(Value::Object(self.action("retry_item", s.text("action.try_again"), "link")));
                }
            }
            _ => {}
        }
        // Someone who sent a file through a link and is not a friend: Add, as a mention of them would offer it.
        let addable = person.link_contact && person.relation == Relation::Removed && !item.outgoing;
        if let (true, Some(key), Some(id)) = (addable, person.identity_key, non_empty(person.friends_id.as_deref())) {
            let first = self.first_name_for_person(person);
            let mut add =
                self.action("add_from_mention", s.text_with("transfer.action.add", &[("first", &first)]), "link");
            add.insert("friends_id".into(), json!(id));
            add.insert("identity_key".into(), json!(key_string(&key)));
            add.insert("name".into(), json!(mention_name(person.name.as_deref(), Some(id))));
            actions.push(Value::Object(add));
        }
        actions
    }

    /// PROTOCOL.md transfer thumbnail: the PNG views load in place of the type icon, or null.
    fn thumbnail(&self, item: &ItemFacts) -> Value {
        // An empty path keeps a photo's place while its picture is on the way.
        match item.thumbnail_path.as_deref() {
            Some(path) if item.thumbnail_width > 0 && item.thumbnail_height > 0 => json!({
                "path": path,
                "width": item.thumbnail_width,
                "height": item.thumbnail_height,
                "source": if item.thumbnail_from_sender { "sender" } else { "local" },
            }),
            _ => Value::Null,
        }
    }

    pub(crate) fn transfer_item(&self, item: &ItemFacts, person: &PersonFacts) -> Map<String, Value> {
        let s = &self.strings;
        let name = item.file_name.clone().unwrap_or_default();
        let kind_label = s.kind_label(&name, item.file_extension.as_deref());
        let size = s.size_label(item.file_size);
        let state = item.state();
        let automatic = item.accepted_automatically && !item.outgoing;
        let moving = matches!(state, TransferState::Sending | TransferState::Receiving);
        let waiting = matches!(state, TransferState::WaitingForYou | TransferState::Offered);
        let remaining = item.file_size.saturating_sub(item.bytes_done);
        // Floor, so the bar and the percentage never claim 100% before the digest has been checked.
        let percent = if item.file_size > 0 {
            ((item.bytes_done as f64 * 100.0 / item.file_size as f64).floor() as i64).min(100)
        } else {
            0
        };
        // No time left while waiting or at a trickle: hours of it say nothing (2026-12-04).
        let timed = moving && !item.waiting && item.bytes_per_second >= crate::transfer::meter::TIMED_BYTES_PER_SECOND;
        // On the relay the time left never assumes more than the relay allows.
        let rate = s.estimate_bytes_per_second(item.bytes_per_second, item.transfer_route);
        let verb = if state == TransferState::Sending { "sending" } else { "receiving" };
        let direction = if item.outgoing { "out" } else { "in" };
        let first_name = self.first_name_for_person(person);
        let note = self.boost_note(item, &first_name).or_else(|| {
            (waiting || moving)
                .then(|| s.transfer_estimate(remaining, item.bytes_per_second, item.transfer_route))
                .flatten()
        });
        let note_spoken = waiting
            .then(|| s.transfer_estimate_accessibility(remaining, item.bytes_per_second, item.transfer_route))
            .flatten();
        let first = self.first_name_for_person(person);
        let sender = self.title_for_person(person);
        let percent_text = percent.to_string();
        let automatic_text = if automatic { format!(", {}", s.text("transfer.auto")) } else { String::new() };
        let note_text = note_spoken.map(|n| format!(", {n}")).unwrap_or_default();
        let (mut duration, mut left) = (String::new(), String::new());
        if timed {
            duration = s.duration_label(remaining as f64 / rate);
            let spoken = s.duration_accessibility_label(remaining as f64 / rate);
            left = format!(", {}", s.text_with("transfer.left.spoken", &[("duration", &spoken)]));
        }
        let mut extra = String::new();
        let mut status_key = format!("transfer.status.{}", transfer_state_name(state));
        let finishing = item.finishing && state == TransferState::Receiving;
        let awaits = self.file_awaits_friend(item, person);
        if finishing {
            status_key = "transfer.finishing".into();
        } else if awaits {
            status_key = self.arriving_key("transfer.status", person);
        } else if moving {
            status_key = format!("transfer.status.{verb}{}", if timed { "_timed" } else { "" });
        } else if state == TransferState::WaitingForYou && item.asked_because_disk_low {
            status_key = "transfer.status.disk_low".into();
            extra = format!(". {}", s.text("transfer.disk_low.spoken"));
        } else if state == TransferState::Queued && item.outgoing {
            status_key = self.waiting_key("transfer.status", item, person);
        } else if matches!(state, TransferState::Declined | TransferState::Failed) {
            status_key = format!("{status_key}.{direction}");
        }
        let failed = state == TransferState::Failed;
        if failed {
            status_key = self.key_for_failure(&status_key, item.failure_reason.as_deref(), person);
        }
        // A received file says which folder it is in; one kept in the store's own folder stays "Received".
        let here =
            state == TransferState::Received && !item.outgoing && non_empty(item.local_path.as_deref()).is_some();
        let folder = item.saved_in.as_ref().filter(|_| here).and_then(|place| match place {
            SavedPlace::Downloads => Some(s.text("settings.received.default")),
            SavedPlace::AppFiles => Some(self.audience().app_name.clone()),
            SavedPlace::Folder(name) => Some(name.clone()).filter(|n| !n.is_empty()),
        });
        if folder.is_some() {
            status_key = "transfer.status.received.saved".into();
        }
        let mut values: Vec<(&str, &str)> = vec![
            ("first", &first),
            ("sender", &sender),
            ("file", &name),
            ("kind", &kind_label),
            ("size", &size),
            ("percent", &percent_text),
            ("auto", &automatic_text),
            ("note", &note_text),
            ("left", &left),
            ("extra", &extra),
        ];
        if timed {
            values.push(("duration", &duration));
        }
        if let Some(folder) = &folder {
            values.push(("folder", folder));
        }
        let status = match item.mailbox_label {
            // Without room at the host it waits for them: the wait's own words, as in the composer's note.
            Some(label) if state == TransferState::Queued && !(label == "mailbox.full" && self.awaits_route(person)) => s.text_with(label, &[("first", &first)]),
            _ if person.linked => match state {
                TransferState::WaitingForYou => String::new(),
                TransferState::Queued | TransferState::Offered => s.text("message.status.sending"),
                TransferState::Delivered => s.text("linked.status.delivered"),
                TransferState::Failed if item.failure_reason.as_deref() == Some(failure::GONE) => {
                    s.text("linked.transfer.gone")
                }
                TransferState::Failed if item.failure_reason.as_deref() == Some(failure::TOO_BIG) => {
                    let app = item.event_arguments.get("app").map_or("", String::as_str);
                    s.text_with("linked.transfer.too_big", &[("app", app)])
                }
                TransferState::Failed if not_downloaded(item) => s.text("linked.transfer.failed"),
                TransferState::Failed => super::previews::with_why(s.text("linked.status.failed"), item),
                _ => s.text_with(&status_key, &values),
            },
            _ if item.read && self.audience().has(super::PRESENCE) => s.text("message.status.read"),
            _ => s.text_with(&status_key, &values),
        };
        let status_spoken = without_final_period(&status); // the spoken templates end the sentence themselves
        values.push(("status", &status_spoken));
        let mut spoken_key = format!("transfer.spoken.{direction}.{}", transfer_state_name(state));
        if failed {
            spoken_key = self.key_for_failure(&spoken_key, item.failure_reason.as_deref(), person);
        }
        if folder.is_some() {
            spoken_key = "transfer.spoken.in.received.saved".into();
        }
        if finishing {
            spoken_key = "transfer.spoken.in.finishing".into();
        }
        if awaits {
            spoken_key = "transfer.spoken.in.awaited".into();
        }
        let assistant = self.assistant_label(item, person);
        // Every spoken template lists "{file}, {kind}, {size}", so the assistant is said right after the file's facts.
        let said_size = assistant.as_ref().map(|a| format!("{size}, {}", s.spoken_fragment(a)));
        let mut said = values.clone();
        if let Some(said_size) = &said_size {
            said.retain(|(k, _)| *k != "size");
            said.push(("size", said_size));
        }
        // A linked app's file was sent already, and an own one is downloaded like anybody's.
        let there = matches!(state, TransferState::WaitingForYou | TransferState::Receiving | TransferState::Received);
        let spoken = match (person.linked && there, item.outgoing) {
            _ if person.linked && not_downloaded(item) => format!("{name}, {kind_label}. {status_spoken}."),
            (true, true) => format!("{name}, {kind_label}"),
            (true, false) => format!("{sender}: {name}, {kind_label}"),
            _ => s.text_with(&spoken_key, &said),
        };
        let mut meta = s.text_with("transfer.meta", &[("kind", &kind_label), ("size", &size)]);
        if person.linked && item.file_size == 0 {
            meta.clone_from(&kind_label); // its app does not know the size
        }
        if automatic {
            meta = s.text_with("preview.with_status", &[("text", &meta), ("status", &s.text("transfer.auto"))]);
        }
        let progress = if finishing {
            json!({"fraction": 1.0, "determinate": true, "accessibility_label": s.text("transfer.progress.finishing")})
        } else if awaits && item.bytes_done == 0 {
            Value::Null
        } else if moving {
            json!({
                "fraction": percent as f64 / 100.0,
                "determinate": item.file_size > 0,
                "accessibility_label": s.text_with(&format!("transfer.progress.{verb}"), &values),
            })
        } else {
            Value::Null
        };
        // Received here, or sent from another of this person's computers and copied here (only a copy has a path).
        let local_path = non_empty(item.local_path.as_deref());
        let here = local_path.filter(|_| item.outgoing || state == TransferState::Received);
        let sent_from = non_empty(item.sent_from.as_deref()).filter(|_| self.audience().has("chats.linked"));
        let here = here.or(sent_from);
        let extension = non_empty(item.file_extension.as_deref()).map(str::to_lowercase);
        let mut transfer = Map::new();
        transfer.insert("kind".into(), json!("transfer"));
        transfer.insert("item_id".into(), json!(item.item_id));
        transfer.insert("transfer_id".into(), json!(item.transfer_id.as_ref().unwrap_or(&item.item_id)));
        transfer.insert("direction".into(), json!(direction));
        transfer.insert(
            "file".into(),
            json!({
                "name": name,
                "kind_label": kind_label,
                "size_label": if person.linked && item.file_size == 0 { String::new() } else { size.clone() },
                "size_bytes": item.file_size,
                "path": here,
                "type_identifier": non_empty(item.file_type_identifier.as_deref()),
                "extension": extension,
            }),
        );
        transfer.insert("thumbnail".into(), self.thumbnail(item));
        transfer.insert("meta_label".into(), json!(meta));
        transfer.insert("state".into(), json!(transfer_state_name(state)));
        transfer.insert("status_label".into(), json!(status));
        transfer.insert("route_note".into(), json!(note));
        transfer.insert("progress".into(), progress);
        transfer.insert("actions".into(), Value::Array(self.transfer_actions(item, person)));
        transfer.insert("assistant_label".into(), json!(assistant));
        transfer.insert("time_label".into(), json!(s.clock_label(item.sent_at)));
        let spoken = match item.caption.as_deref().filter(|_| !person.linked) {
            Some(words) => format!("{}. {words}", spoken.trim_end_matches('.')),
            None => spoken,
        };
        transfer.insert("accessibility_label".into(), json!(spoken));
        if self.audience().has("chats.linked") && !person.linked {
            transfer.insert("media".into(), json!(super::previews::kind_of_file(&name)));
            transfer.insert("caption".into(), json!(item.caption));
            if self.audience().has(super::AUTO_FILES) {
                transfer.insert("get".into(), self.get_file(item, person, &name, &size));
            }
            let album = item.album.as_ref();
            let album = album.map(|(id, index, count)| json!({"id": id, "index": index, "count": count}));
            transfer.insert("album".into(), json!(album));
            if let Some((id, text, own)) = item.quote.as_ref() {
                let sender = if *own { String::new() } else { self.title_for_person(person) };
                transfer.insert("quote".into(), json!({"item_id": id, "text": text, "sender": sender}));
            }
        }
        // A file on another of the person's computers, one copying to them, or one moved or deleted (again.rs).
        let mut transfer = self.transfer_where_it_is(transfer, item, person);
        self.progress_by_route(&mut transfer, item);
        self.kept_routes(&mut transfer, item);
        transfer
    }
}
