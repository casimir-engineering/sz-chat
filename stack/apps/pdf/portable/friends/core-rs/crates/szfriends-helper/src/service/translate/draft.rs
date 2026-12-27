//! What the person is writing, in the language of who reads it: on a tap, back into the field, and sent by nobody but them.
//! It goes to the engine they chose, once they agreed that their own words go there too, and nothing of it is kept.
use super::*;

/// The one such text that is being translated: a newer one ends it.
pub(super) struct Draft {
    id: u64,
    piece: Piece,
    /// Whether `||` hides words in this chat.
    hides: bool,
    /// With our server the answer to the app waits for it.
    reply: Option<Reply>,
    cancel: Option<Cancel>,
}

impl Draft {
    pub fn is_with_us(&self) -> bool {
        self.cancel.is_some()
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
    }
}

/// A connection to our server that is being opened, or is, for what the person writes. It says nothing about them.
pub(super) struct Near {
    http: mpsc::Receiver<Http>,
    cancel: Cancel,
    since: f64,
}

impl Near {
    /// The server closes one that nothing was asked over after a minute.
    pub fn is_fresh(&self) -> bool {
        (unix_now() - self.since).abs() < 45.0
    }

    /// What asks if it can't be had.
    pub fn client(&self, config: &relay::Config) -> (Http, Cancel) {
        (config.client_of(&self.cancel), self.cancel.clone())
    }

    /// Blocks while it is being opened.
    pub fn opened(self) -> Option<Http> {
        self.http.recv().ok()
    }
}

/// Why there is no work to do for such a text.
fn refused(code: &'static str) -> IntentError {
    IntentError::new(code)
}

impl State {
    /// The language to write in, in a chat that shows `rows`: the one chosen there, else the one most of what others wrote
    /// is in, unless the reader reads it, else Chinese where the chat is translated and nothing else tells.
    pub(super) fn translate_write(&self, settings: &Settings, chat: &str, rows: &[Value], on: bool) -> Option<&'static str> {
        let sql = "SELECT language FROM translate_write WHERE chat=?1";
        let chosen = self.store.connection().query_row(sql, [chat], |r| r.get::<_, String>(0)).optional().ok().flatten();
        if let Some(chosen) = chosen.as_deref().and_then(text::known) {
            return Some(chosen);
        }
        if settings.to.is_empty() {
            return None;
        }
        let mut found: HashMap<&'static str, usize> = HashMap::new();
        for (_, said) in rows.iter().rev().filter_map(|row| words(row, false)).take(GLANCE.0) {
            let start: String = own_words(said).chars().take(GLANCE.1).collect();
            if let Some(language) = text::language(&text::take_out(&start).0, &settings.to) {
                *found.entry(language).or_default() += 1;
            }
        }
        let most = found.into_iter().max_by_key(|(language, count)| (*count, *language)).map(|(language, _)| language);
        most.or(on.then_some("zh-Hans")).filter(|language| !text::same(language, &settings.to))
    }

    /// `translate_draft {conversation_id, text, to?, agreed?}`
    pub(super) fn translate_draft(&mut self, client: u64, req: &Value, device: bool, reply: Reply) -> Option<Reply> {
        let refuse = |reply: Reply, e: IntentError| {
            reply.error(e.code, None, Value::Object(e.details));
            None
        };
        let (engine, piece) = match self.translate_draft_piece(client, req, device) {
            Ok(work) => work,
            Err(e) => return refuse(reply, e),
        };
        self.translate_draft_ends("cancelled", |_| true);
        self.translate.serial += 1;
        let id = self.translate.serial;
        let hides = !self.translate_open(client, &piece.key.0).is_some_and(|(_, data)| typed(&piece.key.0, data));
        let job = match engine {
            Engine::Device => json!({"job":id,"engine":"device","from":piece.from,"to":piece.to,"text":piece.words}),
            Engine::OpenRouter => {
                let model = self.translate.settings.as_ref().map(|s| s.model.clone()).unwrap_or_default();
                json!({"job":id,"engine":"openrouter","body":ask::body(&model, std::slice::from_ref(&piece))})
            }
            Engine::Relay => {
                let sealed = self.translate.relay.as_ref().filter(|_| !self.mobile_data_off());
                let mut sealed = sealed.and_then(|config| relay::seal(config, std::slice::from_ref(&piece)));
                if let Some(sealed) = &mut sealed {
                    // Somebody is waiting to send it.
                    sealed.wait = Duration::from_secs(55);
                }
                let done = move |state: &mut State, answer| state.translate_draft_relayed(id, answer);
                let Some(cancel) = sealed.and_then(|sealed| self.translate_ask_us(sealed, true, done)) else {
                    return refuse(reply, refused("offline"));
                };
                self.translate.draft = Some(Draft { id, piece, hides, reply: Some(reply), cancel: Some(cancel) });
                return None;
            }
        };
        reply.ok(json!({"job":job,"to":piece.to}));
        self.translate.draft = Some(Draft { id, piece, hides, reply: None, cancel: None });
        None
    }

    /// The person writes in a chat where our server may translate their words: the connection is there when they ask for
    /// it, which saves a few seconds on a long way.
    pub(crate) fn translate_draft_near(&mut self, client: u64, chat: &str) {
        let ours = |s: &Settings| s.engine == Some(Engine::Relay) && s.drafts == Some(Engine::Relay);
        let kept = |(.., since): &(Http, Cancel, f64)| (unix_now() - since).abs() < QUIET - 15.0;
        if !self.translate.settings.as_ref().is_some_and(ours)
            || self.translate.draft.is_some()
            || self.translate.http.as_ref().is_some_and(kept)
            || self.translate.near.as_ref().is_some_and(Near::is_fresh)
            || self.mobile_data_off()
            || !self.translate_open(client, chat).is_some_and(|(_, data)| data["translate"]["write"].is_string())
        {
            return;
        }
        let Some((mut http, cancel)) = self.translate.relay.as_ref().map(relay::Config::client) else { return };
        let (send, opened) = mpsc::channel();
        let work = move || {
            // One that can't be opened now is tried again by the call itself.
            let _ = http.open();
            let _ = send.send(http);
        };
        if std::thread::Builder::new().name("szfriends-translate".into()).spawn(work).is_ok() {
            self.translate.near = Some(Near { http: opened, cancel, since: unix_now() });
        }
    }

    /// Who translates it, and what of it.
    fn translate_draft_piece(&mut self, client: u64, req: &Value, device: bool) -> Result<(Engine, Piece)> {
        let chat = req["conversation_id"].as_str().filter(|c| !c.is_empty() && c.len() <= 512);
        let chat = chat.ok_or_else(|| field("conversation_id"))?.to_owned();
        if closed(&self.store, &chat) {
            return Err(refused("not_allowed"));
        }
        let said = req["text"].as_str().ok_or_else(|| field("text"))?;
        let mut settings = self.translate.settings.clone().unwrap_or_default();
        let engine = settings.engine.filter(|engine| match engine {
            Engine::Device => device,
            Engine::OpenRouter => !settings.model.is_empty(),
            Engine::Relay => self.translate.relay.is_some(),
        });
        let engine = engine.ok_or_else(|| refused("no_engine"))?;
        let chosen = match req.get("to") {
            Some(to) => Some(to.as_str().and_then(text::known).ok_or_else(|| field("to"))?),
            None => None,
        };
        let shown = || self.translate_open(client, &chat)?.1["translate"]["write"].as_str().and_then(text::known);
        let to = chosen.or_else(shown).ok_or_else(|| refused("no_language"))?;
        if chosen.is_some() {
            let sql = "INSERT OR REPLACE INTO translate_write(chat,language) VALUES(?1,?2)";
            self.store.connection().execute(sql, [&*chat, to]).map_err(internal)?;
            self.changed();
        }
        let (words, parts) = text::take_out(said);
        // Marks stand for what no engine may touch, and have no letters.
        if !words.chars().any(char::is_alphabetic) {
            return Err(refused("nothing"));
        }
        if said.chars().count() > LONGEST || engine == Engine::Relay && relay::cost(&words) > relay::LONGEST {
            return Err(refused("long"));
        }
        let from = match text::language(&words, to) {
            Some(from) if text::same(from, to) => return Err(refused("same")),
            Some(from) => from,
            // A few letters say little: it is what the person speaks.
            None => text::known(&settings.to).filter(|own| !text::same(own, to)).unwrap_or("en"),
        };
        // The last question, so that nobody is asked for nothing.
        if engine != Engine::Device && settings.drafts != Some(engine) {
            if req["agreed"] != true {
                return Err(refused("not_allowed"));
            }
            settings.drafts = Some(engine);
            settings.save(&self.store)?;
            self.translate.settings = Some(settings);
        }
        let (from, to, key) = (from.to_owned(), to.to_owned(), (chat, String::new()));
        // Asked for: at our server it goes before what arrives.
        let piece = Piece {
            key, source: digest(said), stored: String::new(), group: false, from, to, words, parts, asked: true, arrived: false,
        };
        Ok((engine, piece))
    }

    fn translate_draft_relayed(&mut self, id: u64, answer: std::result::Result<Vec<String>, relay::Refusal>) {
        let Some(mut draft) = self.translate.draft.take_if(|draft| draft.id == id) else { return };
        // It is over: its connection is kept.
        draft.cancel = None;
        let Some(reply) = draft.reply.take() else { return };
        match answer.map_err(|(reason, _)| refused(reason)).and_then(|texts| put_back(&draft, texts.first())) {
            Ok(done) => reply.ok(done),
            Err(e) => reply.error(e.code, None, json!({})),
        }
    }

    /// The answer to `translate_result` for such a text. `None`: that work is a message's.
    pub(super) fn translate_draft_result(&mut self, id: u64, req: &Value) -> Option<Answer> {
        let draft = self.translate.draft.take_if(|draft| draft.id == id && draft.reply.is_none())?;
        if let Some(reason) = req["error"].as_str() {
            let known = ["language", "same", "key", "credit", "busy", "offline"].into_iter().find(|known| *known == reason);
            return Some(Err(refused(known.unwrap_or("failed"))));
        }
        let texts = req["content"].as_str().and_then(ask::texts);
        let text = req["text"].as_str().map(str::to_owned).or_else(|| texts.filter(|texts| texts.len() == 1)?.pop());
        Some(put_back(&draft, text.as_ref()))
    }

    /// Lets go of the text being translated if `which` says so, and tells its app why.
    pub(super) fn translate_draft_ends(&mut self, why: &'static str, which: impl Fn(&Draft) -> bool) {
        if let Some(reply) = self.translate.draft.take_if(|draft| which(draft)).and_then(|mut draft| draft.reply.take()) {
            reply.error(why, None, json!({}));
        }
    }
}

/// What the app puts in the field.
fn put_back(draft: &Draft, translated: Option<&String>) -> Answer {
    let piece = &draft.piece;
    // What the person hid must not go out readable: then their own words stay.
    if draft.hides && translated.is_some_and(|text| text::uncovers(&piece.words, text)) {
        return Err(refused("hidden"));
    }
    let done = translated.and_then(|text| text::put_back(&piece.words, &piece.parts, text));
    let (text, doubtful) = done.ok_or_else(|| refused("failed"))?;
    let mut answer = json!({"text":text,"to":piece.to});
    if doubtful {
        answer["uncertain"] = json!(true);
    }
    Ok(answer)
}
