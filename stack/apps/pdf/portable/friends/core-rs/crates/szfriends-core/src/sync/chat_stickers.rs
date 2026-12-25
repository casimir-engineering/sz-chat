//! Stickers in a chat that came to or were sent from another of the person's devices, when the same picture is among
//! their stickers here: it needs no copying from there.

use rusqlite::types::Value;

use super::files::{want_key, ALL};
use super::SyncEngine;
use crate::store::{stickers, sync_files, sync_log, Store};

/// At once; the rest follow with the next look.
const MOST: usize = 20;
const RECEIVED: i64 = 6;

/// Those with no record here. One that has a record was here before, and the person may have deleted it.
const MISSING: &str = "SELECT f.transfer_id,lower(hex(substr(f.digest,1,16))) FROM sync_files f
    WHERE f.file_name GLOB 'sticker-*' AND (f.outgoing=1 OR f.state=?1)
    AND EXISTS(SELECT 1 FROM carried c WHERE c.name='sk/i/'||lower(hex(substr(f.digest,1,16))) AND length(c.value)>0)
    AND NOT EXISTS(SELECT 1 FROM transfers t WHERE t.transfer_id=f.transfer_id) ORDER BY f.created_at DESC";

impl SyncEngine {
    /// Puts the pictures of such stickers where a copy from the other device would go. Whether there were any.
    pub fn stickers_in_chats(&mut self, store: &Store) -> bool {
        let rows = store.conn.prepare(MISSING).and_then(|mut q| {
            let rows = q.query_map([RECEIVED], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<(String, String)>>>()
        });
        let mut came = 0;
        for (transfer, id) in rows.unwrap_or_default() {
            if came == MOST {
                break;
            }
            if !self.sticker_copies.refused.contains(&transfer) {
                came += usize::from(self.sticker_in_chat(store, &transfer, &id).is_some());
            }
        }
        came > 0
    }

    fn sticker_in_chat(&mut self, store: &Store, transfer: &str, id: &str) -> Option<()> {
        let one = stickers::get(&store.conn, id)?;
        let picture = stickers::picture(store.state_dir(), &one)?;
        let file = sync_files::sync_file(&store.conn, transfer).ok()??;
        if Some(file.digest.as_slice()) != one.digest().as_ref().map(|d| d.as_slice()) || file.size != one.size {
            return None;
        }
        // Beside the pictures, where a start clears away what an end in between left.
        let part = picture.with_file_name(format!("{transfer}.part"));
        stickers::second_name(&picture, &part).ok()?;
        let before = sync_log::state(&store.conn, &want_key(transfer)).unwrap_or(Value::Null);
        // It stays with the app, not in the person's Downloads.
        let _ = sync_log::set_state(&store.conn, &want_key(transfer), Value::Integer(ALL));
        let done = self.adopt_copied_file(store, transfer, &part);
        let _ = std::fs::remove_file(&part);
        if done.is_err() {
            let _ = sync_log::set_state(&store.conn, &want_key(transfer), before);
            self.sticker_copies.refused.insert(transfer.to_owned());
        }
        done.ok()
    }
}
