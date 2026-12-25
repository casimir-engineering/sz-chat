//! Who writes here, as the app last knew it. The helper writes it (`push_reader`), the extension reads it.
use crate::Key;
use serde::{Deserialize, Serialize};

mod key {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(key: &super::Key, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(key))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<super::Key, D::Error> {
        let text = String::deserialize(d)?;
        hex::decode(text).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| serde::de::Error::custom("no key"))
    }
}

mod keys {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(keys: &[super::Key], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(keys.iter().map(hex::encode))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<super::Key>, D::Error> {
        let key = |text: String| hex::decode(text).ok().and_then(|b| b.try_into().ok());
        let all: Option<_> = Vec::<String>::deserialize(d)?.into_iter().map(key).collect();
        all.ok_or_else(|| serde::de::Error::custom("no key"))
    }
}

mod maybe {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(key: &Option<super::Key>, s: S) -> Result<S::Ok, S::Error> {
        match key {
            Some(key) => s.serialize_str(&hex::encode(key)),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<super::Key>, D::Error> {
        let Some(text) = Option::<String>::deserialize(d)? else { return Ok(None) };
        let key = hex::decode(text).ok().and_then(|b| b.try_into().ok());
        key.map(Some).ok_or_else(|| serde::de::Error::custom("no key"))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    /// Off: notifications say who wrote, not what.
    pub preview: bool,
    /// The person's own devices, removed ones too. What they wrote is no news.
    #[serde(with = "keys")]
    pub own: Vec<Key>,
    pub people: Vec<Person>,
    pub groups: Vec<Group>,
    pub apps: Vec<LinkedApp>,
    pub linked: Vec<LinkedChat>,
}

/// A friend.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Person {
    #[serde(with = "key")]
    pub root: Key,
    /// Their conversation.
    pub chat: String,
    pub name: String,
    /// Their files arrive without asking.
    pub auto_accept: bool,
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    #[serde(with = "key")]
    pub device: Key,
    /// The connection key the person knows it by.
    #[serde(with = "maybe", default)]
    pub key: Option<Key>,
    /// It signs what it sends with that key. An item without it is not from there, or not to be shown.
    pub signs: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub title: String,
    /// Conversations of the friends whose items may bring its messages: everybody in it, or its owner alone.
    pub from: Vec<String>,
    /// Its owner passes everything on.
    pub owned: bool,
    /// The person owns it: a member's item brings that member's own messages and nobody else's.
    pub mine: bool,
}

/// An app linked behind the friend `peer`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkedApp {
    pub id: String,
    pub name: String,
    pub peer: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkedChat {
    pub chat: String,
    pub title: String,
    /// One can answer in it.
    pub reply: bool,
}

impl Book {
    /// The friend with the first device `root`, when `device` is one of theirs.
    pub fn person(&self, root: &Key, device: &Key) -> Option<&Person> {
        self.people.iter().find(|p| p.root == *root && p.devices.iter().any(|d| d.device == *device))
    }

    /// What comes from this friend may have been written by others: in a group they own, or in an app linked there.
    pub(crate) fn passes_on(&self, person: &Person) -> bool {
        self.groups.iter().any(|g| g.owned && !g.mine && g.from.contains(&person.chat)) || self.apps.iter().any(|a| a.peer == person.chat)
    }
}
