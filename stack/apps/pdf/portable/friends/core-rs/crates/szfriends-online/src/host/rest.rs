//! The connection of a phone app in the background (HOST-PROTOCOL-MAILBOX.md § Rest). Every packet wakes the phone, so
//! the host is asked to be quiet: one ping every four minutes, sent by the host, because an incoming packet wakes a
//! phone whose own timers stand still. This side pings by itself only once the host's ping stays out.
//!
//! Some networks forget a silent connection sooner. One that was gone after such a silence has the next ones on that
//! kind of network pinged more often, step by step; after a week the longest is tried again. Others close it: that
//! counts the second time in a row, as a host that starts again closes it too.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::client::HostClient;

/// Seconds of silence, the longest first. The last is what every app does in front.
const STEPS: [u64; 6] = [240, 180, 120, 75, 45, 25];
/// How long after the host's ping was due this side sends its own: the host looks every 25 s.
const LATE: f64 = 45.0;
const BACK_WITHIN: f64 = 20.0;
/// Nothing came for this long: a silent connection.
const SILENT: f64 = 30.0;
const FORGET: f64 = 7.0 * 86400.0;
/// This often a resting device's record is published again, on the host's ping. It is valid for three times as long, so
/// that a call still finds the device.
pub(super) const RECORD_EVERY: f64 = 200.0;
pub(super) const RECORD_LASTS: i64 = 900;

#[derive(Debug, Default)]
pub(super) struct Rest {
    /// The app is in the background, on this kind of network.
    kind: Option<String>,
    /// The connected host takes `session_rest`.
    pub(super) offered: bool,
    /// What it was last told on this connection.
    told: u64,
    /// When something last came from it.
    pub(super) heard: f64,
    /// The same on the wall clock: a phone's own clock may stand still while it sleeps.
    heard_at: f64,
    /// The kind of network an unanswered ping says something about.
    asking: Option<String>,
    /// A silent connection was closed on this kind of network, and none was pinged by the host since.
    closed: Option<String>,
    /// A connection that a silence ended, by the kind of network, and when.
    gone: Option<(String, f64)>,
    published: f64,
    file: Option<PathBuf>,
    /// By kind of network: the step, and when it was found.
    steps: HashMap<String, (usize, f64)>,
}

fn wall() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl Rest {
    /// A phone app that is not in front.
    pub(super) fn in_background(&self) -> bool {
        self.kind.is_some()
    }

    fn step(&self, kind: &str) -> usize {
        self.steps.get(kind).filter(|(_, at)| wall() - at < FORGET).map_or(0, |(step, _)| (*step).min(STEPS.len() - 1))
    }

    /// Connected again. At once after a silent connection was gone: the network was there and had forgotten it, so
    /// this kind wants a shorter silence. Later: there was no network.
    fn back(&mut self, now: f64) {
        let Some((kind, _)) = self.gone.take().filter(|(_, at)| now - at < BACK_WITHIN) else { return };
        let step = (self.step(&kind) + 1).min(STEPS.len() - 1);
        crate::transport::log_line(&format!("online: a silent connection was gone; at rest on {kind}: every {} s", STEPS[step]));
        self.steps.insert(kind, (step, wall()));
        if let Some(file) = &self.file {
            let _ = std::fs::write(file, json!(self.steps).to_string());
        }
    }
}

impl HostClient {
    /// Where the steps found are kept between runs.
    pub fn keep_rest_in(&mut self, file: PathBuf) {
        let read = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        self.rest.steps = read.unwrap_or_default();
        self.rest.file = Some(file);
    }

    /// The app left the front (`Some`: the kind of network it is on) or is in front again. Both are told to the host.
    pub fn set_rest(&mut self, kind: Option<String>) {
        if self.rest.kind == kind {
            return;
        }
        let was = std::mem::replace(&mut self.rest.kind, kind);
        self.tell_rest();
        if self.rest.kind.is_none() {
            self.retry_soon();
        }
        if self.rest.kind.is_none() && self.rest.offered && self.is_checked_in() {
            // It may have died in the silence: known in seconds, not at the next message.
            self.rest.asking = was;
            self.ping_now(8.0);
        }
    }

    pub(super) fn rest_connected(&mut self, offered: bool) {
        let now = self.now();
        self.rest.back(now);
        self.rest.offered = offered;
        self.rest.told = 0;
        self.rest.published = wall();
        self.tell_rest();
    }

    pub(super) fn rest_closed(&mut self) {
        self.rest.offered = false;
        self.rest.told = 0;
        self.rest.asking = None;
    }

    /// The connection is gone. A silence did it if a ping after one was not answered, or if it was closed in one twice.
    pub(super) fn rest_lost(&mut self) {
        let now = self.now();
        let mut kind = self.rest.asking.take();
        if kind.is_none() && self.resting() && wall() - self.rest.heard_at >= SILENT {
            let closed = std::mem::replace(&mut self.rest.closed, self.rest.kind.clone());
            kind = closed.filter(|before| Some(before) == self.rest.kind.as_ref());
        }
        if kind.is_some() {
            self.rest.closed = None;
        }
        self.rest.gone = kind.map(|kind| (kind, now));
    }

    fn tell_rest(&mut self) {
        if !self.rest.offered || !self.is_checked_in() {
            return;
        }
        let ping = self.rest.kind.as_deref().map_or(0, |kind| STEPS[self.rest.step(kind)]);
        if ping == self.rest.told {
            return;
        }
        let Value::Object(fields) = json!({ "ping": ping }) else { return };
        self.send("session_rest", fields);
        self.rest.told = ping;
        self.heard();
    }

    /// Whether the host was asked to be quiet, and says itself when something waits.
    pub(super) fn resting(&self) -> bool {
        self.rest.told != 0
    }

    /// Something came from the host: the next ping of this side is due when the host's stayed out.
    pub(super) fn heard(&mut self) {
        self.rest.heard = self.now();
        self.rest.heard_at = wall();
        if self.resting() {
            self.next_ping = self.rest.heard + self.rest.told as f64 + LATE;
        } else {
            self.next_ping = self.next_ping.min(self.rest.heard + super::client::PING_INTERVAL);
        }
    }

    /// Whether the host spoke within the last `seconds`, a sleep of this device counted in.
    pub(super) fn just_heard(&self, seconds: f64) -> bool {
        self.now() - self.rest.heard < seconds && (wall() - self.rest.heard_at).abs() < seconds
    }

    /// The phone slept past the time the host's ping was due.
    pub(super) fn rest_overdue(&self) -> bool {
        self.resting()
            && self.rest.asking.is_none()
            && wall() - self.rest.heard_at > self.rest.told as f64 + LATE
    }

    /// Nothing was heard for longer than the rest: is the connection still there?
    pub(super) fn rest_asks(&mut self) {
        if self.resting() {
            self.rest.asking = self.rest.kind.clone();
        }
    }

    pub(super) fn rest_answered(&mut self) {
        self.rest.asking = None;
    }

    /// The host's ping woke this phone: a good time for the record.
    pub(super) fn host_pinged(&mut self) {
        self.rest.closed = None;
        if self.resting() && (wall() - self.rest.published).abs() >= RECORD_EVERY {
            self.publish_soon();
        }
    }

    pub(super) fn record_published(&mut self) {
        self.rest.published = wall();
    }
}
