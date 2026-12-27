//! Which paths of an iroh session carry (ADR 0028 § 2: a connection's LAN, direct Internet and relay paths carry
//! together). A session has one route for the race and the planner, the one it was dialed or moved on; what is drawn
//! is each path by the peer's address on it: the LAN when that address is on this side's LAN (its IPv4 network or IPv6
//! /64, or link-local), direct Wi-Fi on a direct link, the relay on the relay, the Internet otherwise. A path carries
//! while its bytes grow faster than an idle path's acknowledgements and pings.

use std::collections::HashMap;
use std::net::SocketAddr;

use szfriends_core::wire::RouteMethod;

use super::State;

/// A path carries while it moves at least this many bytes a second.
const CARRYING_RATE: f64 = 50_000.0;
/// And for this long after it last did (as the route meter's links, `transfer::meter::CARRYING_SECONDS`).
const CARRYING_SECONDS: f64 = 2.0;
/// The paths are read at most this often.
const READ_EVERY: f64 = 0.25;

#[derive(Debug, Default)]
pub(crate) struct PathMeter {
    read_at: f64,
    sessions: HashMap<u64, Vec<Seen>>,
    logged_at: f64,
    /// What was drawn last: each session's paths, their routes and whether each carries.
    pub(crate) shown: Vec<(u64, RouteMethod, bool)>,
}

#[derive(Debug)]
struct Seen {
    at: Option<SocketAddr>,
    route: RouteMethod,
    bytes: u64,
    read_at: f64,
    carried_at: f64,
}

impl State {
    /// Reads every iroh session's paths (at most every [`READ_EVERY`]); true when what is drawn of them changed.
    pub(crate) fn read_paths(&mut self, now: f64) -> bool {
        if now - self.path_meter.read_at < READ_EVERY {
            return false;
        }
        self.path_meter.read_at = now;
        self.log_paths(now);
        let mut sessions: HashMap<u64, Vec<Seen>> = HashMap::new();
        for (id, session) in &self.sessions.map {
            let Some(watch) = session.meta.iroh_paths.as_ref() else { continue };
            if !session.channel.is_established() || session.channel.is_closed() {
                continue;
            }
            let before = self.path_meter.sessions.remove(id).unwrap_or_default();
            let mut seen = Vec::new();
            for (at, bytes) in (watch.0)() {
                let route = self.path_route(at);
                let carried_at = match before.iter().find(|s| s.at == at) {
                    Some(old) if bytes > old.bytes && now > old.read_at => {
                        let rate = (bytes - old.bytes) as f64 / (now - old.read_at);
                        if rate >= CARRYING_RATE {
                            now
                        } else {
                            old.carried_at
                        }
                    }
                    Some(old) => old.carried_at,
                    None => 0.0,
                };
                seen.push(Seen { at, route, bytes, read_at: now, carried_at });
            }
            sessions.insert(*id, seen);
        }
        self.path_meter.sessions = sessions;
        let mut shown: Vec<(u64, RouteMethod, bool)> = Vec::new();
        for (id, seen) in &self.path_meter.sessions {
            for s in seen {
                let carrying = s.carried_at > 0.0 && now - s.carried_at <= CARRYING_SECONDS;
                match shown.iter_mut().find(|(i, r, _)| i == id && *r == s.route) {
                    Some(entry) => entry.2 |= carrying,
                    None => shown.push((*id, s.route, carrying)),
                }
            }
        }
        shown.sort_unstable_by_key(|(id, route, carrying)| (*id, *route as u8, *carrying));
        if shown == self.path_meter.shown {
            return false;
        }
        self.log_path_changes(&shown);
        self.path_meter.shown = shown;
        true
    }

    /// Once a second, for the log of connections (`path_log.rs`).
    fn log_paths(&mut self, now: f64) {
        use super::path_log;
        if !path_log::on() || now - self.path_meter.logged_at < 1.0 {
            return;
        }
        self.path_meter.logged_at = now;
        for (id, session) in &self.sessions.map {
            let Some(watch) = session.meta.iroh_quality.as_ref() else { continue };
            if !session.channel.is_established() || session.channel.is_closed() {
                continue;
            }
            let paths = (watch.0)().into_iter().map(|(at, rtt, sent, lost, chosen)| {
                path_log::Quality { at, route: self.path_route(at), rtt, sent, lost, chosen }
            });
            path_log::paths(*id, paths.collect());
        }
        path_log::punches(|peer| {
            self.sessions.map.iter().find(|(_, s)| s.meta.iroh_peer.as_ref() == Some(peer)).map(|(id, _)| *id)
        });
    }

    /// An iroh session's paths as drawn: each route once, and whether it carries; empty for any other session.
    pub(crate) fn path_routes(&self, session: u64) -> Vec<(RouteMethod, bool)> {
        self.path_meter.shown.iter().filter(|(id, ..)| *id == session).map(|(_, route, c)| (*route, *c)).collect()
    }

    /// One line per session whose routes or carrying changed: "session #3: paths LAN (carrying), Internet".
    fn log_path_changes(&self, shown: &[(u64, RouteMethod, bool)]) {
        let of = |list: &[(u64, RouteMethod, bool)], id: u64| -> Vec<(RouteMethod, bool)> {
            list.iter().filter(|(i, ..)| *i == id).map(|(_, r, c)| (*r, *c)).collect()
        };
        let mut ids: Vec<u64> = shown.iter().map(|(id, ..)| *id).collect();
        ids.dedup();
        for id in ids {
            let now = of(shown, id);
            if now == of(&self.path_meter.shown, id) {
                continue;
            }
            let seen = self.path_meter.sessions.get(&id).map(Vec::as_slice).unwrap_or_default();
            let names: Vec<String> = now
                .iter()
                .map(|(route, carrying)| {
                    let mut at: Vec<String> =
                        seen.iter().filter(|s| s.route == *route).filter_map(|s| s.at.map(|a| a.to_string())).collect();
                    at.sort();
                    at.dedup();
                    let at = if at.is_empty() { String::new() } else { format!(" {}", at.join(" ")) };
                    format!("{}{at}{}", super::route_name(*route), if *carrying { " (carrying)" } else { "" })
                })
                .collect();
            crate::log!("session #{id}: paths {}", names.join(", "));
        }
    }
}
