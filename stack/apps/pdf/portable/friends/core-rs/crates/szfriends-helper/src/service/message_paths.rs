//! A conversation's outbox belongs to its head, but a token lane can
//! outrank every other link in a promotion even when it is a quiet radio.
//! Choose an authenticated path independently for each message. Only a
//! durable peer ACK clears the entry. Calls and file transfers are separate.
use super::*;
use std::time::Duration;
use szfriends_core::{
    nearby::rank,
    store::{apart, OutboxState},
    wire::{Pattern, RouteMethod},
};

/// A message not confirmed within this is sent again, on another path when there is one.
const CONFIRMED: Duration = Duration::from_secs(2);
/// Unless their system still answers, or they confirm other messages: they have it, and only take their time (a phone
/// with its screen off). Then after this.
const SLOW: Duration = Duration::from_secs(10);
/// A session that confirmed nothing for this long may be with a phone that sleeps: the host gets the message too, whose
/// word or push wakes it.
#[cfg(feature = "online")]
const LATE: Duration = Duration::from_secs(1);
/// A message written this long ago goes to the mailbox whatever became of it on the sessions: it may wait on one that
/// lost its place, or have gone over one that took everything and brought nothing back.
#[cfg(feature = "online")]
const BEHIND: f64 = 3.0;
/// Also while the session confirms others.
#[cfg(feature = "online")]
const BEHIND_IN_TURN: f64 = 10.0;
/// Nothing at all heard from a device for this long after something was sent to it: it may be gone, and is not shown as
/// reachable until it says something.
const UNHEARD: Duration = Duration::from_secs(3);
/// Nor their system: the lines it may go over are asked whether they are still there.
const ASKED: Duration = Duration::from_secs(1);
/// A session that answers and confirms nothing at all for this long is still renewed once.
const STUCK: Duration = Duration::from_secs(60);

/// An offer of a file, or an answer to one, that waits for its confirmation.
pub(in crate::service) struct Offered {
    pub wire: String,
    /// The lines it went over, the last one last.
    paths: Vec<u64>,
    at: Instant,
    /// When it is looked at again, and how often it was.
    next: Instant,
    looks: u32,
}

impl Offered {
    pub(super) fn new(wire: String, path: u64) -> Self {
        Self { wire, paths: vec![path], at: Instant::now(), next: Instant::now() + CONFIRMED, looks: 0 }
    }
}

pub(in crate::service) struct Receipt {
    sent: Instant,
    deadline: Instant,
    /// After the regular attempts, one more try if this head confirms other work.
    progress_after: Option<Instant>,
    paths: Vec<u64>,
    /// The lines were asked because of it ([`State::unanswered_messages`]).
    asked: bool,
    /// The host was given it as well.
    #[cfg(feature = "online")]
    late: bool,
}

impl Receipt {
    pub(super) fn new(path: u64) -> Self {
        Self { sent: Instant::now(), deadline: Instant::now() + CONFIRMED,
            progress_after: None, paths: vec![path], asked: false,
            #[cfg(feature = "online")]
            late: false }
    }
}

impl State {
    /// A message of ours on session `head` was sent twice, nothing confirmed it and nothing else was heard: the other
    /// side may be gone from where this session reaches it (an app a push starts again). A busy link still answers.
    pub(in crate::service) fn unanswered(&self, head: u64) -> bool {
        let now = szfriends_core::session::monotonic_now();
        let Some(s) = self.sessions.map.get(&head) else { return false };
        let twice = s.receipts.values().any(|r| r.paths.len() >= 2);
        let call = s.channel.remote_identity().is_some_and(|device| self.call_unanswered(device));
        now.saturating_sub(s.channel.last_heard()) >= CONFIRMED && (call || (twice && !self.answers(head)))
    }

    /// Whether the other side's system acknowledged what we wrote on session `id`, whatever the app there does.
    pub(in crate::service) fn reached(&self, id: u64) -> Option<bool> {
        let meta = &self.sessions.map.get(&id)?.meta;
        match (&meta.iroh_rx, meta.tcp_fd) {
            (Some(rx), _) => Some(meta.asked.is_none_or(|before| (rx.0)() > before)),
            (None, Some(fd)) => szfriends_helper_sys::tcp_info::all_acknowledged(fd),
            _ => None,
        }
    }

    /// Whether session `id` is known to work: their system answered what we wrote last, or they confirmed something
    /// just now. A connection that is gone does neither.
    fn answers(&self, id: u64) -> bool {
        let meta = self.sessions.map.get(&id).map(|s| &s.meta);
        self.reached(id) == Some(true) || meta.and_then(|m| m.confirmed_at).is_some_and(|at| at.elapsed() < CONFIRMED)
    }

    /// A frame whose arrival their system confirms ([`Self::answers`]).
    pub(in crate::service) fn send_message_on(&mut self, path: u64, frame: &Frame) -> bool {
        if self.reached(path) != Some(false) {
            if let Some(s) = self.sessions.map.get_mut(&path) {
                s.meta.asked = s.meta.iroh_rx.as_ref().map(|rx| (rx.0)());
            }
        }
        self.send_on(path, frame)
    }

    /// An offered file, or the answer to one, not confirmed within [`CONFIRMED`]: every line to that device is asked
    /// whether it is still there, and closes if not; what went over it goes another way then, or to the host. The offer
    /// itself goes over another line at once. It used to be looked at once, and never over Bluetooth: a picture then
    /// waited for as long as a silent line stayed open, half a minute (27 December 2026). It is looked at again until it
    /// is confirmed, less and less often.
    pub(in crate::service) fn unanswered_offers(&mut self) {
        let now = Instant::now();
        let mut due = Vec::new();
        for (&head, s) in self.sessions.map.iter_mut() {
            let expecting = &s.expecting;
            s.offered.retain(|offer| expecting.contains_key(&offer.wire));
            due.extend(s.offered.iter().enumerate().filter(|(_, o)| o.next <= now).map(|(at, _)| (head, at)));
        }
        for (head, at) in due {
            let Some(s) = self.sessions.map.get(&head).filter(|s| s.channel.is_established()) else { continue };
            let Some(offer) = s.offered.get(at) else { continue };
            let (wire, paths, sent, looks) = (offer.wire.clone(), offer.paths.clone(), offer.at, offer.looks);
            let (Some(token), device) = (s.expecting.get(&wire).cloned(), s.channel.remote_identity().copied()) else { continue };
            // It arrived, and they only take their time. Asked again, so that a line lost since is noticed.
            let last = paths.last().copied().unwrap_or(head);
            if self.answers(last) && sent.elapsed() < SLOW {
                self.send_message_on(last, &Frame::new(FrameType::Ping));
                // An answer goes over another line all the same: they confirm it the moment it arrives, and the file
                // waits for it.
                let answer = self.store.outbox_entry(&token).ok().flatten().is_some_and(|e| e.kind == OutboxKind::Answer);
                let other = (answer && paths.len() < 3).then(|| self.message_path(head, false, &paths)).flatten();
                let went = other.filter(|id| !paths.contains(id)).filter(|&id| self.offer_over(head, id, &token));
                self.offer_again(head, &wire, CONFIRMED, went);
                continue;
            }
            self.ask_lines();
            if let Some(device) = device {
                self.probe_device(&device, None);
            }
            let other = (paths.len() < 3).then(|| self.message_path(head, false, &paths)).flatten();
            let went = other.filter(|id| !paths.contains(id)).filter(|&id| self.offer_over(head, id, &token));
            if let Some(id) = went {
                let route = |id| self.sessions.map.get(&id).map_or(RouteMethod::None, |s| s.meta.race_route(&s.channel));
                crate::service::path_log::unanswered(last, route(last), route(id), sent.elapsed());
            }
            let wait = Duration::from_secs(4 << looks.min(4));
            self.offer_again(head, &wire, wait, went);
        }
    }

    /// The same answer once more, on another line. One that takes the file by blocks only: a second one by chunks would
    /// start the file again.
    fn answer_over(&mut self, head: u64, path: u64, entry: &OutboxEntry) -> bool {
        let Some(transfer) = crate::service::sessions::answer_transfer(entry).filter(|_| entry.state == OutboxState::Sending)
        else {
            return false;
        };
        let accepts = crate::service::sessions::answer_kind(entry) == "offer_reply" && {
            let payload: Option<serde_json::Value> = entry.payload.as_deref().and_then(|p| serde_json::from_slice(p).ok());
            payload.is_some_and(|p| p["accept"] == true)
        };
        if accepts && !self.sessions.map.get(&head).is_some_and(|s| s.block_receivers.contains(&transfer)) {
            return false;
        }
        let Some((_, frame)) = self.answer_frame(head, entry) else { return false };
        self.store.apply_outbox_event(&entry.entry_id, OutboxEvent::Written).is_ok() && self.send_message_on(path, &frame)
    }

    fn offer_again(&mut self, head: u64, wire: &str, wait: Duration, path: Option<u64>) {
        let offered = self.sessions.map.get_mut(&head).map(|s| &mut s.offered);
        if let Some(offer) = offered.and_then(|all| all.iter_mut().find(|o| o.wire == wire)) {
            offer.next = Instant::now() + wait;
            offer.looks += 1;
            offer.paths.extend(path);
        }
    }

    /// Sends an offer that waits on `head`, or the answer to one, over line `path` too. They keep it once, whichever
    /// comes first.
    fn offer_over(&mut self, head: u64, path: u64, token: &str) -> bool {
        let Ok(Some(entry)) = self.store.outbox_entry(token) else { return false };
        if entry.kind == OutboxKind::Answer {
            return self.answer_over(head, path, &entry);
        }
        if entry.kind != OutboxKind::Offer || entry.state != OutboxState::Sending {
            return false;
        }
        let Some((wire, frame)) = self.offer_frame(&entry) else { return false };
        if self.store.apply_outbox_event(token, OutboxEvent::Written).is_err() || !self.send_message_on(path, &frame) {
            return false;
        }
        // Each is confirmed: the second confirmation is not the file's (`acknowledged`).
        if let Some(s) = self.sessions.map.get_mut(&head) {
            s.other_acks.insert(wire);
        }
        true
    }

    /// The person does something, or waits for an answer: the lines this device has to others, to the relay and to the
    /// host, are asked whether they are still there. One that died without a word was noticed after 15 to 40 s; now one
    /// that says nothing for a second or two gets another beside it. Asked only then, never at rest.
    pub(in crate::service) fn ask_lines(&self) {
        crate::nearby::around::ask_relay();
        #[cfg(feature = "online")]
        if let Some(online) = &self.online {
            online.check_host();
        }
    }

    /// Whether a message waits for its first [`ASKED`]: the look after it comes in time, not up to a second later.
    pub(in crate::service) fn message_just_sent(&self) -> bool {
        self.sessions.map.values().any(|s| {
            s.receipts.values().any(|r| !r.asked) || s.offered.iter().any(|o| o.at.elapsed() < CONFIRMED + ASKED)
        })
    }

    /// A message that reached nobody within [`ASKED`]: the lines are asked, once for each and once for all together.
    pub(in crate::service) fn unanswered_messages(&mut self) {
        let mut paths = Vec::new();
        for receipt in self.sessions.map.values_mut().flat_map(|s| s.receipts.values_mut()) {
            if !receipt.asked && receipt.sent.elapsed() >= ASKED {
                receipt.asked = true;
                paths.extend(receipt.paths.last().copied());
            }
        }
        if paths.into_iter().any(|path| !self.answers(path)) {
            self.ask_lines();
        }
    }

    /// Messages sent and not confirmed within [`LATE`], on a session that confirmed nothing else either: to the mailbox
    /// as well. Whichever arrives first counts.
    #[cfg(feature = "online")]
    pub(in crate::service) fn late_messages(&mut self) {
        if !self.mailbox.takes_mail() {
            return;
        }
        let mut late = Vec::new();
        for s in self.sessions.map.values_mut() {
            if s.meta.confirmed_at.is_some_and(|at| at.elapsed() < LATE) {
                continue;
            }
            // Also those from before: the host connection may have ended before it had them. `also_send` knows.
            for (wire, receipt) in s.receipts.iter_mut().filter(|(_, r)| r.late || r.sent.elapsed() >= LATE) {
                receipt.late = true;
                late.extend(s.expecting.get(wire).cloned());
            }
        }
        let entry = |token: String| self.store.outbox_entry(token.strip_prefix("owner:").unwrap_or(&token)).ok().flatten();
        let mut late: Vec<OutboxEntry> = late.into_iter().filter_map(entry).collect();
        // As they were written: a group's texts stand in the order they arrive.
        late.sort_by(|a, b| a.created_at.total_cmp(&b.created_at).then_with(|| a.entry_id.cmp(&b.entry_id)));
        for entry in late {
            let Ok(Some(person)) = self.store.person_with_conversation(&entry.conversation_id) else { continue };
            let mut mail = std::mem::take(&mut self.mailbox);
            mail.also_send(self, &person, entry);
            self.mailbox = mail;
        }
    }

    /// Whether `entry` was written so long ago that the host gets it too, whatever the sessions still do with it. Not a
    /// file: what it is about goes over the session.
    #[cfg(feature = "online")]
    fn is_behind(&self, entry: &OutboxEntry) -> bool {
        if entry.kind == OutboxKind::Offer {
            return false;
        }
        let age = szfriends_core::store::unix_now() - entry.queued_at;
        let head = self.sessions.live_for(&entry.conversation_id).and_then(|id| self.sessions.map.get(&id));
        let confirms = head.and_then(|s| s.meta.confirmed_at).is_some_and(|at| at.elapsed() < LATE);
        age >= if confirms { BEHIND_IN_TURN } else { BEHIND }
    }

    /// Messages with a live session that nobody confirmed for [`BEHIND`]: to the mailbox as well. [`Self::late_messages`]
    /// knows only those a session carries now; one that waits on a session which lost its place, or that none took, went
    /// neither over a line nor to the host for as long as any session lived.
    #[cfg(feature = "online")]
    pub(in crate::service) fn left_behind(&mut self) {
        let looked = self.sessions.behind_looked;
        if !self.mailbox.takes_mail() || looked.is_some_and(|at| at.elapsed() < LATE) {
            return;
        }
        self.sessions.behind_looked = Some(Instant::now());
        let live: HashSet<String> = self.sessions.adopted_conversations().into_iter().collect();
        for conversation in live {
            let Ok(Some(person)) = self.store.person_with_conversation(&conversation) else { continue };
            let mut mail = std::mem::take(&mut self.mailbox);
            for entry in mail.recent(&self.store, &conversation, BEHIND) {
                if self.is_behind(&entry) && !self.group_waits(&entry.entry_id) {
                    mail.also_send(self, &person, entry);
                }
            }
            self.mailbox = mail;
        }
    }

    /// Which devices leave something of ours unanswered and say nothing else either. Their lines may look alive for a
    /// quarter of a minute more.
    pub(in crate::service) fn look_for_unheard(&mut self) {
        let now = szfriends_core::session::monotonic_now();
        let heard = |id: u64| self.sessions.map.get(&id).map(|s| now.saturating_sub(s.channel.last_heard()));
        let mut unheard = HashSet::new();
        for (&head, s) in &self.sessions.map {
            let Some(conversation) = s.conversation.as_ref().filter(|c| self.sessions.live_for(c) == Some(head)) else { continue };
            let asked = s.receipts.values().map(|r| r.sent).chain(s.offered.iter().map(|o| o.at)).min();
            if asked.is_none_or(|at| at.elapsed() < UNHEARD) {
                continue;
            }
            let lanes = self.sessions.groups.by_head.get(&head).into_iter().flat_map(|g| g.lanes.live().map(|(id, ..)| id));
            // Any device of theirs, over any line.
            let all = self.sessions.open_for(conversation).into_iter().chain(lanes);
            if all.filter_map(heard).min().is_some_and(|quiet| quiet >= UNHEARD) {
                unheard.insert(conversation.clone());
            }
        }
        if unheard != self.sessions.unheard {
            self.sessions.unheard = unheard;
            self.changed();
        }
    }

    /// The session that takes `entry`: the one carrying the conversation, or where that device may not have it, one with
    /// another of the person's devices that may (`store/apart.rs`).
    pub(in crate::service) fn target_for(&self, entry: &OutboxEntry) -> Option<u64> {
        let live = self.sessions.live_for(&entry.conversation_id);
        let conn = self.store.connection();
        let rule = apart::of_entry(conn, entry);
        // Nor does one go to a device whose app is too old to read it, while another of theirs is not.
        let written = matches!(entry.kind, OutboxKind::Message | OutboxKind::Group | OutboxKind::Change | OutboxKind::Offer);
        let oldest = if written { crate::service::routes::oldest_friend() } else { 0 };
        if rule.is_none() && oldest == 0 {
            return live;
        }
        let may = |id: &u64| {
            let device = self.sessions.map.get(id).and_then(|s| s.channel.remote_identity());
            device.is_some_and(|device| {
                rule.is_none_or(|rule| apart::friend_may(conn, &entry.conversation_id, rule, device))
                    && !szfriends_core::store::releases::before(conn, device, oldest)
            })
        };
        live.filter(may).or_else(|| {
            let open = self.sessions.open_for(&entry.conversation_id);
            open.into_iter().filter(|id| self.head_of(*id) == *id).find(may)
        })
    }

    /// Whether a live session carries `entry`, so that the mailbox need not: not once it waits there unconfirmed.
    #[cfg(feature = "online")]
    /// Nor once a small file was not brought in time (small_files.rs).
    pub(in crate::service) fn goes_directly(&self, entry: &OutboxEntry) -> bool {
        if crate::service::small_files::waits(self.store.connection(), entry) || self.is_behind(entry) {
            return false;
        }
        let head = self.target_for(entry).and_then(|id| self.sessions.map.get(&id));
        head.is_some_and(|s| {
            !s.receipts.iter().any(|(wire, r)| {
                let token = s.expecting.get(wire).map(|t| t.strip_prefix("owner:").unwrap_or(t));
                r.late && token == Some(entry.entry_id.as_str())
            })
        })
    }

    /// Another link joined `head`'s group: what waits unconfirmed for a while on the others goes on it now.
    pub(in crate::service) fn retry_on_new_path(&mut self, head: u64) {
        let now = Instant::now();
        let Some(session) = self.sessions.map.get_mut(&head) else { return };
        for receipt in session.receipts.values_mut().filter(|r| r.paths.len() < 3) {
            if receipt.paths.len() == 2 || receipt.deadline <= now + CONFIRMED - Duration::from_millis(500) {
                receipt.deadline = now;
            }
        }
        for offer in session.offered.iter_mut().filter(|o| o.paths.len() < 3 && o.at.elapsed() >= CONFIRMED) {
            offer.next = now;
        }
        self.unanswered_offers();
        self.retry_messages();
    }

    /// Only established links to the same verified device. A first-contact
    /// XX head remains valid for private messages, never for group traffic.
    pub(in crate::service) fn message_path(&self, head: u64, group: bool, tried: &[u64]) -> Option<u64> {
        let conversation = self.sessions.map.get(&head)?.conversation.as_deref()?;
        let other = self
            .sessions
            .groups
            .by_head
            .get(&head)
            .into_iter()
            .flat_map(|g| g.lanes.live().map(|(id, _, _)| id))
            .filter(|&id| id != head);
        std::iter::once(head)
            .chain(other)
            .filter_map(|id| {
                let session = self.sessions.map.get(&id)?;
                let channel = &session.channel;
                if session.meta.superseded
                    || !channel.is_established()
                    || channel.is_closed()
                    || (group && !channel.groups())
                    || (id != head
                        && (self.head_of(id) != head
                            || channel.pattern() != Pattern::IK
                            || session.meta.token_admitted
                            || self.carrier_conversation(id) != Some(conversation)))
                {
                    return None;
                }
                let uses = tried.iter().filter(|&&path| path == id).count();
                let route = session.meta.race_route(channel);
                Some((group && !channel.owner_groups(), uses, rank(route), id != head, id))
            })
            .min()
            .map(|(_, _, _, _, id)| id)
    }

    /// No radio write failure is needed. One-way loss can leave a live
    /// session receiving other traffic without a single receipt coming back.
    pub(in crate::service) fn retry_messages(&mut self) {
        let now = Instant::now();
        let due: Vec<_> = self
            .sessions
            .map
            .iter()
            .flat_map(|(&head, s)| {
                s.receipts
                    .iter()
                    .filter_map(move |(wire, receipt)| (receipt.deadline <= now).then(|| (head, wire.clone())))
            })
            .take(16)
            .collect();
        if due.is_empty() {
            return;
        }
        let mut asked = HashSet::new();
        let mut refill = HashSet::new();
        // One flush for what goes again, before any of it does.
        let _ = self.store.begin_batch();
        for (head, wire) in due {
            let last = self.sessions.map.get(&head).and_then(|s| s.receipts.get(&wire)?.paths.last().copied());
            let answers = last.is_some_and(|path| self.answers(path));
            if !answers {
                self.ask_lines();
            }
            let Some(s) = self.sessions.map.get_mut(&head) else { continue };
            let Some(mut receipt) = s.receipts.remove(&wire) else { continue };
            let Some(token) = s.expecting.get(&wire) else { continue };
            let token = token.strip_prefix("owner:").unwrap_or(token).to_owned();
            if !s.in_flight.contains(&token) || !s.meta.adopted || s.meta.superseded || s.channel.is_closed() {
                continue;
            }
            // Bounded retries, then refresh a stalled session once. A call
            // or an active file transfer owns its link until it finishes.
            let Some(conv) = s.conversation.clone() else { continue };
            let entry = match self.store.outbox_entry(&token) {
                Ok(Some(e)) if e.state == OutboxState::Sending && e.conversation_id == conv => e,
                Ok(other) => {
                    s.in_flight.remove(&token);
                    s.expecting.remove(&wire);
                    // Mailbox or mesh delivery can free the last slot without
                    // any more direct ACKs to wake the waiting outbox.
                    if s.meta.more_waits && other.is_some_and(|e| e.state == OutboxState::Delivered && e.conversation_id == conv) {
                        refill.insert(head);
                    }
                    continue;
                }
                Err(_) => {
                    receipt.deadline = now + Duration::from_secs(3);
                    s.receipts.insert(wire, receipt);
                    continue;
                }
            };
            if answers && receipt.sent.elapsed() < SLOW {
                receipt.deadline = now + CONFIRMED;
                s.receipts.insert(wire, receipt);
                // So that a connection lost since is noticed by the next look.
                if let Some(path) = last.filter(|path| asked.insert(*path)) {
                    self.send_message_on(path, &Frame::new(FrameType::Ping));
                }
                continue;
            }
            // Another device of theirs is connected and passes it on: this one is not waited for.
            if receipt.paths.len() >= 2 && !answers && !self.calls.using_media() && !self.sessions.moving() {
                let silent = self.silent_beside_another_device(head, &conv, receipt.sent.elapsed());
                if !silent.is_empty() {
                    log!("messages: no answer from one of their devices, they go to another one of theirs");
                    silent.into_iter().for_each(|id| self.close(id, CloseReason::Expired));
                    continue;
                }
            }
            if receipt.paths.len() >= 3 {
                if self.calls.using_media() || self.sessions.moving() {
                    receipt.deadline = now + Duration::from_secs(3);
                } else if entry.attempts <= 3 && !(answers && receipt.sent.elapsed() < STUCK) {
                    self.close(head, CloseReason::Expired);
                    continue;
                } else {
                    // Already reconnected once. Do not churn the session.
                    // Wait for a new carrier before another delivery pass.
                    let fresh = self
                        .message_path(head, entry.kind == OutboxKind::Group, &receipt.paths)
                        .is_some_and(|id| !receipt.paths.contains(&id));
                    if fresh {
                        receipt.paths.clear();
                        receipt.progress_after = None;
                    } else if entry.kind == OutboxKind::Message && entry.attempts > 3 {
                        // A later peer ACK proves progress even when the carrier never
                        // changes. Spend this chance once, keeping the original wire ID.
                        let confirmed = self.sessions.map.get(&head).and_then(|s| s.meta.confirmed_at);
                        if receipt.progress_after.zip(confirmed).is_some_and(|(after, ack)| ack > after) {
                            receipt.progress_after = None;
                            if let Some(path) = self.retry_message(head, &entry, &wire, &receipt.paths) {
                                receipt.paths.push(path);
                            }
                        }
                    }
                    receipt.deadline = now + Duration::from_secs(if fresh { 1 } else { 20 });
                }
            } else {
                receipt.deadline = now + Duration::from_secs(2 << receipt.paths.len());
                if let Some(path) = self.retry_message(head, &entry, &wire, &receipt.paths) {
                    let route = |id| self.sessions.map.get(&id).map_or(RouteMethod::None, |s| s.meta.race_route(&s.channel));
                    let over = last.unwrap_or(head);
                    crate::service::path_log::unanswered(over, route(over), route(path), receipt.sent.elapsed());
                    receipt.paths.push(path);
                    if receipt.paths.len() == 3 && entry.kind == OutboxKind::Message {
                        receipt.progress_after = Some(Instant::now());
                    }
                    self.last_known_soon();
                    let device = self.sessions.map.get(&head).and_then(|s| s.channel.remote_identity().copied());
                    if let Some(device) = device.filter(|_| !answers) {
                        self.probe_device(&device, None);
                    }
                }
            }
            self.sessions.map.get_mut(&head).unwrap().receipts.insert(wire, receipt);
        }
        if self.end_store_batch() {
            for head in refill {
                self.deliver_more(head);
            }
        }
    }

    /// Every session with `head`'s device that has said nothing for `quiet`, when a session with another device of the
    /// same person is open; none otherwise.
    fn silent_beside_another_device(&self, head: u64, conversation: &str, quiet: Duration) -> Vec<u64> {
        let now = szfriends_core::session::monotonic_now();
        let device = |id: u64| self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
        let heard = |id: u64| {
            self.sessions.map.get(&id).is_some_and(|s| now.saturating_sub(s.channel.last_heard()) < quiet)
        };
        let Some(this) = device(head) else { return Vec::new() };
        let open = self.sessions.open_for(conversation);
        // One at rest says nothing either; it only must not have left something of ours unanswered.
        let there = |id: u64| heard(id) || self.reached(id) != Some(false);
        if !open.iter().any(|&id| device(id).is_some_and(|d| d != this) && there(id)) {
            return Vec::new();
        }
        let lanes = self.sessions.groups.by_head.get(&head).into_iter().flat_map(|g| g.lanes.live().map(|(id, ..)| id));
        let all: std::collections::BTreeSet<u64> = open.into_iter().chain(lanes).collect();
        let mut silent: Vec<u64> = all.into_iter().filter(|&id| device(id) == Some(this) && !heard(id)).collect();
        // The one that waits goes last, so that no other of that device takes over from it.
        silent.sort_by_key(|&id| id == head);
        if silent.last() == Some(&head) { silent } else { Vec::new() }
    }

    fn retry_message(&mut self, head: u64, entry: &OutboxEntry, wire: &str, tried: &[u64]) -> Option<u64> {
        let person = self.store.person_with_conversation(&entry.conversation_id).ok()??;
        if person.relation != Relation::Friend || person.key_change_pending {
            return None;
        }
        let path = self.message_path(head, entry.kind == OutboxKind::Group, tried)?;
        let (original, frame) = self.frame_for_entry(path, entry, &person)?;
        if original != wire {
            return None;
        }
        self.store.apply_outbox_event(&entry.entry_id, OutboxEvent::Written).ok()?;
        self.send_message_on(path, &frame);
        Some(path)
    }
}
