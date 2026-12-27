//! Words sent with a file, and albums, in a chat with a friend (`store/captions.rs`). An OFFER carries them only when
//! every device of both sides shows them; otherwise the words are a message of their own, as before.

use szfriends_core::presentation::kind_of_file;
use szfriends_core::store::captions::{self, File, Place, ALBUM_MAX, CAPTION_MAX};
use szfriends_core::store::{quotes, Store, TransferRecord};
use szfriends_core::wire::{tag, Frame};

use super::intents::Answer;
use super::{unhex, State};
use crate::log;

/// What an app names when it draws `caption` and `album`.
pub(super) const CAPABILITY: &str = "chats.captions";

/// When the friend sent the file, where the offer says it.
pub(super) fn offered_at(frame: &Frame) -> Option<f64> {
    frame.integer(tag::SENT_AT).map(|ms| ms as f64 / 1000.0)
}

/// What came with a friend's file, once its offer is recorded. False: the store could not write it, so the offer is not
/// confirmed and comes again with its words.
pub(super) fn keep(store: &mut Store, conversation: &str, wire: &str, frame: &Frame) -> bool {
    let album = frame.get(tag::ALBUM).zip(frame.integer(tag::SENT_AT)).and_then(|(f, at)| Place::read(f, at));
    let file = File { caption: frame.text(tag::TEXT).map(str::to_owned), album };
    if file == File::default() {
        return true;
    }
    let quoted = frame.get(tag::QUOTE).map(hex::encode);
    if let Err(error) = store.set_file(conversation, wire, &file, None, quoted.as_deref()) {
        log!("what came with a file was not kept: {error}");
        return !error.not_written();
    }
    true
}

impl State {
    /// This device's app draws them.
    pub(super) fn shows_captions(&self) -> bool {
        self.clients.values().any(|c| c.audience.has(CAPABILITY))
    }

    /// Whether words may go with a file to this friend: every device of theirs and of the person shows them.
    pub(super) fn captions_go(&self, conversation: &str) -> bool {
        let conn = self.store.connection();
        let person = self.store.person_with_conversation(conversation).ok().flatten();
        let Some(root) = person.and_then(|p| p.identity_key) else { return false };
        let me = self.identity.public_key();
        captions::shown_by(conn, &root, None) && self.own_root().is_none_or(|own| captions::shown_by(conn, &own, Some(&me)))
    }

    /// Files of one call just staged, in the order shown: their time, their albums, and the words on the first.
    pub(super) fn together(&mut self, conversation: &str, transfers: &[String], base: f64, words: Option<(&str, Option<String>)>) {
        let base = (base * 1000.0).max(0.0) as u64;
        let is_picture = |id: &String| {
            let record = self.store.transfer(id).ok().flatten();
            record.is_some_and(|r| matches!(kind_of_file(&r.file_name), "photo" | "video"))
        };
        let pictures: Vec<usize> = (0..transfers.len()).filter(|i| is_picture(&transfers[*i])).collect();
        let mut files = vec![File::default(); transfers.len()];
        let albums: Vec<&[usize]> = pictures.chunks(ALBUM_MAX.into()).filter(|a| a.len() > 1).collect();
        // Each file is a millisecond after the one before it, and an album stands where its first photo does.
        let place = |file: &usize| (albums.iter().find(|a| a.contains(file)).map_or(*file, |a| a[0]), *file);
        let mut order: Vec<usize> = (0..transfers.len()).collect();
        order.sort_by_key(place);
        let mut at = vec![base; transfers.len()];
        for (i, &file) in order.iter().enumerate() {
            at[file] = base + i as u64;
        }
        for album in albums {
            let Some(id) = unhex(&szfriends_core::store::new_identifier()).and_then(|id| <[u8; 16]>::try_from(id).ok())
            else {
                continue;
            };
            for (place, &index) in album.iter().enumerate() {
                files[index].album = Some(Place::new(&id, place as u8, at[index]));
            }
        }
        let mut quoted = None;
        if let Some((words, answers)) = words {
            files[0].caption = Some(words.to_owned());
            quoted = answers;
        }
        for ((transfer, file), at) in transfers.iter().zip(&files).zip(at) {
            let quoted = quoted.take();
            let _ = self.store.set_file(conversation, transfer, file, Some(at as f64 / 1000.0), quoted.as_deref());
        }
    }

    /// `text` as the words of a file, if it may be: without the quote it answers, which is named by its ID.
    pub(super) fn as_caption<'t>(&self, conversation: &str, text: &'t str) -> Option<&'t str> {
        let words = if self.connects.quoting.is_some() { quotes::own_words(text) } else { text };
        let fits = !words.trim().is_empty() && words.len() <= CAPTION_MAX && !words.contains("\nSZP2 {");
        (fits && self.shows_captions() && self.captions_go(conversation)).then_some(words)
    }

    /// The offer of `record` with what goes with it. A device that came in the meantime may not show the words: then
    /// they go by themselves.
    pub(super) fn offer_with_words(&mut self, record: &TransferRecord, mut frame: Frame) -> Frame {
        let file = captions::of(self.store.connection(), &record.transfer_id);
        let conversation = &record.conversation_id;
        if !self.captions_go(conversation) {
            if file.caption.is_some() {
                self.words_apart(record);
            }
            return frame;
        }
        let Some(row) = super::facts::item_row(&self.store, conversation, &record.transfer_id) else { return frame };
        let sent = (row.sent_at * 1000.0).round().max(0.0) as u64;
        frame = frame.with(tag::SENT_AT, sent.to_be_bytes());
        if let Some(words) = file.caption {
            frame = frame.with(tag::TEXT, words.into_bytes());
        }
        let quoted = quotes::of(self.store.connection(), &record.transfer_id).and_then(|q| unhex(&q));
        if let Some(quoted) = quoted {
            frame = frame.with(tag::QUOTE, quoted);
        }
        if let Some(place) = file.album {
            let count = captions::count(self.store.connection(), conversation, true, &place.album);
            if let Some(field) = place.field(count.clamp(0, 255) as u8).filter(|_| count > 1) {
                frame = frame.with(tag::ALBUM, field);
            }
        }
        frame
    }

    fn words_apart(&mut self, record: &TransferRecord) {
        let quoted = quotes::of(self.store.connection(), &record.transfer_id);
        let Ok(Some(words)) = self.store.take_caption(&record.transfer_id) else { return };
        self.connects.quoting = quoted;
        let sent: Answer = self.queue_text(&record.conversation_id, words, szfriends_core::store::new_identifier());
        self.connects.quoting = None;
        if sent.is_err() {
            log!("the words of a file could not go by themselves");
        }
        self.schedule_reconsider();
        self.changed();
    }
}
