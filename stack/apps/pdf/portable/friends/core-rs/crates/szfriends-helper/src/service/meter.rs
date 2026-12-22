//! Counting what each route carries for each transfer (szfriends-core's `transfer::meter`, PROTOCOL.md § Fast
//! transfers, Progress by route): every PART and CHUNK a session sends or receives, by its transfer and the session's
//! route, and what a snapshot reads of it.

use std::cell::RefCell;

use szfriends_core::presentation::ItemFacts;
use szfriends_core::session::monotonic_now;
use szfriends_core::transfer::RouteMeter;
use szfriends_core::wire::{tag, Frame, FrameType, RouteMethod};

use super::{hex, State};

/// Counts a PART's or a CHUNK's file bytes for its transfer on `route`, and the session `session` as moving them
/// (`sent`: going out); a HAVE or PROGRESS (what the receiver acknowledged) only marks the session carrying; any other
/// frame counts nothing.
pub(crate) fn count(meter: &RefCell<RouteMeter>, frame: &Frame, route: RouteMethod, session: u64, sent: bool) {
    if matches!(frame.frame_type, FrameType::Have | FrameType::Progress) {
        meter.borrow_mut().session_acknowledged(session, route, monotonic_now().as_secs_f64());
        return;
    }
    if !matches!(frame.frame_type, FrameType::Part | FrameType::Chunk) {
        return;
    }
    let (Some(id), Some(data)) = (frame.get(tag::ID), frame.get(tag::DATA)) else { return };
    if data.is_empty() {
        return;
    }
    let now = monotonic_now().as_secs_f64();
    let mut meter = meter.borrow_mut();
    meter.carried(&hex(id), route, data.len() as u64, now);
    meter.session_carried(session, route, sent, now);
}

impl State {
    /// A transfer's routes, speed and time left as the meter has them, and the computers it comes from at once.
    pub(crate) fn meter_facts(&self, item: &mut ItemFacts, transfer_id: &str) {
        use szfriends_core::presentation::TransferState;
        let moving = matches!(item.state(), TransferState::Sending | TransferState::Receiving);
        // One of our files going by blocks shows what its receiver acknowledged, not only what the store recorded:
        // whole blocks, and the pieces of the others as they arrive (a block that fails its check is wanted again,
        // and its pieces go back). Never less than it was known to have: a new session's acknowledgements start
        // again from nothing, and between sessions there are none.
        if item.outgoing && item.state() == TransferState::Sending {
            let sends = self.sessions.map.values().filter_map(|s| s.block_senders.get(transfer_id));
            let acknowledged = sends.map(|send| acknowledged_bytes(send, item.file_size)).max();
            let now = item.bytes_done.max(acknowledged.unwrap_or(0));
            item.bytes_done = self.meter.borrow_mut().reach(transfer_id, now);
        }
        // A copy pulled here (from our other computers, or Get again) counts what the pull has, not the record's.
        let done = match self.pull_fraction(transfer_id) {
            Some(fraction) => (fraction * item.file_size as f64) as u64,
            None => item.bytes_done,
        };
        let remaining = item.file_size.saturating_sub(done);
        let reading = self.meter.borrow_mut().reading(transfer_id, remaining, monotonic_now().as_secs_f64());
        // Nothing counted in this run (the helper started again, or nothing came yet) is waiting too.
        item.waiting = moving;
        if let Some(reading) = reading {
            let view = Self::view_route;
            item.route_bytes = reading.route_bytes.iter().map(|(r, b)| (view(*r), *b)).collect();
            item.active_routes = reading.active.iter().map(|r| view(*r)).collect();
            item.bytes_per_second = reading.bytes_per_second;
            item.seconds_left = reading.seconds_left;
            item.waiting = moving && reading.waiting;
        }
        (item.holders, item.own_holders) = self.pulls.holders(transfer_id);
    }
}

/// What the receiver has of one of our files as a session knows it: all but the blocks it asked for and did not
/// acknowledge yet, and the pieces acknowledged of those; 0 before it asked for anything.
pub(crate) fn acknowledged_bytes(send: &super::blocks::BlockSend, size: u64) -> u64 {
    let Some(held) = send.serve.held_bytes() else { return 0 };
    (held + send.slices.acked_bytes(send.serve.geometry())).min(size)
}
