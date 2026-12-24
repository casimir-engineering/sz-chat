//! Files on another of the person's computers in the Rust helper (`SZFriendsNearbyService+Devices.m` § Files): which
//! files another computer holds and this one does not, whether the copy is running, and Get (`fetch_from_device`).
//! A file the person moved or deleted here is one this computer does not hold either (ADR 0016).

use std::collections::BTreeMap;

use szfriends_core::presentation::{DeviceFileFacts, FilesCount};
use szfriends_core::store::devices::{self, DeviceRecord};
use szfriends_core::store::linked::marked_sender;
use szfriends_core::store::{sync_files, unix_now};
use szfriends_core::sync::holds_transfer;

use super::devices::{device_id, local_device_name};
use super::State;

/// A computer not connected for this long is not counted on for its files.
const AWAY_AFTER: f64 = 14.0 * 86_400.0;

fn last_heard(device: &DeviceRecord) -> f64 {
    device.last_seen_at.unwrap_or(0.0).max(device.added_at)
}

impl State {
    /// Files another authorized computer of ours holds whose bytes are not here: never here, or moved or deleted
    /// here. `names` names the profile's computers.
    /// And how many files only this computer has.
    pub(crate) fn device_file_facts(
        &self,
        names: &BTreeMap<[u8; 32], String>,
        records: &[DeviceRecord],
        now: f64,
    ) -> (BTreeMap<String, DeviceFileFacts>, FilesCount) {
        let conn = self.store.connection();
        let mut copying = BTreeMap::new();
        for exchange in self.devices.exchanges.values() {
            if let Some((transfer, fraction)) = exchange.copying() {
                copying.insert(transfer.to_owned(), fraction);
            }
        }
        if let Some(current) = &self.pulls.current {
            if let Some(fraction) = self.pull_fraction(&current.transfer_id) {
                copying.insert(current.transfer_id.clone(), fraction);
            }
        }
        let mut files = BTreeMap::new();
        let mut only_here = FilesCount::default();
        // What a linked app sent comes from that app again, on any computer.
        let mut linked = BTreeMap::new();
        for file in sync_files::sync_files(conn).unwrap_or_default() {
            let row = sync_files::transfer(conn, &file.transfer_id).ok().flatten();
            let from_app = *linked
                .entry(file.conversation_id.clone())
                .or_insert_with(|| marked_sender(conn, &file.conversation_id).is_some());
            let holders: Vec<_> = file.holders.iter().filter(|k| self.is_own_device(k)).collect();
            if row.as_ref().is_some_and(|t| holds_transfer(&self.store, t)) {
                if holders.is_empty() && !from_app {
                    only_here.add(file.size);
                }
                continue;
            }
            // A holder that is connected now, else the first.
            let (mut holder, mut connected) = (None, false);
            for key in file.holders.iter().filter(|k| self.is_own_device(k)) {
                let live = self.own_device_live_link(key).is_some();
                if holder.is_none() || (live && !connected) {
                    holder = Some(*key);
                }
                connected = connected || live;
            }
            let Some(holder) = holder else { continue };
            // Listed until the person asks for it on this computer; nothing copies by itself.
            let fetching = self.devices.engine.is_file_requested(&self.store, &file.transfer_id);
            let away = !file.holders.iter().any(|h| self.device_may_answer(h));
            let seen = records.iter().filter(|d| holders.contains(&&d.device_key)).map(last_heard);
            let facts = DeviceFileFacts {
                file_name: file.file_name.clone(),
                size: file.size,
                with_others: self.devices.engine.is_file_requested_with_others(&self.store, &file.transfer_id),
                never_here: row.is_none() && !from_app,
                only_on: (holders.len() == 1 && !from_app).then(|| device_id(holders[0])),
                away,
                last_seen_at: seen.reduce(f64::max).or(Some(now)),
                device_name: names.get(&holder).cloned().unwrap_or_else(local_device_name),
                fetching,
                holder_connected: connected,
                fraction: copying.get(&file.transfer_id).copied().unwrap_or(0.0),
                // The session carrying the copy, as the conversation's route shows a friend's file.
                route: self
                    .own_device_live_link(&holder)
                    .map(|id| {
                        let s = &self.sessions.map[&id];
                        super::nearby::view_route(s.meta.race_route(&s.channel))
                    })
                    .unwrap_or_default(),
            };
            files.insert(file.transfer_id, facts);
        }
        (files, only_here)
    }

    /// What is on this computer of ours is still arriving here.
    pub(crate) fn device_sends_more(&self, key: &[u8; 32]) -> bool {
        let exchange = self.own_device_live_link(key).and_then(|id| self.devices.exchanges.get(&id));
        exchange.is_some_and(|e| e.peer_has_more(&self.devices.engine, &self.store))
    }

    /// The other way round: that computer does not have all that is here, or has not confirmed it yet.
    pub(crate) fn device_lacks_more(&self, key: &[u8; 32]) -> bool {
        let exchange = self.own_device_live_link(key).and_then(|id| self.devices.exchanges.get(&id));
        exchange.is_some_and(|e| e.peer_lacks(&self.devices.engine, &self.store))
    }

    /// Another of our computers that is connected, or was not long ago: it can still give a file. One that was wiped
    /// or lost never connects again, and nothing says so.
    pub(crate) fn device_may_answer(&self, key: &[u8; 32]) -> bool {
        if !self.is_own_device(key) {
            return false;
        }
        if self.own_device_live_link(key).is_some() {
            return true;
        }
        let conn = self.store.connection();
        let root = devices::root_for_device(conn, key).ok().flatten();
        let records = root.and_then(|r| devices::devices_of_root(conn, &r).ok()).unwrap_or_default();
        let heard = records.iter().find(|d| d.device_key == *key).map(last_heard);
        heard.is_none_or(|at| unix_now() - at < AWAY_AFTER)
    }

    /// Copy here every file that was never here and is on another of our computers, or every file only `device` has;
    /// or stop that.
    pub(crate) fn copy_from_devices(&mut self, device: Option<&str>, stop: bool) -> Result<(), &'static str> {
        if self.removed_computer() {
            return Err("not_allowed");
        }
        let (files, _) = self.device_file_facts(&BTreeMap::new(), &[], unix_now());
        if stop {
            for id in files.iter().filter(|(_, f)| f.with_others).map(|(id, _)| id) {
                let _ = self.devices.engine.cancel_file_request(&self.store, id);
            }
            for id in files.iter().filter(|(_, f)| f.with_others).map(|(id, _)| id) {
                self.pull_not_wanted(id);
            }
        } else {
            let wanted = |f: &DeviceFileFacts| match device {
                Some(device) => f.only_on.as_deref() == Some(device),
                None => f.never_here && !f.away,
            };
            let chosen: Vec<_> = files.into_iter().filter(|(_, f)| wanted(f) && !f.fetching).collect();
            self.room_for(chosen.iter().map(|(_, f)| f.size).sum())?;
            let ids: Vec<String> = chosen.into_iter().map(|(id, _)| id).collect();
            self.devices.engine.request_files(&self.store, &ids).map_err(|_| "internal")?;
            self.schedule_reconsider();
            self.reconsider_pulls();
        }
        self.pump_sync();
        self.changed();
        Ok(())
    }

    /// Get: copy here a file another of our computers holds. Allowed while its bytes are not here (never copied, or
    /// moved or deleted here); the computer holding it is reached nearby or online.
    pub fn fetch_from_device(&mut self, transfer_id: &str) -> Result<(), &'static str> {
        if self.removed_computer() {
            return Err("not_allowed");
        }
        let conn = self.store.connection();
        let row = sync_files::transfer(conn, transfer_id).ok().flatten();
        if row.is_some_and(|t| holds_transfer(&self.store, &t)) {
            return Err("not_allowed");
        }
        let file = sync_files::sync_file(conn, transfer_id).ok().flatten().ok_or("not_found")?;
        if !file.holders.iter().any(|h| self.is_own_device(h)) {
            return Err("not_found");
        }
        self.room_for(file.size)?;
        self.devices.engine.request_file(&self.store, transfer_id).map_err(|_| "internal")?;
        self.pump_sync();
        // The computer holding it is dialed, nearby or online.
        self.schedule_reconsider();
        self.reconsider_pulls();
        self.changed();
        Ok(())
    }

    /// Cancel after Get: the copy stops; what arrived waits for another Get. `false` when nothing was asked.
    pub(crate) fn cancel_fetch_from_device(&mut self, transfer_id: &str) -> bool {
        if !self.devices.engine.is_file_requested(&self.store, transfer_id) {
            return false;
        }
        let _ = self.devices.engine.cancel_file_request(&self.store, transfer_id);
        self.pull_not_wanted(transfer_id);
        self.pump_sync();
        self.changed();
        true
    }
}
