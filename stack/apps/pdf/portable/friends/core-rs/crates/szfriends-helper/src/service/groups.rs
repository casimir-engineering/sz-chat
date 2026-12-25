//! Group actions are explicit local intents. Live and mailbox delivery share the durable
//! per-friend outbox. Large distributions materialize that outbox a page at a time.
use super::{intents::Answer, Input, State};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use szfriends_core::{
    intents::IntentError,
    store::changes::What,
    store::groups::{LATER, NEEDS_UPDATE},
    store::linked,
    store::{OutboxEvent, OutboxKind, OutboxState, StoreError},
    wire::{tag, Frame, FrameType, Pattern},
};

pub(super) fn error(e: StoreError) -> IntentError {
    IntentError::new(match e {
        StoreError::NotFound => "not_found",
        StoreError::Stale => "stale",
        StoreError::Invalid(NEEDS_UPDATE) => NEEDS_UPDATE,
        StoreError::Invalid(_) | StoreError::Constraint | StoreError::IdentityMismatch => "not_allowed",
        _ => "internal",
    })
}

fn mute_name(gid: &str) -> String {
    let digest = Sha256::digest(format!("group\0{gid}").as_bytes());
    format!("{}{}", linked::MUTE, hex::encode(&digest[..20]))
}

/// Durable work lives in the outbox. Coalesce only the wakeups of already active
/// sessions, with one deferred callback outstanding regardless of fan-out size.
#[derive(Default)]
pub(super) struct Delivery {
    order: VecDeque<u64>,
    queued: HashSet<u64>,
    distribution_due: Option<Instant>,
    retries: u8,
    needs_refresh: bool,
    needs_discovery: bool,
    refreshed: Option<Instant>,
    /// Refused by a member's device, by outbox entry: when it goes again, and how often it was refused.
    later: HashMap<String, (Instant, u32)>,
    /// The next of those to look at.
    later_due: Option<Instant>,
}

/// It may only have come before they heard of a device or a member: soon again, then less and less often.
const AGAIN: Duration = Duration::from_secs(20);
const AGAIN_SLOWEST: u32 = 8;
/// Some three days of refusals.
const AGAIN_MOST: u32 = 60;

pub(super) fn owner_frame(frame: &Frame) -> bool {
    frame
        .get(tag::GROUP)
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .is_some_and(|event| event[0] == 2)
}

impl State {
    pub(super) fn queue_group_link(&mut self, link: u64) {
        if self.group_delivery.queued.insert(link) {
            if self.group_delivery.order.is_empty() {
                let _ = self.input.send(Input::Deferred(Box::new(Self::deliver_group_batch)));
            }
            self.group_delivery.order.push_back(link);
        }
    }

    fn deliver_group_batch(&mut self) {
        let start = Instant::now();
        for _ in 0..4 {
            let Some(link) = self.group_delivery.order.front().copied() else { return };
            // Keep the head in the queue while delivering. Another turn requested by
            // this link (a backlog) shares the same single continuation.
            self.group_delivery.queued.remove(&link);
            if self.sessions.map.contains_key(&link) {
                self.deliver_pending(link);
            }
            self.group_delivery.order.pop_front();
            if start.elapsed() >= Duration::from_millis(3) {
                break;
            }
        }
        if !self.group_delivery.order.is_empty() {
            let _ = self.input.send(Input::Deferred(Box::new(Self::deliver_group_batch)));
        }
    }

    pub(super) fn group_changed(&mut self, targets: Vec<String>) {
        self.changed();
        if targets.is_empty() {
            return;
        }
        self.resume_group_distribution();
        self.wake_group_targets(targets);
        self.refresh_group_delivery();
    }

    pub(super) fn resume_group_distribution(&mut self) {
        self.group_delivery.distribution_due.get_or_insert_with(|| Instant::now() + Duration::from_millis(10));
    }

    pub(super) fn group_wakeup(&self) -> Option<Duration> {
        let due = [self.group_delivery.distribution_due, self.group_delivery.later_due].into_iter().flatten().min();
        due.map(|at| at.saturating_duration_since(Instant::now()))
    }

    /// Refused entries whose time came go to whoever is connected; the others go when they connect.
    fn send_refused_again(&mut self) {
        let now = Instant::now();
        if self.group_delivery.later_due.is_none_or(|due| due > now) {
            return;
        }
        let later = std::mem::take(&mut self.group_delivery.later);
        let mut links = HashSet::new();
        for (id, (at, times)) in later {
            let waits = self.store.outbox_entry(&id).ok().flatten().filter(|e| e.state == OutboxState::Queued);
            let Some(entry) = waits else { continue };
            links.extend(self.sessions.live_for(&entry.conversation_id).filter(|_| at <= now));
            self.group_delivery.later.insert(id, (at, times));
        }
        self.group_delivery.later_due = self.group_delivery.later.values().map(|l| l.0).filter(|at| *at > now).min();
        links.into_iter().for_each(|id| self.queue_group_link(id));
    }
    pub(super) fn group_waits(&self, entry: &str) -> bool {
        self.group_delivery.later.get(entry).is_some_and(|(at, _)| *at > Instant::now())
    }
    /// `entry` goes at that time at the earliest.
    pub(super) fn group_later(&mut self, entry: &str, at: Instant) {
        let times = self.group_delivery.later.get(entry).map_or(0, |(_, times)| *times);
        self.group_delivery.later.insert(entry.to_owned(), (at, times));
        self.group_delivery.later_due = Some(self.group_delivery.later_due.map_or(at, |due| due.min(at)));
    }
    /// A member's device said no to `entry`. False: it has none to send again.
    pub(super) fn group_refused(&mut self, entry: &str) -> bool {
        let times = self.group_delivery.later.remove(entry).map_or(0, |(_, times)| times + 1);
        if times > AGAIN_MOST {
            let _ = self.store.apply_outbox_event(entry, OutboxEvent::Refused);
            self.changed();
            return true;
        }
        let Ok(Some(again)) = self.store.group_event_again(entry) else { return false };
        let at = Instant::now() + AGAIN * (1 << times.min(AGAIN_SLOWEST));
        self.group_delivery.later.insert(again, (at, times));
        self.group_delivery.later_due = Some(self.group_delivery.later_due.map_or(at, |due| due.min(at)));
        self.changed();
        true
    }
    /// Somebody's devices, or what they take, changed: what was refused before that goes at once, to `one` or to all.
    fn group_refusals_over(&mut self, one: Option<&str>) {
        let now = Instant::now();
        let to = |id: &str| self.store.outbox_entry(id).ok().flatten().map(|e| e.conversation_id);
        let which: Vec<String> =
            self.group_delivery.later.keys().filter(|id| one.is_none() || to(id).as_deref() == one).cloned().collect();
        for id in which {
            self.group_delivery.later.insert(id, (now, 0));
            self.group_delivery.later_due = Some(now);
        }
    }

    /// Who takes part in groups with several devices: what friends said, and what this person tells the others.
    pub(super) fn group_devices_pass(&mut self) {
        self.group_pictures_pass();
        self.group_links_pass();
        self.note_group_devices_told();
        let mut targets = Vec::new();
        let mut news = false;
        for (conversation, devices) in self.said_group_devices() {
            if self.store.friend_group_devices(&conversation, devices).unwrap_or(false) {
                news = true;
                targets.extend(self.store.tell_group_devices(Some(&conversation)).unwrap_or_default());
                // What waited for that, such as an invitation, goes now and not only in their next session.
                targets.push(conversation);
            }
        }
        for (conversation, devices, level) in self.said_group_levels() {
            if self.store.friend_group_level(&conversation, devices, level).unwrap_or(false) {
                self.changed();
                self.group_members.told = false;
            }
        }
        targets.extend(self.store.tell_group_devices(None).unwrap_or_default());
        if !std::mem::replace(&mut self.group_members.told, true) {
            targets.extend(self.store.tell_group_people().unwrap_or_default());
        }
        if news {
            targets.extend(self.store.tell_group_changes().unwrap_or_default());
        }
        if news || !targets.is_empty() {
            self.group_refusals_over(None);
            self.group_changed(targets);
        }
    }
    /// The creator of a group changes its title or picture.
    pub(super) fn set_group(&mut self, gid: &str, title: Option<String>, picture: Option<Value>) -> Answer {
        let picture = match picture {
            None => None,
            Some(choice) => {
                let read = |path: String| std::fs::read(path).map_err(|_| IntentError::new("internal"));
                Some(self.chosen_photo(&choice)?.and_then(|p| p.path).map(read).transpose()?)
            }
        };
        let picture = picture.as_ref().map(|p| p.as_deref());
        let targets = self.store.change_group(gid, title.as_deref(), picture).map_err(error)?;
        self.pump_sync();
        self.group_changed(targets);
        Ok(json!({}))
    }
    /// Pictures of groups that came: shown once drawn anew here.
    pub(super) fn group_pictures_pass(&mut self) {
        for new in self.store.new_group_pictures().unwrap_or_default() {
            let read = |p: szfriends_core::store::sync_records::Picture| std::fs::read(p.path?).ok();
            let jpeg = if new.jpeg.is_empty() { Some(vec![]) } else { self.photo_received(&new.jpeg).and_then(read) };
            let _ = self.store.keep_group_picture(&new, jpeg.as_deref());
            self.changed();
        }
    }
    /// A friend's devices changed, as they said in a group event.
    /// `changed`: whose list is another now.
    pub(super) fn group_event_taken(&mut self, frame: &Frame, changed: &[String]) {
        let event = frame.get(tag::GROUP).and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
        match event.as_ref().and_then(|event| event[1].as_str()) {
            Some("chain") if !changed.is_empty() => {
                self.people_changed();
                changed.iter().for_each(|one| self.group_refusals_over(Some(one)));
            }
            Some("picture") => self.group_pictures_pass(),
            _ => {}
        }
    }

    /// One SQLite page per deadline, even under continuous IPC or link traffic.
    /// A restart only needs to re-arm this timer. The checkpoint itself is durable.
    pub(super) fn pump_groups_if_due(&mut self) {
        self.send_refused_again();
        if self.group_delivery.distribution_due.is_none_or(|at| at > Instant::now()) {
            return;
        }
        self.group_delivery.distribution_due = None;
        if self.store.in_batch() {
            self.resume_group_distribution();
            return;
        }
        match self.store.pump_group_distribution() {
            Ok(targets) => {
                self.group_delivery.retries = 0;
                if !targets.is_empty() {
                    self.wake_group_targets(targets);
                    self.resume_group_distribution();
                    // Coalesce expensive discovery, view rebuilds and mailbox work.
                    if self.group_delivery.refreshed.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                        return;
                    }
                }
            }
            Err(_) => {
                let delivery = &mut self.group_delivery;
                if delivery.retries == 0 {
                    crate::log!("group distribution paused after a local store error; will retry");
                }
                let delay = Duration::from_millis(500 << delivery.retries.min(6));
                delivery.retries = delivery.retries.saturating_add(1);
                delivery.distribution_due = Some(Instant::now() + delay);
            }
        }
        if self.group_delivery.needs_refresh {
            self.changed();
            self.refresh_group_delivery();
        }
    }

    fn refresh_group_delivery(&mut self) {
        self.group_delivery.needs_refresh = false;
        self.group_delivery.refreshed = Some(Instant::now());
        #[cfg(feature = "online")]
        self.mailbox.prompt(2.1);
        if std::mem::take(&mut self.group_delivery.needs_discovery) {
            self.schedule_reconsider();
        }
    }

    fn wake_group_targets(&mut self, targets: Vec<String>) {
        self.group_delivery.needs_refresh = true;
        // Index just the live set. Never scan every link for every invitee.
        let mut live: std::collections::HashMap<_, _> = self
            .sessions
            .map
            .iter()
            .filter(|(_, s)| {
                s.meta.adopted && !s.meta.superseded && (s.channel.groups() || s.channel.pattern() == Pattern::XX)
            })
            .filter_map(|(id, s)| Some((s.conversation.clone()?, *id)))
            .collect();
        for conv in targets {
            if let Some(id) = live.remove(&conv) {
                self.queue_group_link(id);
            } else {
                self.group_delivery.needs_discovery = true;
                if live.is_empty() {
                    break;
                }
            }
        }
    }
    /// No IK member is available. Keep chat up on the XX introduction
    /// until a friend dial wins the race or a verified IK lane opens.
    pub(super) fn prepare_group_link(&mut self, head: u64) {
        let Some(session) = self.sessions.map.get(&head) else { return };
        if session.channel.pattern() != Pattern::XX
            || session.channel.is_closed()
            || session.channel.remote_capabilities() & szfriends_core::wire::consts::CAPABILITY_GROUPS == 0
        {
            return;
        }
        if !session.meta.group_upgrade {
            let radio = session.channel.initiator_route() == szfriends_core::wire::RouteMethod::Bluetooth;
            self.sessions.map.get_mut(&head).unwrap().meta.group_upgrade = true;
            if radio {
                for adapter in &mut self.nearby.adapters {
                    if adapter.method() == szfriends_core::nearby::Method::Bluetooth {
                        adapter.reread();
                    }
                }
            }
            self.schedule_reconsider_after(0.0);
        }
    }

    pub(super) fn create_group(
        &mut self,
        title: String,
        conversations: Vec<String>,
        token: String,
        owner: bool,
    ) -> Answer {
        let (gid, targets) = if owner {
            self.store.create_owner_group(&title, &conversations, &token)
        } else {
            self.store.create_group(&title, &conversations, &token)
        }
        .map_err(error)?;
        self.group_changed(targets);
        Ok(json!({"group_id":gid}))
    }
    pub(super) fn group_members(&self, gid: String, offset: usize) -> Answer {
        self.store.group_member_page(&gid, offset).map_err(error)
    }
    pub(super) fn answer_group(&mut self, gid: String, accept: bool) -> Answer {
        let targets = self.store.answer_group(&gid, accept).map_err(error)?;
        self.group_changed(targets);
        Ok(json!({}))
    }
    pub(super) fn send_group_message(&mut self, gid: String, text: String, token: String, mentions: &Value) -> Answer {
        let (mid, targets) =
            self.store.send_group_words(&self.identity, &gid, &text, &token, mentions).map_err(error)?;
        self.group_changed(targets);
        Ok(json!({"message_id":mid}))
    }
    pub(super) fn receive_group(&mut self, id: u64, conversation: &str, frame: &Frame) {
        let Some(session) = self.sessions.map.get(&id) else { return };
        let owner = owner_frame(frame);
        if !session.channel.groups() || owner && !session.channel.owner_groups() {
            return;
        }
        let Some(device) = session.channel.remote_identity().copied() else { return };
        let Some(wire) = frame.get(tag::ID) else { return };
        let cursor = self.group_notice_cursor();
        let before=self.history_cursor();
        match self.store.receive_group_with_targets(conversation, &device, frame) {
            Ok(targets) => {
                self.record_group_path(before, self.session_path(id), &device);
                if owner {
                    self.send_on(id, &Frame::new(FrameType::Ack).with(tag::ID, wire).with(tag::GROUP, [1]));
                } else {
                    self.send_ack(id, wire);
                }
                self.group_changed(targets.clone());
                self.withdraw_group_notice(frame);
                self.group_event_taken(frame, &targets);
                if let Some(seq) = cursor {
                    self.notify_new_group_post(seq);
                }
            }
            // On its way from another of the person's devices. An earlier app would give up after a refusal: without
            // an answer it sends again in the next session.
            Err(StoreError::Invalid(LATER)) if !self.store.sends_groups_again(conversation) => {}
            Err(StoreError::Invalid(_)) => {
                // Generic refusal without disclosing which identity failed a membership check.
                self.send_on(id, &Frame::new(FrameType::Ack).with(tag::ID, wire).with(tag::GROUP, [0]));
                // They may not know yet that they are not in it any more.
                self.queue_group_link(id);
            }
            Err(_) => {} // A local storage failure is retryable, never a receipt.
        }
    }

    /// Reactions, edits and taking back in a group, named by its messages' `history_id`.
    pub(super) fn change_group(&mut self, gid: &str, kind: &str, req: &Value) -> Answer {
        let item = req["item_id"].as_str().unwrap_or("");
        let missing = || IntentError::new("not_found");
        let (said, own) = self.store.group_words(gid, item).map_err(error)?.ok_or_else(missing)?;
        if kind != "react" && !own {
            return Err(IntentError::new("not_allowed"));
        }
        let seq = item.strip_prefix('h').and_then(|seq| seq.parse().ok());
        if kind == "edit_message" && seq.is_some_and(|seq| self.store.group_file_of(gid, seq).is_some()) {
            return Err(IntentError::new("unavailable"));
        }
        let (what, text) = match kind {
            "react" => {
                let emoji = req["emoji"].as_str().filter(|e| e.chars().count() <= 32);
                (What::React, emoji.ok_or_else(|| IntentError::field("invalid_field", "emoji"))?.to_owned())
            }
            "recall_message" => (What::Recall, String::new()),
            _ => {
                let words = super::plugins::chats::edited(&said, req)?;
                if !szfriends_core::store::groups::valid_text(&words) {
                    return Err(IntentError::field("invalid_field", "text"));
                }
                if words == said {
                    return Ok(json!({}));
                }
                (What::Edit, words)
            }
        };
        let mentions = req.get("mentions").filter(|m| m.is_array());
        let changed = self.store.change_group_message(&self.identity, gid, what, item, &text, mentions);
        let targets = changed.map_err(|e| match e {
            StoreError::Stale => IntentError::new("unavailable"),
            e => error(e),
        })?;
        self.group_changed(targets);
        Ok(json!({}))
    }

    /// Muted on one of the person's devices, on all of them: told like a friend's chat ([`linked::MUTE`]).
    pub(super) fn mute_group(&mut self, gid: &str, req: &Value) -> Answer {
        let c = self.store.connection();
        let here = "SELECT EXISTS(SELECT 1 FROM group_threads WHERE gid=?1)";
        // No table: nobody made a group yet.
        if !c.query_row(here, [gid], |r| r.get(0)).unwrap_or(false) {
            return Err(IntentError::new("not_found"));
        }
        self.mute_chat(&format!("group:{gid}"), &mute_name(gid), req)?;
        Ok(json!({}))
    }
    pub(super) fn group_muted(&self, gid: &str) -> bool {
        self.group_hush(gid).muted
    }
    pub(super) fn describe_mute(&self, group: &mut Value) {
        let gid = group["group_id"].as_str().unwrap_or("").to_owned();
        let hush = self.group_hush(&gid);
        group["muted"] = json!(hush.muted);
        group["muted_until_ms"] = json!(hush.until);
        szfriends_core::presentation::folder_mute(group, hush.own, hush.own_until, &hush.folder, hush.always);
    }
    fn group_hush(&self, gid: &str) -> super::folders::mute::Hush {
        self.hush(&format!("group:{gid}"), &mute_name(gid))
    }
    /// A chat muted until now is heard again.
    pub(super) fn end_mutes(&mut self) {
        if linked::end_mutes(self.store.connection()).unwrap_or(false) {
            self.schedule_sync_capture();
            self.changed();
            #[cfg(feature = "online")]
            self.mutes_changed();
        }
    }
    /// The muted groups with everybody whose device may bring their messages here, as `mailbox/quiet.rs` names them.
    pub(super) fn muted_groups(&self) -> Vec<super::plugins::chats::Muted> {
        let c = self.store.connection();
        let all = "SELECT gid,conv FROM group_members WHERE conv IS NOT NULL";
        let rows = c.prepare(all).and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, String)>>>()
        });
        let mut muted = HashMap::new();
        let mut out = vec![];
        for (gid, conversation) in rows.unwrap_or_default() {
            let hush = muted.entry(gid.clone()).or_insert_with(|| self.group_hush(&gid));
            if hush.muted {
                let (own, until) = (hush.own, hush.until.unwrap_or(0));
                // Few, and first among those that only their folders make quiet.
                let last = i64::MAX;
                out.push(super::plugins::chats::Muted { conversation, chat: format!("group\0{gid}"), until, own, last });
            }
        }
        out
    }

    /// A member took a message back: what a notification said of it goes.
    pub(super) fn withdraw_group_notice(&mut self, frame: &Frame) {
        let event = frame.get(tag::GROUP).and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
        if let Some((thread, key)) = event.and_then(|event| self.store.group_notice_gone(&event)) {
            self.notify_gone(&thread, &key);
        }
    }

    pub(super) fn group_rejected(&mut self, id: u64, conversation: &str, wire: &str, owner_capable: bool) {
        let Some(s) = self.sessions.map.get_mut(&id) else { return };
        let Some(token) = s.expecting.get(wire).cloned() else { return };
        if token.starts_with("owner:") && !owner_capable {
            return;
        }
        let token = token.strip_prefix("owner:").unwrap_or(&token).to_owned();
        let Some(entry) = self.store.outbox_entry(&token).ok().flatten() else { return };
        if entry.kind != OutboxKind::Group || entry.conversation_id != conversation {
            return;
        }
        s.expecting.remove(wire);
        s.receipts.remove(wire);
        s.in_flight.remove(&token);
        if !self.group_refused(&token) {
            let _ = self.store.apply_outbox_event_from(&token, OutboxEvent::Refused, conversation);
            self.changed();
        }
        self.deliver_more(id);
    }
}
