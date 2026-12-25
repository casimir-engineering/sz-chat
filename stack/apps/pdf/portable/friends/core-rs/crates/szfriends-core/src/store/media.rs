//! Pictures, previews, key reviews and Try again on a file (`SZFriendsStore.m` profile picture,
//! `SZFriendsStorePeople.m` `SZFriendsStoreAcceptPendingStaticKey`, `SZFriendsTransfers.m` `-retryTransfer:`,
//! `SZFriendsTransferThumbnails.m`): what the Mac helper's store does for these that the rest of this store did not.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension};

use super::sync_records::Picture;
use super::transfer_files::create_staging_file;
use super::transfers::{apply_event, load, set_column};
use super::{unix_now, Result, Store, StoreError, TransferEvent, TransferState};

/// `<state dir>/thumbnails`: the PNGs views load (PROTOCOL.md § Thumbnails).
pub const THUMBNAIL_DIRECTORY: &str = "thumbnails";
/// `<state dir>/pictures`: own and friends' photos, `<sha256>.jpg`.
pub const PICTURE_DIRECTORY: &str = "pictures";
/// The schema's bound on a preview's side.
const THUMBNAIL_MAX_SIDE: u32 = 192;

/// Where a preview came from (`SZFriendsThumbnailSource`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailSource {
    /// The sender's picture of the file, received before acceptance.
    Sender = 1,
    /// Made on this device from the file itself.
    Local = 2,
}

/// One transfer's preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbnailRecord {
    pub transfer_id: String,
    pub source: ThumbnailSource,
    pub width: u32,
    pub height: u32,
    pub path: PathBuf,
    /// Ours, until the friend's device acknowledged it: what travels.
    pub qoi: Option<Vec<u8>>,
}

/// The names previews are written under: 32 lowercase hex digits and ".png", so a row never points elsewhere.
pub fn is_thumbnail_name(name: &str) -> bool {
    name.len() == 36
        && name.ends_with(".png")
        && name[..32].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn thumbnail_row(conn: &rusqlite::Connection, transfer_id: &str, directory: &Path) -> Result<Option<ThumbnailRecord>> {
    let row = conn
        .query_row(
            "SELECT source, width, height, png_name, qoi FROM transfer_thumbnails WHERE transfer_id = ?1",
            [transfer_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<Vec<u8>>>(4)?,
                ))
            },
        )
        .optional()?;
    Ok(row.filter(|(_, _, _, name, _)| is_thumbnail_name(name)).map(|(source, width, height, name, qoi)| {
        ThumbnailRecord {
            transfer_id: transfer_id.to_owned(),
            source: if source == 1 { ThumbnailSource::Sender } else { ThumbnailSource::Local },
            width: width.clamp(0, i64::from(THUMBNAIL_MAX_SIDE)) as u32,
            height: height.clamp(0, i64::from(THUMBNAIL_MAX_SIDE)) as u32,
            path: directory.join(name),
            qoi,
        }
    }))
}

fn checked_name(directory: &Path, path: &Path, width: u32, height: u32) -> Result<String> {
    let name = path.file_name().and_then(|n| n.to_str()).filter(|n| is_thumbnail_name(n));
    let inside = path.parent() == Some(directory);
    match name {
        Some(name)
            if inside && (1..=THUMBNAIL_MAX_SIDE).contains(&width) && (1..=THUMBNAIL_MAX_SIDE).contains(&height) =>
        {
            Ok(name.to_owned())
        }
        _ => Err(StoreError::Invalid("bad thumbnail")),
    }
}

fn may_record_received(conn: &rusqlite::Connection, transfer_id: &str, conversation_id: &str) -> Result<bool> {
    let Some(transfer) = load(conn, transfer_id)? else { return Ok(false) };
    let waiting = matches!(transfer.state, TransferState::WaitingForYou | TransferState::Receiving);
    let existing: i64 =
        conn.query_row("SELECT count(*) FROM transfer_thumbnails WHERE transfer_id = ?1", [transfer_id], |r| r.get(0))?;
    Ok(!transfer.outgoing
        && waiting
        && !conversation_id.is_empty()
        && transfer.conversation_id == conversation_id
        && existing == 0)
}

impl Store {
    pub fn thumbnail_directory(&self) -> PathBuf {
        self.state_dir().join(THUMBNAIL_DIRECTORY)
    }

    pub fn picture_directory(&self) -> PathBuf {
        self.state_dir().join(PICTURE_DIRECTORY)
    }

    /// The person's own picture.
    pub fn profile_picture(&self) -> Picture {
        super::sync_records::profile(self.connection())
            .map(|(_, picture)| picture)
            .unwrap_or_else(|_| Picture::placeholder())
    }

    pub fn set_profile_picture(&mut self, picture: &Picture) -> Result<()> {
        self.write(|conn| {
            conn.execute("INSERT INTO profile(id) VALUES (1) ON CONFLICT(id) DO NOTHING", [])?;
            conn.execute(
                "UPDATE profile SET picture_kind = ?1, picture_set = ?2, picture_index = ?3, picture_path = ?4, \
                 picture_sha256 = ?5 WHERE id = 1",
                params![picture.kind, picture.set, picture.index, picture.path, picture.sha256],
            )?;
            Ok(())
        })
    }

    /// A friend's or requester's picture as their PROFILE last gave it.
    pub fn person_picture(&self, conversation_id: &str) -> Picture {
        let row = self.connection().query_row(
            "SELECT picture_kind, picture_set, picture_index, picture_path, picture_sha256 FROM friends \
             WHERE conversation_id = ?1",
            [conversation_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<Vec<u8>>>(4)?,
                ))
            },
        );
        match row {
            Ok((Picture::ANIMAL, set, index, _, _)) => Picture::animal(set, index),
            Ok((Picture::IMAGE, _, _, Some(path), Some(sha))) => Picture::image(path, sha),
            _ => Picture::placeholder(),
        }
    }

    pub fn set_person_picture(&mut self, conversation_id: &str, picture: &Picture) -> Result<bool> {
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE friends SET picture_kind = ?1, picture_set = ?2, picture_index = ?3, picture_path = ?4, \
                 picture_sha256 = ?5 WHERE conversation_id = ?6 AND NOT (picture_kind = ?1 AND picture_set = ?2 \
                 AND picture_index = ?3 AND picture_path IS ?4 AND picture_sha256 IS ?5)",
                params![picture.kind, picture.set, picture.index, picture.path, picture.sha256, conversation_id],
            )?;
            Ok(changed > 0)
        })
    }

    /// accept_key_change: the reviewed key becomes the one dialled, and nothing the old key earned carries over
    /// (verification and automatic acceptance off). Stale when no reviewed key is stored (the change was marked
    /// without one): the caller then clears the review and keeps the key it knows, unverified.
    pub fn accept_pending_static_key(&mut self, conversation_id: &str) -> Result<()> {
        self.write(|conn| {
            let pending: Option<Option<Vec<u8>>> = conn
                .query_row("SELECT pending_static_pk FROM friends WHERE conversation_id = ?1", [conversation_id], |r| {
                    r.get(0)
                })
                .optional()?;
            match pending {
                None => Err(StoreError::NotFound),
                Some(None) => Err(StoreError::Stale),
                Some(Some(_)) => {
                    conn.execute(
                        "UPDATE friends SET static_pk = pending_static_pk, pending_static_pk = NULL, \
                         key_change_pending = 0, verified = 0, verified_at = NULL, auto_accept = 0 \
                         WHERE conversation_id = ?1",
                        [conversation_id],
                    )?;
                    Ok(())
                }
            }
        })
    }

    /// A friend presented a static key their identity certified (the caller checked the certificate): kept for review,
    /// never dialled until accept_key_change, and automatic acceptance off (`SZFriendsStoreNotePresentedStaticKey`).
    pub fn hold_pending_static_key(&mut self, conversation_id: &str, static_key: &[u8; 32]) -> Result<()> {
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE friends SET pending_static_pk = ?1, key_change_pending = 1, auto_accept = 0 \
                 WHERE conversation_id = ?2",
                params![static_key.as_slice(), conversation_id],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound);
            }
            super::trust::changed_key(conn, conversation_id)
        })
    }

    /// The review ends with the key already known: no longer pending, and not verified any more.
    pub fn clear_key_review(&mut self, conversation_id: &str) -> Result<()> {
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE friends SET key_change_pending = 0, pending_static_pk = NULL, verified = 0, verified_at = NULL \
                 WHERE conversation_id = ?1",
                [conversation_id],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound);
            }
            Ok(())
        })
    }

    /// Try again on a transfer that failed after acceptance: an incoming one resumes receiving from its verified bytes
    /// (from zero after a digest mismatch, in a fresh staging file); an outgoing one is queued to be offered again
    /// when its snapshot is still there (FileMissing otherwise).
    pub fn retry_transfer(&mut self, transfer_id: &str) -> Result<()> {
        let partial_directory = self.state_dir().join("received").join(".partial");
        let record = load(self.connection(), transfer_id)?.ok_or(StoreError::NotFound)?;
        if record.state != TransferState::Failed {
            return Err(StoreError::Stale);
        }
        if record.outgoing && record.staged_path.as_ref().is_none_or(|p| fs::symlink_metadata(p).is_err()) {
            return Err(StoreError::FileMissing);
        }
        let mut created = None;
        if !record.outgoing {
            let existing = super::receive::partial_path(self.connection(), transfer_id)?;
            if existing.is_none_or(|p| fs::symlink_metadata(p).is_err()) {
                fs::create_dir_all(&partial_directory)?;
                created = Some(create_staging_file(&partial_directory)?);
            }
        }
        let result = self.write(|conn| {
            if let Some(fresh) = &created {
                set_column(conn, transfer_id, "partial_path", &fresh.to_string_lossy().into_owned())?;
                set_column(conn, transfer_id, "verified_bytes", &0)?;
            }
            apply_event(conn, transfer_id, TransferEvent::Retry, None).map(|_| ())
        });
        if result.is_err() {
            if let Some(fresh) = &created {
                let _ = fs::remove_file(fresh); // rolled back: no row names it
            }
        }
        result
    }

    pub fn thumbnail(&self, transfer_id: &str) -> Option<ThumbnailRecord> {
        thumbnail_row(self.connection(), transfer_id, &self.thumbnail_directory()).ok().flatten()
    }

    /// Our picture of a file we send, when it has none. `qoi` is kept for the friend while the offer is pending; one
    /// that is on its way or arrived already needs the picture for our own history only.
    pub fn set_outgoing_thumbnail(
        &mut self,
        transfer_id: &str,
        path: &Path,
        width: u32,
        height: u32,
        qoi: &[u8],
    ) -> Result<()> {
        let directory = self.thumbnail_directory();
        let name = checked_name(&directory, path, width, height)?;
        self.write(|conn| {
            let transfer = load(conn, transfer_id)?.filter(|t| t.outgoing).ok_or(StoreError::Stale)?;
            let qoi = match transfer.state {
                TransferState::Queued | TransferState::Offered => Some(qoi),
                TransferState::Sending | TransferState::Delivered => None,
                _ => return Err(StoreError::Stale),
            };
            if thumbnail_row(conn, transfer_id, &directory)?.is_some() {
                return Err(StoreError::Stale);
            }
            conn.execute(
                "INSERT INTO transfer_thumbnails (transfer_id, source, width, height, png_name, qoi, delivered, \
                 created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    transfer_id,
                    ThumbnailSource::Local as i64,
                    width,
                    height,
                    name,
                    qoi,
                    qoi.is_none(),
                    unix_now()
                ],
            )?;
            Ok(())
        })
    }

    /// Our previews still to send in a conversation: offers pending, not yet acknowledged, oldest first.
    pub fn thumbnails_to_send(&self, conversation_id: &str) -> Vec<ThumbnailRecord> {
        let conn = self.connection();
        let directory = self.thumbnail_directory();
        let ids: Vec<String> = conn
            .prepare(
                "SELECT t.transfer_id FROM transfer_thumbnails t JOIN transfers r ON r.transfer_id = t.transfer_id \
                 WHERE r.conversation_id = ?1 AND r.outgoing = 1 AND r.state IN (?2, ?3) AND t.delivered = 0 AND \
                 t.qoi IS NOT NULL ORDER BY r.created_at, r.transfer_id",
            )
            .and_then(|mut s| {
                s.query_map(
                    params![conversation_id, TransferState::Queued as i64, TransferState::Offered as i64],
                    |r| r.get(0),
                )?
                .collect()
            })
            .unwrap_or_default();
        ids.iter().filter_map(|id| thumbnail_row(conn, id, &directory).ok().flatten()).collect()
    }

    /// The friend's device acknowledged our preview: the QOI was kept only to be sent; the PNG stays for our history.
    pub fn mark_thumbnail_delivered(&mut self, transfer_id: &str, conversation_id: &str) -> Result<()> {
        self.write(|conn| {
            let transfer = load(conn, transfer_id)?;
            if !transfer.is_some_and(|t| t.outgoing && t.conversation_id == conversation_id) {
                return Err(StoreError::Invalid("not our offer to them"));
            }
            conn.execute(
                "UPDATE transfer_thumbnails SET delivered = 1, qoi = NULL WHERE transfer_id = ?1",
                [transfer_id],
            )?;
            Ok(())
        })
    }

    /// Whether a friend's preview may be kept: one of their offers whose file has not arrived, with none yet.
    pub fn may_record_received_thumbnail(&self, transfer_id: &str, conversation_id: &str) -> bool {
        may_record_received(self.connection(), transfer_id, conversation_id).unwrap_or(false)
    }

    pub fn record_received_thumbnail(
        &mut self,
        transfer_id: &str,
        conversation_id: &str,
        path: &Path,
        width: u32,
        height: u32,
    ) -> Result<()> {
        let name = checked_name(&self.thumbnail_directory(), path, width, height)?;
        self.write(|conn| {
            if !may_record_received(conn, transfer_id, conversation_id)? {
                return Err(StoreError::Stale);
            }
            conn.execute(
                "INSERT INTO transfer_thumbnails (transfer_id, source, width, height, png_name, qoi, delivered, \
                 created_at) VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0, ?6)",
                params![transfer_id, ThumbnailSource::Sender as i64, width, height, name, unix_now()],
            )?;
            Ok(())
        })
    }

    /// Once a received file checked: our own picture of it replaces the sender's, or none does (`path` None). The
    /// file of the picture replaced is removed.
    pub fn replace_received_thumbnail(&mut self, transfer_id: &str, local: Option<(&Path, u32, u32)>) -> Result<()> {
        let directory = self.thumbnail_directory();
        let name = local.map(|(path, width, height)| checked_name(&directory, path, width, height)).transpose()?;
        let replaced = self.write(|conn| {
            let transfer = load(conn, transfer_id)?;
            if !transfer.is_some_and(|t| !t.outgoing && t.state == TransferState::Received) {
                return Err(StoreError::Stale);
            }
            let replaced: Option<String> = conn
                .query_row("SELECT png_name FROM transfer_thumbnails WHERE transfer_id = ?1", [transfer_id], |r| {
                    r.get(0)
                })
                .optional()?;
            conn.execute("DELETE FROM transfer_thumbnails WHERE transfer_id = ?1", [transfer_id])?;
            if let (Some(name), Some((_, width, height))) = (&name, local) {
                conn.execute(
                    "INSERT INTO transfer_thumbnails (transfer_id, source, width, height, png_name, qoi, delivered, \
                     created_at) VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0, ?6)",
                    params![transfer_id, ThumbnailSource::Local as i64, width, height, name, unix_now()],
                )?;
            }
            Ok(replaced)
        })?;
        if let Some(old) = replaced.filter(|n| is_thumbnail_name(n) && Some(n) != name.as_ref()) {
            let _ = fs::remove_file(directory.join(old));
        }
        Ok(())
    }

    /// Preview files no row names any more (a declined offer's, history deleted): removed.
    pub fn remove_unnamed_thumbnails(&self) {
        let directory = self.thumbnail_directory();
        let Ok(entries) = fs::read_dir(&directory) else { return };
        let named: std::collections::HashSet<String> = self
            .connection()
            .prepare("SELECT png_name FROM transfer_thumbnails")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_thumbnail_name(&name) && !named.contains(&name) {
                // Written a moment ago and not yet recorded: left for the next sweep.
                let young = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                if young.is_none_or(|age| age.as_secs() > 60) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}
