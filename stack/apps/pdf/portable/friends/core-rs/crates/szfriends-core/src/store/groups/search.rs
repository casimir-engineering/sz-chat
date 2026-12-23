//! Group search is local. The index is populated on the first search and then
//! only for new rows. Clearing history also clears the folded copies, even if
//! an older app performs the deletion.
use super::*;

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
    // Group messages are immutable. A cleared body is a tombstone.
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
