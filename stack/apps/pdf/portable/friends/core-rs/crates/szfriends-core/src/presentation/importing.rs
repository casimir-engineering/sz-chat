//! What a notification says about older messages that a linked app takes from the person's phone.
use super::{NotificationWords, SnapshotBuilder};

/// Where that stands now, as far as somebody has to know it.
#[derive(Clone, Debug, Default)]
pub struct ImportNews {
    pub app: String,
    /// `ended`, `interrupted`, `expired`, `done`, or `room` and the GB that are left.
    pub what: String,
    pub reason: String,
    pub hotspot: bool,
    pub other_phone: bool,
    /// The other app runs on a server, not on a computer beside the person.
    pub server: bool,
    /// It was started on this device.
    pub here: bool,
    pub first: bool,
    /// How many chats got older messages.
    pub chats: Option<i64>,
    /// The one chat that it was started for.
    pub chat: Option<String>,
    pub key: String,
}

impl SnapshotBuilder {
    pub fn notify_import(&self, news: &ImportNews) -> NotificationWords {
        let s = &self.strings;
        let place = s.text(if news.server { "linked.import.server" } else { "linked.import.computer" });
        let phone = s.text(match (news.other_phone, news.here) {
            (true, _) => "linked.import.phone.other",
            (_, true) => "linked.import.phone.this",
            _ => "linked.import.phone.your",
        });
        let text = |key: &str, more: &[(&str, &str)]| {
            let mut all = vec![("app", news.app.as_str()), ("Place", &place), ("Phone", &phone)];
            all.extend_from_slice(more);
            s.text_with(&format!("linked.import.{key}"), &all)
        };
        let words = |title: String, body: String| NotificationWords { title, body };
        if let Some(left) = news.what.strip_prefix("room") {
            return words(text("room.title", &[]), text("room", &[("n", left)]));
        }
        match (news.what.as_str(), news.chats) {
            ("ended", _) => words(text("ended.title", &[]), text("ended", &[])),
            ("expired", _) => words(text("expired.title", &[]), text("expired", &[])),
            ("done", Some(0)) => words(text("nothing.title", &[]), text("nothing", &[])),
            ("done", _) if news.chat.is_some() => {
                words(text("done.title", &[]), text("done.chat", &[("chat", news.chat.as_deref().unwrap_or(""))]))
            }
            ("done", _) if news.first => words(text("first.title", &[]), text("first", &[])),
            ("done", Some(1)) => words(text("done.title", &[]), text("done.one", &[])),
            ("done", Some(n)) => words(text("done.title", &[]), text("done.many", &[("n", &n.to_string())])),
            ("done", None) => words(text("done.title", &[]), text("done", &[])),
            _ => {
                let why = match news.reason.as_str() {
                    "full" => return words(text("full.title", &[]), text("full", &[])),
                    "phone_network" if news.hotspot => "hotspot",
                    why @ ("phone_network" | "computer_network" | "computer_slept" | "computer_vpn") => why,
                    _ => "unknown",
                };
                words(text("stopped.title", &[]), text(&format!("stopped.{why}"), &[]))
            }
        }
    }
}
