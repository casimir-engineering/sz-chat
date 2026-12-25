//! Friends who are away while the person looks at their chat. A lookup shows a friend's return only in the minute after
//! they published (HOST-PROTOCOL-ONLINE.md, Periods), but an offer reaches them as soon as they are back. So while the
//! chat is in front the next offer follows the unanswered one, instead of after the driver's waits.

use std::collections::HashMap;

/// After this long the driver's waits apply again: the friend is probably not coming back soon.
const WATCH_FOR: f64 = 600.0;
/// Between two offers to any of them. A friend's host takes 10 a minute from one person, and a friend may have several
/// devices, each offered to in its turn; one with a single device is offered to as each offer runs out (15 s).
const OFFERS_APART: f64 = 10.0;

#[derive(Debug, Default)]
pub(crate) struct Watched {
    /// Since when, and when each was offered to last.
    friends: HashMap<[u8; 32], (f64, f64)>,
    offered: Option<f64>,
}

impl Watched {
    /// All of them now; one that was there keeps its time.
    pub fn set(&mut self, friends: Vec<[u8; 32]>, now: f64) {
        self.friends = friends.into_iter().map(|k| (k, self.friends.get(&k).copied().unwrap_or((now, 0.0)))).collect();
    }

    /// Whom to offer to now: of those `waiting`, the one whose last offer is the longest ago.
    pub fn next(&mut self, now: f64, waiting: impl Fn(&[u8; 32]) -> bool) -> Option<[u8; 32]> {
        if self.friends.is_empty() || self.offered.is_some_and(|at| now - at < OFFERS_APART) {
            return None;
        }
        let due = self.friends.iter().filter(|(key, (since, _))| now - since < WATCH_FOR && waiting(key));
        let key = due.min_by(|a, b| a.1 .1.total_cmp(&b.1 .1)).map(|(key, _)| *key)?;
        self.friends.entry(key).and_modify(|friend| friend.1 = now);
        self.offered = Some(now);
        Some(key)
    }
}

/// Friends being called with no connection to them. Their app may start at any moment, and an offer from before that
/// reached nobody: a new one takes its place while the call looks for them.
const CALL_FOR: f64 = 45.0;
/// How old an unanswered offer gets, longer each time (the last one again after that): an answer over a slow connection
/// must find its offer still there. And how far apart two to anybody are. A friend's host takes 10 a minute from one
/// person, and ours 30 in all.
const CALL_AGAIN: [f64; 4] = [3.0, 5.0, 8.0, 12.0];
const CALLS_APART: f64 = 2.0;

#[derive(Debug, Default)]
pub(crate) struct Called {
    /// Since when, when each was offered to last, and how many times again.
    friends: HashMap<[u8; 32], (f64, f64, usize)>,
    offered: f64,
}

impl Called {
    /// All of them now; one that was there keeps its time. The offer the call begins with goes by itself.
    pub fn set(&mut self, friends: Vec<[u8; 32]>, now: f64) {
        self.friends = friends.into_iter().map(|k| (k, self.friends.get(&k).copied().unwrap_or((now, now, 0)))).collect();
    }

    /// Whom to offer to again now: of those `waiting`, the one whose last offer is the longest ago.
    pub fn next(&mut self, now: f64, waiting: impl Fn(&[u8; 32]) -> bool) -> Option<[u8; 32]> {
        if self.friends.is_empty() || now - self.offered < CALLS_APART {
            return None;
        }
        let due = (self.friends.iter())
            .filter(|(_, (since, at, times))| {
                now - since < CALL_FOR && now - at >= CALL_AGAIN[(*times).min(CALL_AGAIN.len() - 1)]
            })
            .filter(|(key, _)| waiting(key));
        let key = due.min_by(|a, b| a.1 .1.total_cmp(&b.1 .1)).map(|(key, _)| *key)?;
        self.friends.entry(key).and_modify(|friend| (friend.1, friend.2) = (now, friend.2 + 1));
        self.offered = now;
        Some(key)
    }
}
