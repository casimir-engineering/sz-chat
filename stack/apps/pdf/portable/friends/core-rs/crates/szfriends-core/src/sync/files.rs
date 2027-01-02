//! Files between own devices (`SZFriendsSyncFiles.m`): every device knows every transfer record at once, and the bytes
//! copy only when the person asks on this device ("On <device> · Download here"), in You as anywhere else. The copy
//! runs on a session (`exchange.rs`); here is which files to copy, where their bytes are, and what a finished copy
//! becomes.

use std::path::{Path, PathBuf};

use rusqlite::types::Value;

use super::engine::SyncEngine;
use super::SyncError;
use crate::store::destination::{mark_published, ReceivedSource};
use crate::store::stickers;
use crate::store::sync_files::{self, SyncFile};
use crate::store::sync_log;
use crate::store::sync_records::SyncTransfer;
use crate::store::{modified_ns, sanitized_file_name, Store};

/// How the person asked for a file: by itself, or with all the others.
const ONE: i64 = 1;
pub(super) const ALL: i64 = 3;

pub(super) fn want_key(transfer_id: &str) -> String {
    format!("want/{transfer_id}")
}

/// `path` (relative to the state directory, or absolute) when it is a regular file of `size` bytes. A location only the
/// app's publisher reaches (a content URI in Android's Downloads) counts when the publisher says it is there at that
/// size, and `read` copies it out to a file this process can read.
fn whole_file(store: &Store, path: Option<&str>, size: u64, read: bool) -> Option<PathBuf> {
    let text = path.filter(|p| !p.is_empty())?;
    if text.contains("://") {
        let external = store.received_defaults().external.clone()?;
        external.size(text).filter(|s| *s == size)?;
        return if read { external.copy_out(text) } else { Some(PathBuf::from(text)) };
    }
    let path = PathBuf::from(text);
    let path = if path.is_absolute() { path } else { store.state_dir().join(path) };
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    (metadata.is_file() && metadata.len() == size).then_some(path)
}

fn bytes_of(store: &Store, transfer: &SyncTransfer, read: bool) -> Option<PathBuf> {
    let size = transfer.size;
    if !transfer.outgoing {
        // Received here (or copied from another of our devices): the published file, where it was saved.
        return whole_file(store, transfer.received_path.as_deref(), size, read).filter(|_| transfer.state == 6);
    }
    whole_file(store, transfer.staged_path.as_deref(), size, read)
        .or_else(|| whole_file(store, transfer.received_path.as_deref(), size, read))
        .or_else(|| {
            let path = whole_file(store, transfer.source_path.as_deref(), size, read)?;
            let unchanged = transfer.source_mtime_ns != 0 && modified_ns(&path) == transfer.source_mtime_ns;
            unchanged.then_some(path)
        })
}

/// Whether this device has a transfer's bytes now (ADR 0016): a received file where it was saved, at its size; for one
/// of ours, the snapshot, a copy, or the file it was sent from while unchanged (size and modification time).
pub fn holds_transfer(store: &Store, transfer: &SyncTransfer) -> bool {
    bytes_of(store, transfer, false).is_some()
}

/// Where to read a transfer's bytes from, as [`holds_transfer`] finds them; `None`: none.
pub fn local_path_of_transfer(store: &Store, transfer: &SyncTransfer) -> Option<PathBuf> {
    bytes_of(store, transfer, true)
}

impl SyncEngine {
    /// Where this device keeps a file's bytes, or `None` ([`local_path_of_transfer`]).
    pub fn local_path_of_file(&self, store: &Store, transfer_id: &str) -> Option<PathBuf> {
        let transfer = sync_files::transfer(&store.conn, transfer_id).ok().flatten()?;
        local_path_of_transfer(store, &transfer)
    }

    /// The bytes this device gives another own one that asks for them, with their size and digest: a file of a chat, or
    /// a sticker's picture.
    pub(super) fn held(&self, store: &Store, id: &str) -> Option<(PathBuf, u64, Vec<u8>)> {
        if let Some(one) = stickers::get(&store.conn, id) {
            return Some((stickers::picture(store.state_dir(), &one)?, one.size, one.digest()?.to_vec()));
        }
        let transfer = sync_files::transfer(&store.conn, id).ok().flatten()?;
        Some((local_path_of_transfer(store, &transfer)?, transfer.size, transfer.digest))
    }

    /// Records whose bytes are on another device and not here that the person asked for: one by one (Download here)
    /// oldest first, then the pictures of their stickers ([`stickers::Copies`]), then those asked for together,
    /// newest first. No file of a chat copies by itself.
    pub fn files_wanted(&self, store: &Store) -> Vec<SyncFile> {
        let conn = &store.conn;
        let me = self.device_key();
        let (mut asked, mut together) = (Vec::new(), Vec::new());
        for file in sync_files::sync_files(conn).unwrap_or_default() {
            let here = sync_files::transfer(conn, &file.transfer_id).ok().flatten();
            if here.as_ref().is_some_and(|t| holds_transfer(store, t)) {
                continue; // its bytes are here
            }
            if !file.holders.iter().any(|h| *h != me) {
                continue;
            }
            // Only what the person asked for here: a file another computer has is listed, never pulled.
            match sync_log::state(conn, &want_key(&file.transfer_id)) {
                Ok(Value::Integer(ALL)) => together.push(file),
                Ok(Value::Null) | Err(_) => {}
                Ok(_) => asked.push(file),
            }
        }
        let older =
            |a: &SyncFile, b: &SyncFile| a.created_at.total_cmp(&b.created_at).then(a.transfer_id.cmp(&b.transfer_id));
        szfriends_wire::order::sort_by(&mut asked, older);
        szfriends_wire::order::sort_by(&mut together, |a, b| older(b, a));
        asked.append(&mut stickers::wanted(store, me, &self.sticker_copies));
        asked.append(&mut together);
        asked
    }

    /// "Download here": copy this file's bytes here at the next chance, whatever its size.
    pub fn request_file(&mut self, store: &Store, transfer_id: &str) -> Result<(), SyncError> {
        if sync_files::sync_file(&store.conn, transfer_id)?.is_none() {
            return Err(SyncError::Malformed("no such file record"));
        }
        sync_log::set_state(&store.conn, &want_key(transfer_id), Value::Integer(1))?;
        self.note_new_events();
        Ok(())
    }

    /// Copies these here one after the other; a file asked for by itself meanwhile goes first.
    pub fn request_files(&mut self, store: &Store, transfer_ids: &[String]) -> Result<(), SyncError> {
        for id in transfer_ids.iter().filter(|id| !self.is_file_requested(store, id)) {
            sync_log::set_state(&store.conn, &want_key(id), Value::Integer(ALL))?;
        }
        self.note_new_events();
        Ok(())
    }

    /// Whether this file was asked for with others ([`Self::request_files`]), not by itself.
    pub fn is_file_requested_with_others(&self, store: &Store, transfer_id: &str) -> bool {
        sync_log::state(&store.conn, &want_key(transfer_id)).is_ok_and(|v| v == Value::Integer(ALL))
            || stickers::get(&store.conn, transfer_id).is_some()
    }

    pub fn is_file_requested(&self, store: &Store, transfer_id: &str) -> bool {
        self.file_requested(store, transfer_id).unwrap_or(false)
    }

    /// Whether a request remains, preserving a store error for callers that are cancelling it.
    pub fn file_requested(&self, store: &Store, transfer_id: &str) -> Result<bool, SyncError> {
        Ok(sync_log::state(&store.conn, &want_key(transfer_id))? != Value::Null)
    }

    /// Cancel after Get: what arrived so far waits in received/.partial/ for another Get.
    pub fn cancel_file_request(&mut self, store: &Store, transfer_id: &str) -> Result<(), SyncError> {
        sync_log::set_state(&store.conn, &want_key(transfer_id), Value::Null)?;
        self.note_new_events();
        Ok(())
    }

    /// A copy arrived whole at `path` (its digest checked by the caller): published where received files go,
    /// recorded, announced.
    pub fn adopt_copied_file(&mut self, store: &Store, transfer_id: &str, path: &Path) -> Result<(), SyncError> {
        if let Some(one) = stickers::get(&store.conn, transfer_id) {
            let kept = stickers::keep(store.state_dir(), &one, path, true);
            let _ = std::fs::remove_file(path);
            kept.map_err(|_| SyncError::Malformed("a sticker's picture"))?;
            // Many come one after the other: the service tells the other devices of them together.
            self.sticker_copies.came = true;
            return Ok(());
        }
        let file =
            sync_files::sync_file(&store.conn, transfer_id)?.ok_or(SyncError::Malformed("no such file record"))?;
        let name = sanitized_file_name(&file.file_name);
        // Many at once stay with the app: they would fill the folder the person's own downloads go to.
        let together = self.is_file_requested_with_others(store, transfer_id);
        let places = if together && !store.has_publish_folder(transfer_id) { store.own_places() } else { store.places_for(transfer_id) };
        let (stored, _) = places.publish(path, &name, &mut |_| Ok(()))?;
        let recorded = sync_files::insert_copied_transfer(&store.conn, &file, &stored)
            .and_then(|()| mark_published(&store.conn, transfer_id, Some(ReceivedSource::Device)));
        if let Err(error) = recorded {
            if Path::new(&stored).is_absolute() {
                let _ = std::fs::remove_file(&stored);
            }
            return Err(error.into());
        }
        let _ = sync_log::set_state(&store.conn, &want_key(transfer_id), Value::Null);
        self.note_changed(Some(&file.conversation_id));
        self.flush_changes();
        // Now held here too: the next capture says so, and other devices may copy it from this one.
        self.capture_local_changes(store);
        Ok(())
    }
}
