//! Channel reactions are signed metadata, never quoted messages. The latest choice per
//! writer and message wins. Empty removes it. A batch lets tools update a set in one post.
use super::*;
use std::collections::BTreeMap;

pub(super) type Choices = HashMap<String, Value>;

fn emoji(s: &str) -> bool {
    s.is_empty() || (s.chars().count() <= 32 && s.chars().any(|c| c >= '\u{a9}')
        && s.chars().all(|c| !c.is_control() && !c.is_whitespace()
            && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')))
}

/// Only called once the author's proof has been checked.
pub(super) fn read(content: &Value, info: &mut Value) -> bool {
    let post = &content["post"];
    let Some(changes) = post["reactions"].as_object() else { return false };
    if changes.is_empty() || changes.len() > 100 || !post["done"].is_null() || !post["quote"].is_null()
        || !post["gone"].is_null() || !content["replaces"].is_null() || content["text"] != "" || !content["sent_at_ms"].as_i64().is_some_and(|n| n > 0)
        || !changes.iter().all(|(id, value)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
            && value.as_str().is_some_and(emoji))
    {
        return false;
    }
    info["post"]["reactions"] = post["reactions"].clone();
    true
}

impl State {
    pub(super) fn channel_react(&mut self, at: usize, req: &Value, version: &str, reply: Reply) {
        let make = || -> Result<Value> {
            if req["local"] == true { return Err(error("unavailable")); }
            let channel = &self.feedback.channels[at].id;
            let wanted = req["item_id"].as_str().ok_or_else(|| field("item_id"))?;
            let choice = req["emoji"].as_str().filter(|s| emoji(s)).ok_or_else(|| field("emoji"))?;
            let was = change::Was::load(self.store.connection(), channel)?;
            let id = was.now(wanted);
            let sql = "SELECT 1 FROM feedback_items WHERE channel=?1 AND id=?2 AND state=1 AND about IS NULL
                UNION ALL SELECT 1 FROM feedback_posts WHERE channel=?1 AND id=?2 AND state IN(0,1) AND about IS NULL";
            if !self.store.connection().prepare_cached(sql).map_err(internal)?.exists([channel, id]).map_err(internal)? {
                return Err(error("not_found"));
            }
            let mut content = send::stamped("", version, &req["build"]);
            // The signature identifies the device. Reactions carry no profile or quoted text.
            content["post"] = json!({"key":b64::encode_url(&self.identity.public_key())});
            // A delayed upload must not replace a newer choice or undo a removal.
            let tick = "INSERT INTO feedback_meta(key,value) VALUES('reaction_clock',?1)
                ON CONFLICT(key) DO UPDATE SET value=max(value+1,?1) RETURNING value";
            let serial: i64 = self.store.connection().query_row(tick, [now_ms()], |r| r.get(0)).map_err(internal)?;
            content["sent_at_ms"] = json!(serial);
            content["post"]["reactions"] = json!({(id):choice});
            Ok(content)
        };
        match make() {
            Ok(content) => self.channel_write(at, post::Draft {
                content, picture: None, ours: true, signed: true, edit: None,
            }, post::answer(reply)),
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
    }

    pub(super) fn channel_reactions(&self, channel: &str, was: &change::Was) -> Result<Choices> {
        let sql = "SELECT info,received,0,n FROM feedback_items WHERE channel=?1 AND state=1 AND about='react'
            UNION ALL SELECT info,made,1,made FROM feedback_posts WHERE channel=?1 AND state IN(0,1) AND about='react'
            ORDER BY 3,4";
        let mut read = self.store.connection().prepare_cached(sql).map_err(internal)?;
        let mut rows = read.query([channel]).map_err(internal)?;
        let mut latest = HashMap::new();
        let mut times = HashMap::new();

        while let Some(row) = rows.next().map_err(internal)? {
            let info: Value = serde_json::from_str(&row.get::<_, String>(0).map_err(internal)?).map_err(internal)?;
            let Some(changes) = info["post"]["reactions"].as_object() else { continue };
            let Some(key) = post::key_of(&info["post"]) else { continue };
            // Choices belong to each signing device. Every reader counts the same writers.
            let own = key == self.identity.public_key();
            let writer = key;
            for (target, choice) in changes {
                let k = (was.now(target).to_owned(), writer);
                let time = info["sent_at_ms"].as_i64().unwrap_or_default();
                let last = times.entry(k.clone()).or_insert(0);
                if *last > time { continue; }
                *last = time;
                if let Some(s) = choice.as_str().filter(|s| !s.is_empty()) {
                    latest.insert(k, (s.to_owned(), own));
                } else {
                    latest.remove(&k);
                }
            }
        }
        let mut counts = BTreeMap::new();
        for ((id, _), (s, own)) in latest {
            let (count, mine) = counts.entry((id,s)).or_insert((0i64,false));
            *count += 1;
            *mine |= own;
        }
        let mut grouped: HashMap<String, Vec<Value>> = HashMap::new();
        for ((id, s), (count, mine)) in counts {
            grouped.entry(id).or_default().push(json!({"emoji":s,"count":count,"mine":mine}));
        }
        Ok(grouped.into_iter().map(|(id, v)| (id, Value::Array(v))).collect())
    }
}
