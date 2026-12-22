//! Wake hints share the authenticated mailbox connection. They cannot create a
//! conversation, accept a call, acknowledge an item or carry media.
use super::*;
use crate::server::{Connection, Reply};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(in crate::service) struct Wakes {
    pub(super) registration: Option<(u64, Instant, Value, Reply)>,
    refresh: Option<(u64, Instant, (i64, i64), Reply)>,
}

fn uuid(s: &Value) -> bool {
    s.as_str().is_some_and(|s| {
        s.len() == 36
            && s.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
                }
            })
    })
}

fn registration(frame: &Value) -> Option<Value> {
    if !uuid(&frame["target"]) {
        return None;
    }
    if frame["type"] == "push_unregister" {
        return Some(json!({"type":"mailbox_wake_unregister","target":frame["target"]}));
    }
    let key = frame["wake_key"].as_str()?;
    if frame["type"] != "push_register"
        || key.len() != 44
        || STANDARD.decode(key).ok()?.len() != 32
        || !matches!(frame["environment"].as_str(), Some("development" | "production"))
    {
        return None;
    }
    let mut request = json!({"type":"mailbox_wake_register","target":frame["target"],
        "wake_key":key,"environment":frame["environment"]});
    let mut any = false;
    for kind in ["message_token", "voip_token"] {
        if let Some(value) = frame.get(kind) {
            let t = value.as_str()?;
            if !(32..=512).contains(&t.len())
                || t.len() % 2 != 0
                || !t.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return None;
            }
            request[kind] = value.clone();
            any = true;
        }
    }
    any.then_some(request)
}

impl State {
    pub(in crate::service) fn push_intent(&mut self, connection: &Connection, frame: &Value, reply: Reply) {
        let client = connection.id();
        // This is not a general IPC token registration API. Only the in-process iOS build accepts it.
        if !cfg!(target_os = "ios")
            || self.removed_computer()
            || self.online.is_none()
            || !connection.client().is_some_and(|c| {
                c.toolkit == "ios" && c.app_id == "app.shenzhen.messenger" && c.capabilities.contains("push.wake.v1")
            })
        {
            return reply.error("not_allowed", None, json!({}));
        }
        if frame["type"] == "push_refresh" && uuid(&frame["event"]) {
            if self.wakes.refresh.is_some() {
                return reply.error("busy", None, json!({}));
            }
            self.wakes.refresh = Some((client, Instant::now(), self.wake_cursor(), reply));
            self.mailbox.prompt(0.0);
            self.reach_online();
            self.mailbox_step(None);
        } else if let Some(request) = registration(frame) {
            if self.wakes.registration.is_some() || self.mailbox.wake_pending {
                return reply.error("busy", None, json!({}));
            }
            self.wakes.registration = Some((client, Instant::now(), request, reply));
            self.wake_tick();
        } else {
            reply.error("invalid_field", None, json!({}))
        }
    }

    fn wake_cursor(&self) -> (i64, i64) {
        self.store
            .connection()
            .query_row(
                "SELECT coalesce((SELECT max(seq) FROM messages),0),coalesce((SELECT max(seq) FROM group_history),0)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_default()
    }

    pub(in crate::service) fn wake_tick(&mut self) {
        if let Some((client, start, cursor, reply)) = self.wakes.refresh.take() {
            let changed = self.wake_cursor() != cursor;
            if !self.clients.contains_key(&client) || self.removed_computer() {
                reply.error("not_allowed", None, json!({}));
            } else if changed || start.elapsed() >= Duration::from_secs(13) {
                reply.ok(json!({"changed":changed}));
            } else {
                self.wakes.refresh = Some((client, start, cursor, reply))
            }
        }
        if let Some((client, start, request, reply)) = self.wakes.registration.take() {
            if !self.clients.contains_key(&client)
                || self.removed_computer()
                || start.elapsed() > Duration::from_secs(7)
            {
                reply.error("unavailable", None, json!({}));
                return;
            }
            // Do not queue a registration behind a file transfer. Once sent,
            // hold its slot through the reply, even if the UI stops waiting.
            if self.mailbox.wake
                && !self.mailbox.wake_pending
                && self.mailbox.window.pending.is_empty()
                && !self.mobile_data_off()
                && self.mailbox.window.allowance() > 0
            {
                if let Some(generation) = self.mailbox.generation {
                    let mut mail = std::mem::take(&mut self.mailbox);
                    mail.wake_pending = true;
                    mail.since = unix_now();
                    mail.window.dispatch(self, generation, request.clone());
                    self.mailbox = mail;
                }
            }
            self.wakes.registration = Some((client, start, request, reply));
        }
    }

    // Called only for a locally initiated, direct, private call. Use a service
    // deadline, never an outbox entry that could ring after a disconnect.
    pub(in crate::service) fn wake_call(&mut self, root: Key, id: [u8; 16], waiting: &[Key]) -> bool {
        if !self.mailbox.wake || self.mobile_data_off() || waiting.is_empty() {
            return false;
        }
        let (Some(generation), Some(o)) = (self.mailbox.generation, self.online.as_ref()) else { return false };
        let devices: Vec<_> = waiting.iter().take(64).map(hex::encode).collect();
        let request = json!({"type":"mailbox_wake_call","call":hex::encode(id),"recipient":hex::encode(root),
            "devices":devices});
        let now = Instant::now();
        o.online.links(move |_, host| {
            if now.elapsed() < Duration::from_secs(2) {
                host.send_wake(generation, request);
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn register_only_expected_fields_and_complete_tokens() {
        let mut r = json!({"type":"push_register","target":"f5784432-c8f8-42ce-bfef-ed9b72e729e4",
            "environment":"development","wake_key":STANDARD.encode([19;32]),"id":"2","text":"excluded"});
        assert!(registration(&r).is_none());
        r["voip_token"] = "11".repeat(32).into();
        let valid = registration(&r).unwrap();
        assert!(valid.get("text").is_none() && valid.get("id").is_none());
        assert_eq!(valid["type"], "mailbox_wake_register");
        for k in ["target", "message_token", "environment", "wake_key", "voip_token"] {
            let mut broken = r.clone();
            broken[k] = "bad".into();
            assert!(registration(&broken).is_none(), "{k}");
        }
        r["type"] = "push_unregister".into();
        assert_eq!(registration(&r).unwrap().as_object().unwrap().len(), 2);
    }
}
