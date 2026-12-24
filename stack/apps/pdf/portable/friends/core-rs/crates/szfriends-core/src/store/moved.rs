//! iOS may give an app a new data folder when it is updated: the files move along, the paths kept here do not. Only the
//! folder's ID differs, so that is what changes, before anything reads them.

use std::path::Path;

use rusqlite::{params, Connection};

use super::Result;

const FOLDER: &str = "/Containers/Data/Application/";
const ID: usize = 36;

const PATHS: [(&str, &[&str]); 5] = [
    ("profile", &["picture_path"]),
    ("friends", &["picture_path"]),
    ("transfers", &["staged_path", "partial_path", "final_path", "received_path", "source_path"]),
    ("links", &["snapshot_path", "source_path"]),
    ("szp_media", &["path"]),
];

/// Where the ID stands in a text, from `from` on.
fn id_at(text: &str, from: usize) -> Option<usize> {
    let mut from = from;
    loop {
        let at = from + text.get(from..)?.find(FOLDER)? + FOLDER.len();
        let is_id = |id: &str| id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        if text.get(at..at + ID).is_some_and(is_id) && text.as_bytes().get(at + ID) == Some(&b'/') {
            return Some(at);
        }
        from = at;
    }
}

/// `text` with the folder of `place` in every path of the app's data folder.
pub fn brought_along(mut text: String, place: &Path) -> String {
    let Some(here) = place.to_str().and_then(|p| id_at(p, 0).map(|at| &p[at..at + ID])) else { return text };
    let mut from = 0;
    while let Some(at) = id_at(&text, from) {
        text.replace_range(at..at + ID, here);
        from = at + ID;
    }
    text
}

pub(super) fn follow(conn: &Connection, state_dir: &Path) -> Result<()> {
    let Some(here) = state_dir.to_str().and_then(|dir| id_at(dir, 0).map(|at| dir[at..at + ID].to_owned())) else {
        return Ok(());
    };
    let tx = conn.unchecked_transaction()?;
    for (table, columns) in PATHS {
        let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)";
        if !tx.query_row(sql, [table], |r| r.get::<_, bool>(0))? {
            continue; // made by the helper when it is first needed
        }
        for c in columns {
            let at = format!("instr({c},?1)+{}", FOLDER.len());
            tx.execute(
                &format!(
                    "UPDATE {table} SET {c}=substr({c},1,{at}-1)||?2||substr({c},{at}+{ID})
                     WHERE instr({c},?1)>0 AND substr({c},{at},{ID})<>?2 AND substr({c},{at}+{ID},1)='/'"
                ),
                params![FOLDER, here],
            )?;
        }
    }
    // Settings with several paths in one value.
    let kept: Vec<(String, String)> = tx
        .prepare("SELECT key,value FROM meta WHERE typeof(value)='text' AND instr(value,?1)>0")?
        .query_map([FOLDER], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (key, value) in kept {
        let new = brought_along(value.clone(), state_dir);
        if new != value {
            tx.execute("UPDATE meta SET value=?2 WHERE key=?1", [key, new])?;
        }
    }
    tx.commit()?;
    Ok(())
}
