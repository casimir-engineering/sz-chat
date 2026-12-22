//! The glue's streams (sink.m) on the core's side, for `macos::nearby`.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;

/// The glue's streams: their bytes go to the stream the core was handed for each id. The glue starts reading only
/// after it named a stream, but a stream named on one queue may still be read on another thread: what comes before
/// the core holds it waits here. Anything for a stream that already ended is dropped.
#[derive(Default)]
pub(super) struct StreamTable {
    open: HashMap<u64, Sender<Vec<u8>>>,
    early: HashMap<u64, (Vec<Vec<u8>>, bool)>,
    claimed: HashSet<u64>,
}

impl StreamTable {
    pub(super) fn claim(&mut self, id: u64, sender: Sender<Vec<u8>>) {
        if !self.claimed.insert(id) {
            return;
        }
        let (bytes, closed) = self.early.remove(&id).unwrap_or_default();
        for piece in bytes {
            let _ = sender.send(piece);
        }
        if closed {
            let _ = sender.send(Vec::new());
        } else {
            self.open.insert(id, sender);
        }
    }

    pub(super) fn bytes(&mut self, id: u64, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if let Some(sender) = self.open.get(&id) {
            if sender.send(data.to_vec()).is_err() {
                self.open.remove(&id);
            }
        } else if !self.claimed.contains(&id) {
            self.early.entry(id).or_default().0.push(data.to_vec());
        }
    }

    pub(super) fn closed(&mut self, id: u64) {
        if let Some(sender) = self.open.remove(&id) {
            let _ = sender.send(Vec::new());
        } else if !self.claimed.contains(&id) {
            self.early.entry(id).or_default().1 = true;
        }
    }
}
