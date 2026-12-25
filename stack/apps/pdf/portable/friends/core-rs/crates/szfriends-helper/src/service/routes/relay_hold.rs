//! What waits a moment when only the relay carries a pair (ADR 0032): a text, a group text or a file's offer goes on
//! the relay only once the pair has been on it alone for [`HOLD`], counted from when the relay became its only link
//! (or this device's network changed), not from when the text was written. A session that starts on the relay gets its
//! direct path within that time or, mostly, never: 25 of the 26 of the owner's sessions that ever got one had it
//! within 2 s, 24 within 1 s (30 sessions, December 2026). So a text written to somebody reached only by the relay
//! waits at most once, and not at all once the relay has carried for two seconds. Receipts, answers and calls never
//! wait. Nothing waits in a phone app that is not in front: the system may stop it before the time is up.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use szfriends_core::wire::RouteMethod;

use super::Work;
use crate::service::State;

/// How long the direct routes have the pair to themselves.
const HOLD: Duration = Duration::from_millis(2000);
/// How often a held text looks for a better link.
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// Direct is tried every second for this long after the relay became a pair's only link, whatever the work.
const TRY_FOR: Duration = Duration::from_secs(30);
/// Then, with nothing going on between the two: this often for [`QUIET_FOR`], and after that, or at once in a phone app
/// in the background, only every [`REST`].
const QUIET: Duration = Duration::from_secs(15);
const QUIET_FOR: Duration = Duration::from_secs(300);
const REST: Duration = Duration::from_secs(300);

/// A conversation whose only link is the relay.
#[derive(Clone, Copy, Debug)]
struct Alone {
    since: Instant,
    /// The app left the front meanwhile: what comes next does not wait either.
    over: bool,
}

impl Alone {
    fn holds(&self, now: Instant) -> bool {
        !self.over && now.saturating_duration_since(self.since) < HOLD
    }
}

/// How long the connections of an app that just came may take to say what it can.
const APP_SETTLES: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug, Default)]
pub(crate) struct RelayHold {
    /// By conversation, written by [`State::relay_hold_pass`] alone.
    alone: HashMap<String, Alone>,
    /// Conversations with something held, and what the app showed when it was: that conversation, or a group's.
    held: HashMap<String, Option<String>>,
    /// By pair: since when nothing goes on between the two.
    quiet: HashMap<String, Instant>,
    /// Whether this app was in the background at the last pass (a phone's; a computer never says so).
    background: bool,
    /// Whether the friends heard of this run's start.
    greeted: bool,
    /// Since when a chat app is there.
    app_since: Option<Instant>,
}

impl RelayHold {
    /// The network changed: every direct route has its chance again.
    pub(super) fn restart(&mut self) {
        self.alone.clear();
        self.quiet.clear();
    }
}

/// A phone, or a test home playing one.
pub(in crate::service) fn phone() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
        || (cfg!(feature = "netsim") && std::env::var_os("SZFRIENDS_TEST_QUIC_PHONE").is_some_and(|v| v == "1"))
}

impl State {
    /// Whether this is a phone app in the background, as its platform says.
    pub(crate) fn phone_in_background(&self) -> bool {
        self.routes.background && phone()
    }

    /// Whether the relay is the only link session `head` has for small things to `conversation`. What holds and what
    /// lets go both ask this, so nothing is held that the pass does not count the time of.
    fn relay_alone(&self, conversation: &str, head: u64) -> bool {
        self.sessions.live_for(conversation) == Some(head)
            && self.sessions.map.get(&head).is_some_and(|s| s.meta.adopted)
            && self
                .message_path(head, false, &[])
                .and_then(|path| self.sessions.map.get(&path))
                .is_some_and(|s| s.meta.race_route(&s.channel) == RouteMethod::Relay)
    }

    /// Whether what goes to `conversation`, carried by session `head`, waits for a direct route now.
    pub(crate) fn hold_for_direct(&mut self, conversation: &str, head: u64) -> bool {
        if self.phone_in_background() || !self.relay_alone(conversation, head) {
            return false;
        }
        // Not counted yet: the relay became the only link just now, and the pass after this input starts its time.
        let now = Instant::now();
        let hold = self.routes.hold.alone.get(conversation).is_none_or(|alone| alone.holds(now));
        if hold && !self.routes.hold.held.contains_key(conversation) {
            let shown = self.shown_with(conversation);
            self.routes.hold.held.insert(conversation.to_owned(), shown);
        }
        hold
    }

    /// What the app shows now that something to `conversation` may have been written in: it, or a group's thread.
    fn shown_with(&self, conversation: &str) -> Option<String> {
        if self.notify_focused(conversation) {
            return Some(conversation.to_owned());
        }
        // A store without groups has no such table.
        let mut query = self.store.connection().prepare("SELECT 'group:' || gid FROM group_threads").ok()?;
        let threads: Vec<String> = query.query_map([], |row| row.get(0)).ok()?.flatten().collect();
        threads.into_iter().find(|thread| self.notify_focused(thread))
    }

    /// Whether a chat app is there and has said whether it takes calls: a connection made before that promises none for
    /// as long as it lasts (`calls/early.rs`). Only one of an app's connections may say so: the others get a moment.
    fn chat_app_there(&mut self) -> bool {
        if !self.clients.values().any(|c| c.connection.client().is_some_and(|c| crate::service::mesh::chat_app(&c.app_id))) {
            return false;
        }
        let since = *self.routes.hold.app_since.get_or_insert_with(Instant::now);
        self.calls_taken() > 0 || since.elapsed() >= APP_SETTLES
    }

    /// After every input: since when each conversation has the relay alone, and what was held goes once a better link
    /// came, its time is up or the app leaves the front.
    pub(super) fn relay_hold_pass(&mut self) {
        let background = self.phone_in_background();
        if std::mem::replace(&mut self.routes.hold.background, background) && !background {
            self.last_known_again();
            // The first time of a run waits for the app, below.
            if self.routes.hold.greeted {
                self.greet_friends();
            }
        }
        // A phone may have been started by a push: its platform says whether it is in front.
        if !self.routes.hold.greeted && !background && (!phone() || self.routes.told) && self.chat_app_there() {
            self.routes.hold.greeted = true;
            self.greet_friends();
        }
        let live = self.sessions.map.iter().filter_map(|(id, s)| Some((*id, s.conversation.clone()?)));
        let live: Vec<(u64, String)> = live.collect();
        let alone: Vec<String> =
            live.into_iter().filter(|(id, c)| self.relay_alone(c, *id)).map(|(_, conversation)| conversation).collect();
        let now = Instant::now();
        self.routes.hold.alone.retain(|key, _| alone.contains(key));
        for key in alone {
            self.routes.hold.alone.entry(key).or_insert(Alone { since: now, over: false });
        }
        if self.routes.hold.held.is_empty() {
            return;
        }
        let phone = phone();
        for (conversation, shown) in std::mem::take(&mut self.routes.hold.held) {
            // An app tells which conversation it shows and, as it leaves the front, that it shows none: at once, where
            // the platform's own word for the background comes up to a second later, or never (an iPhone's).
            let left = background || (phone && shown.as_ref().is_some_and(|thread| !self.notify_focused(thread)));
            let holds = match self.routes.hold.alone.get_mut(&conversation) {
                Some(alone) => {
                    alone.over |= left;
                    alone.holds(now)
                }
                None => false,
            };
            if holds {
                self.routes.hold.held.insert(conversation, shown);
            } else if let Some(id) = self.sessions.live_for(&conversation) {
                self.deliver_pending(id);
            }
        }
    }

    pub(super) fn relay_hold_wakeup(&self) -> Option<Duration> {
        (!self.routes.hold.held.is_empty()).then_some(LOOK_EVERY)
    }

    /// How often iroh punches toward a pair whose relay alone carries it: every second while anything goes on between
    /// the two and for the first half minute, else every 15 s for five minutes, then every five minutes (iroh itself
    /// looks once a minute, and at once when an address changes). In a phone app in the background an open
    /// conversation is nothing going on.
    pub(super) fn punch_pace(&mut self, key: &str, work: Work) -> Duration {
        let background = self.phone_in_background();
        let hold = &mut self.routes.hold;
        if work == Work::Moving || (work == Work::Open && !background) {
            hold.quiet.remove(key);
            return Duration::from_secs(1);
        }
        let quiet = hold.quiet.entry(key.to_owned()).or_insert_with(Instant::now).elapsed();
        if background {
            REST
        } else if hold.alone.get(key).is_some_and(|alone| alone.since.elapsed() < TRY_FOR) {
            Duration::from_secs(1)
        } else if quiet < QUIET_FOR {
            QUIET
        } else {
            REST
        }
    }
}
