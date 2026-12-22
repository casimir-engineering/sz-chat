//! Bounded writes to the same item. The host processes a connection in order.
//! Four base64 chunks fit the server's 256 KiB slow-reader budget.
use super::*;
use std::time::Instant;

#[derive(Default)]
pub(super) struct Window {
    sent: VecDeque<Instant>,
    sequence: u64,
    pub pending: VecDeque<Value>,
}

impl Window {
    pub fn allowance(&mut self) -> usize {
        while self.sent.front().is_some_and(|t| t.elapsed().as_secs() >= 1) {
            self.sent.pop_front();
        }
        480usize.saturating_sub(self.sent.len()).min(4)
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
            if state.sessions.live_for(&upload.entry.conversation_id).is_some() {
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
        for _ in 0..count {
            if put {
                let last = size.saturating_sub(cursor) <= CHUNK as u64;
                if cursor == 0 || last {
                    // Commit cancellation eligibility BEFORE handing the final chunk to the socket thread.
                    let id = &self.outgoing.as_ref()?.entry.entry_id;
                    state.store.mark_mailbox_write(id, last).ok()?;
                    state.changed();
                }
            }
            self.window.dispatch(state, generation, next.clone());
            cursor += CHUNK as u64;
            if cursor >= size || self.window.pending.len() >= count {
                break;
            }
            next["offset"] = cursor.into();
            if put {
                let mut file = File::open(&self.outgoing.as_ref()?.path).ok()?;
                file.seek(SeekFrom::Start(cursor)).ok()?;
                let mut buf = vec![0; CHUNK.min((size - cursor) as usize)];
                file.read_exact(&mut buf).ok()?;
                next["data"] = STANDARD.encode(&buf).into();
            }
        }
        Some(())
    }
}
