//! What a phone app in the background lets go of, so that the phone can sleep: its connection to the Friends host is
//! asked to be quiet and to say when something waits (`mailbox_new`), Bluetooth and the LAN are no longer searched, and
//! once nothing went on for a minute its direct connections and the relay's go. This device stays reachable: whoever
//! has something for it finds it over the host, and a connection comes back for that.
//!
//! A connection is let go only with a peer that knows what it means (`CAPABILITY_RESTS`): an older one would dial again
//! at once, for nothing. Neither side then dials the other without something to say.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use szfriends_core::store::{often::Often, unix_now, Person, Relation};
use szfriends_core::wire::{status::flag, CloseReason};

use super::State;
use crate::nearby::Searching;

/// Moving to another app and back lets go of nothing.
const SETTLED: Duration = Duration::from_secs(10);
/// Connections go after this long without anything between this device and anybody.
const IDLE: Duration = Duration::from_secs(60);
/// After a wake everything is as in front for this long.
const AWAKE: Duration = Duration::from_secs(10);
/// A file somebody offers keeps the connection this long, for the person to take it. Taken later, a new one is made.
const OFFER_KEEPS: f64 = 600.0;
/// What changed on one of the person's devices (read marks, settings) wakes a resting other one this often at most.
/// New messages do not wait for it (`mailbox/siblings.rs`). Where none of them answers, the next look for them comes
/// after twice as long each time: a computer may be off for days.
const NEWS_APART: f64 = 300.0;
const NEWS_APART_MOST: f64 = 3600.0;
/// One look for them.
const NEWS_LOOK: Duration = Duration::from_secs(20);

#[derive(Debug, Default)]
pub(crate) struct Rest {
    /// In the background since.
    since: Option<Instant>,
    on: bool,
    /// The kind of network the host was told this device rests on.
    told: Option<String>,
    /// The direct connections went; nothing is dialed without a reason.
    links: bool,
    /// When something last went on, with what that is judged by: the store's version, what is new in it, and the open
    /// sessions.
    busy: Option<Instant>,
    seen: (u64, (i64, i64, i64), usize),
    awake: Option<Instant>,
    /// Devices that let go of us, until the next session with them.
    peers: HashMap<[u8; 32], f64>,
    /// When the last session with another device of ours ended for a rest, and whether something changed since.
    own_ended: f64,
    own_news: bool,
    /// Looking for them since, and how often none answered.
    own_look: Option<Instant>,
    own_missed: i32,
}

/// Open, with somebody who knows what letting it go means.
fn can_rest(session: &super::sessions::Session) -> bool {
    session.channel.is_established() && !session.channel.is_closed() && session.channel.rests()
}

impl State {
    /// Whether this phone app is in the background for good, and the host is asked to be quiet.
    pub(crate) fn at_rest(&self) -> bool {
        self.rest.on
    }

    /// Something came for this device, or it was woken: connections may come back.
    pub(crate) fn rest_interrupted(&mut self) {
        self.rest.links = false;
        self.rest.busy = Some(Instant::now());
        self.rest.awake = Some(Instant::now());
        crate::nearby::quic::rest(false);
        // Whoever was left alone meanwhile (`nearby/known.rs`).
        self.schedule_reconsider();
    }

    pub(super) fn rest_tick(&mut self) {
        self.rest_peers_back();
        self.look_for_own_devices();
        let now = Instant::now();
        if !self.phone_in_background() || self.nearby.shut_down {
            if self.rest.since.take().is_some() && std::mem::take(&mut self.rest.on) {
                self.rest_over();
            }
            return;
        }
        let since = *self.rest.since.get_or_insert(now);
        if now.duration_since(since) < SETTLED {
            return;
        }
        if !std::mem::replace(&mut self.rest.on, true) {
            self.rest.busy = Some(now);
            #[cfg(feature = "online")]
            self.mailbox.prompt(1.0);
        }
        self.tell_host_rest();
        let awake = self.awake_at_rest();
        let busy = self.rest_busy();
        self.search_nearby(awake || busy);
        if busy {
            self.rest.busy = Some(now);
        }
        if self.rest.busy.is_some_and(|at| now.duration_since(at) < IDLE) {
            return;
        }
        // Again after somebody's dial brought one back.
        if !self.rest.links || self.sessions.map.values().any(can_rest) {
            if self.rest_waits() {
                self.rest.busy = Some(now);
                return;
            }
            self.let_links_go();
        }
        if !self.sessions.map.values().any(|s| !s.channel.is_closed()) {
            crate::nearby::quic::rest(true);
        }
    }

    fn rest_over(&mut self) {
        self.rest.told = None;
        self.rest_interrupted();
        self.search_nearby(true);
        #[cfg(feature = "online")]
        {
            if let Some(online) = &self.online {
                online.online.links(|_, host| host.set_rest(None));
            }
            self.mailbox.prompt(0.0);
        }
        // Whoever is around is connected again without waiting to be asked.
        self.schedule_reconsider();
        #[cfg(feature = "online")]
        self.reach_online();
    }

    fn tell_host_rest(&mut self) {
        #[cfg(feature = "online")]
        {
            let flags = self.routes.local.flags;
            let kind = match flags {
                f if f & flag::ETHERNET != 0 => "ethernet",
                f if f & flag::WIFI != 0 => "wifi",
                f if f & flag::CELLULAR != 0 => "mobile",
                _ => "other",
            };
            let Some(online) = &self.online else {
                self.rest.told = None;
                return;
            };
            if self.rest.told.as_deref() != Some(kind) {
                self.rest.told = Some(kind.to_owned());
                online.online.links(move |_, host| host.set_rest(Some(kind.to_owned())));
            }
        }
    }

    /// Searching for others nearby: not at rest, except now and then where only that finds anybody.
    fn search_nearby(&mut self, awake: bool) {
        #[cfg(feature = "online")]
        let host = self.online.as_ref().is_some_and(|o| o.is_available());
        #[cfg(not(feature = "online"))]
        let host = false;
        let how = if awake || !self.rest.on {
            Searching::Always
        } else if host || self.routes.platform.validated == Some(true) {
            Searching::Never
        } else if self.anything_waits() {
            Searching::Always
        } else {
            Searching::NowAndThen
        };
        for adapter in &mut self.nearby.adapters {
            adapter.searching(how);
        }
    }

    /// Something goes on, by what costs nothing to look at.
    fn rest_busy(&mut self) -> bool {
        let open = self.sessions.map.values().filter(|s| s.channel.is_established() && !s.channel.is_closed()).count();
        // The version alone moves every minute, with writes that are no news (what waits is looked at for its age).
        let version = self.store.version();
        let news = match version == self.rest.seen.0 {
            true => self.rest.seen.1,
            #[cfg(feature = "online")]
            false => self.wake_cursor(),
            #[cfg(not(feature = "online"))]
            false => (version as i64, 0, 0),
        };
        let seen = (version, news, open);
        let before = std::mem::replace(&mut self.rest.seen, seen);
        seen.1 != before.1
            || seen.2 > before.2
            || self.sessions.moving()
            || self.pulls.current.is_some()
            || self.boost.active()
            || self.calls.using_media()
            || self.sessions.map.values().any(|s| !s.channel.is_established())
    }

    /// Shortly after a wake.
    fn awake_at_rest(&self) -> bool {
        self.rest.awake.is_some_and(|at| at.elapsed() < AWAKE)
    }

    /// All that waits for `person` is on the host already, and this device is at rest: they fetch it there. Looking for
    /// somebody who is away for days would have the phone awake every minute.
    pub(crate) fn left_to_mailbox(&self, person: &Person) -> bool {
        #[cfg(feature = "online")]
        if self.rest.on && !self.awake_at_rest() && !self.calls.dialing(&person.conversation_id) {
            let root = person.identity_key;
            return self
                .store
                .pending_outbox(&person.conversation_id)
                .is_ok_and(|waiting| !waiting.is_empty() && waiting.iter().all(|entry| self.mailbox.left(&self.store, entry, root.as_ref())));
        }
        let _ = person;
        false
    }

    /// What this person's devices take in groups, while friends are to be asked for so that they hear it: after an update
    /// two friends with nothing to send would not meet, and a group of theirs would stay as it was. Not at rest.
    #[cfg(feature = "online")]
    pub(crate) fn groups_to_tell(&self) -> Option<[u8; 8]> {
        self.store.group_devices().filter(|_| !self.rest.on || self.awake_at_rest())
    }

    /// Something waits that a connection open now can still bring over.
    fn rest_waits(&self) -> bool {
        self.sessions
            .map
            .values()
            .filter(|s| s.meta.live && !s.channel.is_closed())
            .filter_map(|s| self.store.person_with_conversation(s.conversation.as_deref()?).ok().flatten())
            .any(|person| self.waits_for(&person) || self.asks_about_file(&person))
    }

    fn asks_about_file(&self, person: &Person) -> bool {
        let since = unix_now() - OFFER_KEEPS;
        self.store.file_offered_since(&person.conversation_id, since).unwrap_or(false)
    }

    /// The connections went, and no file moves over one that came back: mobile data beside Wi-Fi is let go too, with
    /// its own endpoint and the system's request that keeps it on.
    pub(crate) fn rests_from_connections(&self) -> bool {
        self.rest.links && !self.sessions.moving()
    }

    /// Whether this phone rests, or a device of `person`.
    pub(crate) fn rests_with(&self, person: &Person) -> bool {
        // One just closed, whose reason is looked at in a moment (`closed`), counts too.
        let ending = |s: &super::sessions::Session| {
            s.channel.is_closed() && s.conversation.as_deref() == Some(person.conversation_id.as_str())
        };
        self.rest.on
            || self.sessions.map.values().any(ending)
            || !self.rest.peers.is_empty()
                && (person.identity_key.is_some_and(|key| self.rest.peers.contains_key(&key))
                    || self.friend_other_devices(person).iter().any(|d| self.rest.peers.contains_key(&d.device_key)))
    }

    fn anything_waits(&self) -> bool {
        #[cfg(feature = "online")]
        let caller_pending = self.expected_caller().is_some();
        #[cfg(not(feature = "online"))]
        let caller_pending = false;

        // While at rest an open chat alone never makes a peer deliverable. With
        // no call or in-memory request, only persisted work can justify a scan.
        if self.rest.on && !caller_pending && !self.calls.busy()
            && !self.group_files.shared.has_reach() && !self.shares.has_waiting_request()
        {
            if self.no_persisted_nearby_work() {
                return false;
            }
            if self.receiving_friend_waits() {
                return true;
            }
        }
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        people.iter().any(|p| p.relation == Relation::Friend && self.waits_for(p))
    }

    /// Find one friend through the small Receiving index and confirm with the ordinary wait predicate.
    /// An unavailable index or changing candidate leaves the complete contact walk in charge.
    fn receiving_friend_waits(&self) -> bool {
        let Ok(conversation) = self.store.connection().often(
            "SELECT incoming.conversation_id FROM transfers AS incoming INDEXED BY transfers_incoming_wait
             WHERE incoming.outgoing = 0 AND incoming.state IS 4
               AND EXISTS(SELECT 1 FROM friends WHERE conversation_id = incoming.conversation_id AND relation = ?1)
             LIMIT 1",
            [Relation::Friend as i64],
            |row| row.get::<_, String>(0),
        ) else {
            return false;
        };
        self.store
            .person_with_conversation(&conversation)
            .ok()
            .flatten()
            .is_some_and(|person| person.relation == Relation::Friend && self.waits_for(&person))
    }

    fn no_persisted_nearby_work(&self) -> bool {
        let conn = self.store.connection();
        let has_work = |sql| {
            conn.prepare_cached(sql).and_then(|mut query| query.query_row([], |row| row.get::<_, bool>(0)))
        };
        // One SQLite snapshot for all durable reasons to scan. Only the
        // statements are cached, so other writers' commits remain visible.
        let work = has_work(
            "SELECT EXISTS(SELECT 1 FROM outbox INDEXED BY outbox_waiting_since WHERE state IN (0,1,2))
                 OR EXISTS(SELECT 1 FROM transfers INDEXED BY transfers_incoming_wait
                           WHERE outgoing = 0 AND state IS 4 LIMIT 1)
                 OR EXISTS(SELECT 1 FROM sync_state INDEXED BY sync_again_asked
                           WHERE key >= 'again/' AND key < 'again0' AND typeof(value)='integer' AND value=1)"
        ).or_else(|_| {
            // If the optional Get again index is unavailable, keep the earlier coarse gate.
            has_work(
                "SELECT EXISTS(SELECT 1 FROM outbox INDEXED BY outbox_waiting_since WHERE state IN (0,1,2))
                     OR EXISTS(SELECT 1 FROM transfers INDEXED BY transfers_incoming_wait
                               WHERE outgoing = 0 AND state IS 4 LIMIT 1)
                     OR EXISTS(SELECT 1 FROM sync_state WHERE key GLOB 'again/*')"
            )
        }).or_else(|_| {
            // The receiving index is optional. Any history with no usable
            // index still takes the old contact walk, with no full table scan.
            has_work(
                "SELECT EXISTS(SELECT 1 FROM outbox INDEXED BY outbox_waiting_since WHERE state IN (0,1,2))
                     OR EXISTS(SELECT 1 FROM transfers)
                     OR EXISTS(SELECT 1 FROM sync_state WHERE key GLOB 'again/*')"
            )
        });
        matches!(work, Ok(false))
    }

    fn waits_for(&self, person: &Person) -> bool {
        self.has_deliverable(person)
            || self.calls.dialing(&person.conversation_id)
            || !self.store.unfinished_incoming_transfers(&person.conversation_id).unwrap_or_default().is_empty()
    }

    /// The app stops running now, until something wakes it: what the clock would do in a minute happens at once.
    pub(super) fn rest_now(&mut self) {
        // The app stops in a moment, and with it what waits to be said.
        self.tell_first();
        self.told();
        let now = Instant::now();
        self.rest.since.get_or_insert(now);
        self.rest.on = true;
        self.tell_host_rest();
        self.let_links_go();
        self.rest.awake = None;
        self.rest.busy = now.checked_sub(IDLE);
    }

    fn let_links_go(&mut self) {
        let going = self.sessions.map.iter().filter(|(_, s)| can_rest(s));
        let (ids, peers): (Vec<u64>, Vec<_>) = going.map(|(id, s)| (*id, s.channel.remote_identity().copied())).unzip();
        // What our other devices were not told yet stays to be told when only a friend's connection goes.
        let own = peers.iter().flatten().any(|device| self.is_own_device(device));
        if !std::mem::replace(&mut self.rest.links, true) || own {
            self.own_devices_told();
        }
        for id in &ids {
            self.close(*id, CloseReason::Resting);
            self.service(*id);
        }
        if !ids.is_empty() {
            crate::log!("at rest: {} connection(s) let go", ids.len());
        }
    }

    fn own_devices_told(&mut self) {
        self.rest.own_ended = unix_now();
        self.rest.own_news = false;
        self.rest.own_look = None;
        self.rest.own_missed = 0;
    }

    /// Something changed here that a resting device of ours, or one this phone let go, does not know yet.
    fn look_for_own_devices(&mut self) {
        if !self.rest.own_news {
            return;
        }
        let open = self.sessions.map.values().filter(|s| s.channel.is_established() && !s.channel.is_closed());
        if open.filter_map(|s| s.channel.remote_identity()).any(|device| self.is_own_device(device)) {
            return self.own_devices_told();
        }
        match self.rest.own_look {
            Some(since) if since.elapsed() >= NEWS_LOOK => {
                self.rest.own_look = None;
                self.rest.own_ended = unix_now();
                self.rest.own_missed += 1;
            }
            Some(_) => {}
            None => {
                let apart = (NEWS_APART * f64::from(1 << self.rest.own_missed.min(5))).min(NEWS_APART_MOST);
                if unix_now() - self.rest.own_ended >= apart {
                    self.rest.own_look = Some(Instant::now());
                    self.schedule_reconsider();
                    #[cfg(feature = "online")]
                    self.reach_online();
                }
            }
        }
    }

    /// A session ended because the other device rests.
    pub(crate) fn peer_rests(&mut self, device: [u8; 32]) {
        self.rest.peers.insert(device, unix_now());
        if self.is_own_device(&device) {
            self.own_devices_told();
        }
    }

    fn rest_peers_back(&mut self) {
        if self.rest.peers.is_empty() {
            return;
        }
        let open = self.sessions.map.values().filter(|s| s.channel.is_established() && !s.channel.is_closed());
        let back: Vec<[u8; 32]> = open.filter_map(|s| s.channel.remote_identity().copied()).collect();
        self.rest.peers.retain(|device, _| !back.contains(device));
    }

    /// Whether `device` is left alone: one of the two rests, and there is nothing to say.
    pub(crate) fn left_alone(&self, device: &[u8; 32], conversation: Option<&str>) -> bool {
        let own = self.is_own_device(device);
        // Our other devices may be switched off for days: at rest they are not looked for either.
        let resting = self.rest.links || (own && self.rest.on && !self.awake_at_rest());
        if !resting && !self.rest.peers.contains_key(device) {
            return false;
        }
        if own {
            return self.rest.own_look.is_none();
        }
        let person = match conversation {
            Some(conversation) => self.store.person_with_conversation(conversation),
            None => self.store.person_with_identity_key(device),
        };
        let Some(person) = person.ok().flatten().filter(|p| p.relation == Relation::Friend) else { return false };
        #[cfg(feature = "online")]
        if self.expects_caller(&person) {
            return false;
        }
        !self.waits_for(&person)
    }

    /// Something changed here while a device of ours rests: it hears of it, not at once.
    pub(crate) fn news_for_resting_devices(&mut self) {
        let resting = self.rest.links || self.rest.peers.keys().any(|device| self.is_own_device(device));
        if resting && !self.rest.own_news && self.devices.engine.capture_local_changes(&self.store) > 0 {
            self.rest.own_news = true;
        }
    }
}
