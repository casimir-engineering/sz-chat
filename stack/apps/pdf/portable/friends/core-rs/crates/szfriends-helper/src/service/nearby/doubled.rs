//! Looking for a direct way beside a relay link that already works. The search meets over the relay first, where the
//! two are connected, so its connection closes as a duplicate, and the next search began at once: 7 to 10 in a row,
//! one every two seconds, all in vain and over mobile data (seen 2026-12-25). After such an end the next one waits,
//! longer each time. The iroh link that works looks for a direct path itself meanwhile: every second while a file moves
//! or a call runs (on the side that opened it), and at once when either side learns a new address.
//!
//! A wait counts only while such a link stands. A changed network, the app in front again and a direct path end it. While
//! the person is called or a call with them rings here or runs, none is longer than [`IN_CALL`]: a link that a released
//! app opened looks at that app's pace, which knows no calls.
use std::collections::HashMap;

use szfriends_core::store::unix_now;
use szfriends_core::wire::RouteMethod;
use szfriends_online::driver::BACKOFF_STEPS;
use szfriends_online::order::LogEntry;
use szfriends_online::transport::Technique;

use crate::service::sessions::Session;
use crate::service::State;

/// The longest wait during a call.
const IN_CALL: f64 = 15.0;

pub(crate) type Doubled = HashMap<[u8; 32], Wait>;

#[derive(Debug)]
pub struct Wait {
    /// Such ends in a row.
    count: usize,
    since: f64,
    until: f64,
    /// The network it began on.
    network: u64,
}

impl State {
    /// An online attempt with `device` ended.
    pub(crate) fn note_doubled(&mut self, device: &[u8; 32], entry: &LogEntry) {
        let only_relay = entry.seconds_to_first_stream >= 0.0 && entry.final_technique == Technique::Relay;
        if !only_relay || !self.relayed(device) {
            return;
        }
        let network = self.routes.generation();
        let since = unix_now();
        let mut before = 0;
        if let Some(wait) = self.nearby.doubled.get_mut(device).filter(|w| w.network == network) {
            if since < wait.until {
                wait.since = since; // the other side's search: ours does not wait longer for it
                return;
            }
            before = wait.count;
        }
        let until = since + BACKOFF_STEPS[before.min(BACKOFF_STEPS.len() - 1)];
        self.nearby.doubled.insert(*device, Wait { count: before + 1, since, until, network });
    }

    /// Before the searches are chosen: where a direct path works, the next wait is a short one again.
    pub(crate) fn doubled_over(&mut self) {
        let mut waits = std::mem::take(&mut self.nearby.doubled);
        waits.retain(|device, _| {
            let with = |s: &Session| s.channel.remote_identity() == Some(device) && s.channel.is_established();
            !self.sessions.map.iter().any(|(id, s)| with(s) && self.group_has_route(*id, RouteMethod::Internet))
        });
        self.nearby.doubled = waits;
    }

    /// Whether another search for `device` waits.
    pub(crate) fn doubled(&self, device: &[u8; 32]) -> bool {
        let Some(wait) = self.nearby.doubled.get(device) else { return false };
        let now = unix_now();
        wait.network == self.routes.generation()
            && now < wait.until
            && self.relayed(device)
            && (now < wait.since + IN_CALL || !self.calling(device))
    }

    /// A call with this device rings here or runs, or its person is being called.
    fn calling(&self, device: &[u8; 32]) -> bool {
        self.sessions.map.iter().any(|(id, s)| s.channel.remote_identity() == Some(device) && self.calls.runs_on(*id))
            || self
                .store
                .person_with_identity_key(device)
                .ok()
                .flatten()
                .is_some_and(|person| self.calls.calling(&person.conversation_id))
    }

    /// An iroh link with this very device works, over the relay and no direct one.
    fn relayed(&self, device: &[u8; 32]) -> bool {
        self.sessions.map.iter().any(|(id, s)| {
            s.channel.remote_identity() == Some(device)
                && s.meta.iroh_rx.is_some()
                && s.meta.live
                && !s.meta.superseded
                && s.channel.is_established()
                && !s.channel.is_closed()
                && self.group_has_route(*id, RouteMethod::Relay)
                && !self.group_has_route(*id, RouteMethod::Internet)
        })
    }
}
