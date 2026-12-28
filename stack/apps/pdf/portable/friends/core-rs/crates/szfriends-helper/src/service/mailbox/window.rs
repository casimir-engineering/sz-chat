//! Several chunks of one item on the way at once. The host processes a connection in order, so each answer makes room for
//! the next chunk. The same connection carries call signals, new mail and pings, which wait behind the chunks: one more
//! goes at a time while answers come soon, one fewer when they do not. A host says how many it takes; six base64 chunks
//! fit the 256 KiB slow-reader budget of one that does not.
use super::*;
use std::time::{Duration, Instant};

const UNSAID: usize = 6;
/// More than this waits in our own socket for nothing.
const MOST: u64 = 64;
/// Always this many: on a slow line about as much waits as ever did, on a long one it still flows.
const LEAST: usize = 4;
/// A chunk answered within this found no long queue.
const SOON: Duration = Duration::from_millis(1000);

pub(super) struct Window {
    limit: usize,
    /// How many go at once now, by how soon the answers come.
    now: usize,
    sent: VecDeque<Instant>,
    sequence: u64,
    /// What waits for its answer, and since when each does.
    pub pending: VecDeque<Value>,
    since: VecDeque<Instant>,
}

impl Default for Window {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Window {
    /// `said`: how many the host takes, from its signed welcome.
    pub fn new(said: Option<u64>) -> Self {
        let limit = said.map_or(UNSAID, |n| n.clamp(1, MOST) as usize);
        let now = UNSAID.min(limit);
        Self { limit, now, sent: VecDeque::new(), sequence: 0, pending: VecDeque::new(), since: VecDeque::new() }
    }

    /// The oldest one was answered.
    pub fn answered(&mut self) -> Option<Value> {
        let req = self.pending.pop_front()?;
        let took = self.since.pop_front().map(|at| at.elapsed());
        if matches!(req["type"].as_str(), Some("mailbox_get" | "mailbox_put")) {
            self.now = match took {
                Some(took) if took > SOON => (self.now - 1).max(LEAST.min(self.limit)),
                _ => (self.now + 1).min(self.limit),
            };
        }
        Some(req)
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.since.clear();
    }

    pub fn allowance(&mut self) -> usize {
        while self.sent.front().is_some_and(|t| t.elapsed().as_secs() >= 1) {
            self.sent.pop_front();
        }
        480usize.saturating_sub(self.sent.len()).min(self.now.saturating_sub(self.pending.len()))
    }

    pub fn dispatch(&mut self, state: &State, generation: u64, mut req: Value) {
        let Some(o) = &state.online else { return };
        self.sent.push_back(Instant::now());
        self.sequence += 1;
        req["req"] = self.sequence.into();
        let mut saved = req.clone();
        // Keep correlation fields, never the bulk data.
        if let Some(fields) = saved.as_object_mut() {
            for private in ["data", "wake_key", "voip_token", "message_token"] {
                fields.remove(private);
            }
        }
        self.pending.push_back(saved);
        self.since.push_back(Instant::now());
        o.online.links(move |_, host| {
            host.send_mailbox(generation, req);
        });
    }
}

impl Mailbox {
    pub(super) fn dispatch(&mut self, state: &mut State, generation: u64, req: Value) -> Option<()> {
        let count = self.window.allowance();
        if count == 0 {
            self.front(req);
            return None;
        }
        let get = req["type"] == "mailbox_get";
        let put = req["type"] == "mailbox_put";
        if put || req["type"] == "mailbox_begin" {
            // A request can wait behind the rate limiter or mobile-data policy. The person may have
            // withdrawn it, blocked this friend or completed delivery on a live session in the meantime.
            let upload = self.outgoing.as_ref()?;
            if upload.begin["id"] != req["id"] || upload.begin["recipient"] != req["recipient"] {
                return None;
            }
            if upload.active(state).is_none() {
                let cancel = json!({"type":"mailbox_cancel","recipient":req["recipient"],"id":req["id"]});
                upload.clear();
                self.front(cancel);
                return None;
            }
            if state.goes_directly(&upload.entry) {
                self.tries.remove(&upload.entry.entry_id);
                return None;
            }
        }
        self.since = unix_now();
        if !get && !put {
            self.window.dispatch(state, generation, req);
            return Some(());
        }
        let mut cursor = req["offset"].as_u64()?;
        let size = if get {
            self.incoming.as_ref()?["size"].as_u64()?
        } else {
            self.outgoing.as_ref()?.begin["size"].as_u64()?
        };
        let mut next = req;
        for sent in 1..=count {
            if put {
                let last = size.saturating_sub(cursor) <= CHUNK as u64;
                if cursor == 0 || last {
                    // Commit cancellation eligibility BEFORE handing the final chunk to the socket thread.
                    let id = &self.outgoing.as_ref()?.entry.entry_id;
                    let marked = state.store.mark_mailbox_write(id, last);
                    marked.inspect_err(|e| crate::log!("mailbox: a chunk was not sent, the store refused: {e}")).ok()?;
                    state.changed();
                }
            }
            self.window.dispatch(state, generation, next.clone());
            cursor += CHUNK as u64;
            if cursor >= size || sent == count {
                break;
            }
            next["offset"] = cursor.into();
            if put {
                next["data"] = STANDARD.encode(piece(&self.outgoing.as_ref()?.path, cursor, size)?).into();
            }
        }
        Some(())
    }

    /// An answer made room: the next chunks of the same item go out behind those still on the way. Not when something
    /// else is due, which gets its turn once these are answered.
    pub(super) fn top_up(&mut self, state: &mut State, generation: u64, now: f64) -> Option<()> {
        if self.next <= now || state.mobile_data_off() || state.store.in_batch() {
            return None;
        }
        let mut next = self.window.pending.back()?.clone();
        let put = next["type"] == "mailbox_put";
        if !put && next["type"] != "mailbox_get" || self.window.allowance() == 0 {
            return None;
        }
        if put && self.message_waits() {
            return None;
        }
        // Withdrawn, or on its way over a live session: said once, when what is out is answered.
        if put && self.outgoing.as_ref().is_none_or(|up| up.active(state).is_none() || state.goes_directly(&up.entry)) {
            return None;
        }
        let offset = next["offset"].as_u64()? + CHUNK as u64;
        let size = if put { self.outgoing.as_ref()?.begin["size"].as_u64()? } else { self.incoming.as_ref()?["size"].as_u64()? };
        if offset >= size {
            return None;
        }
        next["offset"] = offset.into();
        if put {
            let path = &self.outgoing.as_ref()?.path;
            next["data"] = STANDARD.encode(piece(path, offset, size)?).into();
        }
        self.dispatch(state, generation, next)
    }
}

/// The chunk at `offset` of a sealed item on disk.
fn piece(path: &std::path::Path, offset: u64, size: u64) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = vec![0; size.saturating_sub(offset).min(CHUNK as u64) as usize];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}
