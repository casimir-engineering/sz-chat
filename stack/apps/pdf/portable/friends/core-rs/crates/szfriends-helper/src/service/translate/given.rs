//! What a linked app itself says a message means in another language. In the reader's own it is shown like a translation
//! of ours, and nobody is asked for one: it costs nothing and goes to nobody.
use szfriends_core::store::often::Often;
use super::*;

/// The app may say it a moment after the message: that long nobody else is asked, in chats where it does.
const WAIT: Duration = Duration::from_secs(2);
/// What is shown of a message that another one quotes.
const QUOTED: usize = 240;

/// The app's own translation of one message.
pub(super) struct Given {
    text: String,
    from: &'static str,
    /// A number, a link or a sign around hidden words is missing in it.
    doubtful: bool,
}

/// Whether the person turned `chat` off, with any engine.
fn turned_off(store: &Store, chat: &str) -> bool {
    let sql = "SELECT 1 FROM translate_chats WHERE chat=?1 AND mode=0";
    store.connection().often(sql, [chat], |_| Ok(())).optional().ok().flatten().is_some()
}

impl State {
    /// The app's own translation of `item`, where the reader sees it: in their language, unless they turned the chat or
    /// translation as a whole off, or read the original. `asked`: they tapped this very message.
    pub(super) fn translate_given(&self, covered: &Covered, chat: &str, item: &str, asked: bool) -> Option<Given> {
        let settings = self.translate.settings.as_ref().filter(|s| !s.to.is_empty() && chats::is_linked(chat))?;
        let (said, _, given) = chats::given(self, item).filter(|(_, language, _)| text::reads(language, &settings.to))?;
        let wanted = match covered {
            _ if asked => true,
            // Where nobody was ever asked it costs nobody anything.
            Covered::None => {
                // Where nothing else can be had, it is there until they turn it off.
                (settings.first || closed(&self.store, chat))
                    && (settings.on || settings.engine.is_none())
                    && !turned_off(&self.store, chat)
            }
            covered => covered.has(&self.store, chat, item),
        };
        let (words, parts) = text::take_out(&said);
        let from = text::language(&words, &settings.to).filter(|from| wanted && !text::same(from, &settings.to))?;
        if !asked && (settings.never.iter().any(|l| text::same(l, from)) || settings.leaves(&said)) {
            return None;
        }
        let (text, doubtful) = text::put_back(&words, &parts, &text::marked(&given, &parts))?;
        Some(Given { text, from, doubtful })
    }

    /// The same as the view of the message `row` has it, with what it quotes.
    pub(super) fn translate_given_shown(&self, covered: &Covered, chat: &str, row: &Value, asked: bool) -> Option<Value> {
        let given = self.translate_given(covered, chat, row["item_id"].as_str()?, asked)?;
        let quoted = quote(row).map(|(quoted, _)| self.translate_given_quote(covered, chat, row).unwrap_or(quoted));
        let text = quoted.map_or(given.text.clone(), |quoted| {
            let lines: Vec<String> = quoted.lines().map(|line| format!("> {line}")).collect();
            format!("{}\n\n{}", lines.join("\n"), given.text)
        });
        let to = self.translate.settings.as_ref().map(|s| s.to.as_str());
        let mut shown = json!({"state":"ready","text":text,"from":given.from,"to":to});
        if given.doubtful {
            shown["uncertain"] = json!(true);
        }
        Some(shown)
    }

    /// What `row` quotes, as the app translated the message it is from.
    pub(super) fn translate_given_quote(&self, covered: &Covered, chat: &str, row: &Value) -> Option<String> {
        let from = row["quote"]["item_id"].as_str()?;
        let text = self.translate_given(covered, chat, from, false).filter(|given| !given.doubtful)?.text;
        let short: String = text.chars().take(QUOTED).collect();
        Some(if short.len() < text.len() { format!("{}…", short.trim_end()) } else { text })
    }

    /// The same for a line that has room for one text.
    pub(super) fn translate_given_line(&self, chat: &str, item: &str) -> Option<String> {
        let covered = self.translate.settings.as_ref().map(|s| s.covers(&self.store, chat))?;
        let sql = "SELECT 1 FROM translate_asked WHERE chat=?1 AND item=?2";
        let asked = self.store.connection().often(sql, [chat, item], |_| Ok(())).optional().ok().flatten().is_some();
        self.translate_given(&covered, chat, item, asked).filter(|given| !given.doubtful).map(|given| given.text)
    }

    /// Of messages that have just come, those that are to be translated now. For the others the app may still say it.
    pub(super) fn translate_waits_for_app(&mut self, settings: &Settings, new: Vec<Key>) -> Vec<Key> {
        self.translate.arrivals.later.retain(|(_, key)| !new.contains(key));
        let (later, now): (Vec<Key>, Vec<Key>) = new.into_iter().partition(|(chat, item)| {
            // Only what would be translated at all: the reader's own languages are there at once.
            let foreign = |said: String| {
                if settings.leaves(&said) {
                    return false;
                }
                let from = text::language(&text::take_out(&said).0, &settings.to);
                from.is_some_and(|from| !text::same(from, &settings.to) && !settings.never.iter().any(|l| text::same(l, from)))
            };
            chats::is_linked(chat)
                && settings.covers(&self.store, chat).is_on()
                && chats::gives(self, chat, |language| text::reads(language, &settings.to))
                && chats::given(self, item).is_none_or(|(_, language, _)| !text::reads(&language, &settings.to))
                && chats::said(self, item).is_some_and(foreign)
        });
        if !later.is_empty() {
            self.changed();
        }
        for key in later {
            self.translate.arrivals.holds(&key);
            self.translate.arrivals.later.push((Instant::now() + WAIT, key));
        }
        now
    }

    /// Those the app has said nothing about by now.
    pub(super) fn translate_waited(&mut self) -> Vec<Key> {
        let now = Instant::now();
        let later = std::mem::take(&mut self.translate.arrivals.later);
        let (due, later): (Vec<_>, Vec<_>) = later.into_iter().partition(|(at, _)| *at <= now);
        self.translate.arrivals.later = later;
        due.into_iter().map(|(_, key)| key).collect()
    }
}
