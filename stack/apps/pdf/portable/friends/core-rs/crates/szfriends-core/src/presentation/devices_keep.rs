//! What is only on one of the person's devices (PROTOCOL.md § Devices, Files another computer holds). The reader has
//! set up a new device, or is about to remove or give away an old one, and wonders whether everything is here.
use serde_json::{json, Value};

use super::devices::{DeviceFacts, DeviceFileFacts};
use super::{DevicesFacts, SnapshotBuilder};

/// Files by number and size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilesCount {
    pub count: i64,
    pub bytes: u64,
}

impl FilesCount {
    pub fn add(&mut self, bytes: u64) {
        self.count += 1;
        self.bytes += bytes;
    }

    fn of<'a>(files: impl Iterator<Item = &'a DeviceFileFacts>) -> Self {
        let mut all = Self::default();
        files.for_each(|f| all.add(f.size));
        all
    }
}

const NAMED: usize = 3;

impl SnapshotBuilder {
    fn count_text(&self, key: &str, files: FilesCount, device: &str) -> String {
        let size = self.strings.size_label(files.bytes);
        let apps = self.strings.apps();
        self.strings.text_count(key, files.count, &[("size", &size), ("device", device), ("apps", &apps)])
    }

    /// profile.devices.files: what is only on the other devices, with one button to copy it all, or how far that is.
    pub(crate) fn files_elsewhere(&self, facts: &DevicesFacts) -> Value {
        if facts.removed {
            return Value::Null;
        }
        let coming = FilesCount::of(facts.files.values().filter(|f| f.with_others));
        let rest = FilesCount::of(facts.files.values().filter(|f| f.never_here && !f.fetching && !f.away));
        let (files, copying) = if coming.count > 0 { (coming, true) } else { (rest, false) };
        if files.count == 0 {
            return Value::Null;
        }
        let connected = facts.files.values().any(|f| f.with_others && f.holder_connected);
        let (label, button) = match (copying, connected) {
            (true, true) => ("devices.files.copying", "devices.files.stop"),
            (true, false) => ("devices.files.waiting", "devices.files.stop"),
            (false, _) => ("devices.files.elsewhere", "devices.files.copy"),
        };
        let mut action =
            self.action("copy_from_devices", self.strings.text(button), if copying { "link" } else { "primary" });
        if copying {
            action.insert("stop".into(), json!(true));
        }
        json!({
            "count": files.count,
            "size_bytes": files.bytes,
            "copying": copying,
            "label": self.count_text(label, files, ""),
            "action": action,
        })
    }

    /// profile.devices.only_here: what another device would have to copy before this one goes.
    pub(crate) fn files_only_here(&self, facts: &DevicesFacts) -> Value {
        if facts.removed || facts.only_here.count == 0 || facts.computers.len() < 2 {
            return Value::Null;
        }
        json!({
            "count": facts.only_here.count,
            "size_bytes": facts.only_here.bytes,
            "label": self.count_text("devices.files.only_here", facts.only_here, ""),
        })
    }

    /// What goes with `device` when it is removed: words for the question, and the files with the way to keep them.
    pub(crate) fn lost_with_device(&self, facts: &DevicesFacts, device: &DeviceFacts, last: &str) -> (String, Value) {
        let s = &self.strings;
        let mut only: Vec<&DeviceFileFacts> =
            facts.files.values().filter(|f| f.only_on.as_deref() == Some(device.device_id.as_str())).collect();
        only.sort_by(|a, b| b.size.cmp(&a.size).then(a.file_name.cmp(&b.file_name)));
        let files = FilesCount::of(only.iter().copied());
        let mut words = Vec::new();
        let mut kept = Value::Null;
        if files.count > 0 {
            let coming = only.iter().all(|f| f.fetching);
            let names: Vec<&str> = only.iter().take(NAMED).map(|f| f.file_name.as_str()).collect();
            let key = if coming { "devices.remove.files.copying" } else { "devices.remove.files" };
            words.push(self.count_text(key, files, &device.name));
            let action = (!coming).then(|| {
                let mut action = self.action("copy_from_devices", s.text("devices.remove.files.copy"), "primary");
                action.insert("device_id".into(), json!(device.device_id));
                action
            });
            kept = json!({
                "count": files.count,
                "size_bytes": files.bytes,
                "names": names,
                "copying": coming,
                "action": action,
            });
        }
        let values = [("device", device.name.as_str()), ("last", last)];
        if device.undelivered > 0 {
            words.push(s.text_count("devices.remove.undelivered", device.undelivered, &values));
        }
        if !device.connected {
            let never = device.last_seen_at.is_none();
            words.push(s.text_with(if never { "devices.remove.never" } else { "devices.remove.since" }, &values));
        } else if device.sends_more {
            words.push(s.text_with("devices.remove.arriving", &values));
        }
        (words.join("\n\n"), kept)
    }
}
