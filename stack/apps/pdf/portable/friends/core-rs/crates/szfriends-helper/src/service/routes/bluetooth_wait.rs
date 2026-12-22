//! Bluetooth waits while it cannot work (ADR 0027 rules 3 and 4 apply to a feasible route only): a Bluetooth try or
//! dial that fails while the route is blocked (a test build's netsim), the radio here is off or unusable, or the peer
//! is not seen over Bluetooth, holds the route back 1 s, then 2, 4, … up to 30 s after each failure. Meanwhile the
//! route is not feasible: the planner neither tries it nor opens a lane on it, and nearby dialing skips it. The wait
//! ends at once when what held it clears (the block lifts, the radio comes back, the peer is seen again) or Bluetooth
//! carries, and the next try goes then.

use std::time::{Duration, Instant};

use szfriends_core::nearby::Method;
use szfriends_core::presentation::AdapterState;
use szfriends_core::routes::PlannerInput;
use szfriends_core::wire::status::flag;
use szfriends_core::wire::RouteMethod;

use crate::service::State;

/// The first wait after a failure where Bluetooth cannot work, doubled after each further one up to the most.
const FIRST: Duration = Duration::from_secs(1);
const MOST: Duration = Duration::from_secs(30);

/// Why Bluetooth cannot work toward a pair now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unusable {
    /// A test build's network conditions block it.
    Blocked,
    /// The radio here is off, denied or unavailable.
    RadioOff,
    /// No fresh Bluetooth sighting of the peer.
    NotSeen,
}

impl Unusable {
    fn says(self) -> &'static str {
        match self {
            Self::Blocked => "blocked",
            Self::RadioOff => "off or unavailable here",
            Self::NotSeen => "not seeing them",
        }
    }
}

/// A pair's Bluetooth wait: until when, how long the last one was, and what held it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wait {
    until: Instant,
    step: Duration,
    why: Unusable,
}

impl State {
    /// Why Bluetooth cannot work toward pair `key` now, if it cannot.
    pub(crate) fn bluetooth_unusable(&self, key: &str) -> Option<Unusable> {
        #[cfg(feature = "netsim")]
        if crate::netsim::gate(crate::netsim::Kind::Bluetooth) != crate::netsim::Gate::Open {
            return Some(Unusable::Blocked);
        }
        if matches!(
            self.nearby.state_of(Method::Bluetooth),
            AdapterState::RadioOff | AdapterState::Denied | AdapterState::Unavailable
        ) {
            return Some(Unusable::RadioOff);
        }
        let seen = self
            .nearby
            .merger
            .candidates()
            .iter()
            .filter(|c| c.conversation_id.as_deref() == Some(key))
            .flat_map(|c| c.sightings.iter())
            .any(|s| s.route == RouteMethod::Bluetooth);
        (!seen).then_some(Unusable::NotSeen)
    }

    /// A Bluetooth try or dial toward pair `key` failed: where Bluetooth cannot work, the route waits (longer each
    /// time); otherwise the planner's own gaps apply. A failure the running wait already covers changes nothing.
    pub(crate) fn bluetooth_failed(&mut self, key: &str, now: Instant) {
        let Some(why) = self.bluetooth_unusable(key) else { return };
        let Some(pair) = self.routes.pairs.get_mut(key) else { return };
        if pair.bluetooth_wait.is_some_and(|w| now < w.until) {
            return;
        }
        let step = pair.bluetooth_wait.map_or(FIRST, |w| (w.step * 2).min(MOST));
        pair.bluetooth_wait = Some(super::bluetooth_wait::Wait { until: now + step, step, why });
        crate::log!(
            "routes {}: Bluetooth {}: next try in {} s",
            super::act::pair_name(key),
            why.says(),
            step.as_secs()
        );
        self.schedule_reconsider_after(step.as_secs_f64());
    }

    /// Bluetooth carried for pair `key`: no wait.
    pub(crate) fn bluetooth_worked(&mut self, key: &str) {
        if let Some(pair) = self.routes.pairs.get_mut(key) {
            pair.bluetooth_wait = None;
        }
    }

    /// Whether pair `key`'s Bluetooth waits now (its tries, lanes and dials skipped).
    pub(crate) fn bluetooth_waiting(&self, key: &str) -> bool {
        let now = Instant::now();
        self.routes.pairs.get(key).and_then(|p| p.bluetooth_wait).is_some_and(|w| now < w.until)
    }

    /// Before pair `key`'s plan: a wait whose cause cleared ends (the next try goes now); while one runs, Bluetooth is
    /// not feasible in the planner's inputs (no sighting, the peer not advertising).
    pub(super) fn hold_bluetooth(&mut self, key: &str, input: &mut PlannerInput, now: Instant) {
        let Some(wait) = self.routes.pairs.get(key).and_then(|p| p.bluetooth_wait) else { return };
        if self.bluetooth_unusable(key) != Some(wait.why) {
            crate::log!(
                "routes {}: Bluetooth no longer {}: trying it now",
                super::act::pair_name(key),
                wait.why.says()
            );
            self.bluetooth_worked(key);
            return;
        }
        if now < wait.until {
            input.sightings.retain(|r| *r != RouteMethod::Bluetooth);
            if let Some(peer) = input.peer.as_mut() {
                peer.flags &= !flag::BT_ADV;
            }
        }
    }
}
