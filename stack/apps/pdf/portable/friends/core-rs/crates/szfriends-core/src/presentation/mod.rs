//! Friends' presentation (`service/presentation/`): the string catalog and the builder of display-ready snapshots.
//!
//! Logic lives in the service, not the views. This layer turns plain facts into exactly the `data` objects
//! PROTOCOL.md documents per view: rows already sorted, labels such as "Yesterday" or "Over Bluetooth, about 6 min",
//! countdown text, badge counts and which buttons show. Views render them and nothing more, so the React UI, AppKit
//! and GTK draw the same thing. Pure: no store, radios, sockets or clock reads; time is passed in, so the output is
//! testable against the golden fixtures in `portable/friends/fixtures/snapshots/`, which the suite rebuilds as the
//! same JSON values the Objective-C builder makes.
//!
//! Every user-facing string comes from the catalog ([`catalog`]), written for the person reading it and about what
//! happens to their message ("Sends when Mei is nearby with ShenzhenPDF, Shenzhen Files or Shenzhen 3D open").

mod adding;
mod again;
mod avatar;
pub mod catalog;
mod conversation;
mod compare;
#[allow(dead_code, unreachable_pub, clippy::all)]
#[rustfmt::skip]
mod qrcodegen;
mod details;
mod devices;
mod devices_files;
mod devices_keep;
pub mod facts;
mod found;
mod importing;
mod items;
mod join;
mod join_offer;
mod linked;
mod links;
mod list;
mod mention_view;
pub mod names;
pub mod mentions;
mod messages;
mod nearby;
mod notifications;
pub mod places;
mod previews;
pub use previews::kind_of_file;
mod auto_files;
mod presence;
pub use compare::{CompareFacts, ContactCode, ScanAnswer, Scanned, WordsStage, COMPARE};
pub use presence::{PresenceFacts, PRESENCE, SEEN};
pub use auto_files::{AutoFilesFacts, AUTO_FILES};
mod remove;
mod routes;
pub mod search;
mod segments;
mod settings;
mod shared;
mod shelf;
mod call_lines;
mod newest;
mod strings;
pub mod text;
pub mod time;
mod transfer_routes;
mod transfers;
mod units;

pub use avatar::{initials, placeholder_color, AnimalSet, Picture};
pub use devices::{DeviceFacts, DeviceFileFacts, DevicesFacts};
pub use devices_keep::FilesCount;
pub use facts::*;
pub use join::{JoinRequestFacts, JoiningFacts, JoiningState};
pub use adding::{Adding, AddingFacts, AddingOffers, AddingPerson, AddingRequest};
pub use importing::ImportNews;
pub use linked::{linked_kind, LinkedApp, LinkedChat, LinkedHit, LinkedItem, LinkedRequest, NOTICE, RESEND};
pub use mention_view::MentionDirectory;
pub use notifications::{NotificationFacts, NotificationWords, NotifyPermission, PeopleNotice, ReplyWords};
pub use strings::{Strings, Values};

use serde_json::Value;

/// Builds each view's `data` object exactly as PROTOCOL.md specifies it, for one audience. The helper wraps it in a
/// snapshot frame and sends it only when it differs from the last one sent on that subscription.
#[derive(Clone, Debug)]
pub struct SnapshotBuilder {
    strings: Strings,
    animal_set: Option<AnimalSet>,
    /// What mentions in conversations and search results resolve against; None shows every mention as plain text
    /// under the name its sender wrote. The list resolves its previews against the people and profile it is given.
    pub mention_directory: Option<MentionDirectory>,
    /// One profile on several computers, for an audience whose helper announces "devices"; None keeps every
    /// snapshot as one computer shows it.
    pub devices: Option<DevicesFacts>,
    /// This device doesn't reach the Friends host now, which takes messages for friends who are away.
    pub cut_off: bool,
}

impl SnapshotBuilder {
    /// `animal_set`: the set avatars are validated against and colored from (the host's copy of
    /// `avatars/animals/manifest.json`); without one every animal is drawn as a placeholder.
    pub fn new(audience: Audience, animal_set: Option<AnimalSet>) -> Self {
        Self { strings: Strings::new(audience), animal_set, mention_directory: None, devices: None, cut_off: false }
    }

    pub fn strings(&self) -> &Strings {
        &self.strings
    }

    pub fn audience(&self) -> &Audience {
        self.strings.audience()
    }

    pub fn animal_set(&self) -> Option<&AnimalSet> {
        self.animal_set.as_ref()
    }

    /// The conversation view; `waiting_elsewhere` counts the rows waiting for an answer other than this one.
    pub fn conversation(
        &self,
        person: &PersonFacts,
        items: &[ItemFacts],
        has_earlier: bool,
        highlight_item_id: Option<&str>,
        waiting_elsewhere: i64,
        now: f64,
    ) -> Value {
        let mut conversation =
            self.build_conversation(person, items, has_earlier, highlight_item_id, waiting_elsewhere, now);
        if self.audience().has(PRESENCE) {
            conversation["presence"] = self.presence(person, now);
        }
        self.conversation_with_devices(conversation, person)
    }

    /// The profile view, with Your computers when the builder has devices facts.
    pub fn profile(&self, profile: &ProfileFacts, waiting_elsewhere: i64) -> Value {
        let mut data = self.build_profile(profile, waiting_elsewhere);
        if let (Some(devices), Value::Object(map)) = (&self.devices, &mut data) {
            map.insert("devices".into(), self.devices_section(devices, devices.now));
        }
        data
    }
}

/// Beside a chat's `muted`: whether that is its own switch, and what its folders and the person's exception say.
pub fn folder_mute(view: &mut Value, itself: bool, itself_until: Option<i64>, folder: &Option<String>, always: bool) {
    for (field, holds) in [("muted_itself", itself), ("always_notify", always)] {
        if holds {
            view[field] = Value::Bool(true);
        }
    }
    if let Some(until) = itself_until {
        view["muted_itself_until_ms"] = until.into();
    }
    if let Some(folder) = folder {
        view["folder_muted"] = Value::String(folder.clone());
    }
}
