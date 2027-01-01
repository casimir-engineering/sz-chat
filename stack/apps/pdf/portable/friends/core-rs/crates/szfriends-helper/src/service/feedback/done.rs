//! Marks: a member says that an item is done, with a few words or none, or open again. A mark is a post that quotes the
//! item ([`post`]), so only somebody who holds the channel's key can make one. The one the relay numbered last counts;
//! one written here and still on its way counts before that. Apps from before show it as the post it is.
use super::change::Was;
use super::post::{Draft, FAILED};
use super::reader::Content;
use super::*;
use rusqlite::Row;
use std::collections::HashMap;

/// How a mark's text begins, or all of it, and the whole text of one that takes it back.
pub(super) const SIGN: &str = "\u{2705}";
pub(super) const OPEN_AGAIN: &str = "\u{21a9}\u{fe0f} Open again";
const WORDS_MAX: usize = 200;

/// What a row must be for there to be something to show: a mark without words is only seen at its item.
pub(super) const VISIBLE: &str = "((done IS NULL OR text<>'') AND about IS NOT 'react')";

/// Whether these words are a mark's: one short line.
fn words_fit(words: &str) -> bool {
    words.chars().count() <= WORDS_MAX && !words.contains(['\n', '\t'])
}

/// The text of a mark as everyone gets it.
fn signed(done: bool, words: &str) -> String {
    match (done, words) {
        (false, _) => OPEN_AGAIN.to_owned(),
        (true, "") => SIGN.to_owned(),
        (true, words) => format!("{SIGN} {words}"),
    }
}

/// The text of a kept row, whose sign is not kept with it.
pub(super) fn text_of(done: Option<bool>, text: String) -> String {
    done.map_or(text.clone(), |done| signed(done, &text))
}

pub(super) struct Mark {
    pub done: bool,
    pub about: String,
}

/// Makes `content` a mark if its post, already proven, is one: what it says must be what apps from before show.
pub(super) fn read(content: &mut Content, done: &Value) {
    let Some(done) = done.as_bool() else { return };
    let Some(about) = content.info["post"]["quote"]["id"].as_str().map(str::to_owned) else { return };
    let words = match done {
        true => content.text.strip_prefix(SIGN).filter(|rest| rest.is_empty() || rest.starts_with(' ')),
        false => (content.text == OPEN_AGAIN).then_some(""),
    };
    if let Some(words) = words.map(str::trim).filter(|w| content.image.is_none() && words_fit(w)) {
        content.text = words.to_owned();
        content.mark = Some(Mark { done, about });
    }
}

/// The mark that counts for an item.
pub(super) struct Counting {
    /// The mark's own id.
    pub id: String,
    pub done: bool,
    words: String,
    post: Value,
    at: i64,
    sending: bool,
}

pub(super) struct Marks {
    /// By the item they are about, in its version of now.
    by: HashMap<String, Counting>,
    pub was: Was,
    pub reactions: super::reaction::Choices,
}

impl Marks {
    /// The one that counts for `id`, any version's.
    pub fn of(&self, id: &str) -> Option<&Counting> {
        self.by.get(self.was.now(id))
    }
}

impl State {
    pub(super) fn channel_marks(&self, channel: &str) -> Result<Marks> {
        let was = Was::load(self.store.connection(), channel)?;
        // Own ones on their way come after all that the relay has numbered.
        let sql = "SELECT about,id,done,text,info,received,0,n AS place FROM feedback_items
            WHERE channel=?1 AND state=1 AND done IS NOT NULL
            UNION ALL SELECT about,id,done,text,info,made,1,made FROM feedback_posts
            WHERE channel=?1 AND state<>?2 AND done IS NOT NULL ORDER BY 7,8";
        let mut read = self.store.connection().prepare(sql).map_err(internal)?;
        let row = |r: &Row| {
            let info: Value = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
            let (id, done, words, at, sending) = (r.get(1)?, r.get(2)?, r.get(3)?, r.get(5)?, r.get(6)?);
            Ok((r.get(0)?, Counting { id, done, words, post: info["post"].clone(), at, sending }))
        };
        let mut by = HashMap::new();
        for mark in read.query_map(params![channel, FAILED], row).map_err(internal)? {
            let (about, mark): (String, Counting) = mark.map_err(internal)?;
            by.insert(was.now(&about).to_owned(), mark);
        }
        let reactions = self.channel_reactions(channel, &was)?;
        Ok(Marks { by, was, reactions })
    }

    /// What the item says about being done; `None` while it is open.
    pub(super) fn channel_done_of(&self, marks: &Marks, id: &str) -> Option<Value> {
        let mark = marks.of(id).filter(|m| m.done)?;
        Some(json!({"text":mark.words,"author":self.channel_author(&mark.post, mark.at),"timestamp_ms":mark.at,
            "sending":mark.sending}))
    }

    /// `{channel_id, item, done, text?}`: marks an item, or takes the mark back. Nothing is sent where nothing changes.
    pub(super) fn channel_done(&mut self, req: &Value, version: &str, reply: Reply) {
        let read = || -> Result<Option<(usize, Value)>> {
            let at = self.channel_at(req)?;
            let channel = &self.feedback.channels[at].id;
            let item = req["item"].as_str().ok_or_else(|| field("item"))?;
            let marks = self.channel_marks(channel)?;
            let item = marks.was.now(item);
            let done = req["done"].as_bool().ok_or_else(|| field("done"))?;
            let words = match &req["text"] {
                Value::Null => String::new(),
                text => clean(text.as_str().ok_or_else(|| field("text"))?, false).trim().to_owned(),
            };
            if !words_fit(&words) || (!done && !words.is_empty()) {
                return Err(field("text"));
            }
            let sql = "SELECT done IS NOT NULL FROM feedback_items WHERE channel=?1 AND id=?2 AND state=1
                UNION ALL SELECT done IS NOT NULL FROM feedback_posts WHERE channel=?1 AND id=?2 AND state<>3 LIMIT 1";
            let row = self.store.connection().query_row(sql, [&channel[..], item], |r| r.get::<_, bool>(0));
            if row.optional().map_err(internal)?.ok_or_else(|| error("not_found"))? {
                // A mark cannot be marked.
                return Err(field("item"));
            }
            let now = marks.of(item).filter(|m| m.done);
            if now.is_some() == done && now.is_none_or(|m| words.is_empty() || m.words == words) {
                return Ok(None);
            }
            let said = json!({"text":signed(done, &words),"quote_item":item});
            let mut content = self.channel_content(channel, &said, version)?;
            content["post"]["done"] = json!(done);
            Ok(Some((at, content)))
        };
        match read() {
            Ok(Some((at, content))) => {
                self.channel_write(
                    at,
                    Draft { content, picture: None, ours: true, signed: true, edit: None },
                    post::answer(reply),
                );
            }
            Ok(None) => reply.ok(json!({})),
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
    }
}
