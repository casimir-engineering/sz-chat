//! Files the open conversations show, watched (`SZFriendsFileWatch.m`): a file received here, a copy from another
//! device, or the file one was sent from, moved, deleted or put back changes what its item says ("Moved or
//! deleted", "Here and on …", "Changed since you sent it") and what our other devices hear we hold. Nothing else
//! marks the views changed then, so each of those paths is looked at once a second while a conversation that shows
//! it is subscribed, and never otherwise: not before a client subscribes, not after its views go away.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use szfriends_core::store::sync_files;

use super::views::ViewKind;
use super::State;

/// How often the shown files are looked at.
const EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct ShownFiles {
    /// When they were last looked at.
    at: Option<Instant>,
    /// The transfers the subscribed conversations showed then, and the paths their items depend on.
    transfers: BTreeSet<String>,
    paths: Vec<String>,
    /// What those paths were then: whether each is there, its size and modification time.
    stamps: Vec<Option<(u64, u128)>>,
}

fn stamp(path: &str) -> Option<(u64, u128)> {
    let metadata = std::fs::metadata(Path::new(path)).ok()?;
    let modified = metadata.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos());
    Some((metadata.len(), modified.unwrap_or(0)))
}

impl State {
    /// The transfers each subscribed conversation's last snapshot shows.
    fn shown_transfers(&self) -> BTreeSet<String> {
        let mut shown = BTreeSet::new();
        for client in self.clients.values() {
            for subscription in client.subscriptions.values().filter(|s| s.view == ViewKind::Conversation) {
                let items = subscription.last.as_ref().and_then(|d| d["items"].as_array());
                for item in items.into_iter().flatten() {
                    if let Some(id) = item["transfer_id"].as_str() {
                        shown.insert(id.to_owned());
                    }
                }
            }
        }
        shown
    }

    /// Once a second at most: marks the views changed when a shown file appeared, moved or went away.
    pub(crate) fn look_at_shown_files(&mut self) {
        if self.shown_files.at.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        let transfers = self.shown_transfers();
        if transfers.is_empty() {
            self.shown_files = ShownFiles::default(); // no view shows a file: nothing looked at
            return;
        }
        if transfers != self.shown_files.transfers || self.shown_files.at.is_none() {
            let conn = self.store.connection();
            let mut paths = Vec::new();
            for id in &transfers {
                if let Ok(Some(t)) = sync_files::transfer(conn, id) {
                    paths.extend([t.received_path, t.staged_path, t.source_path].into_iter().flatten());
                }
            }
            let stamps = paths.iter().map(|p| stamp(p)).collect();
            self.shown_files = ShownFiles { at: Some(Instant::now()), transfers, paths, stamps };
            return;
        }
        let stamps: Vec<_> = self.shown_files.paths.iter().map(|p| stamp(p)).collect();
        self.shown_files.at = Some(Instant::now());
        if stamps != self.shown_files.stamps {
            self.shown_files.stamps = stamps;
            // The paths themselves are read again with the next look (a download may have given one a new path).
            self.shown_files.transfers.clear();
            self.changed();
            self.schedule_sync_capture(); // whether we hold it reaches our other devices
        }
    }
}
