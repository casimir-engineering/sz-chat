//! What belongs to a file in a chat with a friend beside its bytes: the words sent with it, and the album it is part
//! of. The history row's body stays the file's name, as every version has it; search finds both.

use rusqlite::{params, Connection, OptionalExtension};

use super::{changes, linked, Result, Store};

/// Longer words go as a message of their own.
pub const CAPTION_MAX: usize = 4096;
/// One album holds this many; the next one begins with the file after.
pub const ALBUM_MAX: u8 = 10;

const TABLE: &str = "CREATE TABLE IF NOT EXISTS message_files(
  item_id TEXT PRIMARY KEY, caption TEXT, album TEXT, place INTEGER NOT NULL DEFAULT 0);
 CREATE INDEX IF NOT EXISTS message_files_album ON message_files(album) WHERE album IS NOT NULL;
 CREATE TRIGGER IF NOT EXISTS message_files_gone AFTER DELETE ON messages
 BEGIN DELETE FROM message_files WHERE item_id=old.item_id; END;";

/// A place in an album. The name is the sender's ID and the time the album was sent, so an ID used again another day
/// is another album.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub album: String,
    pub place: u8,
}

impl Place {
    /// `sent_ms`: when this file was sent; the files of one album follow each other by a millisecond.
    pub fn new(id: &[u8; 16], place: u8, sent_ms: u64) -> Self {
        Self { album: format!("{}.{}", hex::encode(id), sent_ms.saturating_sub(place.into())), place }
    }

    /// As an OFFER carries it: the ID, the place, and how many there are.
    pub fn read(field: &[u8], sent_ms: u64) -> Option<Self> {
        let id: [u8; 16] = field.get(..16)?.try_into().ok()?;
        let &[place, count] = field.get(16..)? else { return None };
        ((2..=ALBUM_MAX).contains(&count) && place < count).then(|| Self::new(&id, place, sent_ms))
    }

    pub fn field(&self, count: u8) -> Option<Vec<u8>> {
        let mut out = hex::decode(self.album.split_once('.')?.0).ok().filter(|id| id.len() == 16)?;
        out.extend([self.place, count.clamp(self.place + 1, ALBUM_MAX)]);
        Some(out)
    }
}

/// What stands for one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    pub caption: Option<String>,
    pub album: Option<Place>,
}

pub fn of(conn: &Connection, item: &str) -> File {
    // No table: no file here has either.
    let Ok(mut q) = conn.prepare("SELECT caption,album,place FROM message_files WHERE item_id=?1") else {
        return File::default();
    };
    let row = q.query_row([item], |r| {
        let album: Option<String> = r.get(1)?;
        let place: u8 = r.get(2)?;
        Ok(File { caption: r.get(0)?, album: album.map(|album| Place { album, place }) })
    });
    row.optional().ok().flatten().unwrap_or_default()
}

/// How many of an album are in this chat, in this direction. Never what the sender says.
pub fn count(conn: &Connection, conversation: &str, outgoing: bool, album: &str) -> i64 {
    let sql = "SELECT count(*) FROM message_files f JOIN messages m ON m.item_id=f.item_id
        WHERE f.album=?1 AND m.conversation_id=?2 AND m.direction=?3 AND m.transfer_id IS NOT NULL";
    conn.query_row(sql, params![album, conversation, outgoing], |r| r.get(0)).unwrap_or(0)
}

/// The words that came with an album, on whichever of its files they are.
pub fn of_album(conn: &Connection, conversation: &str, outgoing: bool, album: &str) -> Option<String> {
    let sql = "SELECT f.caption FROM message_files f JOIN messages m ON m.item_id=f.item_id
        WHERE f.album=?1 AND m.conversation_id=?2 AND m.direction=?3 AND f.caption IS NOT NULL ORDER BY f.place LIMIT 1";
    conn.query_row(sql, params![album, conversation, outgoing], |r| r.get(0)).optional().ok().flatten()
}

/// Search finds a file by its name and by its words.
fn fold(conn: &Connection, item: &str) -> Result<()> {
    let name: Option<String> = conn
        .query_row("SELECT body FROM messages WHERE item_id=?1 AND kind=1", [item], |r| r.get(0))
        .optional()?
        .flatten();
    let Some(name) = name else { return Ok(()) };
    let mut folded = crate::presentation::search::fold_item(&name, false);
    let caption = of(conn, item).caption;
    if let Some(words) = caption.as_deref().and_then(super::quotes::words_with_file) {
        folded = format!("{folded}\n{}", crate::presentation::search::fold_item(words, true));
    }
    conn.execute("UPDATE messages SET folded=?1 WHERE item_id=?2 AND folded IS NOT ?1", [&folded, item])?;
    Ok(())
}

/// Keeps what came with a file whose history row is there. What is kept already stands.
pub(crate) fn set(conn: &Connection, conversation: &str, item: &str, file: &File) -> Result<()> {
    let caption = file.caption.as_deref().filter(|c| !c.trim().is_empty() && c.len() <= CAPTION_MAX);
    let sql = "SELECT direction FROM messages WHERE conversation_id=?1 AND item_id=?2 AND kind=1";
    let outgoing: Option<bool> = conn.query_row(sql, [conversation, item], |r| r.get(0)).optional()?;
    let Some(outgoing) = outgoing.filter(|_| caption.is_some() || file.album.is_some()) else { return Ok(()) };
    conn.execute_batch(TABLE)?;
    // A place that is taken: this file stands alone.
    let taken = "SELECT EXISTS(SELECT 1 FROM message_files f JOIN messages m ON m.item_id=f.item_id
        WHERE f.album=?1 AND f.place=?2 AND f.item_id!=?3 AND m.conversation_id=?4 AND m.direction=?5)";
    let album = match &file.album {
        Some(p) if !conn.query_row(taken, params![p.album, p.place, item, conversation, outgoing], |r| r.get(0))? => {
            Some(p)
        }
        _ => None,
    };
    conn.execute(
        "INSERT OR IGNORE INTO message_files(item_id,caption,album,place) VALUES(?1,?2,?3,?4)",
        params![item, caption, album.map(|p| &p.album), album.map_or(0, |p| p.place)],
    )?;
    fold(conn, item)?;
    // An edit or taking back that was here first.
    changes::settle(conn, conversation, item).map(drop)
}

/// The author's new words for a file that had some.
pub(super) fn edit(conn: &Connection, item: &str, words: &str) -> Result<()> {
    if of(conn, item).caption.is_none() {
        return Ok(());
    }
    let words: String = match words.len() <= CAPTION_MAX {
        true => words.to_owned(),
        false => words.char_indices().take_while(|(at, c)| at + c.len_utf8() <= CAPTION_MAX).map(|(_, c)| c).collect(),
    };
    conn.execute("UPDATE message_files SET caption=?1 WHERE item_id=?2 AND caption IS NOT NULL", [&words, item])?;
    fold(conn, item)
}

/// Taken back: nothing of it stays.
pub(super) fn forget(conn: &Connection, item: &str) -> Result<()> {
    if of(conn, item) != File::default() {
        conn.execute("DELETE FROM message_files WHERE item_id=?1", [item])?;
    }
    Ok(())
}

/// Whether every device in `root`'s profile but `me` shows words with a file. One that does not would lose them.
pub fn shown_by(conn: &Connection, root: &[u8; 32], me: Option<&[u8; 32]>) -> bool {
    each(conn, root, me, linked::shows_captions)
}

/// Whether every device in `root`'s profile but `me` takes messages away at their end. One that does not would keep them.
pub fn ended_by(conn: &Connection, root: &[u8; 32], me: Option<&[u8; 32]>) -> bool {
    each(conn, root, me, linked::takes_ends)
}

/// Whether every device in `root`'s profile leaves out translation and voice to text where an app wants neither.
pub fn without_ai_by(conn: &Connection, root: &[u8; 32]) -> bool {
    each(conn, root, None, linked::takes_without_ai)
}
/// The names of those that don't.
pub fn with_ai_by(conn: &Connection, root: &[u8; 32]) -> Vec<String> {
    let Ok(Some(chain)) = super::devices::chain_for_root(conn, root) else { return vec![] };
    let old = chain.authorized_devices().filter(|d| !linked::takes_without_ai(conn, &d.device_key));
    old.map(|d| d.name.clone()).collect()
}

/// Whether any device in `root`'s profile compares by scan and by three words.
pub fn compared_by(conn: &Connection, root: &[u8; 32]) -> bool {
    devices(conn, root).is_some_and(|all| all.iter().any(|d| linked::compares(conn, d)))
}

/// The devices in `root`'s profile.
pub fn devices(conn: &Connection, root: &[u8; 32]) -> Option<Vec<[u8; 32]>> {
    match super::devices::chain_for_root(conn, root) {
        Ok(Some(chain)) => Some(chain.authorized_devices().map(|d| d.device_key).collect()),
        Ok(None) => Some(vec![*root]),
        Err(_) => None,
    }
}

fn each(conn: &Connection, root: &[u8; 32], me: Option<&[u8; 32]>, knows: fn(&Connection, &[u8; 32]) -> bool) -> bool {
    let Some(devices) = devices(conn, root) else { return false };
    !devices.is_empty() && devices.iter().filter(|d| Some(*d) != me).all(|d| knows(conn, d))
}

impl Store {
    /// The words and the album of a file whose row is there, the time it was sent, and what its words answer.
    pub fn set_file(
        &mut self,
        conversation: &str,
        item: &str,
        file: &File,
        sent_at: Option<f64>,
        quoted: Option<&str>,
    ) -> Result<()> {
        self.write(|conn| {
            if let Some(at) = sent_at {
                conn.execute(
                    "UPDATE messages SET sent_at=?1 WHERE conversation_id=?2 AND item_id=?3 AND kind=1",
                    params![at, conversation, item],
                )?;
            }
            if let Some(quoted) = quoted {
                super::quotes::set(conn, item, quoted)?;
            }
            set(conn, conversation, item, file)
        })
    }

    /// The words of a file that cannot carry them after all: off the file, for the caller to send by themselves.
    pub fn take_caption(&mut self, item: &str) -> Result<Option<String>> {
        self.write(|conn| {
            let Some(caption) = of(conn, item).caption else { return Ok(None) };
            conn.execute("UPDATE message_files SET caption=NULL WHERE item_id=?1", [item])?;
            fold(conn, item)?;
            Ok(Some(caption))
        })
    }
}
