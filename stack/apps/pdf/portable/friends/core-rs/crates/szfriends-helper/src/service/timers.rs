//! When the service looks at its sessions again, and the periodic work it does then (split from `sessions.rs`).

use std::time::{Duration, Instant};

use szfriends_core::session::monotonic_now;
use szfriends_core::store::unix_now;

use super::State;

impl State {
    /// The next time the service should look at its sessions.
    pub fn next_wakeup(&self) -> Duration {
        let now = monotonic_now();
        let timers = self.sessions.map.values().filter_map(|s| s.channel.poll_timeout()).chain(self.pull_due()).min();
        let flush = self
            .sessions
            .map
            .values()
            .filter_map(|s| s.flush_due)
            .chain(self.store.block_flush_due())
            .chain(self.finishing_due())
            .min();
        // Nothing else due: the loop's own timers decide (`tick_every`).
        let mut wait = timers.map_or(IDLE_TICK, |at| at.saturating_sub(now));
        if let Some(at) = flush {
            wait = wait.min(at.saturating_duration_since(Instant::now()));
        }
        let devices = [self.devices.capture_at, self.devices.groups_at, self.devices.code_deadline.map(|(_, at)| at), self.devices.refresh_at];
        if let Some(at) = devices.into_iter().flatten().min_by(f64::total_cmp) {
            wait = wait.min(Duration::from_secs_f64((at - unix_now()).max(0.0)));
        }
        if let Some(at) = self.nearby_wakeup() {
            wait = wait.min(Duration::from_secs_f64((at - unix_now()).max(0.0)));
        }
        if let Some(routes) = self.routes_wakeup() {
            wait = wait.min(routes);
        }
        #[cfg(feature = "online")]
        if let Some(at) = self.mailbox_due() {
            wait = wait.min(Duration::from_secs_f64((at - unix_now()).max(0.0)));
        }
        wait
    }

    /// When the mailbox looks again because something was written: not with mobile data off, when it does not look.
    #[cfg(feature = "online")]
    fn mailbox_due(&self) -> Option<f64> {
        self.mailbox.due().filter(|_| !self.mobile_data_off())
    }

    /// Which of [`next_wakeup`](Self::next_wakeup)'s times are already past: what the loop's floor names when it holds.
    pub fn past_due(&self) -> String {
        let (now, instant, unix) = (monotonic_now(), Instant::now(), unix_now());
        let mut due = Vec::new();
        for (id, s) in &self.sessions.map {
            if s.channel.poll_timeout().is_some_and(|at| at <= now) {
                due.push(format!("session #{id} timer"));
            }
            if s.flush_due.is_some_and(|at| at <= instant) {
                due.push(format!("session #{id} flush"));
            }
        }
        if self.pull_due().is_some_and(|at| at <= now) {
            due.push("pull".to_owned());
        }
        if self.store.block_flush_due().is_some_and(|at| at <= instant) {
            due.push("block flush".to_owned());
        }
        if self.finishing_due().is_some_and(|at| at <= instant) {
            due.push("finishing".to_owned());
        }
        let devices = [self.devices.capture_at, self.devices.groups_at, self.devices.code_deadline.map(|(_, at)| at), self.devices.refresh_at];
        if devices.into_iter().flatten().any(|at| at <= unix) {
            due.push("own devices".to_owned());
        }
        #[cfg(feature = "online")]
        if self.mailbox_due().is_some_and(|at| at <= unix) {
            due.push("mailbox".to_owned());
        }
        if self.nearby_wakeup().is_some_and(|at| at <= unix) {
            due.push("nearby".to_owned());
        }
        if self.routes_wakeup().is_some_and(|wait| wait.is_zero()) {
            due.push("routes".to_owned());
        }
        if due.is_empty() {
            "nothing now".to_owned()
        } else {
            due.join(", ")
        }
    }

    /// How often the loop's periodic work runs now: four times a second while anything moves or is being reached (a
    /// copy, a dial, a handshake, an online try, a pull, a boost, a liveness probe), else once a second. What it looks
    /// at while idle either has a time of its own in [`next_wakeup`](Self::next_wakeup) or can wait that second.
    pub fn tick_every(&self) -> Duration {
        let busy = self.sessions.moving()
            || !self.nearby.dials.is_empty()
            || !self.nearby.staged.is_empty()
            || self.pulls.current.is_some()
            || self.boost.active()
            || self.routes.trying_online()
            || self.message_just_sent()
            || self.sessions.map.values().any(|s| !s.channel.is_established() || s.meta.liveness_probe.is_some());
        if busy {
            BUSY_TICK
        } else {
            IDLE_TICK
        }
    }

    /// Whether a time the periodic work keeps (nearby's, joining's, our devices' sync) has come.
    pub fn tick_due(&self) -> bool {
        let now = unix_now();
        let devices = [self.devices.capture_at, self.devices.groups_at, self.devices.code_deadline.map(|(_, at)| at), self.devices.refresh_at];
        #[cfg(feature = "online")]
        if self.mailbox_due().is_some_and(|at| at <= now) {
            return true;
        }
        devices.into_iter().flatten().chain(self.nearby_wakeup()).any(|at| at <= now)
    }

    /// Periodic work: nearby's timers, friends online could reach, and what waited too long in the outbox. Work whose
    /// inputs are all in the store and the sessions runs again only once those changed, or after a while.
    pub fn tick(&mut self) {
        self.calls_tick();
        self.index_tick();
        self.call_history();
        self.retry_messages();
        self.unanswered_offers();
        self.unanswered_messages();
        self.look_for_unheard();
        #[cfg(feature = "online")]
        self.late_messages();
        #[cfg(feature = "online")]
        self.left_behind();
        #[cfg(feature = "online")]
        self.late_small_files();
        self.nearby_tick();
        self.rest_tick();
        self.link_tick();
        self.notes_tick();
        if self.devices.exchanges.values().any(|exchange| exchange.held()) {
            self.pump_sync();
        }
        #[cfg(feature = "online")]
        self.mailbox_step(None);
        #[cfg(feature="online")]
        self.wake_tick();
        #[cfg(feature="online")]
        self.radio_tick();
        #[cfg(feature = "feedback")]
        self.feedback_tick();
        self.probes_tick();
        self.boost_tick();
        self.direct_wifi_tick();
        self.lane_health_tick();
        self.shares_tick();
        let now = Instant::now();
        let retry = self.pulls.next_try().is_some_and(|at| at <= now);
        let parts = self.idle_parts(None);
        self.idle.tick(parts, now);
        let pulls = self.pulls.current.is_some() || retry || self.gates.pulls.due(self.idle_inputs(Some(parts[1])), PULLS_AGAIN, now);
        if pulls {
            self.reconsider_pulls();
            self.gates.pulls.ran(self.idle_inputs(None), now);
        }
        self.serving_tick();
        self.group_pulls_tick();
        self.join_tick(unix_now());
        self.end_mutes();
        self.sync_tick(unix_now());
        let online = self.gates.reach_online.due(self.idle_inputs(None), REACH_ONLINE_AGAIN, now);
        if online {
            self.reach_online();
            self.gates.reach_online.ran(self.idle_inputs(None), now);
        }
        self.idle.ran(pulls, online);
        #[cfg(feature = "online")]
        self.sweep_links();
        #[cfg(feature = "online")]
        self.offer_join_online();
        if self.gates.outbox_expired_at.is_none_or(|at| now.duration_since(at) >= OUTBOX_EXPIRY_EVERY) {
            self.gates.outbox_expired_at = Some(now);
            if let Ok(expired) = self.store.expire_outbox(unix_now()) {
                if !expired.is_empty() {
                    self.changed();
                }
            }
        }
    }

    /// The store's indexes that came with a later version: one at a time, some time after the start, and never while a
    /// call or a file is on its way, since a long history takes a moment.
    fn index_tick(&mut self) {
        let now = Instant::now();
        let (next, done) = *self.gates.indexes.get_or_insert((now + INDEXES_AFTER, 0));
        // An iPhone in the background may stop the app in the middle of it.
        let leaves = cfg!(target_os = "ios") && self.phone_in_background();
        if now < next || leaves || self.calls.busy() || self.sessions.moving() {
            return;
        }
        let more = szfriends_core::store::often::index(self.store.connection(), done);
        let again = if more { INDEXES_APART } else { Duration::from_secs(365 * 24 * 3600) };
        self.gates.indexes = Some((now + again, done + 1));
    }

    /// What reaching friends online and starting pulls decide from: the store, the sessions and what each carries,
    /// the host connection, the people nearby, and whether mobile data may be used.
    fn idle_inputs(&self, sessions: Option<u64>) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.idle_parts(sessions).hash(&mut hasher);
        hasher.finish()
    }

    /// `idle_inputs`' parts, each hashed alone (`idle_report::INPUTS` names them).
    fn idle_parts(&self, sessions: Option<u64>) -> [u64; 5] {
        use std::hash::{Hash, Hasher};
        let one = |value: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            value(&mut hasher);
            hasher.finish()
        };
        // The diagnostic tick cannot change the session map. Reuse its fingerprint for the pull gate,
        // while still reading the store generation again since another connection can change it.
        let sessions = sessions.unwrap_or_else(|| {
            let mut sessions: Vec<_> = self
                .sessions
                .map
                .iter()
                .map(|(id, s)| {
                    let channel = &s.channel;
                    let flags = (s.meta.live, s.meta.superseded, s.meta.adopted, channel.is_established());
                    (*id, flags, channel.is_closed(), channel.initiator_route() as u8, channel.all_routes())
                })
                .collect();
            sessions.sort_unstable();
            one(&|h| sessions.hash(h))
        });
        [
            one(&|h| self.store.version().hash(h)),
            sessions,
            one(&|h| self.online.as_ref().map(|o| o.is_available()).hash(h)),
            one(&|h| self.nearby.merger.generation().hash(h)),
            one(&|h| self.mobile_data_off().hash(h)),
        ]
    }
}

/// The loop's periodic work while anything moves, and while the helper is idle (`State::tick_every`).
pub(super) const BUSY_TICK: Duration = Duration::from_millis(250);
pub(super) const IDLE_TICK: Duration = Duration::from_secs(1);
/// Friends online are looked at again at least this often while nothing they depend on changed: the online driver's
/// waits end in the meantime (`szfriends_online::driver`), and the next look after one ends starts the next try.
const REACH_ONLINE_AGAIN: Duration = Duration::from_secs(30);
/// Pulls with none running are looked at again at least this often while nothing they depend on changed (and once a
/// file no holder could give may be tried again).
const PULLS_AGAIN: Duration = Duration::from_secs(30);
/// Messages are kept in the outbox for days: looking for those that waited too long once a minute is soon enough.
const OUTBOX_EXPIRY_EVERY: Duration = Duration::from_secs(60);

/// A call that woke the device has rung by then.
const INDEXES_AFTER: Duration = Duration::from_secs(15);
const INDEXES_APART: Duration = Duration::from_secs(2);

/// When a piece of periodic work last ran, and on what (`State::idle_inputs`).
#[derive(Debug, Default)]
pub(crate) struct Gate {
    at: Option<Instant>,
    inputs: u64,
}

impl Gate {
    fn due(&self, inputs: u64, again: Duration, now: Instant) -> bool {
        self.at.is_none_or(|at| inputs != self.inputs || now.duration_since(at) >= again)
    }

    fn ran(&mut self, inputs: u64, now: Instant) {
        self.at = Some(now);
        self.inputs = inputs;
    }
}

/// The periodic work that waits for its inputs to change (`State::tick`).
#[derive(Debug, Default)]
pub(crate) struct Gates {
    reach_online: Gate,
    pulls: Gate,
    outbox_expired_at: Option<Instant>,
    /// When the next index is made, and its number.
    indexes: Option<(Instant, usize)>,
}
