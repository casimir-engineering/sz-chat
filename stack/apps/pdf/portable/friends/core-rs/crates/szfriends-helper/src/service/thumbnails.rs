//! File previews between friends (`SZFriendsNearbyService+Thumbnails.m`, ADR 0008; PROTOCOL.md § Thumbnails): ours is
//! made when a file is offered and follows its OFFER until the friend's device acknowledges it; theirs is kept once per
//! offer and only while the file has not arrived; once it arrives and checks, our own preview of the real file
//! replaces theirs, or none does. Drawing the picture is the platform's (QuickLook on macOS; nothing elsewhere yet),
//! two at a time off the service's thread; the codecs, limits and files are the core's
//! (`szfriends_core::transfer::thumbnail`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use szfriends_core::store::{unix_now, OutboxKind, ThumbnailSource, TransferState};
use szfriends_core::transfer::thumbnail::{self, Thumbnail};
use szfriends_core::wire::{tag, Frame, FrameType};

use super::{unhex, Input, State};

/// How many previews are drawn at once (`SZFriendsThumbnailMaker`).
const RENDERERS: usize = 2;

struct Job {
    transfer_id: String,
    path: PathBuf,
    uniform_type: Option<String>,
    outgoing: bool,
    /// `path` is this job's own (`hold`).
    held: bool,
}

impl Job {
    /// The snapshot goes as soon as the file has arrived, which can be before its turn here: a second name keeps it
    /// until it is drawn. One left behind by a crash goes with the unknown files there at the next start.
    fn hold(&mut self) {
        let held = self.path.with_file_name(format!("{}-picture", self.transfer_id));
        if self.outgoing && std::fs::hard_link(&self.path, &held).is_ok() {
            self.path = held;
            self.held = true;
        }
    }
}

type Queue = Arc<(Mutex<VecDeque<Job>>, Condvar)>;

/// The previews being drawn, and the received files already looked at this run.
pub(crate) struct ThumbnailArea {
    queue: Queue,
    renderers: usize,
    /// Received files that finished after this, not yet looked at, get our own preview.
    received_since: f64,
    looked_at: HashSet<String>,
    /// Small JPEGs the app made of the files it is sending now, where nothing here draws one: file to picture.
    pub(super) supplied: HashMap<PathBuf, PathBuf>,
}

impl Default for ThumbnailArea {
    fn default() -> Self {
        Self {
            queue: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())),
            renderers: 0,
            received_since: unix_now(),
            looked_at: HashSet::new(),
            supplied: HashMap::new(),
        }
    }
}

/// The platform's picture of a file, fitted and encoded; None when it draws nothing.
fn render(job: &Job) -> Option<Thumbnail> {
    #[cfg(target_os = "macos")]
    {
        let side = thumbnail::MAX_SIDE;
        let (rgba, width, height) = szfriends_helper_sys::macos::media::thumbnail(
            &job.path,
            job.uniform_type.as_deref(),
            side,
            thumbnail::RENDER_TIMEOUT,
        )?;
        thumbnail::from_pixels(&thumbnail::Pixels::new(rgba, width, height)?)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = job;
        None
    }
}

fn renderer(queue: Queue, input: std::sync::mpsc::Sender<Input>) {
    loop {
        let job = {
            let (jobs, ready) = &*queue;
            let mut jobs = jobs.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = jobs.pop_front() {
                    break job;
                }
                jobs = ready.wait(jobs).unwrap_or_else(|e| e.into_inner());
            }
        };
        let made = render(&job);
        if job.held {
            let _ = std::fs::remove_file(&job.path);
        }
        let done = move |state: &mut State| {
            let sent = job.outgoing.then(|| job.transfer_id.clone());
            state.thumbnail_drawn(job, made);
            // Its offer went before the picture was drawn, which follows now.
            let record = sent.and_then(|id| state.store.transfer(&id).ok().flatten());
            if let Some(record) = record {
                state.deliver_to(&record.conversation_id);
            }
        };
        if input.send(Input::Deferred(Box::new(done))).is_err() {
            return; // the service stopped
        }
    }
}

impl State {
    fn draw_thumbnail(&mut self, mut job: Job) {
        if !cfg!(target_os = "macos") {
            // Nothing draws previews here yet: a received file's sender picture goes as it would without one.
            return self.thumbnail_drawn(job, None);
        }
        job.hold();
        let (jobs, ready) = &*self.thumbnails.queue;
        jobs.lock().unwrap_or_else(|e| e.into_inner()).push_back(job);
        ready.notify_one();
        if self.thumbnails.renderers < RENDERERS {
            let (queue, input) = (self.thumbnails.queue.clone(), self.input.clone());
            let started = std::thread::Builder::new()
                .name("szfriends-thumbnail".into())
                .spawn(move || renderer(queue, input))
                .is_ok();
            self.thumbnails.renderers += usize::from(started);
        }
    }

    /// A file just offered: its preview, drawn from the staged snapshot, whose type its name or the offer gives.
    pub(crate) fn make_thumbnail(&mut self, transfer_id: &str) {
        let Some(record) = self.store.transfer(transfer_id).ok().flatten() else { return };
        let Some(path) = record.staged_path.clone().filter(|_| record.outgoing) else { return };
        #[cfg(target_os = "macos")]
        let uniform_type = record
            .uniform_type
            .clone()
            .or_else(|| szfriends_helper_sys::macos::media::type_identifier(&record.file_name));
        #[cfg(not(target_os = "macos"))]
        let uniform_type = record.uniform_type.clone();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let picture = record.source_path.as_ref().and_then(|file| self.thumbnails.supplied.get(file));
            let made = picture.and_then(|jpeg| super::pictures::small_jpeg(jpeg));
            let job = Job { transfer_id: transfer_id.to_owned(), path, uniform_type, outgoing: true, held: false };
            return self.thumbnail_drawn(job, made);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.draw_thumbnail(Job {
            transfer_id: transfer_id.to_owned(),
            path,
            uniform_type,
            outgoing: true,
            held: false,
        });
    }

    /// Keeps the picture. Sends nothing: a phone's is here before the words and the album are on the file.
    fn thumbnail_drawn(&mut self, job: Job, made: Option<Thumbnail>) {
        let directory = self.store.thumbnail_directory();
        let written = made.as_ref().and_then(|t| match thumbnail::write_file(&t.png, &directory) {
            Ok(path) => Some(path),
            Err(error) => {
                crate::log!("could not write a preview: {error}");
                None
            }
        });
        if job.outgoing {
            let (Some(made), Some(path)) = (made, written) else { return };
            // Stale when it was declined, withdrawn or failed meanwhile: then nobody needs the picture.
            let kept = self.store.set_outgoing_thumbnail(&job.transfer_id, &path, made.width, made.height, &made.qoi);
            if kept.is_err() {
                let _ = std::fs::remove_file(&path);
                return;
            }
        } else {
            // No picture of the real file means none at all: the sender's picture is not proof of what arrived.
            let local = made.as_ref().zip(written.as_deref()).map(|(t, path)| (path, t.width, t.height));
            if self.store.replace_received_thumbnail(&job.transfer_id, local).is_err() {
                if let Some(path) = &written {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        self.changed();
    }

    /// Our previews waiting in a conversation, each once on the session carrying it and only after its OFFER: once
    /// the offer is in flight on this session, or already acknowledged. A peer that negotiated minor 0 does not know
    /// THUMBNAIL and would close the session on it.
    pub(crate) fn send_thumbnails(&mut self, id: u64, conversation: &str) {
        let Some(session) = self.sessions.map.get(&id) else { return };
        if session.channel.negotiated_minor() < 1 || self.sessions.live_for(conversation) != Some(id) {
            return;
        }
        let waiting = self.store.thumbnails_to_send(conversation);
        if waiting.is_empty() {
            return;
        }
        let offers: Vec<(String, String)> = self
            .store
            .pending_outbox(conversation)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.kind == OutboxKind::Offer)
            .filter_map(|e| Some((e.item_id?, e.entry_id)))
            .collect();
        for record in waiting {
            let (Some(wire), Some(qoi)) = (unhex(&record.transfer_id), record.qoi.clone()) else { continue };
            let Some(session) = self.sessions.map.get(&id) else { return };
            if session.thumbnails_sent.contains(&record.transfer_id) {
                continue;
            }
            let offered = self
                .store
                .transfer(&record.transfer_id)
                .ok()
                .flatten()
                .is_some_and(|t| t.state == TransferState::Offered);
            let in_flight =
                offers.iter().any(|(item, entry)| *item == record.transfer_id && session.in_flight.contains(entry));
            if !offered && !in_flight {
                continue;
            }
            let frame = Frame::new(FrameType::Thumbnail)
                .with(tag::ID, wire)
                .with(tag::WIDTH, (record.width as u16).to_be_bytes())
                .with(tag::HEIGHT, (record.height as u16).to_be_bytes())
                .with(tag::DATA, qoi);
            if self.send_on(id, &frame) {
                if let Some(session) = self.sessions.map.get_mut(&id) {
                    session.thumbnails_sent.insert(record.transfer_id.clone());
                }
            }
        }
    }

    /// The friend's device has our preview: the QOI was kept only to be sent.
    pub(crate) fn thumbnail_acknowledged(&mut self, conversation: &str, transfer_id: &str) {
        if let Err(error) = self.store.mark_thumbnail_delivered(transfer_id, conversation) {
            crate::log!("a preview acknowledgement was not applied: {error}");
        }
    }

    /// A friend's preview of a file they offer: kept only for one of their offers whose file has not arrived and that
    /// has none yet, after every check; acknowledged whatever was decided, after the commit when kept, so an honest
    /// sender stops resending.
    pub(crate) fn received_thumbnail(&mut self, id: u64, frame: &Frame, conversation: &str, wire: &str) {
        let (Some(id_bytes), Some(qoi), Some(width), Some(height)) =
            (frame.get(tag::ID), frame.get(tag::DATA), frame.integer(tag::WIDTH), frame.integer(tag::HEIGHT))
        else {
            return;
        };
        let id_bytes = id_bytes.to_vec();
        let kept = self.keep_thumbnail(qoi, width, height, wire, conversation);
        // For a file that already comes, after the file's own: up to library 74 a sender took a late ACK of the preview
        // for the file's, and let go of a file that was still on its way. It keeps the preview until that ACK.
        if self.store.transfer(wire).ok().flatten().is_some_and(|r| r.state == TransferState::Receiving) {
            self.sessions.preview_acks.insert(wire.to_owned());
        } else if self.known_offer(wire, conversation) {
            self.send_ack(id, &id_bytes);
        }
        if kept {
            self.changed();
        }
    }

    /// Their offer is here, or was deleted here. A preview's receipt carries the offer's id, and they take it for the
    /// offer's: for one that could not be kept there is none.
    fn known_offer(&self, wire: &str, conversation: &str) -> bool {
        self.store.transfer(wire).ok().flatten().is_some()
            || szfriends_core::store::sync_history::is_deleted(self.store.connection(), wire, conversation).unwrap_or(false)
    }

    fn keep_thumbnail(&mut self, qoi: &[u8], width: u64, height: u64, transfer_id: &str, conversation: &str) -> bool {
        if !self.store.may_record_received_thumbnail(transfer_id, conversation) {
            crate::log!("a preview for an offer that is not waiting, or a second one, was refused");
            return false;
        }
        let (png, width, height) = match thumbnail::png_from_received(qoi, width, height) {
            Ok(decoded) => decoded,
            Err(reason) => {
                crate::log!("a preview was refused: {reason}");
                return false;
            }
        };
        let path = match thumbnail::write_file(&png, &self.store.thumbnail_directory()) {
            Ok(path) => path,
            Err(error) => {
                crate::log!("could not write a preview: {error}");
                return false;
            }
        };
        if self.store.record_received_thumbnail(transfer_id, conversation, &path, width, height).is_err() {
            let _ = std::fs::remove_file(&path);
            return false;
        }
        true
    }

    /// After every input: files from friends that arrived and checked since the last look get our own preview of the
    /// real file in place of the sender's (`makeLocalThumbnailForReceivedTransfer:`).
    pub(crate) fn thumbnails_pass(&mut self) {
        let since = self.thumbnails.received_since;
        let rows: Vec<(String, String, f64)> = self
            .store
            .connection()
            .prepare(
                "SELECT transfer_id, received_path, updated_at FROM transfers WHERE outgoing = 0 AND state = ?1 \
                 AND received_path IS NOT NULL AND updated_at >= ?2 ORDER BY updated_at",
            )
            .and_then(|mut s| {
                s.query_map(rusqlite::params![TransferState::Received as i64, since], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?
                .collect()
            })
            .unwrap_or_default();
        for (transfer_id, path, updated_at) in rows {
            self.thumbnails.received_since = self.thumbnails.received_since.max(updated_at);
            if !self.thumbnails.looked_at.insert(transfer_id.clone()) {
                continue;
            }
            // Once per file: a preview already ours stays.
            let theirs = self.store.thumbnail(&transfer_id).is_none_or(|t| t.source == ThumbnailSource::Sender);
            if theirs {
                let job =
                    Job { transfer_id, path: PathBuf::from(path), uniform_type: None, outgoing: false, held: false };
                self.draw_thumbnail(job);
            }
        }
    }
}
