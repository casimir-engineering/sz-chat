//! What a notification says about one sealed mailbox item. An iPhone whose app was closed runs only a small extension
//! for a push, beside an app that may start at any moment. So this opens neither the profile's database nor its
//! identity: it has the key that reads this device's mailbox items ([`szfriends_mailbox_crypto::reading_key`]) and the
//! [`Book`], what the app last wrote down about who writes here. It cannot sign, send or acknowledge anything.
//!
//! It is as strict as the app about who wrote an item. Whatever it is not sure of has no words here, and the
//! notification stays the host's "New message".

mod book;
mod letter;
mod words;

pub use book::{Book, Device, Group, LinkedApp, LinkedChat, Person};
pub use letter::{signer, Letter};
pub use words::{Said, Words};

pub type Key = [u8; 32];

/// What the push says about the item (HOST-PROTOCOL-MAILBOX.md, "Names and words in a visible push").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    /// Lets this device read the item's start at the host.
    pub token: Key,
    pub sender: Key,
    pub device: Key,
    pub id: Key,
    pub size: u64,
}

impl Note {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let part = |n: usize| bytes[n * 32..][..32].try_into().ok();
        if bytes.len() != 136 {
            return None;
        }
        Some(Self {
            token: part(0)?,
            sender: part(1)?,
            device: part(2)?,
            id: part(3)?,
            size: u64::from_be_bytes(bytes[128..].try_into().ok()?),
        })
    }
}

/// The key that reads this device's items, and whose they are.
#[derive(Clone)]
pub struct Reader {
    pub key: Key,
    /// This device.
    pub device: Key,
    /// The person's first device, which their items are for.
    pub root: Key,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reader")
    }
}

/// What the notification says. `item` is the start of the sealed item, or none when it could not be fetched: then it
/// says who wrote. None when nobody in the book sent it, or when it may be somebody else's words.
pub fn say(reader: &Reader, book: &Book, note: &Note, item: Option<&[u8]>) -> Option<Words> {
    let person = book.person(&note.sender, &note.device)?;
    let Some(item) = item else { return (!book.passes_on(person)).then(|| words::only_who(person)) };
    let letter = Letter::open(reader, note, item)?;
    letter.is_from(person, &note.device).then(|| words::of(book, &reader.root, person, &letter))?
}
