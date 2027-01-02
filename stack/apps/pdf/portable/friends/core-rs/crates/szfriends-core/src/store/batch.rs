//! Store batches (ADR 0018 § 9.3): what one burst of work writes — files staged together, offers recorded and
//! answered back to back, small files received and published — shares one transaction and one full flush, instead of
//! one of each per write. The helper opens a batch before it handles what arrived and closes it before it sends
//! anything, so nothing it acknowledges is less durable than before.
//!
//! Inside a batch every [`Store::write`] is a savepoint; files are ordered on disk (`order_writes`) and the batch's
//! commit flushes the drive once for all of them. Publishing keeps ADR 0003's rule that the name a file takes is
//! durable before the file takes it: publishes wait for the batch's end, where every file's name is claimed in the
//! batch's commit, the files are moved, and one more commit records them received.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::destination::{rename_no_replace, sync_directory};
use super::transfers::{set_column, TransferRecord};
use super::{unique_destination, Result, Store};

/// A batch's state.
#[derive(Debug, Default)]
pub(crate) struct Batch {
    /// Batches opened inside this one: only the outermost end commits.
    depth: usize,
    /// Whether its transaction began: at the first write, so a batch nothing writes in costs no transaction (the
    /// helper opens one for every friend's session on every pass of its loop).
    begun: bool,
    /// Verified files waiting to be published at the batch's end.
    pending: Vec<(TransferRecord, PathBuf)>,
}

/// A file published at a batch's end: its transfer and where it went, or why it could not.
#[derive(Debug)]
pub struct Published {
    pub transfer_id: String,
    pub conversation_id: String,
    pub result: Result<PathBuf>,
}

impl Store {
    /// Opens a batch; inside one already open, the same batch, which then ends with the outermost end.
    pub fn begin_batch(&mut self) -> Result<()> {
        match self.batch.as_mut() {
            Some(batch) => batch.depth += 1,
            None => self.batch = Some(Batch::default()),
        }
        Ok(())
    }

    /// The open batch's transaction, begun now if nothing wrote in it yet.
    pub(super) fn batch_transaction(&mut self) -> Result<()> {
        if let Some(batch) = self.batch.as_mut().filter(|b| !b.begun) {
            self.conn.execute_batch("BEGIN IMMEDIATE")?;
            batch.begun = true;
        }
        Ok(())
    }

    /// In an open batch: what is written from here on stays or goes as one ([`Store::end_part`]).
    pub fn begin_part(&mut self) -> Result<()> {
        self.batch_transaction()?;
        Ok(self.conn.execute_batch("SAVEPOINT batch_part")?)
    }

    /// Ends the part. `Some`: it is taken back, with this device's own copies of the files `staged` in it.
    pub fn end_part(&mut self, staged: Option<&[String]>) -> Result<()> {
        let Some(staged) = staged else { return Ok(self.conn.execute_batch("RELEASE batch_part")?) };
        // Only what this device made for them: never the file they were made from.
        let mut copies = Vec::new();
        for id in staged {
            copies.extend([self.state_dir().join("outgoing").join(id), self.sender_tree_path(id)]);
            let preview = "SELECT png_name FROM transfer_thumbnails WHERE transfer_id = ?1";
            let preview = self.conn.query_row(preview, [id], |r| r.get::<_, String>(0));
            copies.extend(preview.ok().map(|name| self.thumbnail_directory().join(name)));
        }
        let undone = self.conn.execute_batch("ROLLBACK TO batch_part; RELEASE batch_part");
        super::memo::forget();
        undone?;
        super::transfer_files::delete_private(self.state_dir(), copies);
        Ok(())
    }

    /// Removes snapshots from an aborted send after the batch no longer owns them.
    pub fn discard_uncommitted_outgoing(&self, staged: &[String]) {
        let copies = staged.iter().filter(|id| matches!(self.transfer(id), Ok(None)))
            .flat_map(|id| [self.state_dir().join("outgoing").join(id), self.sender_tree_path(id)]);
        super::transfer_files::delete_private(self.state_dir(), copies);
    }

    /// Whether writes now join a batch (files are then made durable by its commit).
    pub fn in_batch(&self) -> bool {
        self.batch.is_some()
    }

    /// Whether the batch wrote anything that its end commits.
    pub fn batch_wrote(&self) -> bool {
        self.batch.as_ref().is_some_and(|b| b.depth == 0 && (b.begun || !b.pending.is_empty()))
    }

    /// Commits the batch, then publishes what it verified (names claimed durably first) and returns those files, so
    /// the caller acknowledges each only now.
    pub fn end_batch(&mut self) -> Result<Vec<Published>> {
        if let Some(batch) = self.batch.as_mut().filter(|b| b.depth > 0) {
            batch.depth -= 1;
            return Ok(Vec::new());
        }
        let Some(batch) = self.batch.take() else { return Ok(Vec::new()) };
        if batch.begun || !batch.pending.is_empty() {
            super::memo::forget();
        }
        if batch.pending.is_empty() {
            if batch.begun {
                self.commit_batch()?;
            }
            return Ok(Vec::new());
        }
        if !batch.begun {
            self.conn.execute_batch("BEGIN IMMEDIATE")?;
        }
        // Each file's name, claimed in the same commit as everything else, in the one folder they all go to.
        let folder = self.places().batch_folder();
        let mut claimed: Vec<(TransferRecord, PathBuf, Option<PathBuf>)> = Vec::new();
        let mut taken: HashSet<PathBuf> = HashSet::new();
        for (record, partial) in batch.pending {
            // Two files of one name in one batch: the second publishes alone, after the first took the name.
            let destination = folder
                .as_ref()
                .map(|folder| unique_destination(folder, &record.file_name))
                .filter(|candidate| taken.insert(candidate.clone()));
            if let Some(destination) = &destination {
                let text = destination.to_string_lossy().into_owned();
                let named = set_column(&self.conn, &record.transfer_id, "final_path", &text)
                    .and_then(|_| set_column(&self.conn, &record.transfer_id, "publishing", &1));
                if let Err(error) = named {
                    self.undo_batch();
                    return Err(error);
                }
            }
            claimed.push((record, partial, destination));
        }
        self.commit_batch()?;
        // The moves, then one commit that records them received. A name taken meanwhile, or a folder that refuses,
        // publishes that file alone, as outside a batch.
        let mut moved = Vec::new();
        let mut alone = Vec::new();
        for (record, partial, destination) in claimed {
            match destination {
                Some(destination) if rename_no_replace(&partial, &destination).is_ok() => {
                    moved.push((record, destination))
                }
                _ => alone.push((record, partial)),
            }
        }
        if let Some(folder) = &folder {
            if !moved.is_empty() {
                sync_directory(folder);
                super::saved::record_fallback(self.state_dir(), None);
            }
        }
        let mut published = Vec::new();
        if !moved.is_empty() {
            let recorded = self.write(|conn| {
                for (record, destination) in &moved {
                    super::receive::mark_received(conn, record, &destination.to_string_lossy())?;
                }
                Ok(())
            });
            for (record, destination) in moved {
                let result = match &recorded {
                    Ok(()) => Ok(destination),
                    Err(error) => Err(error.clone()),
                };
                published.push(Published {
                    transfer_id: record.transfer_id,
                    conversation_id: record.conversation_id,
                    result,
                });
            }
        }
        for (record, partial) in alone {
            let result = self.publish_now(&record, &partial);
            published.push(Published {
                transfer_id: record.transfer_id,
                conversation_id: record.conversation_id,
                result,
            });
        }
        Ok(published)
    }

    /// The batch's commit. One that fails is undone as a whole: SQLite leaves some open (a full disk, a busy file), and
    /// what is written next would join it.
    fn commit_batch(&mut self) -> Result<()> {
        if let Err(error) = self.conn.execute_batch("COMMIT") {
            self.undo_batch();
            return Err(error.into());
        }
        self.vacuum_if_pending();
        Ok(())
    }

    fn undo_batch(&mut self) {
        if !self.conn.is_autocommit() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        super::memo::forget();
    }

    /// A history deletion made inside the batch scrubs the file now that it committed (`sync_history::vacuum`).
    fn vacuum_if_pending(&mut self) {
        let pending: Option<String> = rusqlite::OptionalExtension::optional(self.conn.query_row(
            "SELECT value FROM meta WHERE key = 'vacuum_pending'",
            [],
            |r| r.get(0),
        ))
        .ok()
        .flatten();
        if pending.is_some() {
            let _ = super::sync_history::vacuum(&self.conn);
        }
    }

    /// Publishes now, or at the batch's end when one is open (then `Ok` of an empty path: the caller waits for
    /// [`Store::end_batch`] to acknowledge it).
    pub(super) fn publish_or_defer(&mut self, record: &TransferRecord, partial: &Path) -> Result<PathBuf> {
        // A copy into a folder of its own publishes now: the batch publishes into one folder (ADR 0029).
        if self.publish_folders.contains_key(&record.transfer_id) {
            return self.publish_now(record, partial);
        }
        match self.batch.as_mut() {
            Some(batch) => {
                batch.pending.push((record.clone(), partial.to_path_buf()));
                Ok(PathBuf::new())
            }
            None => self.publish_now(record, partial),
        }
    }
}
