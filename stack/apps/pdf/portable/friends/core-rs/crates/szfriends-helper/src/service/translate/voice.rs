//! What a voice message says, as text (sz-translate/PROTOCOL.md § Voice messages as text). The app listens and hands
//! the words over; here they are kept beside the message, shown with it, and translated like any other. They stay on
//! this device: no friend, no other device of the person and no linked app gets them. They go with the message.
use super::*;

pub(in crate::service) const CAPABILITY: &str = "voice.text.v1";
/// Ten minutes of fast speech are about 3,500 Chinese or 12,000 Latin characters.
const MOST: usize = 20_000;

/// A message its author took back has an empty body; one withdrawn before it left is marked.
pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS voice_text(chat TEXT NOT NULL,item TEXT NOT NULL,text TEXT NOT NULL,
 language TEXT NOT NULL,PRIMARY KEY(item,chat)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS voice_text_taken_back AFTER UPDATE OF body,cancelled ON messages
 WHEN new.cancelled=1 OR new.body=''
 BEGIN DELETE FROM voice_text WHERE item=old.item_id AND chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS voice_text_deleted AFTER DELETE ON messages
 BEGIN DELETE FROM voice_text WHERE item=old.item_id AND chat=old.conversation_id; END;
CREATE TRIGGER IF NOT EXISTS voice_text_changed AFTER UPDATE ON voice_text
 BEGIN DELETE FROM translate_done WHERE item=old.item AND chat=old.chat; END;
CREATE TRIGGER IF NOT EXISTS voice_text_hidden AFTER DELETE ON voice_text
 BEGIN DELETE FROM translate_done WHERE item=old.item AND chat=old.chat; END;";

/// The text kept for a file, for the check that a translation still belongs to it.
pub(super) fn kept(store: &Store, chat: &str, item: &str) -> Option<String> {
    let sql = "SELECT text FROM voice_text WHERE item=?1 AND chat=?2";
    store.connection().query_row(sql, [item, chat], |r| r.get(0)).optional().ok().flatten()
}

impl State {
    /// Puts the texts there are beside their files.
    pub(in crate::service) fn voice_shown(&self, chat: &str, data: &mut Value) {
        let sql = "SELECT item,text,language FROM voice_text WHERE chat=?1";
        let Ok(mut all) = self.store.connection().prepare(sql) else { return };
        let read = |r: &rusqlite::Row<'_>| {
            let language: String = r.get(2)?;
            let mut transcript = json!({"text": r.get::<_, String>(1)?});
            if !language.is_empty() {
                transcript["language"] = json!(language);
            }
            Ok((r.get::<_, String>(0)?, transcript))
        };
        let Ok(texts) = all.query_map([chat], read) else { return };
        let mut texts: HashMap<String, Value> = texts.flatten().collect();
        for row in data["items"].as_array_mut().into_iter().flatten().filter(|row| row["kind"] == "transfer") {
            if let Some(transcript) = row["item_id"].as_str().and_then(|item| texts.remove(item)) {
                row["transcript"] = transcript;
            }
        }
    }

    /// `voice_text {conversation_id, item_id, text, language?}`: keeps the words of a file, or with an empty `text`
    /// forgets them.
    pub(super) fn voice_text(&mut self, req: &Value) -> Answer {
        let chat = req["conversation_id"].as_str().ok_or_else(|| field("conversation_id"))?;
        let item = req["item_id"].as_str().ok_or_else(|| field("item_id"))?;
        let text = req["text"].as_str().map(str::trim).filter(|t| t.chars().count() <= MOST);
        let text = text.ok_or_else(|| field("text"))?;
        if closed(&self.store, chat) && !text.is_empty() {
            return Err(IntentError::new("not_allowed"));
        }
        let language = req["language"].as_str().and_then(text::known).unwrap_or_default();
        let c = self.store.connection();
        if text.is_empty() {
            c.execute("DELETE FROM voice_text WHERE item=?1 AND chat=?2", [item, chat]).map_err(internal)?;
        } else {
            // Only beside a file that is there: a message deleted or taken back while the app listened keeps nothing.
            let sql =
                "INSERT INTO voice_text(chat,item,text,language) SELECT conversation_id,item_id,?3,?4 FROM messages
                WHERE item_id=?1 AND conversation_id=?2 AND kind=1 AND cancelled=0 AND body IS NOT ''
                ON CONFLICT(item,chat) DO UPDATE SET text=excluded.text,language=excluded.language";
            if c.execute(sql, params![item, chat, text, language]).map_err(internal)? == 0 {
                return Err(field("item_id"));
            }
        }
        self.translate.failed.remove(&(chat.to_owned(), item.to_owned()));
        self.changed();
        Ok(json!({}))
    }
}
