//! `conversation_media`: what a chat holds of one kind (photos and videos, files, web links, voice messages), newest
//! first, page by page. It answers once: nothing is subscribed to, nothing is read by it, and no file is asked for.

use rusqlite::params;
use serde_json::{json, Value};
use szfriends_core::presentation::{ItemFacts, ItemKind, SnapshotBuilder};
use szfriends_core::store::{groups, linked::hidden_sql, unix_now};

use super::{chats, internal, IntentError, Result, State};
use crate::service::facts::item_row;
use crate::service::intents::Answer;

pub(in crate::service) const CAPABILITY: &str = "conversation.media";
pub(super) const INTENT: &str = "conversation_media";
const KINDS: [&str; 4] = ["media", "files", "links", "voice"];

/// Bit of each of [`KINDS`]: one item can be of two, as a photo with a link in its words.
pub(super) const MEDIA: u8 = 1;
pub(super) const FILE: u8 = 2;
pub(super) const LINK: u8 = 4;
pub(super) const VOICE: u8 = 8;

/// Gathers a page from rows that come newest first.
pub(super) struct Shelf {
    wanted: u8,
    /// Only what is older than the last item the client has: the chat's own order.
    pub(super) before: Option<(f64, i64)>,
    limit: usize,
    /// On the first page: the kinds found so far.
    kinds: Option<u8>,
    taken: usize,
    more: bool,
    last: Option<(f64, i64)>,
}
impl Shelf {
    /// Whether a row of `kinds` at `place` belongs to the page.
    pub(super) fn takes(&mut self, kinds: u8, place: (f64, i64)) -> bool {
        if let Some(found) = &mut self.kinds {
            *found |= kinds;
        }
        if kinds & self.wanted == 0 || self.more {
            return false;
        }
        if self.taken == self.limit {
            self.more = true;
            return false;
        }
        self.taken += 1;
        self.last = Some(place);
        true
    }
    pub(super) fn is_full(&self) -> bool {
        self.more
            && self
                .kinds
                .is_none_or(|kinds| kinds == MEDIA | FILE | LINK | VOICE)
    }
    fn answer(self, items: Vec<Value>) -> Value {
        let cursor = self
            .last
            .filter(|_| self.more)
            .map(|(at, seq)| format!("{at}_{seq}"));
        let mut answer = json!({"items": items, "more": self.more, "cursor": cursor});
        if let Some(found) = self.kinds {
            answer["kinds"] = KINDS
                .iter()
                .enumerate()
                .filter(|(i, _)| found & 1 << i != 0)
                .map(|(_, k)| *k)
                .collect();
        }
        answer
    }
}

fn field(name: &'static str) -> IntentError {
    IntentError::field("invalid_field", name)
}

pub(super) fn answer(state: &mut State, client: u64, id: &str, req: &Value) -> Answer {
    let kind = KINDS
        .iter()
        .position(|kind| req["kind"] == *kind)
        .ok_or_else(|| field("kind"))?;
    let before = match &req["before"] {
        Value::Null => None,
        cursor => {
            let place = cursor.as_str().and_then(|c| c.split_once('_'));
            let place = place
                .and_then(|(at, seq)| Some((at.parse::<f64>().ok()?, seq.parse::<i64>().ok()?)));
            Some(
                place
                    .filter(|(at, _)| at.is_finite())
                    .ok_or_else(|| field("before"))?,
            )
        }
    };
    let limit = match &req["limit"] {
        Value::Null => 60,
        limit => limit.as_u64().ok_or_else(|| field("limit"))?.clamp(1, 100) as usize,
    };
    let kinds = before.is_none().then_some(0);
    let mut shelf = Shelf {
        wanted: 1 << kind,
        before,
        limit,
        kinds,
        taken: 0,
        more: false,
        last: None,
    };
    let builder = chats::builder_for(state, client);
    let mut items = if chats::is_linked(id) {
        let there = builder.audience().has(chats::CAPABILITY);
        if !there {
            None
        } else {
            chats::shelf(state, &builder, id, &mut shelf)?
        }
    } else if let Some(gid) = id.strip_prefix("group:") {
        if builder.audience().has("groups") {
            of_group(state, &builder, gid, &mut shelf)?
        } else {
            None
        }
    } else {
        of_person(state, &builder, id, &mut shelf)?
    }
    .ok_or_else(|| IntentError::field("not_found", "conversation_id"))?;
    #[cfg(feature = "translate")]
    {
        let audience = builder.audience();
        let name = if id.starts_with("group:") {
            "messages"
        } else {
            "items"
        };
        let chat = id.strip_prefix("group:").unwrap_or(id);
        let mut data = json!({name: items});
        if audience.has(crate::service::translate::voice::CAPABILITY) {
            state.voice_shown(chat, &mut data);
        }
        if audience.has(crate::service::translate::CAPABILITY) {
            let second = audience.has(crate::service::translate::SECOND);
            state.translate_shown(chat, second, &mut data);
        }
        items = data[name]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
    }
    items.reverse();
    Ok(shelf.answer(items))
}

/// The rows of a view without its day lines, each with its time.
pub(super) fn timed(mut data: Value, facts: &[ItemFacts]) -> Vec<Value> {
    let rows = data["items"]
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    let with_time = |mut row: Value| {
        let facts = facts
            .iter()
            .find(|facts| row["item_id"] == facts.item_id.as_str())?;
        row["timestamp_ms"] = json!((facts.sent_at * 1000.0).round() as i64);
        Some(row)
    };
    rows.into_iter()
        .filter(|row| row["kind"] != "day")
        .filter_map(with_time)
        .collect()
}

fn of_person(
    state: &mut State,
    builder: &SnapshotBuilder,
    id: &str,
    shelf: &mut Shelf,
) -> Result<Option<Vec<Value>>> {
    let world = state.world();
    let Some(person) = world
        .people
        .iter()
        .chain(&world.you)
        .find(|p| p.conversation_id == id)
    else {
        return Ok(None);
    };
    // Words without a dot hold no link: they are left out before anything is looked up about them.
    let sql = format!(
        "SELECT item_id, kind, sent_at, seq, coalesce(body, ''), \
         coalesce((SELECT file_name FROM transfers t WHERE t.transfer_id = messages.transfer_id), '') \
         FROM messages WHERE conversation_id = ?1 AND (kind = 1 OR kind = 0 AND instr(body, '.') > 0) AND NOT {} \
         AND (?2 IS NULL OR (sent_at, seq) < (?2, ?3)) ORDER BY sent_at DESC, seq DESC",
        hidden_sql()
    );
    let c = state.store.connection();
    let mut rows = c.prepare(&sql).map_err(internal)?;
    let (at, seq) = shelf.before.unzip();
    let rows = rows.query_map(params![id, at, seq], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            (r.get::<_, f64>(2)?, r.get::<_, i64>(3)?),
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    });
    let mut facts = vec![];
    for row in rows.map_err(internal)? {
        let (item, kind, place, words, name) = row.map_err(internal)?;
        // A file's own row has its name for a body: that is no link, whatever it is called.
        // Words sent with it may hold one.
        let kinds = match kind {
            1 => {
                let file = builder.kind_of_file(&name);
                let caption = szfriends_core::store::captions::of(c, &item).caption;
                let link = caption.is_some_and(|words| builder.has_web_link(&words));
                file.map_or(FILE, |voice| if voice { VOICE } else { MEDIA }) | if link { LINK } else { 0 }
            }
            _ if builder.has_web_link(&words) => LINK,
            _ => continue,
        };
        // Taken back: an event stands there now.
        let shown = item_row(&state.store, id, &item).map(|row| state.item_facts(row));
        let Some(shown) = shown.filter(|facts| facts.kind != ItemKind::Event) else {
            continue;
        };
        if shelf.takes(kinds, place) {
            facts.push(shown);
        }
        if shelf.is_full() {
            break;
        }
    }
    let data = builder.conversation(person, &facts, false, None, 0, unix_now());
    Ok(Some(timed(data, &facts)))
}

/// A group's messages as its own view has them.
fn of_group(
    state: &State,
    builder: &SnapshotBuilder,
    gid: &str,
    shelf: &mut Shelf,
) -> Result<Option<Vec<Value>>> {
    const AT_ONCE: usize = 300;
    let mut offset = match shelf.before {
        Some(place) => state
            .store
            .group_messages_since(gid, place)
            .map_err(internal)?,
        None => 0,
    };
    let mut found = vec![];
    loop {
        let Ok(mut data) = state.store.group_slice(gid, AT_ONCE, offset) else {
            return if offset == 0 {
                Ok(None)
            } else {
                Ok(Some(found))
            };
        };
        builder.finish_group(&mut data);
        state.describe_group_files(builder, &mut data);
        let earlier = data["has_earlier"] == true;
        let rows = data["messages"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        for mut row in rows.into_iter().rev() {
            // A file's text is its name or kind, which is no link; its caption is.
            let (said, mut kinds) = match row["media"].as_str() {
                Some("photo" | "video") => (&row["caption"], MEDIA),
                Some("voice") => (&row["caption"], VOICE),
                Some(_) => (&row["caption"], FILE),
                None => (&row["text"], 0),
            };
            if builder.has_web_link(said.as_str().unwrap_or("")) {
                kinds |= LINK;
            }
            if row["kind"] == "event" || kinds == 0 {
                continue;
            }
            let seq = row["history_id"]
                .as_str()
                .and_then(groups::history_seq)
                .unwrap_or(0);
            let pos = state
                .store
                .group_message_position(gid, seq)
                .map_err(internal)?;
            if shelf.takes(kinds, (pos, seq)) {
                row["timestamp_ms"] =
                    json!((row["sent_at"].as_f64().unwrap_or(0.0) * 1000.0).round() as i64);
                found.insert(0, row);
            }
        }
        if shelf.is_full() || !earlier {
            return Ok(Some(found));
        }
        offset += AT_ONCE;
    }
}
