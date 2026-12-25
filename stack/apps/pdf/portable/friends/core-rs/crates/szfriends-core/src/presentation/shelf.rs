//! What a file or a message is on the page that lists a chat's photos, files, links and voice messages.

use super::previews::kind_of_file;
use super::segments::next_link;
use super::{LinkedChat, PersonFacts, SnapshotBuilder};
use serde_json::{json, Value};

impl SnapshotBuilder {
    /// By a file's name: a voice message (`Some(true)`), a photo or video (`Some(false)`), or any other file.
    pub fn kind_of_file(&self, name: &str) -> Option<bool> {
        match kind_of_file(name) {
            "voice" => Some(true),
            "photo" | "video" => Some(false),
            _ => None,
        }
    }

    /// Whether the views show an address of the web as a link in `text`; one of an e-mail is none.
    pub fn has_web_link(&self, text: &str) -> bool {
        let mut from = 0;
        while let Some((_, end, url)) = next_link(text, from) {
            if url.starts_with("http") {
                return true;
            }
            from = end;
        }
        false
    }
}

impl SnapshotBuilder {
    /// A chat's name and picture on the page that says what takes how much space.
    pub fn storage_person(&self, person: &PersonFacts) -> Value {
        json!({"conversation_id": person.conversation_id, "title": self.title_for_person(person),
            "avatar": self.avatar_for_person(person)})
    }
    pub fn storage_linked(&self, chat: &LinkedChat) -> Value {
        json!({"conversation_id": chat.id, "title": chat.title,
            "avatar": self.linked_avatar(&chat.picture, &chat.id, &chat.title)})
    }
}
