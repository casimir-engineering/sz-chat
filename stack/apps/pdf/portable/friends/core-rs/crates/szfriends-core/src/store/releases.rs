//! Which release a friend's app is of, as each of their devices says in STATUS (the Android number of the pair), kept
//! for when they sleep: what an app that old cannot read waits here until they have updated.

use rusqlite::Connection;

use super::{Result, Store};

/// Which release a device's app is of.
const RELEASE: &str = "release";
/// The oldest release whose messages that app reads.
const READS_FROM: &str = "reads_from";

/// Whether every device of theirs that ever said its release is older than `oldest`. False while none did.
pub fn all_before(c: &Connection, conversation: &str, oldest: u32) -> bool {
    if oldest == 0 {
        return false;
    }
    let devices = super::groups::own::devices_of_friend(c, conversation).unwrap_or_default();
    devices.iter().filter_map(|device| of(c, device, RELEASE)).max().is_some_and(|newest| newest < oldest)
}

/// Whether that device said it is older than `oldest`.
pub fn before(c: &Connection, device: &[u8; 32], oldest: u32) -> bool {
    oldest > 0 && of(c, device, RELEASE).is_some_and(|release| release < oldest)
}

/// Whether none of their devices reads an app as old as `own` any more.
pub fn left_behind(c: &Connection, conversation: &str, own: u32) -> bool {
    let devices = super::groups::own::devices_of_friend(c, conversation).unwrap_or_default();
    // A device that never said from which one on reads all; one that never said anything does not count.
    let from = devices.iter().filter(|d| of(c, d, RELEASE).is_some()).map(|d| of(c, d, READS_FROM).unwrap_or(0));
    from.min().is_some_and(|from| from > own)
}

fn of(c: &Connection, device: &[u8; 32], what: &str) -> Option<u32> {
    let sql = "SELECT CAST(value AS INTEGER) FROM meta WHERE key=?1";
    c.query_row(sql, [format!("{what}.{}", hex::encode(device))], |r| r.get(0)).ok()
}

impl Store {
    /// What a friend's device said of itself: its release, and from which one on it reads (0: any). Whether that was news.
    pub fn note_release(&mut self, device: &[u8; 32], release: u32, reads_from: u32) -> Result<bool> {
        let news = [(RELEASE, release), (READS_FROM, reads_from)];
        let news: Vec<_> = news.into_iter().filter(|(what, n)| of(&self.conn, device, what).unwrap_or(0) != *n).collect();
        if news.is_empty() {
            return Ok(false);
        }
        self.write(|c| {
            for (what, n) in &news {
                let key = format!("{what}.{}", hex::encode(device));
                c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", (key, n))?;
            }
            Ok(true)
        })
    }
}
