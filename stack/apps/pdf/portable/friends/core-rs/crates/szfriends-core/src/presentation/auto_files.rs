//! Photos, voice messages and videos that come by themselves (the helper's `auto_files.rs`): the settings, what a
//! waiting one offers, and what the notification says.

use serde_json::{json, Value};

use super::facts::{ItemFacts, PersonFacts, Relation, TransferState};
use super::notifications::NotificationWords;
use super::previews::kind_of_file;
use super::SnapshotBuilder;

/// What an app names when it draws `get` and has the two choices in its settings.
pub const AUTO_FILES: &str = "files.auto";

/// Up to how many megabytes, 0 for never, and what can be chosen.
#[derive(Clone, Copy, Debug)]
pub struct AutoFilesFacts<'a> {
    pub mobile: u32,
    pub wifi: u32,
    pub mobile_choices: &'a [u32],
    pub wifi_choices: &'a [u32],
    /// The person linked an app, whose photos come this way as well.
    pub linked: bool,
}

impl SnapshotBuilder {
    /// The settings' `auto_files`.
    pub fn auto_files(&self, facts: AutoFilesFacts) -> Value {
        let s = &self.strings;
        let label = |mb: u32| match mb {
            0 => s.text("settings.media.never"),
            mb => s.text_with("settings.media.up_to", &[("size", &s.size_label(u64::from(mb) * 1_000_000))]),
        };
        let one = |key: &str, mb: u32, choices: &[u32]| {
            let choices: Vec<Value> = choices.iter().map(|mb| json!({"mb": mb, "label": label(*mb)})).collect();
            json!({"label": s.text(key), "mb": mb, "value_label": label(mb), "choices": choices})
        };
        let mut note = s.text("settings.media.note").to_owned();
        if facts.linked {
            note = format!("{note} {}", s.text("settings.media.note.linked"));
        }
        json!({
            "label": s.text("settings.media.label"),
            "note": note,
            "mobile": one("settings.media.mobile", facts.mobile, facts.mobile_choices),
            "wifi": one("settings.media.wifi", facts.wifi, facts.wifi_choices),
        })
    }

    /// `get` of a photo, video or voice message that waits: one tap on its place brings it.
    pub(crate) fn get_file(&self, item: &ItemFacts, person: &PersonFacts, name: &str, size: &str) -> Value {
        let waits = !item.outgoing && item.state() == TransferState::WaitingForYou && person.relation == Relation::Friend;
        let key = match kind_of_file(name) {
            "photo" => "transfer.get.photo",
            "video" => "transfer.get.video",
            "voice" => "transfer.get.voice",
            _ => return Value::Null,
        };
        if !waits || person.linked {
            return Value::Null;
        }
        json!({"label": self.strings.text_with(key, &[("size", size)])})
    }

    /// Photos, videos or voice messages of a friend: they came, whether or not they are here yet. `None` when any of
    /// the files is of another kind.
    pub fn notify_media(&self, person: &PersonFacts, names: &[&str]) -> Option<NotificationWords> {
        let mut kinds: Vec<&str> = names
            .iter()
            .map(|name| if crate::store::stickers::sides(name).is_some() { "sticker" } else { kind_of_file(name) })
            .collect();
        if kinds.iter().any(|kind| *kind != "sticker") {
            // Among photos it counts as one.
            kinds.iter_mut().filter(|kind| **kind == "sticker").for_each(|kind| *kind = "photo");
        }
        kinds.sort_unstable();
        kinds.dedup();
        let key = match kinds[..] {
            ["photo"] => "notify.media.photo",
            ["sticker"] => "notify.media.sticker",
            ["video"] => "notify.media.video",
            ["photo", "video"] => "notify.media.both",
            ["voice"] => "notify.media.voice",
            _ => return None,
        };
        let title = self.title_for_person(person);
        let body = self.strings.text_count(key, names.len() as i64, &[("name", &title)]);
        Some(NotificationWords { title, body })
    }
}
