//! Leaving a group, adding and removing people, and ending it (`szfriends_core::store::groups::members`).
use super::{groups, State};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use szfriends_core::{
    intents::IntentError,
    presentation::SnapshotBuilder,
    store::groups::{members::Members, NEEDS_UPDATE},
    store::{OutboxEntry, StoreError},
};

/// How long this device waits for news from the person's others before it writes in their groups.
const NEWS: Duration = Duration::from_secs(5);
/// What a session with one of those takes to bring it.
const HEARD: Duration = Duration::from_millis(1500);

/// The code of an error, and what the person reads.
pub(super) type Refusal = (&'static str, String);

#[derive(Default)]
pub(super) struct Area {
    /// When this device was reachable again, and when one of the person's others was.
    up: Option<Instant>,
    own: Option<Instant>,
    /// Whoever is in the person's groups has heard who else is.
    pub(super) told: bool,
}

impl State {
    pub(super) fn group_member_intent(&mut self, client: u64, kind: &str, req: &Value) -> Option<Result<Value, Refusal>> {
        if !matches!(kind, "change_members" | "leave_group") {
            return None;
        }
        let plain = |error: IntentError| (error.code, "That didn\u{2019}t work. Try again.".to_owned());
        if self.removed_computer() || !self.clients.get(&client).is_some_and(|c| c.is_chat_app()) {
            return Some(Err(plain(IntentError::new("not_allowed"))));
        }
        let gid = req["group_id"].as_str().unwrap_or("").to_owned();
        let changed = if kind == "leave_group" {
            self.store.leave_group(&self.identity, &gid)
        } else {
            let list = |name: &str| -> Vec<String> {
                let all = req[name].as_array().into_iter().flatten();
                all.filter_map(|one| one.as_str().map(str::to_owned)).collect()
            };
            let add = list("add");
            let changed = self.store.change_group_members(&self.identity, &gid, &add, &list("remove"));
            if matches!(changed, Err(StoreError::Invalid(NEEDS_UPDATE))) {
                let app = self.clients.get(&client).map_or("SZ Chat".into(), |c| c.audience.app_name.clone());
                return Some(Err((NEEDS_UPDATE, self.who_updates(&gid, Some(&add), &app))));
            }
            changed
        };
        Some(match changed {
            Ok(targets) => {
                self.pump_sync();
                self.group_changed(targets);
                Ok(json!({}))
            }
            Err(StoreError::NotFound) => Err(("not_found", "This group is not here any more.".into())),
            Err(StoreError::Stale) => Err(("stale", "Something changed in the meantime. Look again.".into())),
            Err(error) => Err(plain(groups::error(error))),
        })
    }

    /// Who has to update before they can be added: `among` those, or of all friends.
    fn who_updates(&self, gid: &str, among: Option<&[String]>, app: &str) -> String {
        if matches!(self.store.group_members_can(gid), Members::Update) {
            return format!("To add or remove people, update {app} on all your devices.");
        }
        let blocked = self.store.group_cannot_add(gid).unwrap_or_default().1;
        let names: Vec<&str> = blocked
            .iter()
            .filter(|(conv, _)| among.is_none_or(|among| among.contains(conv)))
            .map(|(_, name)| name.as_str())
            .collect();
        match names.as_slice() {
            [] => String::new(),
            [one] => format!("{one} needs to update {app} before you can add them."),
            [one, two] => format!("{one} and {two} need to update {app} before you can add them."),
            [one, two, rest @ ..] => {
                format!("{one}, {two} and {} more need to update {app} before you can add them.", rest.len())
            }
        }
    }

    /// What the person can do about who is in the group. `whole`: its own page, not its row.
    pub(super) fn describe_group_members(&self, builder: &SnapshotBuilder, group: &mut Value, whole: bool) {
        let Some(gid) = group["group_id"].as_str().map(str::to_owned) else { return };
        let app = &builder.audience().app_name;
        let can = self.store.group_members_can(&gid);
        let mention = (group["can_send"] == true).then_some("mention");
        let features: &[&str] = match can {
            Members::Change => &["add", "remove", "leave"],
            Members::Leave | Members::Update => &["leave"],
            _ => &[],
        };
        if !features.is_empty() || mention.is_some() {
            let mut all = group["features"].as_array().cloned().unwrap_or_default();
            all.extend(features.iter().copied().chain(mention).map(|f| json!(f)));
            group["features"] = Value::Array(all);
        }
        let note = match can {
            Members::Fixed => Some("Nobody can be added to this group or leave it. To have other people, make a new group.".into()),
            Members::Update => Some(self.who_updates(&gid, None, app)),
            _ => None,
        };
        if let Some(note) = note {
            group["members_note"] = json!(note);
        }
        if !whole {
            return;
        }
        let confirm = |title: &str, body: &str, button: &str| {
            json!({"title": title, "body": body, "confirm_label": button, "cancel_label": "Cancel", "destructive": true})
        };
        match can {
            Members::Leave => {
                let body = "You get no new messages from it, and can come back only if you are added again. The messages you have stay here.";
                group["leave"] = json!({"label": "Leave group", "confirm": confirm("Leave this group?", body, "Leave")});
            }
            Members::Change | Members::Update => {
                let body = "Nobody can write here any more. Everybody keeps the messages they have.";
                let confirm = confirm("End this group for everyone?", body, "End group");
                group["leave"] = json!({"label": "End group for everyone", "confirm": confirm});
            }
            _ => {}
        }
        if matches!(can, Members::Change) {
            let (out, blocked) = self.store.group_cannot_add(&gid).unwrap_or_default();
            group["cannot_add"] = json!(out);
            if !blocked.is_empty() {
                group["cannot_add_note"] = json!(self.who_updates(&gid, None, app));
            }
        }
    }

    /// A device that was away may not know yet whom another of the person's devices removed: right after it is back, what
    /// it wrote waits until it has heard from those, or for a few seconds.
    pub(super) fn group_waits_for_news(&mut self, entry: &OutboxEntry) -> bool {
        let now = Instant::now();
        let up = *self.group_members.up.get_or_insert(now);
        if up.elapsed() >= NEWS || !self.store.group_entry_of_creator(entry) {
            return false;
        }
        let near = |s: &super::sessions::Session| {
            s.meta.live && !s.channel.is_closed() && s.channel.remote_identity().is_some_and(|key| self.is_own_device(key))
        };
        let own = self.sessions.map.values().any(near);
        let since = own.then(|| *self.group_members.own.get_or_insert(now));
        if since.is_some_and(|at| at.elapsed() >= HEARD) {
            return false;
        }
        self.group_later(&entry.entry_id, now + Duration::from_millis(500));
        true
    }
    pub(super) fn group_links_pass(&mut self) {
        if self.sessions.map.is_empty() {
            self.group_members = Area::default();
        }
    }
}
