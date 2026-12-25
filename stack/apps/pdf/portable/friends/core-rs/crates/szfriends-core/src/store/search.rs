//! Local search (ADR 0003 § Search; `SZFriendsStoreSearch.m`): an FTS5 trigram index over a folded copy of each body,
//! a substring filter for one- and two-character terms, newest first with whole-query hits ranked first.
//!
//! The index is not a versioned migration: it is created at open where the tokenizer exists and kept in step by
//! temporary triggers on this connection, exactly as the helper does (ADR 0003, Corrections), so the schema a Rust
//! store holds is the helper's. Writes made without the index mark it stale and the next open rebuilds it.
//!
//! A message is folded as a reader sees it, each mention as its "@Name" label (ADR 0007,
//! `presentation::search::fold_item`); a helper refolds older rows once per store (`presentation::search::refold`).

use rusqlite::{Connection, OptionalExtension};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use super::people::{Direction, ItemKind};
use super::{Result, StoreError};

/// The diacritics Foundation's diacritic-insensitive folding removes: the combining blocks for Latin, Greek and
/// Cyrillic letters and for symbols. Marks that belong to a script's spelling (Devanagari vowel signs, Arabic harakat,
/// kana sound marks) stay.
fn is_folded_diacritic(c: char) -> bool {
    matches!(u32::from(c), 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
        && is_combining_mark(c)
}

/// Case, diacritic and width folding with no locale (`SZFriendsSearchFold`): fullwidth ASCII and halfwidth katakana
/// to their usual forms, then lower case (with the full folds of ß, ŉ and the Latin ligatures), then the diacritics
/// removed. Halfwidth sound marks are kept as they are. Stored and query text fold identically everywhere.
pub fn fold(text: &str) -> String {
    let mut wide = String::with_capacity(text.len());
    for c in text.nfc() {
        match u32::from(c) {
            0xFF01..=0xFF5E => wide.push(char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c)),
            0xFF65..=0xFF9D => wide.extend(std::iter::once(c).nfkc()),
            _ => wide.push(c),
        }
    }
    let mut lower = String::with_capacity(wide.len());
    for c in wide.chars() {
        match c {
            'ß' | 'ẞ' => lower.push_str("ss"),
            'ŉ' => lower.push_str("ʼn"),
            '\u{FB00}'..='\u{FB06}' => lower.extend(std::iter::once(c).nfkc()),
            _ => lower.extend(c.to_lowercase()),
        }
    }
    lower.nfd().filter(|c| !is_folded_diacritic(*c)).nfc().collect()
}

/// Creates the FTS table and its temporary triggers when the trigram tokenizer exists (`true`); without it, marks the
/// index stale on every change (`false`). A store opened without `allow_trigram` behaves as on such a SQLite.
pub(super) fn prepare(conn: &Connection, allow_trigram: bool) -> Result<bool> {
    let trigram = allow_trigram
        && conn
            .execute_batch(
                "CREATE VIRTUAL TABLE temp.szf_probe USING fts5(x, tokenize='trigram'); DROP TABLE temp.szf_probe",
            )
            .is_ok();
    if !trigram {
        if allow_trigram {
            return Err(StoreError::NoTrigram);
        }
        without_index(conn)?;
        return Ok(false);
    }
    let exists: i64 =
        conn.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'search'", [], |r| {
            r.get(0)
        })?;
    let stale: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key = 'search_stale'", [], |r| r.get(0)).optional()?;
    let fresh = exists > 0 && stale.as_deref() != Some("1");
    let setup = "CREATE VIRTUAL TABLE IF NOT EXISTS main.search USING fts5(folded, content='messages', \
                 content_rowid='seq', tokenize='trigram');\
                 CREATE TEMP TRIGGER IF NOT EXISTS szf_search_ai AFTER INSERT ON main.messages BEGIN \
                 INSERT INTO search(rowid, folded) VALUES (new.seq, new.folded); END;\
                 CREATE TEMP TRIGGER IF NOT EXISTS szf_search_ad AFTER DELETE ON main.messages BEGIN \
                 INSERT INTO search(search, rowid, folded) VALUES ('delete', old.seq, old.folded); END;\
                 CREATE TEMP TRIGGER IF NOT EXISTS szf_search_au AFTER UPDATE OF folded ON main.messages BEGIN \
                 INSERT INTO search(search, rowid, folded) VALUES ('delete', old.seq, old.folded); \
                 INSERT INTO search(rowid, folded) VALUES (new.seq, new.folded); END;";
    let made = (|| -> Result<()> {
        let transaction = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        transaction.execute_batch(setup)?;
        if !fresh {
            rebuild(&transaction)?;
        }
        Ok(transaction.commit()?)
    })();
    // An index that can't be made (a full disk) is no reason to show no chats.
    if made.is_err() {
        without_index(conn)?;
    }
    Ok(made.is_ok())
}

/// Searches read every message, and the index is made again at the next start.
fn without_index(conn: &Connection) -> Result<()> {
    let stale =
        "INSERT INTO meta(key, value) VALUES ('search_stale', '1') ON CONFLICT(key) DO UPDATE SET value = '1'";
    conn.execute_batch(&format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS szf_stale_ai AFTER INSERT ON main.messages BEGIN {stale}; END;\
         CREATE TEMP TRIGGER IF NOT EXISTS szf_stale_ad AFTER DELETE ON main.messages BEGIN {stale}; END;\
         CREATE TEMP TRIGGER IF NOT EXISTS szf_stale_au AFTER UPDATE OF folded ON main.messages BEGIN {stale}; END;"
    ))?;
    Ok(())
}

/// Rebuilds the index from the messages table and clears the stale mark.
pub(super) fn rebuild(conn: &Connection) -> Result<()> {
    let exists: i64 =
        conn.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'search'", [], |r| {
            r.get(0)
        })?;
    if exists > 0 {
        conn.execute_batch("INSERT INTO search(search) VALUES ('rebuild')")?;
    }
    conn.execute_batch("DELETE FROM meta WHERE key = 'search_stale'")?;
    Ok(())
}

/// One history row that matches.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub conversation_id: String,
    pub item_id: String,
    pub kind: ItemKind,
    pub sent_at: f64,
    pub direction: Direction,
    pub text: String,
    /// A file that has the terms only in the words it answers: nothing of its own is found.
    pub only_answered: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HistoryScope<'a> {
    pub conversation: Option<&'a str>,
    pub group: Option<&'a str>,
    pub include_groups: bool,
    pub offset: usize,
    /// Messages whose translation has every term.
    pub translated: &'a [SaidAgain],
}

/// A message in the reader's language, without the words it answers. `chat` is as in a hit: "group:" before a group's.
#[derive(Clone, Debug, PartialEq)]
pub struct SaidAgain {
    pub chat: String,
    pub item: String,
    pub text: String,
}

/// Puts `translated` where a search can join it. The rows are gone again once it has.
fn lay_out(conn: &Connection, translated: &[SaidAgain], whole: &str) -> Result<()> {
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS szf_again(chat TEXT NOT NULL, item TEXT NOT NULL, exact INTEGER NOT NULL,
         PRIMARY KEY(chat, item)) WITHOUT ROWID; SAVEPOINT szf_again; DELETE FROM temp.szf_again;",
    )?;
    let filled = (|| -> Result<()> {
        let mut insert = conn.prepare("INSERT OR IGNORE INTO temp.szf_again(chat, item, exact) VALUES (?1, ?2, ?3)")?;
        for one in translated {
            insert.execute(rusqlite::params![one.chat, one.item, fold(&one.text).contains(whole)])?;
        }
        Ok(())
    })();
    conn.execute_batch("RELEASE szf_again")?;
    filled
}

pub(crate) struct HistoryHit {
    pub hit: SearchHit,
    pub group: Option<(String, String)>,
}

/// FTS5 string syntax: a term in double quotes, inner quotes doubled, is matched literally.
fn phrase(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

/// Every whitespace-separated term must occur, in any order; hits holding the whole query rank first, then newest.
pub(super) fn search(
    conn: &Connection,
    query: &str,
    conversation_ids: Option<&[String]>,
    limit: usize,
    use_index: bool,
) -> Result<Vec<SearchHit>> {
    let hits = search_page(conn, query, conversation_ids, limit, use_index, HistoryScope::default())?;
    Ok(hits.into_iter().map(|row| row.hit).collect())
}

impl super::Store {
    pub(crate) fn history_page(&self, query: &str, scope: HistoryScope<'_>, limit: usize) -> Result<Vec<HistoryHit>> {
        let ids = scope.conversation.map(|id| [id.to_owned()]);
        search_page(&self.conn, query, ids.as_ref().map(|v| v.as_slice()), limit, self.search_uses_index(), scope)
    }
}

fn search_page(
    conn: &Connection,
    query: &str,
    conversation_ids: Option<&[String]>,
    limit: usize,
    use_index: bool,
    scope: HistoryScope<'_>,
) -> Result<Vec<HistoryHit>> {
    if limit == 0 || conversation_ids.is_some_and(<[String]>::is_empty) {
        return Ok(Vec::new());
    }
    let folded = fold(query);
    let mut terms: Vec<&str> = Vec::new();
    for term in folded.split_whitespace() {
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let mut binds: Vec<rusqlite::types::Value> = vec![terms.join(" ").into()];
    // What a linked app sent belongs to its own chats, which are searched on their own.
    let mut clause = format!("m.folded IS NOT NULL{}", super::linked::not_linked_sql(conn));
    let mut indexed = Vec::new();
    for term in &terms {
        // Trigrams need three characters, so 合同 and 合 are a substring test on the folded copy instead.
        if use_index && term.chars().count() >= 3 {
            indexed.push(phrase(term));
        } else {
            clause.push_str(" AND instr(m.folded, ?) > 0");
            binds.push(term.to_string().into());
        }
    }
    if let Some(ids) = conversation_ids {
        clause.push_str(&format!(" AND m.conversation_id IN ({})", vec!["?"; ids.len()].join(",")));
        binds.extend(ids.iter().map(|id| id.clone().into()));
    }
    let mut from = "messages m";
    if !indexed.is_empty() {
        from = "search JOIN messages m ON m.seq = search.rowid";
        clause.push_str(" AND search MATCH ?");
        binds.push(indexed.join(" AND ").into());
    }
    let again = !scope.translated.is_empty();
    if again {
        lay_out(conn, scope.translated, &terms.join(" "))?;
    }
    let mut sql = format!(
        "SELECT m.conversation_id AS cid, m.item_id AS mid, m.kind, m.sent_at AS sent, m.direction, m.body,
         instr(m.folded, ?1)>0 AS exact, NULL AS title, NULL AS name, NULL AS alias, NULL AS author
         FROM {from} WHERE {clause}"
    );
    if again {
        // What has the terms itself is a hit already.
        sql.push_str(&format!(
            " UNION ALL SELECT m.conversation_id, m.item_id, m.kind, m.sent_at, m.direction, m.body, s.exact, NULL, NULL,
             NULL, NULL FROM temp.szf_again s CROSS JOIN messages m ON m.conversation_id = s.chat AND m.item_id = s.item
             WHERE m.folded IS NOT NULL{} AND NOT ({})",
            super::linked::not_linked_sql(conn),
            vec!["instr(m.folded, ?) > 0"; terms.len()].join(" AND ")
        ));
        binds.extend(terms.iter().map(|term| term.to_string().into()));
        if let Some(ids) = conversation_ids {
            sql.push_str(&format!(" AND m.conversation_id IN ({})", vec!["?"; ids.len()].join(",")));
            binds.extend(ids.iter().map(|id| id.clone().into()));
        }
    }
    if scope.include_groups || scope.group.is_some() {
        let me = super::groups::prepare_search(conn)?;
        if scope.group.is_some() {
            sql.clear();
            binds.truncate(1);
            if me.is_none() { return Ok(Vec::new()); }
        }
        if let Some(me) = me {
            if !sql.is_empty() { sql.push_str(" UNION ALL "); }
            // The local member must have joined. A direct group also needs
            // unanimous agreement. A guest cannot see the creator's roster.
            binds.push(me.to_vec().into());
            let key = binds.len();
            let (rank, join, found) = if again {
                (
                    "max(instr(idx.folded,?1)>0, coalesce(s.exact,0))",
                    " LEFT JOIN temp.szf_again s ON s.chat='group:'||h.gid AND s.item='h'||h.seq",
                    "s.item IS NOT NULL OR ",
                )
            } else {
                ("instr(idx.folded,?1)>0", "", "")
            };
            sql.push_str(&format!(
                "SELECT 'group:'||h.gid AS cid, 'h'||h.seq AS mid, 0, h.sent AS sent, h.sender=?{key},
                 h.body, {rank} AS exact, t.title, {},
                 CASE WHEN m.conv IS NULL AND h.sender!=?{key} THEN p.alias END, h.sender
                 FROM group_history h JOIN group_search idx ON idx.seq=h.seq
                 JOIN group_threads t ON t.gid=h.gid
                 JOIN group_members self ON self.gid=h.gid AND self.root=?{key} AND self.conv IS NULL AND self.answer=1
                 LEFT JOIN group_distribution d ON d.gid=h.gid
                 LEFT JOIN group_posts p ON p.gid=h.gid AND p.mid=h.mid AND p.sender=h.sender
                 LEFT JOIN group_members m ON m.gid=h.gid AND m.root=h.sender
                 LEFT JOIN friends f ON f.conversation_id=m.conv AND f.identity_pk=m.root{join}
                 WHERE h.body!='' AND ((d.gid IS NOT NULL AND p.wire IS NOT NULL) OR
                   (d.gid IS NULL AND m.root IS NOT NULL AND NOT EXISTS
                     (SELECT 1 FROM group_members mm WHERE mm.gid=h.gid AND mm.answer!=1)))",
                super::groups::friend_name()
            ));
            if let Some(gid) = scope.group {
                sql.push_str(" AND h.gid=?");
                binds.push(gid.to_owned().into());
            }
            let all = vec!["instr(idx.folded,?)>0"; terms.len()].join(" AND ");
            sql.push_str(&format!(" AND ({found}({all}))"));
            binds.extend(terms.iter().map(|term| term.to_string().into()));
        }
    }
    sql.push_str(" ORDER BY exact DESC, sent DESC, mid DESC, cid DESC LIMIT ? OFFSET ?");
    binds.push((limit as i64).into());
    binds.push((scope.offset as i64).into());
    let shown: std::collections::HashMap<(&str, &str), &str> =
        scope.translated.iter().map(|one| ((one.chat.as_str(), one.item.as_str()), one.text.as_str())).collect();
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(binds), |row| {
        let mut hit = SearchHit {
            conversation_id: row.get(0)?,
            item_id: row.get(1)?,
            kind: ItemKind::from_i64(row.get(2)?),
            sent_at: row.get(3)?,
            direction: Direction::from_i64(row.get(4)?),
            text: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            only_answered: false,
        };
        // A file found by the words sent with it shows them.
        if hit.kind == ItemKind::Transfer {
            let has = |folded: String| terms.iter().any(|t| folded.contains(t));
            if let Some(caption) = super::captions::of(conn, &hit.item_id).caption {
                match super::quotes::words_with_file(&caption).filter(|words| has(crate::presentation::search::fold_item(words, true))) {
                    Some(words) => hit.text = words.to_owned(),
                    None => hit.only_answered = !has(fold(&hit.text)),
                }
            }
        } else if hit.conversation_id.starts_with("group:") && super::quotes::words_with_file(&hit.text).is_none() {
            hit.only_answered = super::groups::files::is_file(conn, &hit.conversation_id[6..], &hit.item_id);
        }
        // The chat shows the translation.
        if let Some(one) = shown.get(&(hit.conversation_id.as_str(), hit.item_id.as_str())) {
            hit.text = (*one).to_owned();
            // A group's file without own words has nothing to translate but what it answers.
            hit.only_answered &= hit.kind == ItemKind::Message;
        }
        let group = if let Some(title) = row.get::<_,Option<String>>(7)? {
            let sender = if let Some(alias) = row.get::<_,Option<String>>(9)? {
                super::groups::guest_name(&hit.conversation_id[6..], &row.get(10)?, &alias).0
            } else {
                row.get::<_, Option<String>>(8)?.unwrap_or_else(|| "Friend".into())
            };
            Some((title,sender))
        } else { None };
        Ok(HistoryHit { hit, group })
    })?;
    let hits = rows.collect::<std::result::Result<_, _>>()?;
    if again {
        conn.execute("DELETE FROM temp.szf_again", [])?;
    }
    Ok(hits)
}
