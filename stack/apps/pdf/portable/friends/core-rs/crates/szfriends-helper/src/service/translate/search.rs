//! What a search finds in translations: only those that are here already and that the chat shows.
use super::text::uncovers;
use super::{channel, chats, digest, is_group, own_words, quoted_again, stored, voice, Covered, Key, Source, State, CAPABILITY, SECOND};
use std::collections::HashMap;
use szfriends_core::presentation::search::{fold_item, search_terms};
use szfriends_core::store::quotes::words_with_file;
use szfriends_core::store::{captions, fold, HistoryScope, SaidAgain, Store};

/// What a message says now, in each form a chat may have it translated from.
struct Said {
    texts: Vec<String>,
    /// Written here. The chat translates such a message only when asked for that very one.
    own: bool,
}

/// Reads what messages say. A common word is in thousands of them, so each query is prepared once.
struct Reader<'s> {
    store: &'s Store,
    me: Option<[u8; 32]>,
    // `None`: this profile has no groups, or no linked app yet.
    group: Option<rusqlite::Statement<'s>>,
    linked: Option<rusqlite::Statement<'s>>,
    friend: Option<rusqlite::Statement<'s>>,
}

impl<'s> Reader<'s> {
    fn new(store: &'s Store) -> Self {
        let ready = |sql| store.connection().prepare(sql).ok();
        Self {
            store,
            me: store.group_self(),
            group: ready("SELECT body,sender=?3 FROM group_history WHERE gid=?1 AND seq=?2 AND body NOT IN('',char(0))"),
            linked: ready(
                "SELECT i.body,i.outgoing OR i.mine FROM friends f
                 JOIN messages m ON m.conversation_id=f.conversation_id AND m.item_id=?1
                 JOIN szp_items i ON i.seq=m.seq WHERE m.cancelled=0",
            ),
            friend: ready(
                "SELECT body,direction=1,kind FROM messages
                 WHERE conversation_id=?1 AND item_id=?2 AND cancelled=0 AND body!=''",
            ),
        }
    }

    fn read(&mut self, key: &Key, group: bool) -> Option<Said> {
        let (chat, item) = key;
        if channel(chat) {
            return Some(Said { texts: vec![stored(self.store, key, false)?], own: false });
        }
        if group {
            let seq = item.strip_prefix('h')?.parse::<i64>().ok()?;
            let read = |r: &rusqlite::Row| Ok((r.get::<_, String>(0)?, r.get(1)?));
            let (body, own) = self.group.as_mut()?.query_row(rusqlite::params![chat, seq, self.me?], read).ok()?;
            // A file's caption stands without what it answers.
            let words = own_words(&body).to_owned();
            return Some(Said { texts: vec![body, words], own });
        }
        if chats::is_linked(chat) {
            let (body, own) = self.linked.as_mut()?.query_row([item], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
            return Some(Said { texts: vec![body], own });
        }
        let read = |r: &rusqlite::Row| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, i64>(2)?));
        let (body, own, kind) = self.friend.as_mut()?.query_row([chat, item], read).ok()?;
        // The body of a file is its name: the chat shows the words sent with it, else what is said in it.
        let texts = match kind {
            0 => vec![body],
            _ => {
                let caption = captions::of(self.store.connection(), item).caption;
                let caption = caption.filter(|words| words_with_file(words).is_some());
                caption.or_else(|| voice::kept(self.store, chat, item)).into_iter().collect()
            }
        };
        Some(Said { texts, own })
    }
}

/// What the message says now, in each form a chat may have it translated from. Empty: it is gone.
pub(super) fn said(store: &Store, chat: &str, item: &str) -> Vec<String> {
    let key = (chat.to_owned(), item.to_owned());
    Reader::new(store).read(&key, is_group(store, chat)).map_or(vec![], |said| said.texts)
}

impl Said {
    /// The form `source` stands for. `None`: the translation is of what it said before somebody edited it.
    fn translated_as(&self, source: &Source) -> Option<&str> {
        // A mention is shown with a name that isn't in the body: there nothing can be told.
        self.texts.iter().find(|text| digest(text) == *source || text.contains("](")).map(String::as_str)
    }
}

impl State {
    /// The translations `client` shows that `holds` says yes to, without the words they answer. In one chat, or in all:
    /// with `apps` those of linked apps and the channels, else those with friends and the groups.
    pub(in crate::service) fn translations_with(
        &self,
        client: u64,
        chat: Option<&str>,
        apps: bool,
        holds: impl Fn(&str) -> bool,
    ) -> Vec<SaidAgain> {
        let audience = self.clients.get(&client).map(|c| &c.audience);
        let knows = |word: &str| audience.is_some_and(|a| a.has(word));
        let Some(settings) = self.translate.settings.as_ref().filter(|_| knows(CAPABILITY)) else { return vec![] };
        let second = knows(SECOND);
        let c = self.store.connection();
        let sql = "SELECT chat,item,text,source FROM translate_done WHERE target=?1 AND (?2 IS NULL OR chat=?2)
            AND substr(item,1,2)<>'q:'";
        let mut found: Vec<(String, String, String, Source)> = vec![];
        let read = c.prepare(sql).and_then(|mut q| {
            let mut rows = q.query(rusqlite::params![settings.to, chat])?;
            while let Some(row) = rows.next()? {
                let chat = row.get_ref(0)?.as_str().unwrap_or_default();
                if apps == (chats::is_linked(chat) || channel(chat)) && holds(row.get_ref(2)?.as_str().unwrap_or_default()) {
                    found.push((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?));
                }
            }
            Ok(())
        });
        let asked = c.prepare("SELECT 1 FROM translate_asked WHERE chat=?1 AND item=?2");
        let (Ok(()), Ok(mut asked)) = (read, asked) else { return vec![] };
        let mut reader = Reader::new(&self.store);
        let mut known: HashMap<String, (Covered, bool)> = HashMap::new();
        found.retain_mut(|(chat, item, text, source)| {
            let (covered, group) = known.entry(chat.clone()).or_insert_with(|| {
                let none = !second && channel(chat);
                (if none { Covered::None } else { settings.covers(&self.store, chat) }, is_group(&self.store, chat))
            });
            let shown = second && asked.exists([&*chat, &*item]).unwrap_or(false);
            if !shown && !covered.has(&self.store, chat, item) {
                return false;
            }
            // Gone or taken back: nothing of it is found.
            let key = (std::mem::take(chat), std::mem::take(item));
            let said = reader.read(&key, *group);
            (*chat, *item) = key;
            let Some(said) = said.filter(|said| shown || !said.own) else { return false };
            let Some(said) = said.translated_as(source) else { return false };
            if !shown && settings.leaves(said) {
                return false;
            }
            let again = quoted_again(said, std::mem::take(text));
            *text = own_words(&again).to_owned();
            // Kept from before such a translation counted as doubtful. The original is still found by its own words.
            if uncovers(own_words(said), text) {
                return false;
            }
            if *group {
                chat.insert_str(0, "group:");
            }
            holds(text)
        });
        let mut found: Vec<SaidAgain> = found.into_iter().map(|(chat, item, text, _)| SaidAgain { chat, item, text }).collect();
        if apps && second {
            for (chat, item) in chats::given_with(self, chat, &holds) {
                let there = found.iter().any(|one| one.item == item) || self.translate_kept(&chat, &item).is_some();
                if let Some(text) = self.translate_given_line(&chat, &item).filter(|text| !there && holds(text)) {
                    found.push(SaidAgain { chat, item, text });
                }
            }
        }
        found
    }

    /// The same for the chats with friends and the groups, folded as their search does it.
    pub(in crate::service) fn translated_history(&self, client: u64, query: &str, scope: &HistoryScope<'_>) -> Vec<SaidAgain> {
        let terms = search_terms(query);
        if terms.is_empty() {
            return vec![];
        }
        let holds = |text: &str| {
            let text = if text.is_ascii() { text.to_ascii_lowercase() } else { fold(text) };
            terms.iter().all(|term| text.contains(term.as_str()))
        };
        let mut found = self.translations_with(client, scope.group.or(scope.conversation), false, holds);
        // A mention's ID is nothing a reader sees.
        found.retain(|one| !one.text.contains("](") || holds(&fold_item(&one.text, true)));
        found
    }

    /// The same by item, for the chats of linked apps and the channels: `words` in small letters.
    pub(in crate::service) fn translated_items(&self, client: u64, chat: Option<&str>, words: &[&str]) -> HashMap<String, SaidAgain> {
        let holds = |text: &str| {
            let text = text.to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let found = self.translations_with(client, chat, true, holds);
        found.into_iter().map(|one| (one.item.clone(), one)).collect()
    }
}
