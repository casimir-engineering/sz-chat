//! Shared folders between friends (ADR 0029). As the owner: what each friend may browse (`shares_fs.rs`), SHARE
//! requests answered on a friend's session, and copies offered file by file through the outbox, staged a few at a
//! time so the loop keeps serving sessions. As the friend: the app's requests sent once a session with bit 12 is up
//! and answered when the owner answers (or `friend_offline`), and the owner's offers of a copy accepted and published
//! into the destination the copy named.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use szfriends_core::intents::{error_message, Intent, IntentError, Wording};
use szfriends_core::presentation::{Audience, Strings};
use szfriends_core::store::{new_identifier, unix_now, Relation};
use szfriends_core::wire::{tag, Frame, FrameType, Pattern};

use super::shares_fs::{self, Grants, Target};
use super::State;
use crate::log;
use crate::server::Reply;

/// How long the friend's device has to answer, from the request (or the listing's last page).
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// A listing page's entries, in encoded bytes: what fits in one SHARE beside the rest of the answer.
const PAGE_BUDGET: usize = 56_000;
/// Staging a copy's files takes at most this long per pass of the loop.
const STAGE_BUDGET: Duration = Duration::from_millis(100);
/// A listing is read once and its next pages served from it for this long (a page is asked from 0 to read it again).
const LISTING_KEPT: Duration = Duration::from_secs(60);
/// Copies asked for are remembered this long for their offers.
const FETCH_KEPT_SECONDS: f64 = 7.0 * 24.0 * 3600.0;
/// The owner's copies offered (transfer → copy), and the friend's copies asked and where their files go.
const SENT_FILE: &str = "shared-folders-sent.json";
const COPIES_FILE: &str = "shared-folders-copies.json";

/// A request of this app's, waiting for the friend's device.
struct Asked {
    conversation: String,
    message: Value,
    reply: Reply,
    audience: Audience,
    name: String,
    sent: bool,
    at: Instant,
    entries: Vec<Value>,
    /// A listing the app asked for page by page: each page is answered as it comes.
    paged: bool,
}

/// One file of a copy still to stage, as the owner.
pub(super) struct Staging {
    pub(super) conversation: String,
    pub(super) folder_id: String,
    q: String,
    path: PathBuf,
    rel: String,
}

#[derive(Default)]
pub struct SharesArea {
    pub(super) grants: Option<Grants>,
    /// As the owner: transfers offered as copies: (conversation, folder id, the OFFER's SHARE field).
    pub(super) sent: BTreeMap<String, (String, String, String)>,
    pub(super) staging: VecDeque<Staging>,
    /// As the friend: requests waiting, by `q`; copies asked (conversation, destination, when); copies' files.
    asked: HashMap<String, Asked>,
    fetches: BTreeMap<String, (String, Option<PathBuf>, f64)>,
    copies: BTreeMap<String, PathBuf>,
    /// As the owner: listings being paged through, by (conversation, folder id, path), and when each was read.
    listings: HashMap<(String, String, String), (Instant, Arc<Vec<Value>>)>,
}

impl std::fmt::Debug for SharesArea {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharesArea").field("asked", &self.asked.len()).field("staging", &self.staging.len()).finish()
    }
}

fn q_valid(q: &str) -> bool {
    !q.is_empty() && q.len() <= 32 && q.bytes().all(|b| b.is_ascii_hexdigit())
}

fn error(code: &str) -> Value {
    json!({"op": "error", "code": code})
}

impl SharesArea {
    /// What was kept across restarts: the copies offered, the copies asked and where their files go.
    pub fn load(state_dir: &std::path::Path) -> Self {
        let mut area = Self::default();
        if let Some(sent) = shares_fs::read_json(&state_dir.join(SENT_FILE)) {
            for (transfer, v) in sent.as_object().into_iter().flatten() {
                let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
                area.sent.insert(transfer.clone(), (text("conversation"), text("folder"), text("field")));
            }
        }
        if let Some(copies) = shares_fs::read_json(&state_dir.join(COPIES_FILE)) {
            for (q, v) in copies["fetches"].as_object().into_iter().flatten() {
                let destination = v["destination"].as_str().map(PathBuf::from);
                let at = v["at"].as_f64().unwrap_or_default();
                if unix_now() - at < FETCH_KEPT_SECONDS {
                    area.fetches
                        .insert(q.clone(), (v["conversation"].as_str().unwrap_or("").to_owned(), destination, at));
                }
            }
            for (transfer, folder) in copies["copies"].as_object().into_iter().flatten() {
                if let Some(folder) = folder.as_str() {
                    area.copies.insert(transfer.clone(), PathBuf::from(folder));
                }
            }
        }
        area
    }

    /// Transfers whose files publish into a copy's destination, for the store at every start.
    pub fn copy_folders(&self) -> impl Iterator<Item = (&String, &PathBuf)> {
        self.copies.iter()
    }

    pub(super) fn has_waiting_request(&self) -> bool {
        self.asked.values().any(|a| !a.sent)
    }

    /// Whether a request waits for a session with this friend: the helper dials them for it.
    pub fn waiting_for(&self, conversation: &str) -> bool {
        self.asked.values().any(|a| !a.sent && a.conversation == conversation)
    }

    /// The SHARE field of an offer that is a copy.
    pub fn sent_field(&self, transfer: &str) -> Option<&str> {
        self.sent.get(transfer).map(|(_, _, field)| field.as_str())
    }
}

impl State {
    pub(super) fn save_shares(&mut self) {
        let dir = self.store.state_dir().to_path_buf();
        let sent: serde_json::Map<String, Value> = (self.shares.sent.iter())
            .map(|(t, (c, f, field))| (t.clone(), json!({"conversation": c, "folder": f, "field": field})))
            .collect();
        let fetches: serde_json::Map<String, Value> = (self.shares.fetches.iter())
            .map(|(q, (c, d, at))| (q.clone(), json!({"conversation": c, "destination": d, "at": at})))
            .collect();
        let copies: serde_json::Map<String, Value> =
            self.shares.copies.iter().map(|(t, f)| (t.clone(), json!(f))).collect();
        let written = shares_fs::write_json(&dir.join(SENT_FILE), &Value::Object(sent)).and_then(|()| {
            shares_fs::write_json(&dir.join(COPIES_FILE), &json!({"fetches": fetches, "copies": copies}))
        });
        if let Err(e) = written {
            log!("shared folders: not saved: {e}");
        }
    }

    /// A session with a friend (never NN, never one of the person's own devices): its conversation.
    fn share_session(&self, id: u64) -> Option<String> {
        let session = self.sessions.map.get(&id)?;
        if session.channel.pattern() == Pattern::NN || self.devices.exchanges.contains_key(&id) {
            return None;
        }
        let conversation = session.conversation.clone()?;
        let person = self.store.person_with_conversation(&conversation).ok().flatten()?;
        (person.relation == Relation::Friend && !self.is_own_device(&person.identity_key?)).then_some(conversation)
    }

    fn send_share(&mut self, id: u64, body: &Value) -> bool {
        self.send_on(id, &Frame::new(FrameType::Share).with(tag::SHARE, body.to_string().into_bytes()))
    }

    /// A SHARE frame: a friend's request about what we share with them, or the answer to one of ours.
    pub(crate) fn share_frame(&mut self, id: u64, frame: &Frame) {
        let body: Option<Value> = frame.get(tag::SHARE).and_then(|b| serde_json::from_slice(b).ok());
        let (Some(body), Some(conversation)) = (body, self.share_session(id)) else { return };
        if let Some(re) = body["re"].as_str() {
            return self.share_answered(id, &conversation, re, &body);
        }
        let Some(q) = body["q"].as_str().filter(|q| q_valid(q)).map(str::to_owned) else { return };
        let mut answer = self.share_request(&conversation, &q, &body);
        answer["re"] = json!(q);
        self.send_share(id, &answer);
        if body["op"] == "fetch" && answer["op"] == "fetch" {
            self.shares_pump();
        }
    }

    /// The owner's answer to one request.
    fn share_request(&mut self, conversation: &str, q: &str, body: &Value) -> Value {
        let state_dir = self.store.state_dir().to_path_buf();
        let op = body["op"].as_str().unwrap_or_default();
        if op == "roots" {
            let grants = self.grants().by_conversation.get(conversation).cloned().unwrap_or_default();
            let roots: Vec<Value> =
                grants.iter().map(|g| json!({"id": g.folder_id, "name": g.name(), "kind": g.kind_name()})).collect();
            return json!({"op": "roots", "roots": roots});
        }
        let (root, path) = (body["root"].as_str().unwrap_or_default(), body["path"].as_str().unwrap_or_default());
        let Some(grant) = self.grants().find(conversation, root).cloned() else { return error("not_found") };
        let Some(target) = shares_fs::resolve(&grant, path, &state_dir) else { return error("not_found") };
        match op {
            "list" => {
                let from = body["from"].as_u64().unwrap_or(0) as usize;
                let key = (conversation.to_owned(), root.to_owned(), path.to_owned());
                let listings = &mut self.shares.listings;
                listings.retain(|_, (at, _)| at.elapsed() < LISTING_KEPT);
                let kept = listings.get(&key).filter(|_| from > 0).map(|(_, entries)| entries.clone());
                let entries = match kept {
                    Some(entries) => entries,
                    None => {
                        let Some(entries) = shares_fs::list(&grant, &target, &shares_fs::home(&state_dir)) else {
                            return error("not_found");
                        };
                        let entries = Arc::new(entries);
                        self.shares.listings.insert(key, (Instant::now(), entries.clone()));
                        entries
                    }
                };
                let (mut page, mut used) = (Vec::new(), 0);
                for entry in entries.iter().skip(from) {
                    used += entry.to_string().len() + 1;
                    if used > PAGE_BUDGET {
                        break;
                    }
                    page.push(entry.clone());
                }
                let next = from + page.len();
                let mut answer = json!({"op": "list", "entries": page});
                if next < entries.len() {
                    answer["next"] = json!(next);
                }
                answer
            }
            "stat" => match &target {
                Target::ListTop => json!({"op": "stat", "entry": {"name": grant.name(), "kind": "folder"}}),
                Target::Real { path, name } => match shares_fs::entry(name, path) {
                    Some(entry) => json!({"op": "stat", "entry": entry}),
                    None => error("not_found"),
                },
            },
            "fetch" => match shares_fs::files_to_copy(&grant, &target, &shares_fs::home(&state_dir)) {
                Ok((files, bytes)) => {
                    log!(
                        "shared folders: copying {} files ({bytes} bytes) of {} to a friend",
                        files.len(),
                        grant.name()
                    );
                    for (path, rel) in files.iter().cloned() {
                        let (conversation, folder_id, q) = (conversation.to_owned(), grant.folder_id.clone(), q.into());
                        self.shares.staging.push_back(Staging { conversation, folder_id, q, path, rel });
                    }
                    json!({"op": "fetch", "files": files.len(), "bytes": bytes})
                }
                Err(code) => error(code),
            },
            _ => error("not_found"),
        }
    }

    /// Stages the copies' next files into the outbox, for at most [`STAGE_BUDGET`]; a folder no longer shared stops.
    pub(crate) fn shares_pump(&mut self) {
        let started = Instant::now();
        let mut touched = Vec::new();
        while started.elapsed() < STAGE_BUDGET {
            let Some(next) = self.shares.staging.pop_front() else { break };
            if self.grants().find(&next.conversation, &next.folder_id).is_none() {
                continue;
            }
            let name = next.rel.rsplit('/').next().map(str::to_owned);
            match self.offer_file(&next.conversation, &next.path, name.as_deref(), None) {
                Ok(transfer) => {
                    let field = json!({"fetch": next.q, "path": next.rel}).to_string();
                    self.shares.sent.insert(transfer, (next.conversation.clone(), next.folder_id, field));
                    if !touched.contains(&next.conversation) {
                        touched.push(next.conversation);
                    }
                }
                Err(e) => log!("shared folders: a file was not offered: {}", e.code),
            }
        }
        if !touched.is_empty() {
            self.save_shares();
            for conversation in touched {
                self.after_send(&conversation);
            }
        }
    }

    /// Every second: copies still to stage, requests to send now that a session is up, requests that waited too long.
    pub(crate) fn shares_tick(&mut self) {
        if !self.shares.staging.is_empty() {
            self.shares_pump();
        }
        self.shares_send_waiting();
        let late: Vec<String> =
            self.shares.asked.iter().filter(|(_, a)| a.at.elapsed() > ANSWER_WAIT).map(|(q, _)| q.clone()).collect();
        for q in late {
            self.share_failed(&q, "friend_offline");
        }
    }

    /// Requests waiting for a session with their friend, sent on the one up now (each tick, and as a session starts
    /// carrying, so a request that brought the session up goes at once).
    pub(crate) fn shares_send_waiting(&mut self) {
        let waiting: Vec<String> = self.shares.asked.iter().filter(|(_, a)| !a.sent).map(|(q, _)| q.clone()).collect();
        for q in waiting {
            let conversation = self.shares.asked[&q].conversation.clone();
            let Some(id) = self.sessions.live_for(&conversation).filter(|id| self.share_session(*id).is_some()) else {
                continue;
            };
            if !self.sessions.map[&id].channel.shared_folders() {
                self.share_failed(&q, "friend_unsupported");
                continue;
            }
            let message = self.shares.asked[&q].message.clone();
            if self.send_share(id, &message) {
                let asked = self.shares.asked.get_mut(&q).expect("listed above");
                (asked.sent, asked.at) = (true, Instant::now());
            }
        }
    }

    fn share_failed(&mut self, q: &str, code: &'static str) {
        let Some(asked) = self.shares.asked.remove(q) else { return };
        // A copy the owner may still have started (asked, answer late) keeps taking its files.
        if asked.message["op"] == "fetch" && (!asked.sent || code != "friend_offline") {
            self.shares.fetches.remove(q);
            self.save_shares();
        }
        let error = match code {
            "too_many_files" => IntentError::field(code, "path"),
            _ => IntentError::new(code).worded(Wording::Named(asked.name.clone())),
        };
        let message = error_message(&error, &Strings::new(asked.audience));
        asked.reply.error(code, message.as_deref(), Value::Object(error.details));
    }

    /// The owner's answer to one of our requests.
    fn share_answered(&mut self, id: u64, conversation: &str, re: &str, body: &Value) {
        if self.shares.asked.get(re).is_none_or(|a| a.conversation != conversation) {
            return;
        }
        let op = body["op"].as_str().unwrap_or_default();
        if op == "error" {
            let code = match body["code"].as_str() {
                Some("not_allowed") => "not_allowed",
                Some("too_many_files") => "too_many_files",
                _ => "not_found",
            };
            return self.share_failed(re, code);
        }
        let mut asked = self.shares.asked.remove(re).expect("checked above");
        let result = match op {
            "roots" => {
                let roots = body["roots"].as_array().cloned().unwrap_or_default();
                let folders: Vec<Value> =
                    roots.iter().map(|r| json!({"folder_id": r["id"], "name": r["name"], "kind": r["kind"]})).collect();
                json!({"folders": folders})
            }
            "list" => {
                let base = asked.message["path"].as_str().unwrap_or_default().to_owned();
                for entry in body["entries"].as_array().into_iter().flatten() {
                    let mut entry = entry.clone();
                    let name = entry["name"].as_str().unwrap_or_default();
                    entry["path"] = json!(if base.is_empty() { name.to_owned() } else { format!("{base}/{name}") });
                    asked.entries.push(entry);
                }
                if asked.paged {
                    let next = body["next"].as_u64().map_or(Value::Null, |n| json!(n));
                    return asked.reply.ok(json!({"entries": std::mem::take(&mut asked.entries), "next": next}));
                }
                if let Some(next) = body["next"].as_u64().filter(|_| asked.entries.len() < shares_fs::LIST_MAX) {
                    // The next page, under the same request.
                    asked.message["from"] = json!(next);
                    asked.at = Instant::now();
                    let message = asked.message.clone();
                    self.shares.asked.insert(re.to_owned(), asked);
                    self.send_share(id, &message);
                    return;
                }
                json!({"entries": std::mem::take(&mut asked.entries)})
            }
            "stat" => json!({"entry": body["entry"]}),
            "fetch" => json!({"copy_id": re, "files": body["files"], "bytes": body["bytes"]}),
            _ => return,
        };
        asked.reply.ok(result);
    }

    /// Their OFFER: a copy we asked this friend for is accepted at once and publishes into the copy's destination.
    pub(crate) fn share_offer(&mut self, conversation: &str, transfer: &str, field: &[u8]) -> bool {
        let Ok(body) = serde_json::from_slice::<Value>(field) else { return false };
        let (Some(q), Some(rel)) = (body["fetch"].as_str(), body["path"].as_str()) else { return false };
        let Some((asker, destination, _)) = self.shares.fetches.get(q).cloned() else { return false };
        if asker != conversation {
            return false;
        }
        if let Some(base) = destination.or_else(|| self.store.received_folder()) {
            let folder = shares_fs::copy_folder(&base, rel);
            self.store.set_publish_folder(transfer, folder.clone());
            self.shares.copies.insert(transfer.to_owned(), folder);
            self.save_shares();
        }
        true
    }

    /// The app's browse, stat and copy: sent to the friend's device, answered when it answers.
    pub(crate) fn shares_ask(&mut self, intent: Intent, audience: Audience, reply: Reply) {
        let paged = matches!(intent, Intent::BrowseShared { folder_id: Some(_), from: Some(_), .. });
        let (conversation, message, destination) = match intent {
            Intent::BrowseShared { conversation_id, folder_id: None, .. } => {
                (conversation_id, json!({"op": "roots"}), None)
            }
            Intent::BrowseShared { conversation_id, folder_id: Some(root), path, from } => {
                (conversation_id, json!({"op": "list", "root": root, "path": path, "from": from.unwrap_or(0)}), None)
            }
            Intent::StatShared { conversation_id, folder_id, path } => {
                (conversation_id, json!({"op": "stat", "root": folder_id, "path": path}), None)
            }
            Intent::CopyShared { conversation_id, folder_id, path, destination } => {
                (conversation_id, json!({"op": "fetch", "root": folder_id, "path": path}), Some(destination))
            }
            _ => return reply.error("internal", None, json!({})),
        };
        let person = self.store.person_with_conversation(&conversation).ok().flatten();
        let Some(person) = person.filter(|p| p.relation == Relation::Friend) else {
            let error = IntentError::new("not_friends");
            let message = error_message(&error, &Strings::new(audience));
            return reply.error(error.code, message.as_deref(), json!({}));
        };
        if let Some(Some(destination)) = &destination {
            if !std::path::Path::new(destination).is_dir() {
                return reply.error("file_missing", None, json!({"path": destination}));
            }
        }
        let q = new_identifier()[..16].to_owned();
        let mut message = message;
        message["q"] = json!(q);
        if let Some(destination) = destination {
            let at = unix_now();
            self.shares.fetches.insert(q.clone(), (conversation.clone(), destination.map(PathBuf::from), at));
            self.save_shares();
        }
        let name = person.name.clone().unwrap_or_default();
        let at = Instant::now();
        let waits_for = conversation.clone();
        let asked = Asked { conversation, message, reply, audience, name, sent: false, at, entries: Vec::new(), paged };
        self.shares.asked.insert(q, asked);
        // Sent at once when a session is up; else the friend is dialed for it (has_deliverable), nearby and online
        // alike, now: the request leaves the store as it was, so the tick's online pass would wait up to 30 s.
        self.shares_tick();
        if self.shares.waiting_for(&waits_for) {
            self.schedule_reconsider();
            self.reach_online();
        }
    }
}
