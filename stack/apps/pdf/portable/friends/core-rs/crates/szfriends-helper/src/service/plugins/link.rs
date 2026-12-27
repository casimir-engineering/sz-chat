//! Whether the person's computer that runs a linked app's connector can be heard from here (plugins/PROTOCOL.md, **Is the
//! link working?**). Looked at only while an app that shows it is in front. Never an old "ok": who stood still, or
//! changed the network, asks again first. That the computer answers is not enough for `ok`: its app has to have confirmed
//! within the last minute that messages come in (`notes.rs`). What isn't known yet is not told at all, for the first
//! minute: a phone lets go of its connections at rest, so every return to the app begins with that, and mostly it takes a
//! few seconds.
use super::chats::{self, App};
use super::*;
use std::time::{Duration, Instant};
use szfriends_core::presentation::SnapshotBuilder;
use szfriends_core::wire::{Frame, FrameType};

pub(in crate::service) const CAPABILITY: &str = "link_state";
/// Silent for so long, it is down.
pub(super) const SILENT: i64 = 120_000;
/// Until then nobody is told that something is looked for, or that the app over there starts.
pub(super) const PATIENT: i64 = 60_000;
/// The same while a message of the person's own waits: longer than most returns to the app take.
const WAITED: i64 = 5_000;
/// How often a quiet link is asked, and how long the answer may take.
const ASK_EVERY: Duration = Duration::from_secs(20);
const ANSWER: Duration = Duration::from_secs(8);
/// Ticks come every second: after such a gap this device slept.
const SLEPT: i64 = 10_000;
/// Without a host for so long, this device itself has no Internet.
const NO_INTERNET: i64 = 20_000;
/// An app is told a newer sign of life at least this often, and the disk keeps it.
const TOLD_EVERY: i64 = 45_000;

/// The last sign of life of each connector's computer.
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS szp_links(peer TEXT PRIMARY KEY NOT NULL,heard INTEGER NOT NULL)";

#[derive(Default)]
struct Link {
    session: Option<u64>,
    /// Heard since this device last slept, changed the network or began to look.
    sure: bool,
    asked: Option<Instant>,
    heard: i64,
    looking: i64,
    /// What the apps were told, and which sign of life came with it.
    told: (&'static str, i64),
}

#[derive(Default)]
pub(in crate::service) struct Links {
    of: std::collections::BTreeMap<String, Link>,
    at: i64,
    generation: u64,
    no_host: Option<i64>,
    /// By app: when its newest message came in here, if it had just been written over there.
    fresh: std::collections::BTreeMap<String, i64>,
    /// The version of the store they were read from.
    read: Option<u64>,
}

impl Link {
    /// `ok`: its computer answers. `quiet`: that isn't known yet. `starting`, `down`, or nothing to say. With it since
    /// when: the last sign of life, or since it is looked for.
    /// `waits`: whether a message of the person's own waits for it.
    fn state(&self, now: i64, offline: bool, waits: impl Fn() -> bool) -> (&'static str, i64) {
        let since = self.heard.max(self.looking);
        if self.session.is_some() && self.sure && now - self.heard <= SILENT {
            ("ok", self.heard)
        } else if self.heard == 0 || self.session.is_none() && offline {
            ("", self.heard) // no Internet here, or never talked to it itself: another device of the person's does
        } else if self.told.0 == "down" || now - since > SILENT {
            ("down", self.heard) // until it is heard again
        } else if now - since > PATIENT || now - since > WAITED && waits() {
            ("starting", since)
        } else {
            ("quiet", since)
        }
    }
}

impl State {
    /// Whether an app in front shows how this contact's computer is doing, so that a link to it is wanted.
    pub(in crate::service) fn link_shown(&self, conversation: &str) -> bool {
        self.connects.links.of.contains_key(conversation) && !self.phone_in_background()
    }

    /// Every second.
    pub(in crate::service) fn link_tick(&mut self) {
        if !self.clients.values().any(|c| c.audience.has(CAPABILITY)) {
            self.connects.links = Links::default();
            return;
        }
        if self.phone_in_background() {
            // Nothing stands there when the app is back, not even for the moment until it is looked at again.
            let links = self.connects.links.of.values_mut();
            if links.fold(false, |shown, link| !std::mem::take(&mut link.told.0).is_empty() || shown) {
                self.connects.notes.away();
                self.changed();
            }
            return;
        }
        let _ = self.link_look();
    }

    /// Which apps' messages just came in. Whether that changed what is shown.
    fn fresh_look(&mut self, now: i64) -> Result<bool> {
        let version = self.store.version();
        let mut fresh = std::mem::take(&mut self.connects.links.fresh);
        let before: Vec<String> = fresh.keys().cloned().collect();
        if self.connects.links.read != Some(version) {
            // The newest one the app sent as it was written: what is fetched later from its past proves nothing.
            const NEWEST: &str = "SELECT a.app,CAST(m.received_at*1000 AS INTEGER),i.ts FROM szp_apps a JOIN szp_items i ON i.seq=
                (SELECT max(seq) FROM szp_items WHERE seq>(SELECT max(seq)-500 FROM szp_items) AND app=a.app
                    AND kind=?1 AND outgoing=0 AND ts>?2)
                JOIN messages m ON m.seq=i.seq WHERE a.linked=1";
            let rows: Vec<(String, i64, i64)> = self
                .store
                .connection()
                .prepare(NEWEST)
                .and_then(|mut q| {
                    q.query_map(params![EVENT, now - 2 * SILENT], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()
                })
                .map_err(internal)?;
            fresh = rows
                .into_iter()
                .filter(|(_, came, written)| came - written <= SILENT)
                .map(|(app, came, _)| (app, came.min(now)))
                .collect();
            self.connects.links.read = Some(version);
        }
        fresh.retain(|_, came| now - *came <= SILENT);
        let changed = !fresh.keys().eq(before.iter());
        self.connects.links.fresh = fresh;
        Ok(changed)
    }

    fn link_look(&mut self) -> Result<()> {
        let now = now();
        let c = self.store.connection();
        if !exists(c, "SELECT 1 FROM sqlite_master WHERE name='szp_apps'", [])? {
            return Ok(());
        }
        let peers: Vec<String> = c
            .prepare(&format!("SELECT DISTINCT a.peer FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer WHERE a.linked=1 AND {USABLE}"))
            .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
            .map_err(internal)?;
        let news = self.fresh_look(now)?;
        let mut links = std::mem::take(&mut self.connects.links);
        let generation = self.routes.generation();
        let slept = links.at == 0 || !(0..=SLEPT).contains(&(now - links.at));
        let anew = slept || generation != links.generation;
        if slept {
            self.connects.notes.away();
        }
        (links.at, links.generation) = (now, generation);
        links.no_host = if self.lacks_host() { links.no_host.or(Some(now)) } else { None };
        let offline = links.no_host.is_some_and(|at| now - at >= NO_INTERNET);
        links.of.retain(|peer, _| peers.contains(peer));
        let mut changed = news;
        for peer in peers {
            let link = links.of.entry(peer.clone()).or_insert_with(|| {
                let _ = self.store.connection().execute_batch(SCHEMA);
                let heard = "SELECT heard FROM szp_links WHERE peer=?1";
                let heard = self.store.connection().query_row(heard, [&peer], |r| r.get(0)).unwrap_or(0);
                Link { heard, looking: now, ..Link::default() }
            });
            if slept {
                link.told.0 = ""; // what was shown before says nothing about now
            }
            if slept || anew && link.sure {
                link.looking = now;
            }
            if anew {
                (link.sure, link.asked) = (false, None);
            }
            let session = self.sessions.live_for(&peer);
            if offline && session.is_none() {
                link.looking = now; // the minute runs once there is Internet
            }
            if session != link.session {
                if session.is_some() {
                    (link.sure, link.heard) = (true, now); // it answered just now
                }
                (link.session, link.asked) = (session, None);
            }
            if let Some(id) = session {
                match link.asked {
                    Some(at) if self.reached(id) != Some(false) => {
                        if !link.sure || at.elapsed() >= ASK_EVERY {
                            link.asked = None;
                        }
                        (link.sure, link.heard) = (true, now);
                    }
                    Some(at) if at.elapsed() >= ANSWER => link.sure = false,
                    _ => {}
                }
                if link.asked.is_none_or(|at| at.elapsed() >= ASK_EVERY) {
                    link.asked = Some(Instant::now());
                    self.send_message_on(id, &Frame::new(FrameType::Ping));
                }
            }
            let state = link.state(now, offline, || chats::own_waits(self, None, Some(&peer)));
            if state.0 != link.told.0 || link.heard - link.told.1 >= TOLD_EVERY {
                let keep = "INSERT INTO szp_links(peer,heard) VALUES(?1,?2) ON CONFLICT DO UPDATE SET heard=excluded.heard";
                let _ = self.store.connection().execute(keep, params![peer, link.heard]);
                link.told = state;
                changed = true;
            }
        }
        self.connects.links = links;
        if anew {
            self.last_known_again(); // at once, also after minutes of trying in vain
        }
        if changed {
            self.changed();
        }
        Ok(())
    }
}

/// Whether that computer has answered this device just now.
pub(super) fn sure(state: &State, peer: &str) -> bool {
    state.connects.links.of.get(peer).is_some_and(|link| link.session.is_some() && link.sure)
}

/// Whether that computer has been silent for a while.
pub(super) fn down(state: &State, peer: &str) -> bool {
    state.connects.links.of.get(peer).is_some_and(|link| link.told.0 == "down")
}

/// Beside the rows of the chat list.
pub(super) fn describe(state: &State, builder: &SnapshotBuilder, list: &mut Value) {
    if !builder.audience().has(CAPABILITY) {
        return;
    }
    let mut out = vec![];
    for App { facts, peer, .. } in chats::linked_apps(state, None).unwrap_or_default() {
        let Some(link) = state.connects.links.of.get(&peer) else { continue };
        let mut row = json!({"app_id":facts.id,"state":link.told.0});
        if link.heard > 0 {
            row["heard_ms"] = json!(link.told.1);
        }
        match link.told.0 {
            "down" => (row["since_ms"], row["cause"]) = (json!(link.told.1), json!("computer")),
            "starting" => (row["since_ms"], row["cause"]) = (json!(link.told.1), json!("looking")),
            _ => {}
        }
        let came = state.connects.links.fresh.get(&facts.id).copied();
        if let Some(since) = needs::since(state, &facts.id) {
            row["state"] = json!("needs_you");
            row["since_ms"] = json!(since);
            if let Some(row) = row.as_object_mut() {
                row.remove("cause");
            }
        } else if link.told.0.is_empty() {
            continue;
        } else if matches!(link.told.0, "ok" | "quiet") {
            if !notes::join(state, &facts.id, &mut row, came) {
                continue;
            }
        } else {
            // One from before it fell silent proves nothing. Later than an answer can take, it came another way: then
            // nobody knows.
            let after = link.told.1 + (ASK_EVERY + ANSWER).as_millis() as i64;
            if came.is_some_and(|came| came > after) {
                continue;
            }
        }
        out.push(row);
    }
    if !out.is_empty() {
        list["link_state"] = json!(out);
    }
}
