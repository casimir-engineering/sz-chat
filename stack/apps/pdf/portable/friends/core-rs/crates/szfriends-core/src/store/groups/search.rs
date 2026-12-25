//! Group search is local. The index is populated on the first search and then
//! only for new rows. Clearing history also clears the folded copies, even if
//! an older app performs the deletion.
use super::*;

/// After an edit: the old words went with it (`group_search_clear`).
pub(super) fn index_again(c: &Connection, gid: &str, sender: &Key, mid: &str) -> Result<()> {
    let table = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_search')";
    let row = "SELECT seq,body FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3 AND body!=''
        AND seq<=(SELECT coalesce(max(seq),0) FROM group_search)";
    if c.query_row(table, [], |r| r.get(0))? {
        let row: Option<(i64, String)> =
            c.query_row(row, params![gid, sender, mid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        if let Some((seq, body)) = row {
            let folded = crate::presentation::search::fold_item(&body, true);
            c.execute("INSERT OR REPLACE INTO group_search(seq,folded) VALUES(?1,?2)", params![seq, folded])?;
        }
    }
    Ok(())
}

impl Store {
    /// The key this person's own messages in groups have. `None` while there is none, or no group yet.
    pub fn group_self(&self) -> Option<Key> {
        let c = self.connection();
        installed(c).ok().filter(|there| *there).and_then(|_| own(c).ok())
    }
}

pub(in crate::store) fn prepare_search(c: &Connection) -> Result<Option<Key>> {
    if !installed(c)? {
        return Ok(None);
    }
    let me = own(c)?;
    if !owner::available(c)? {
        owner::install(c)?;
    }
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_search(
           seq INTEGER PRIMARY KEY REFERENCES group_history(seq) ON DELETE CASCADE,
           folded TEXT NOT NULL);
         CREATE TRIGGER IF NOT EXISTS group_search_clear AFTER UPDATE OF body ON group_history
         BEGIN DELETE FROM group_search WHERE seq=old.seq; END;
         CREATE TRIGGER IF NOT EXISTS group_search_remove AFTER DELETE ON group_history
         BEGIN DELETE FROM group_search WHERE seq=old.seq; END;",
    )?;
    // A cleared body is a tombstone; an edited one is folded again where it changes (`index_again`).
    let mut rows = c.prepare(
        "SELECT seq,body FROM group_history
         WHERE seq > coalesce((SELECT max(seq) FROM group_search),0) AND body!='' ORDER BY seq",
    )?;
    let mut pending = rows.query([])?;
    if let Some(first) = pending.next()? {
        let tx = c.unchecked_transaction()?;
        {
            let mut insert = tx.prepare("INSERT OR REPLACE INTO group_search(seq,folded) VALUES(?1,?2)")?;
            let mut index = |row: &rusqlite::Row<'_>| -> Result<()> {
                let folded = crate::presentation::search::fold_item(&row.get::<_, String>(1)?, true);
                insert.execute(params![row.get::<_, i64>(0)?, folded])?;
                Ok(())
            };
            index(first)?;
            while let Some(row) = pending.next()? {
                index(row)?;
            }
        }
        tx.commit()?;
    }
    Ok(Some(me))
}
