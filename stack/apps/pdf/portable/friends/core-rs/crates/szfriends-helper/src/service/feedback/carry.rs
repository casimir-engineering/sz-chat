//! The person's channels are on every device of theirs (`szfriends_core::store::carried`): which ones, and how far
//! each was read. What is in them comes from the relay to each device.
use super::reader::channel_id;
use super::seal::Link;
use super::*;
use szfriends_core::store::carried::{self, CHANNELS};

pub(super) fn gone(store: &Store, id: &str) {
    let _ = carried::put(store.connection(), &format!("{CHANNELS}{id}"), b"");
}

fn value(name: &str, host: &str, key: &[u8], seen: i64) -> Vec<u8> {
    json!({"host":host,"key":hex(key),"name":name,"seen":seen}).to_string().into_bytes()
}

impl State {
    /// After every input.
    pub(in crate::service) fn channels_carried(&mut self) {
        let version = self.store.version();
        if !self.feedback.is_on() || self.feedback.carried == Some(version) {
            return;
        }
        for (name, value) in carried::all(self.store.connection(), CHANNELS, true).unwrap_or_default() {
            self.channel_from_sibling(&name[CHANNELS.len()..], &value);
        }
        let conn = self.store.connection();
        let _ = carried::taken(conn, CHANNELS);
        let mut news = false;
        let rows = conn.prepare("SELECT id,name,host,key,seen FROM feedback_channels").and_then(|mut read| {
            read.query_map([], |r| {
                let id: String = r.get(0)?;
                Ok((id, value(&r.get::<_, String>(1)?, &r.get::<_, String>(2)?, &r.get::<_, Vec<u8>>(3)?, r.get(4)?)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        });
        for (id, value) in rows.unwrap_or_default() {
            news |= carried::put(conn, &format!("{CHANNELS}{id}"), &value).unwrap_or(false);
        }
        if news {
            self.schedule_sync_capture();
        }
        self.feedback.carried = Some(self.store.version());
    }

    fn channel_from_sibling(&mut self, id: &str, value: &[u8]) {
        let here = self.feedback.channels.iter().any(|c| c.id == id);
        if value.is_empty() {
            if here {
                let _ = self.channel_remove(&json!({"channel_id":id}));
            }
            return;
        }
        let Ok(value) = serde_json::from_slice::<Value>(value) else { return };
        let seen = value["seen"].as_i64().unwrap_or(0).max(0);
        if !here {
            let key = value["key"].as_str().and_then(super::super::unhex).and_then(|k| k.try_into().ok());
            let (Some(host), Some(name), Some(key)) = (value["host"].as_str(), value["name"].as_str(), key) else { return };
            let loopback = self.feedback.config.as_ref().is_some_and(|c| c.loopback);
            let name = short(&json!(name));
            if name.is_empty() || Origin::parse(host, loopback).is_none() {
                return;
            }
            let link = Link { host: host.to_owned(), name, key: zeroize::Zeroizing::new(key) };
            if channel_id(&link) != id || self.channel_take(link).is_err() {
                return;
            }
            self.channels_pump();
        }
        let sql = "UPDATE feedback_channels SET seen=?2 WHERE id=?1 AND seen<?2";
        if self.store.connection().execute(sql, params![id, seen]).is_ok_and(|n| n > 0) {
            self.feedback_changed();
        }
    }
}
