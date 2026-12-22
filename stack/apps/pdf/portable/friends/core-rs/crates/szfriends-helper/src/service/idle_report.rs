//! Once a minute, the periodic work the service did and what started it: the log line the helper's idle cost is read
//! from (how often the views were rebuilt and who asked, how often the gated work ran and which input moved).

use std::collections::HashMap;
use std::panic::Location;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(60);
/// The inputs `State::idle_inputs` hashes, in its order.
pub(crate) const INPUTS: [&str; 5] = ["store", "sessions", "online", "nearby", "mobile data"];

#[derive(Debug, Default)]
pub(crate) struct IdleReport {
    at: Option<Instant>,
    ticks: u32,
    passes: u32,
    views: u32,
    pulls: u32,
    online: u32,
    dirty_by: HashMap<&'static Location<'static>, u32>,
    moved: [u32; 5],
    last: Option<[u64; 5]>,
}

impl IdleReport {
    pub fn dirty(&mut self, by: &'static Location<'static>) {
        *self.dirty_by.entry(by).or_default() += 1;
    }

    /// One pass of the service's loop, whatever woke it.
    pub fn pass(&mut self) {
        self.passes += 1;
    }

    pub fn views(&mut self) {
        self.views += 1;
    }

    pub fn ran(&mut self, pulls: bool, online: bool) {
        self.pulls += u32::from(pulls);
        self.online += u32::from(online);
    }

    /// One tick, with its inputs; the line once a minute has passed.
    pub fn tick(&mut self, parts: [u64; 5], now: Instant) {
        self.ticks += 1;
        if let Some(last) = self.last {
            for (i, (a, b)) in last.iter().zip(parts.iter()).enumerate() {
                self.moved[i] += u32::from(a != b);
            }
        }
        self.last = Some(parts);
        let at = *self.at.get_or_insert(now);
        if now.duration_since(at) < EVERY {
            return;
        }
        let mut by: Vec<_> = self.dirty_by.iter().collect();
        by.sort_by(|a, b| b.1.cmp(a.1));
        let by: Vec<String> =
            by.iter().take(4).map(|(l, n)| format!("{}:{} ×{n}", short(l.file()), l.line())).collect();
        let moved: Vec<String> =
            INPUTS.iter().zip(self.moved).filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} ×{n}")).collect();
        crate::log!(
            "idle work in {} s: {} loop passes, {} ticks, views rebuilt {} (asked by {}), pulls looked at {}, online {}; inputs moved: {}",
            now.duration_since(at).as_secs(),
            self.passes,
            self.ticks,
            self.views,
            if by.is_empty() { "nothing".to_owned() } else { by.join(", ") },
            self.pulls,
            self.online,
            if moved.is_empty() { "none".to_owned() } else { moved.join(", ") }
        );
        *self = Self { last: self.last, at: Some(now), ..Self::default() };
    }
}

fn short(file: &str) -> &str {
    file.rsplit_once("service/").map_or(file, |(_, rest)| rest)
}
