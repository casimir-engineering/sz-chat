//! Shared reversible controls. The model never supplies the label or the
//! previous setting. Re-check the local value when approving and undoing.
use super::*;
use crate::service::{mesh, State};

struct Spec {
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    limits: Option<(u64, u64)>,
}

const fn switch(key: &'static str, label: &'static str) -> Spec {
    Spec { key, label, unit: "", limits: None }
}
const SPECS: &[Spec] = &[
    switch("friends", "Carry SZ Chat messages over Bluetooth"),
    switch("bitchat", "Forward encrypted BitChat traffic over Bluetooth"),
    #[cfg(not(target_os = "android"))]
    switch("debug", "Show the Message Info privacy note"),
    Spec { key: "hops", label: "Maximum relay hops", unit: "", limits: Some((1, 7)) },
    Spec { key: "picture_kib", label: "Relay picture limit", unit: " KiB", limits: Some((0, 256)) },
    Spec { key: "budget_kib_hour", label: "Hourly relay limit", unit: " KiB", limits: Some((16, 16384)) },
    #[cfg(target_os = "android")]
    switch("enabled", "Show message notifications"),
    #[cfg(target_os = "android")]
    switch("preview", "Show message text in notifications"),
    #[cfg(target_os = "android")]
    switch("mobile_data", "Allow mobile data alongside Wi-Fi"),
];

pub(super) fn current(s: &State) -> Value {
    let mut values = s.mesh.settings.json();
    #[cfg(target_os = "android")]
    {
        let prefs = s.notification_facts();
        values["enabled"] = json!(prefs.enabled);
        values["preview"] = json!(prefs.preview);
        if let Some(mobile) = prefs.mobile_data {
            values["mobile_data"] = json!(mobile)
        }
    }
    // Only these keys can be addressed even if settings gain new fields.
    values.as_object_mut().unwrap().retain(|k, _| SPECS.iter().any(|s| s.key == k));
    values
}

pub(super) fn describe(current: &Value) -> Vec<Value> {
    SPECS
        .iter()
        .filter(|s| current.get(s.key).is_some())
        .map(|s| {
            let range = match s.limits {
                None => "on or off".to_string(),
                Some((lo, hi)) => format!("integer {lo} to {hi}{}", s.unit),
            };
            json!({"id":format!("set_{}",s.key),"description":format!("{}. Value is {range}. No chats.",s.label)})
        })
        .collect()
}

pub(super) fn proposal(current: &Value, key: &str, raw: &str) -> Result<Action> {
    let spec = SPECS.iter().find(|s| s.key == key).ok_or_else(invalid)?;
    let before = current.get(key).ok_or_else(invalid)?.clone();
    match spec.limits {
        None if !matches!(raw, "on" | "off") => return Err(invalid()),
        Some((lo, hi)) => {
            let n = raw.parse::<u64>().map_err(|_| invalid())?;
            if !(lo..=hi).contains(&n) || n.to_string() != raw {
                return Err(invalid());
            }
        }
        None => {}
    }
    let label = format!("{} · {}{}", spec.label, raw, spec.unit);
    Ok(Action::Setting { key: key.into(), value: raw.into(), before, label })
}

fn typed(raw: &str) -> Result<Value> {
    match raw {
        "on" => Ok(json!(true)),
        "off" => Ok(json!(false)),
        _ => raw.parse::<u64>().map(Value::from).map_err(|_| invalid()),
    }
}

pub(super) fn apply(book: &mut Book, current: &Value, actions: &[Action], agent: bool) -> Result<Value> {
    let mut patch = json!({});
    for a in actions {
        if let Action::Setting { key, before, value, .. } = a {
            if !agent || patch.get(key).is_some() {
                return Err(invalid());
            }
            if current.get(key) != Some(before) {
                return Err(IntentError::new("conflict"));
            }
            if &proposal(current, key, value)? != a {
                return Err(invalid());
            }
            let next = typed(value)?;
            patch[key] = next.clone();
            let original = book
                .originals
                .get(key)
                .filter(|(_, last)| last == before)
                .map(|(old, _)| old)
                .unwrap_or(before)
                .clone();
            if original == next {
                book.originals.remove(key);
            } else {
                book.originals.insert(key.clone(), (original, next));
            }
        }
    }
    Ok(patch)
}

/// Android's switch for staying reachable in the background: always on now, so there is nothing to undo there.
pub(super) fn forget_removed(book: &mut Book) {
    if book.originals.remove("background").is_some()
        && book.originals.is_empty()
        && book.manual.as_ref() == Some(&book.folders)
    {
        book.manual = None;
        book.undo_count = 0;
    }
}

pub(super) fn restore(book: &mut Book, current: &Value) -> Value {
    let mut patch = json!({});
    for (key, (before, last)) in std::mem::take(&mut book.originals) {
        if current.get(&key) == Some(&last) {
            patch[key] = before
        }
    }
    patch
}

pub(super) fn save(tx: &Connection, settings: mesh::Settings, patch: &Value) -> Result<Option<mesh::Settings>> {
    if !patch.as_object().ok_or_else(invalid)?.keys().any(|k| settings.json().get(k).is_some()) {
        return Ok(None);
    }
    let next = settings.update(patch).ok_or_else(invalid)?;
    tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [mesh::CONFIG, &next.json().to_string()])
        .map_err(internal)?;
    Ok(Some(next))
}

pub(super) fn refresh(s: &mut State, next: Option<mesh::Settings>, patch: &Value) {
    if let Some(next) = next {
        s.install_mesh_settings(next)
    }
    let flags = ["enabled", "preview", "mobile_data"].map(|key| patch[key].as_bool());
    if flags.iter().any(Option::is_some) {
        s.notify_set_prefs(flags[0], flags[1], None, flags[2])
    }
}
