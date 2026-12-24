//! Writing to the channel. An item is sealed as the person taps Send and only its sealed bytes wait on disk; the same
//! bytes go out until the relay has them.
use super::*;
use std::io::Write;
use szfriends_online::host::https::{Answer as Http11, Call};

pub(super) const WAITING_MAX: usize = 50;
const TEXT_MAX: usize = 8000;

#[derive(Default)]
pub(super) struct Queue {
    pub waiting: usize,
    /// Being sealed: they count, but are not on disk yet.
    sealing: usize,
    pub run: Option<Running>,
    fails: u32,
    at: Option<Instant>,
    /// The relay answered, so `at` stands: a new network does not change that.
    held: bool,
}

impl Queue {
    pub fn load(store: &Store) -> Option<Self> {
        let rows = store.connection().prepare("SELECT id FROM feedback_out").ok()?;
        let mut rows = rows;
        let mut ids: HashSet<String> = rows.query_map([], |r| r.get(0)).ok()?.collect::<rusqlite::Result<_>>().ok()?;
        // Left by a stop between the file and its row.
        for entry in std::fs::read_dir(folder(store).join("out")).ok()?.flatten() {
            if !entry.file_name().to_str().is_some_and(|name| ids.contains(name)) {
                remove(&entry.path());
            }
        }
        ids.retain(|id| {
            let there = path(store, id).is_file();
            if !there {
                let _ = store.connection().execute("DELETE FROM feedback_out WHERE id=?1", [id]);
            }
            there
        });
        Some(Self { waiting: ids.len(), ..Self::default() })
    }
    pub fn woke(&mut self) {
        if !self.held {
            (self.fails, self.at) = (0, None);
        }
    }
}

fn path(store: &Store, id: &str) -> PathBuf {
    folder(store).join("out").join(id)
}

fn platform() -> &'static str {
    std::env::consts::OS
}

/// The picture a call names and whether it is covered; hidden only when the app says so.
pub(super) fn picture_named(req: &Value) -> Result<Option<(PathBuf, bool)>> {
    match &req["image_path"] {
        Value::Null => Ok(None),
        Value::String(path) if Path::new(path).is_absolute() => {
            Ok(Some((PathBuf::from(path), req["hidden"].as_bool().unwrap_or(false))))
        }
        _ => Err(field("image_path")),
    }
}

/// What every item says: the text, when, and the app.
pub(super) fn content(req: &Value, version: &str) -> Result<Value> {
    let text = req["text"].as_str().ok_or_else(|| field("text"))?.trim();
    if text.chars().count() > TEXT_MAX || (text.is_empty() && req["image_path"].is_null()) {
        return Err(field("text"));
    }
    Ok(stamped(text, version, &req["build"]))
}

pub(super) fn stamped(text: &str, version: &str, build: &Value) -> Value {
    let mut id = [0u8; 16];
    szfriends_crypto::random_bytes(&mut id);
    json!({"v":1,"id":hex(&id),"sent_at_ms":now_ms(),"text":clean(text, true),
        "app":{"platform":platform(),"version":short(&json!(version)),"build":short(build)},
        "system":"","device":"","screen":"","language":""})
}

/// Seals JSON and picture bytes; `None` when they are too large.
type Seal<'a> = &'a dyn Fn(&[u8], &[u8]) -> Option<Vec<u8>>;

/// The item's id and its sealed bytes, written to a file of that name in `out` and flushed.
pub(super) fn seal(mut content: Value, picture: Option<(PathBuf, bool)>, by: Seal, out: &Path) -> Result<(String, Vec<u8>)> {
    let mut bytes = Vec::new();
    if let Some((path, hidden)) = &picture {
        let about = std::fs::symlink_metadata(path).map_err(|_| field("image_path"))?;
        if !about.is_file() {
            return Err(field("image_path"));
        }
        if about.len() > seal::PLAIN_MAX as u64 {
            return Err(error("too_large"));
        }
        bytes = std::fs::read(path).map_err(|_| field("image_path"))?;
        let read = picture::read(&bytes).ok_or_else(|| field("image_path"))?;
        content["image"] = json!({"type":read.mime,"width":read.width,"height":read.height,"hidden":hidden});
    }
    let json = serde_json::to_vec(&content).map_err(internal)?;
    let item = by(&json, &bytes).ok_or_else(|| error("too_large"))?;
    let id = seal::item_id(&item);
    let written = std::fs::File::create(out.join(&id)).and_then(|mut file| {
        file.write_all(&item)?;
        file.sync_all()
    });
    if written.is_err() {
        remove(&out.join(&id));
        return Err(error("internal"));
    }
    Ok((id, item))
}

impl State {
    fn feedback_content(&self, req: &Value, version: &str) -> Result<Value> {
        let mut content = content(req, version)?;
        for name in ["system", "device", "screen", "language"] {
            content[name] = json!(short(&req[name]));
        }
        if req["contact"].as_bool().unwrap_or(false) {
            // The person chose to be answered: the one case where anything says who they are.
            let (name, friends_id): (Option<String>, Option<String>) = self
                .store
                .connection()
                .query_row("SELECT name,friends_id FROM profile WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(internal)?;
            let friends_id = friends_id.ok_or_else(|| error("unavailable"))?;
            content["reply_to"] = json!({"friends_id":friends_id,"name":short(&json!(name))});
        }
        Ok(content)
    }

    pub(super) fn feedback_send(&mut self, req: &Value, version: &str, reply: Reply) {
        let refuse = |reply: Reply, e: IntentError| reply.error(e.code, None, Value::Object(e.details));
        let read = picture_named(req).and_then(|picture| Ok((picture, self.feedback_content(req, version)?)));
        let (picture, content) = match read {
            Ok(read) => read,
            Err(e) => return refuse(reply, e),
        };
        let queue = &mut self.feedback.queue;
        if queue.waiting + queue.sealing >= WAITING_MAX {
            return refuse(reply, error("busy"));
        }
        let Some(key) = self.feedback.config.as_ref().map(|c| c.key) else { return };
        self.feedback.queue.sealing += 1;
        let (input, out) = (self.input.clone(), folder(&self.store).join("out"));
        let work = move || {
            let taken = picture.as_ref().map(|(path, _)| path.clone());
            let by = |json: &[u8], picture: &[u8]| seal::seal_item(&key, json, picture);
            let sealed = seal(content, picture, &by, &out).map(|(id, _)| id);
            let _ = input.send(Input::Deferred(Box::new(move |state| state.feedback_sealed(sealed, taken, reply))));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    fn feedback_sealed(&mut self, sealed: Result<String>, picture: Option<PathBuf>, reply: Reply) {
        self.feedback.queue.sealing -= 1;
        let queued = sealed.and_then(|id| {
            let added = self.store.connection().execute("INSERT INTO feedback_out(id) VALUES(?1)", [&id]);
            added.map(|_| id.clone()).map_err(|_| {
                remove(&path(&self.store, &id));
                error("internal")
            })
        });
        match queued {
            Ok(id) => {
                if let Some(picture) = picture {
                    remove(&picture);
                }
                // In the channel itself, if the person reads it, this one is their own.
                if szfriends_core::store::linked::note_own_feedback(self.store.connection(), &id).unwrap_or(false) {
                    self.schedule_sync_capture();
                }
                self.feedback.queue.waiting += 1;
                self.feedback_changed();
                reply.ok(json!({"waiting":self.feedback.queue.waiting}));
                self.feedback_pump();
            }
            Err(e) => reply.error(e.code, None, Value::Object(e.details)),
        }
    }

    pub(super) fn feedback_pump(&mut self) {
        let queue = &self.feedback.queue;
        if queue.waiting == 0
            || queue.run.is_some()
            || queue.at.is_some_and(|at| at > Instant::now())
            || self.mobile_data_off()
        {
            return;
        }
        let next = self.store.connection().query_row("SELECT id FROM feedback_out ORDER BY seq LIMIT 1", [], |r| {
            r.get::<_, String>(0)
        });
        let Some((mut http, cancel)) = self.feedback.config.as_ref().and_then(|c| client(&c.host)) else { return };
        let Ok(id) = next else {
            self.feedback.queue.waiting = 0;
            return;
        };
        let serial = self.feedback.next_serial();
        self.feedback.queue.run = Some(Running::new(serial, cancel, 300));
        let (input, file) = (self.input.clone(), path(&self.store, &id));
        let work = move || {
            let answer = std::fs::read(file).and_then(|item| {
                http.call(&Call {
                    method: "POST",
                    path: "/v1/feedback",
                    authorization: None,
                    body: Some(&item),
                    wait: Duration::from_secs(30),
                    max: 4096,
                })
            });
            let _ = input.send(Input::Deferred(Box::new(move |state| state.feedback_posted(&id, answer))));
        };
        std::thread::Builder::new().name("szfriends-feedback".into()).spawn(work).ok();
    }

    fn feedback_posted(&mut self, id: &str, answer: std::io::Result<Http11>) {
        let file = path(&self.store, id);
        let gone = !file.is_file();
        let queue = &mut self.feedback.queue;
        queue.run = None;
        queue.held = false;
        let (status, wait) = answer.map_or((0, None), |a| (a.status, a.retry_after));
        // 400 and 413: the relay will never take it.
        let done = matches!(status, 200 | 400 | 413) || gone;
        if !done {
            queue.fails += 1;
            let asked = told_to_wait(status, wait, queue.fails);
            queue.held = asked.is_some();
            queue.at = Some(Instant::now() + asked.unwrap_or_default().max(pause(queue.fails)));
            crate::log!("feedback: not sent yet (answer {status}), {} waiting", queue.waiting);
            return;
        }
        (queue.fails, queue.at) = (0, None);
        queue.waiting = queue.waiting.saturating_sub(1);
        if self.store.connection().execute("DELETE FROM feedback_out WHERE id=?1", [id]).is_ok() {
            remove(&file);
        }
        if status == 200 {
            let _ = set_meta(&self.store, "last_sent", now_ms());
        }
        crate::log!("feedback: {} (answer {status})", if status == 200 { "sent" } else { "dropped" });
        self.feedback_changed();
        self.feedback_pump();
    }
}
