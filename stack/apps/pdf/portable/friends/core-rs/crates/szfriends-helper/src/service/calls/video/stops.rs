//! One line in the log when a camera's pictures stop for a second in a call between two people, with what this side
//! knows of the reason, and one when they go on. Nothing of the content, and no name or address.
use super::*;

const STOP: Duration = Duration::from_secs(1);
/// One stop in this time is written, the others are counted: a weak line has many.
const APART: Duration = Duration::from_secs(10);

/// Pictures in one direction.
#[derive(Default)]
pub(super) struct Flow {
    last: Option<Instant>,
    /// They stopped, and whether that was written.
    stopped: Option<bool>,
    written: Option<Instant>,
    /// Stops since then that were only counted.
    more: u32,
}
impl Flow {
    fn step(&mut self, whose: &str, on: bool, came: bool, why: impl FnOnce() -> String) {
        let after = self.last.map_or(0.0, |last| last.elapsed().as_secs_f64());
        if !on {
            if self.stopped == Some(true) {
                crate::log!("call: {whose} camera is off now, {after:.1} s after its last picture");
            }
            *self = Self::default();
        } else if came {
            if self.stopped == Some(true) {
                crate::log!("call: {whose} pictures go on after {after:.1} s");
            }
            (self.last, self.stopped) = (Some(Instant::now()), None);
        } else if self.stopped.is_none() && self.last.is_some_and(|last| last.elapsed() >= STOP) {
            let write = self.written.is_none_or(|at| at.elapsed() >= APART);
            self.stopped = Some(write);
            if write {
                let more = match std::mem::take(&mut self.more) {
                    0 => String::new(),
                    n => format!(" ({n} more stops since the last such line)"),
                };
                crate::log!("call: {whose} pictures stopped for 1 s{more}: {}", why());
                self.written = Some(Instant::now());
            } else {
                self.more += 1;
            }
        }
    }
}

impl Video {
    /// After each poll of the app: `v` came from it, `out` goes to it.
    pub(super) fn watch_stops(&mut self, call: &Call, route: &str, v: &Value, out: &Value) {
        if !self.keeps {
            return;
        }
        let ago =
            |at: Option<Instant>| at.map_or("never".into(), |t| format!("{:.1} s ago", t.elapsed().as_secs_f64()));
        let way = || {
            let path = call.udp.as_ref();
            let kind = if path.is_some_and(udp::Path::pictures) { "datagrams" } else { "stream" };
            let gone = if call.line.gone() { "no way to them, " } else { "" };
            format!(
                "{gone}{} by {kind}, last packet {}, connection chosen {}",
                route,
                ago(path.and_then(|p| p.alive)),
                ago(Some(call.moved))
            )
        };
        let Self { rx, tx, seen, given, .. } = self;
        seen.step("their", rx.source == 1, out["video"].is_string(), || {
            let (open, missing) = rx.open();
            let key = if rx.need { ", waits for a key picture" } else { "" };
            format!(
                "{}{key}, {open} pictures incomplete by {missing} parts, {} wait for the app",
                way(),
                rx.ready.len()
            )
        });
        given.step("own", tx.source == 1, v["video"].is_string(), || {
            let rests = if tx.rate.paused() { ", rests for the sound" } else { "" };
            let codec = if tx.selected.is_none() { ", no codec" } else { "" };
            let full = if tx.waits { ", line does not take more" } else { "" };
            format!("the app gave none; {}{rests}{codec}{full}, target {} kbit/s", way(), tx.rate.kbps(true))
        });
    }
}
