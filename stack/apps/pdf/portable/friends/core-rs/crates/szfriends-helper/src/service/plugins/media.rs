//! Photos, files, voice notes and pictures of a linked app. The bytes go as an ordinary file between the source and
//! this profile (direct first, resumable); a `media` record says which file is which, on each of the person's devices.
use super::*;
use crate::service::facts::item_row;
use szfriends_core::intents::Intent;
use std::path::{Path, PathBuf};
use szfriends_core::presentation::facts::failure;
use szfriends_core::presentation::{ItemFacts, ItemKind, TransferState as Shown};
use szfriends_core::store::TransferState;

/// Pictures and previews asked for at a time.
const AT_ONCE: i64 = 12;
/// New photos up to this size come by themselves. A voice message is only got when a person asks for it.
pub(in crate::service) const BY_ITSELF: u64 = 10_000_000;
/// Stickers up to this size also from before the app was linked.
const STICKER: u64 = 2_000_000;
/// A preview is small: nobody asked for a larger file.
const PREVIEW: u64 = 256 * 1024;
/// An answer that did not come in this long is asked for again when wanted.
const PATIENCE: i64 = 24 * 3600 * 1000;
const ASKED: i64 = 120_000;
/// The device that has a file may be out of reach this long before the source is asked for it.
const APART: i64 = 10_000;
const CANCEL_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

/// The files that are copied from another of the person's devices, by transfer: what a tap asked for (else it comes
/// ahead), and when a device that has it was last connected.
pub(super) type Copying = std::collections::BTreeMap<String, (Option<Want>, i64)>;

/// The person deleted this file or stopped getting it. Only an explicit download brings it back.
pub(super) const CLEARED: &str = "cleared";

/// Something the screen misses.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::service) struct Want {
    pub app: String,
    pub media: String,
    pub part: &'static str,
    pub thread: String,
    pub event: String,
}

#[derive(Clone)]
pub(super) struct Held {
    pub(super) state: String,
    path: String,
    pub(super) transfer: String,
    ts: i64,
}
pub(super) fn held(c: &Connection, app: &str, media: &str, part: &str) -> Option<Held> {
    read_held(c, app, media, part).ok().flatten()
}

pub(super) fn read_held(c: &Connection, app: &str, media: &str, part: &str) -> rusqlite::Result<Option<Held>> {
    c.query_row(
        "SELECT state,path,transfer,ts FROM szp_media WHERE app=?1 AND media=?2 AND part=?3",
        [app, media, part],
        |r| Ok(Held { state: r.get(0)?, path: r.get(1)?, transfer: r.get(2)?, ts: r.get(3)? }),
    )
    .optional()
}
pub(super) fn here(held: &Option<Held>) -> Option<String> {
    held.as_ref().filter(|h| h.state == "done" && Path::new(&h.path).is_file()).map(|h| h.path.clone())
}

/// A small picture that came in a record, as a file that the apps can read.
pub(super) fn inline(state: &State, name: &str, data: &str) -> Option<String> {
    let folder = state.store.state_dir().join("thumbnails");
    let kinds: [(&str, &[u8]); 3] = [("jpg", b"\xff\xd8\xff"), ("png", b"\x89PNG"), ("webp", b"RIFF")];
    for (ext, _) in kinds {
        let path = folder.join(format!("linked-{name}.{ext}"));
        if path.is_file() {
            return Some(path.to_string_lossy().into_owned());
        }
    }
    let bytes = crate::service::pictures::base64_decode(data)?;
    let (ext, _) = kinds.into_iter().find(|(_, magic)| bytes.starts_with(magic))?;
    let path = folder.join(format!("linked-{name}.{ext}"));
    std::fs::create_dir_all(&folder).ok()?;
    let partial = path.with_extension("part");
    std::fs::write(&partial, bytes).ok()?;
    std::fs::rename(&partial, &path).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// Deletes what [`inline`] made of a picture.
pub(super) fn forget_inline(state: &State, name: &str) {
    for ext in ["jpg", "png", "webp"] {
        let _ = std::fs::remove_file(state.store.state_dir().join("thumbnails").join(format!("linked-{name}.{ext}")));
    }
}

/// The one text a query finds, or nothing.
pub(super) fn named(c: &Connection, sql: &str, about: &[&str]) -> String {
    c.query_row(sql, rusqlite::params_from_iter(about), |r| r.get(0)).unwrap_or_default()
}

/// Somebody's new picture isn't here yet: until it is, the one before goes on being shown.
pub(super) fn instead(c: &Connection, app: &str, before: &str, new: &str) -> Result<()> {
    if before.is_empty() || new.is_empty() || before == new || here(&held(c, app, new, "original")).is_some() {
        return Ok(());
    }
    let last = match here(&held(c, app, before, "original")) {
        Some(_) => before.to_owned(),
        None => named(c, "SELECT before FROM szp_faces WHERE app=?1 AND media=?2", &[app, before]),
    };
    if !last.is_empty() && last != new {
        c.execute("INSERT OR REPLACE INTO szp_faces(app,media,before) VALUES(?1,?2,?3)", [app, new, &last]).map_err(internal)?;
    }
    Ok(())
}

/// A chat's or a member's picture; asked for the first time it is shown.
pub(super) fn picture(state: &State, app: &str, id: &str) -> Option<String> {
    if id.is_empty() {
        return None;
    }
    let held = held(state.store.connection(), app, id, "original");
    let found = here(&held);
    if found.is_none() {
        want(state, app, id, "original", "", "", &held);
        let c = state.store.connection();
        let before = named(c, "SELECT before FROM szp_faces WHERE app=?1 AND media=?2", &[app, id]);
        return here(&self::held(c, app, &before, "original"));
    }
    found
}

pub(super) fn want(state: &State, app: &str, media: &str, part: &'static str, thread: &str, event: &str, held: &Option<Held>) {
    let asked = held.as_ref().is_some_and(|h| match h.state.as_str() {
        "gone" => true,
        "wanted" | "failed" | "expired" => now() - h.ts < PATIENCE,
        _ => false,
    });
    if !asked {
        let app = app.to_owned();
        let (media, thread, event) = (media.to_owned(), thread.to_owned(), event.to_owned());
        state.connects.wants.borrow_mut().insert(Want { app, media, part, thread, event });
    }
}

/// `extra` of a message sent from one of the person's devices, as the app's own copy of it says it, with the file that
/// was sent: its name is the way to the original on the device it was sent from. The copy's file stays beside it, for
/// the other devices (`way`); `false` says that the app named none. `same`: the words didn't change. `first`: no
/// other version of the message came before, so the file in `before` is the sent one.
pub(super) fn keep_sent(extra: &str, before: &str, same: bool, first: bool) -> Option<String> {
    let before: Value = serde_json::from_str(before).ok()?;
    let mut extra: Value = if extra.is_empty() { json!({}) } else { serde_json::from_str(extra).ok()? };
    let (mut sent, copy) = (before["media"].clone(), extra["media"].take());
    if !sent.is_object() || extra["recalled"] == true || copy["id"] == sent["id"] {
        return None;
    }
    if copy.is_object() || !same {
        if let Some(sent) = sent.as_object_mut() {
            sent.remove("caption");
        }
    }
    if copy["caption"] == false {
        sent["caption"] = json!(false);
    }
    extra["media"] = sent;
    let copy = if copy.is_object() { copy } else { before["copy"].clone() };
    if copy.is_object() || copy == false {
        extra["copy"] = copy;
    } else if first {
        extra["copy"] = json!(false);
    }
    Some(extra.to_string())
}

/// `extra` of a message sent from one of the person's devices, with the file that the app's copy in `copied` names.
/// `changed`: the copy came as a later version, so it is also kept that it named none.
pub(super) fn with_copy(extra: &str, copied: &str, changed: bool) -> Option<String> {
    let mut extra: Value = serde_json::from_str(extra).ok()?;
    let mut copied: Value = if copied.is_empty() { json!({}) } else { serde_json::from_str(copied).ok()? };
    let copy = copied["media"].take();
    if !extra["media"].is_object() || copy["id"] == extra["media"]["id"] || !(copy.is_object() || changed) {
        return None;
    }
    extra["copy"] = if copy.is_object() { copy } else { json!(false) };
    Some(extra.to_string())
}

/// The file of a message, and whether it is shown as one sent from here. A sent one whose file isn't on this device is
/// got from the app's copy, like a received one.
pub(super) fn way<'a>(state: &State, reply: bool, twin: &str, rev: i64, extra: &'a Value) -> (&'a Value, bool) {
    let sent = &extra["media"];
    let copy = match &extra["copy"] {
        copy if copy.is_object() => copy,
        Value::Bool(false) => return (sent, reply),
        // Library 78 and before put the copy's file in place of the sent one.
        _ if !twin.is_empty() && rev > 0 => sent,
        _ => return (sent, reply),
    };
    if !reply {
        return (sent, false);
    }
    let here = state.store.transfer(sent["id"].as_str().unwrap_or("")).ok().flatten().is_some_and(|t| {
        let done = matches!(t.state, TransferState::Delivered | TransferState::Received);
        !done || state.store.sent_from(&t).is_some() || t.received_path.as_ref().is_some_and(|p| p.is_file())
    });
    if here || copy["too_big"] == true {
        (sent, true)
    } else {
        (copy, false)
    }
}

/// Where an item is shown: in the list, or in its chat, before or since the app was linked.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    Row,
    Old,
    New,
}

/// Fills in a photo, file or voice note: where it stands here, and its preview.
pub(super) fn show(state: &State, app: &super::chats::App, thread: &str, event: &str, facts: &mut ItemFacts, media: &Value, reply: bool, look: Look) {
    let id = media["id"].as_str().unwrap_or("");
    let c = state.store.connection();
    facts.kind = ItemKind::Transfer;
    let name = media["name"].as_str().unwrap_or("").to_owned();
    let mut found = None;
    if reply {
        // Sent from one of the person's devices: that file's own row says how far it is.
        if let Some(row) = item_row(&state.store, &app.peer, id) {
            let sent = state.item_facts(row);
            let (item_id, sent_at, outbox) = (facts.item_id.clone(), facts.sent_at, facts.outbox_state);
            // Why the linked app did not take it: that file's own row knows nothing of it.
            let said = facts.failure_reason.take().filter(|why| why.starts_with(failure::SAID));
            *facts = sent;
            (facts.item_id, facts.sent_at, facts.outbox_state) = (item_id, sent_at, outbox);
            facts.failure_reason = said.or(facts.failure_reason.take());
        }
    } else {
        found = held(c, &app.facts.id, id, "original");
        facts.transfer_state = Some(match &found {
            _ if here(&found).is_some() => Shown::Received,
            _ if media["too_big"] == true => Shown::Failed,
            Some(h) if h.state == "gone" => Shown::Failed,
            Some(h) if h.state == "wanted" && now() - h.ts < PATIENCE => Shown::Receiving,
            Some(h) if matches!(h.state.as_str(), "failed" | "expired") => Shown::Failed,
            _ => Shown::WaitingForYou,
        });
        // An own file from another of the person's devices is downloaded too: it was sent, whatever happens here.
        let gone = found.as_ref().is_some_and(|h| h.state == "gone");
        facts.failure_reason = (facts.transfer_state == Some(Shown::Failed))
            .then(|| match () {
                () if media["too_big"] == true => failure::TOO_BIG,
                () if gone => failure::GONE,
                () => failure::NOT_FETCHED,
            })
            .map(str::to_owned);
        if facts.transfer_state == Some(Shown::Receiving) {
            let coming = found.as_ref().and_then(|h| item_row(&state.store, &app.peer, &h.transfer));
            if let Some(t) = coming.map(|row| state.item_facts(row)) {
                facts.bytes_done = t.bytes_done;
                facts.bytes_per_second = t.bytes_per_second;
                facts.seconds_left = t.seconds_left;
                facts.waiting = t.waiting;
                facts.finishing = t.finishing;
            }
        }
        facts.local_path = here(&found);
    }
    facts.event_arguments.insert("app".to_owned(), app.facts.name.clone());
    facts.mailbox_label = None;
    facts.mailbox_commit_possible = false;
    facts.transfer_id = Some(facts.item_id.clone());
    facts.file_extension = Path::new(&name).extension().and_then(|e| e.to_str()).map(str::to_lowercase);
    #[cfg(target_os = "macos")]
    {
        facts.file_type_identifier = szfriends_helper_sys::macos::media::type_identifier(&name);
    }
    facts.file_name = Some(name);
    // One that waits for a tap is announced as larger than it is, for the versions that don't know the mark.
    let on_tap = media["on_tap"] == true;
    facts.file_size = media["size"].as_u64().filter(|size| !on_tap || *size > BY_ITSELF + 1).unwrap_or(0);
    if facts.file_size == 0 {
        // The app did not know; the file itself does.
        let path = facts.local_path.as_deref().or(facts.sent_from.as_deref());
        let size = path.and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
        facts.file_size = size.unwrap_or(0);
    }
    let cleared = found.as_ref().is_some_and(|h| h.state == CLEARED);
    // Its original comes at once: no need for a preview besides.
    let sticker = media["sticker"] == true && !cleared && !on_tap && !reply
        && look != Look::Row && facts.file_size <= STICKER;
    let coming = sticker && matches!(facts.transfer_state, Some(Shown::WaitingForYou | Shown::Receiving | Shown::Received));
    if facts.thumbnail_path.is_none() {
        let preview = match media["preview"].as_str() {
            Some(data) => inline(state, id, data),
            None if media["has_preview"] == true => {
                let small = held(c, &app.facts.id, id, "preview");
                let found = here(&small);
                if found.is_none() && look != Look::Row && !coming {
                    want(state, &app.facts.id, id, "preview", thread, event, &small);
                }
                found
            }
            None => None,
        };
        let photo = media["kind"] == "photo";
        // Without a picture here yet, its size alone keeps the place for it.
        let seen = photo || media["kind"] == "video";
        facts.thumbnail_path =
            preview.or_else(|| facts.local_path.clone().or_else(|| facts.sent_from.clone()).filter(|_| photo)).or_else(|| seen.then(String::new));
        facts.thumbnail_from_sender = facts.local_path.is_none() && facts.sent_from.is_none();
        let side = |key| media[key].as_u64().map_or(0, |n| n.min(100_000) as u32);
        (facts.thumbnail_width, facts.thumbnail_height) = (side("width"), side("height"));
        if facts.thumbnail_width == 0 || facts.thumbnail_height == 0 {
            let size = facts.thumbnail_path.as_deref().and_then(sides);
            (facts.thumbnail_width, facts.thumbnail_height) = size.unwrap_or((320, 320));
        }
    }
    let small = !on_tap && media["kind"] == "photo" && facts.file_size <= BY_ITSELF;
    let photo = small && look == Look::New && !cleared;
    if !reply
        && facts.transfer_state == Some(Shown::WaitingForYou)
        && (sticker || photo && state.linked_photo_fits(facts.file_size))
    {
        want(state, &app.facts.id, id, "original", thread, event, &found);
    }
}

/// A picture's width and height as it is seen, from its first bytes.
pub(in crate::service) fn sides(path: &str) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(256 * 1024).read_to_end(&mut bytes).ok()?;
    let two = |at: usize| Some(u32::from(*bytes.get(at)?) << 8 | u32::from(*bytes.get(at + 1)?));
    let four = |at: usize| Some(two(at)? << 16 | two(at + 2)?);
    if bytes.starts_with(b"\x89PNG") {
        return Some((four(16)?, four(20)?)).filter(|(w, h)| *w > 0 && *h > 0);
    }
    if bytes.starts_with(b"GIF8") {
        let side = |at: usize| Some(u32::from(*bytes.get(at)?) | u32::from(*bytes.get(at + 1)?) << 8);
        return Some((side(6)?, side(8)?)).filter(|(w, h)| *w > 0 && *h > 0);
    }
    if bytes.starts_with(b"RIFF") {
        return crate::service::picture_facts::read(&bytes).map(|p| (p.width, p.height));
    }
    if !bytes.starts_with(b"\xff\xd8") {
        return None;
    }
    let mut at = 2;
    let mut turned = false;
    loop {
        let marker = two(at)?;
        if marker & 0xff00 != 0xff00 {
            return None;
        }
        if matches!(marker & 0xff, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let (w, h) = (two(at + 7)?, two(at + 5)?);
            return Some(if turned { (h, w) } else { (w, h) }).filter(|(w, h)| *w > 0 && *h > 0);
        }
        if marker & 0xff == 0xe1 && bytes.get(at + 4..at + 10) == Some(b"Exif\0\0") {
            turned = on_its_side(&bytes[at + 10..]).unwrap_or(false);
        }
        at += 2 + two(at + 2)? as usize;
    }
}

/// Whether the camera noted (Exif's orientation) that the picture is seen turned by a quarter.
fn on_its_side(tiff: &[u8]) -> Option<bool> {
    let little = tiff.starts_with(b"II");
    let two = |at: usize| {
        let b = [*tiff.get(at)?, *tiff.get(at + 1)?];
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as usize)
    };
    let (low, high) = if little { (two(4)?, two(6)?) } else { (two(6)?, two(4)?) };
    let list = high << 16 | low;
    (0..two(list)?).map(|n| list + 2 + 12 * n).find(|at| two(*at) == Some(0x0112)).and_then(|at| two(at + 8)).map(|o| o >= 5)
}

/// Asks for what the screen misses, and takes what was asked for once it is offered.
pub(super) fn pass(state: &mut State) {
    let rests = std::mem::take(&mut *state.connects.rests.borrow_mut());
    for (app, thread, event) in rests {
        let _ = super::chats::act(state, &app, &thread, &event, "load", json!({}), &new_id());
    }
    let wants = std::mem::take(&mut *state.connects.wants.borrow_mut());
    let c = state.store.connection();
    let mut open: i64 = if wants.is_empty() {
        0
    } else {
        c.query_row("SELECT count(*) FROM szp_media WHERE state='wanted' AND ts>?1", [now() - 600_000], |r| r.get(0))
            .unwrap_or(0)
    };
    for want in wants {
        if open >= AT_ONCE {
            // Shown again as soon as one of these is here.
            break;
        }
        if get(state, &want, true).is_ok() {
            open += 1;
        }
    }
    if state.connects.media_seen == Some((state.store.version(), state.photo_network())) && !super::ahead::due(state) && !due(state) {
        return;
    }
    let coming: Vec<(String, String, String, String)> = state
        .store
        .connection()
        .prepare_cached("SELECT app,media,part,transfer FROM szp_media WHERE state='wanted' AND transfer<>''")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
        .unwrap_or_default();
    state.connects.copying.retain(|id, _| coming.iter().any(|(_, _, _, transfer)| transfer == id));
    for (app, media, part, transfer) in coming {
        take(state, &app, &media, &part, &transfer);
    }
    // Looked at again after a while, not at every step.
    for (_, since) in state.connects.copying.values_mut().filter(|(_, since)| now() >= since + APART) {
        *since = now();
    }
    take_answers(state);
    super::ahead::pass(state);
    state.connects.media_seen = Some((state.store.version(), state.photo_network()));
}

/// One wanted file: accepted when offered, noted once it is here.
fn take(state: &mut State, app: &str, media: &str, part: &str, transfer: &str) {
    let row = state.store.transfer(transfer).ok().flatten();
    let set = |state: &State, to: &str, path: &str| {
        let _ = state.store.connection().execute(
            "UPDATE szp_media SET state=?4,path=?5 WHERE app=?1 AND media=?2 AND part=?3",
            [app, media, part, to, path],
        );
    };
    match row.as_ref().map(|t| (t.state, t.received_path.clone())) {
        Some((_, Some(path))) if path.is_file() => set(state, "done", &path.to_string_lossy()),
        Some((TransferState::Received, _)) => set(state, "failed", ""),
        Some((TransferState::Failed | TransferState::Cancelled | TransferState::Declined, _)) => set(state, "failed", ""),
        Some((TransferState::Receiving, _)) => {
            state.store.set_publish_folder(transfer, folder(state, part, media));
        }
        _ if part == "preview" && row.as_ref().is_some_and(|t| t.size > PREVIEW) => set(state, "failed", ""),
        _ => {
            // Offered to this device, to another one of the person's, or not yet anywhere.
            state.store.set_publish_folder(transfer, folder(state, part, media));
            if let Some(connected) = elsewhere(state, transfer) {
                copy(state, transfer, connected, |state| set(state, "", ""));
            } else if !state.accept_offer(transfer, true) && row.is_none() {
                let _ = state.fetch_from_device(transfer);
            }
        }
    }
}

fn folder(state: &State, part: &str, media: &str) -> PathBuf {
    // Each in a folder of its own, so that a name can come twice.
    let kept = if part == "preview" { "thumbnails" } else { "received" };
    state.store.state_dir().join(kept).join("linked").join(media)
}

/// On the source's side: a photo or file that the person sent is taken at once.
fn take_answers(state: &mut State) {
    let coming: Vec<String> = state
        .store
        .connection()
        .prepare_cached(
            "SELECT i.extra FROM szp_items i WHERE i.kind=1 AND i.outgoing=0 AND i.extra LIKE '%\"media\":%'
            AND NOT EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread AND r.event=i.event
            AND r.kind=2 AND r.outgoing=1)",
        )
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default();
    for extra in coming {
        let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
        let id = extra["media"]["id"].as_str().unwrap_or("").to_owned();
        let offered = state.store.transfer(&id).ok().flatten().is_some_and(|t| t.state == TransferState::WaitingForYou);
        if offered {
            state.store.set_publish_folder(&id, folder(state, "original", &id));
            state.accept_offer(&id, true);
        }
    }
}

/// After a start: files on their way go where they were meant to.
pub(super) fn resume(state: &mut State) {
    let coming: Vec<(String, String, String)> = state
        .store
        .connection()
        .prepare_cached("SELECT media,part,transfer FROM szp_media WHERE state='wanted' AND transfer<>''")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    for (media, part, transfer) in coming {
        state.store.set_publish_folder(&transfer, folder(state, &part, &media));
    }
    let _ = take_answers(state);
}

/// Gets one: from the offer or the person's other device that has it, else from the app.
pub(super) fn get(state: &mut State, want: &Want, automatic: bool) -> Result<()> {
    let c = state.store.connection();
    let known = read_held(c, &want.app, &want.media, want.part).map_err(internal)?;
    if let Some(stopped) = known.as_ref().filter(|h| h.state == CLEARED) {
        if automatic {
            return Ok(());
        }
        if !stopped.transfer.is_empty() {
            finish_cancel(state, &want.app, &want.media, &stopped.transfer)?;
        }
    }
    if here(&known).is_some() {
        return Ok(());
    }
    // Asked for a moment ago, and the app over there has not answered yet: a second tap asks nothing.
    if known.as_ref().is_some_and(|h| h.state == "wanted" && h.transfer.is_empty() && now() - h.ts < ASKED) {
        return Ok(());
    }
    // It is being copied from another device already: from now on for this tap.
    if let Some(held) = known.as_ref().filter(|h| h.state == "wanted" && elsewhere(state, &h.transfer).is_some()) {
        state.connects.copying.entry(held.transfer.clone()).or_insert((None, now())).0 = Some(want.clone());
        return Ok(());
    }
    let transfer = known.as_ref().filter(|h| h.state.is_empty()).map(|h| h.transfer.clone()).unwrap_or_default();
    let still = !transfer.is_empty()
        && match state.store.transfer(&transfer).ok().flatten() {
            _ if elsewhere(state, &transfer).is_some() => {
                state.connects.copying.insert(transfer.clone(), (Some(want.clone()), now()));
                state.fetch_from_device(&transfer).is_ok()
            }
            Some(t) => matches!(t.state, TransferState::WaitingForYou | TransferState::Receiving),
            None => state.fetch_from_device(&transfer).is_ok() || state.store.adopt_synced_offer(&transfer).is_ok(),
        };
    let c = state.store.connection();
    if still {
        c.execute(
            "UPDATE szp_media SET state='wanted',ts=?4 WHERE app=?1 AND media=?2 AND part=?3",
            params![want.app, want.media, want.part, now()],
        )
        .map_err(internal)?;
        return Ok(());
    }
    ask(state, want)
}

/// Asks the source for one, whatever was sent of it before.
pub(super) fn ask(state: &mut State, want: &Want) -> Result<()> {
    let c = state.store.connection();
    let reply = new_id();
    c.execute(
        "INSERT INTO szp_media(app,media,part,state,reply,transfer,ts) VALUES(?1,?2,?3,'wanted',?4,'',?5)
        ON CONFLICT DO UPDATE SET state='wanted',path='',reply=excluded.reply,transfer='',ts=excluded.ts",
        params![want.app, want.media, want.part, reply, now()],
    )
    .map_err(internal)?;
    let more = json!({"media_id":want.media,"part":want.part});
    let result = super::chats::act(state, &want.app, &want.thread, &want.event, "fetch", more, &reply);
    if result.is_err() {
        // The action can fail after it was queued. Only a fetch with no outbox entry can be retried now.
        let token = format!("szp2.{reply}");
        let failed = state.store.connection().execute(
            "UPDATE szp_media SET state='failed' WHERE app=?1 AND media=?2 AND part=?3 AND reply=?4
             AND state='wanted' AND transfer='' AND NOT EXISTS(SELECT 1 FROM outbox WHERE client_token=?5)",
            params![want.app, want.media, want.part, reply, token],
        );
        if failed.is_ok_and(|rows| rows > 0) {
            state.changed();
        }
    }
    result
}

/// Whether another of the person's devices has the whole file of `transfer`, and if so, whether one is connected.
pub(super) fn elsewhere(state: &State, transfer: &str) -> Option<bool> {
    let file = szfriends_core::store::sync_files::sync_file(state.store.connection(), transfer).ok().flatten()?;
    let mut holders = file.holders.iter().filter(|holder| state.is_own_device(holder)).peekable();
    holders.peek()?;
    Some(holders.any(|holder| state.own_device_live_link(holder).is_some()))
}

/// Goes on with a copy from another device. When that is out of reach for too long, a tap asks the source, and what
/// came ahead is given `back`: `ahead` decides anew.
fn copy(state: &mut State, transfer: &str, connected: bool, back: impl Fn(&State)) {
    if let Some((want, since)) = state.connects.copying.get_mut(transfer) {
        if connected {
            *since = now();
        } else if now() >= *since + APART {
            let want = want.take();
            state.connects.copying.remove(transfer);
            state.cancel_fetch_from_device(transfer);
            match want {
                Some(want) => drop(ask(state, &want)),
                None => back(state),
            }
            return;
        }
    }
    if !connected {
        // Begun before the app was started anew.
        state.connects.copying.entry(transfer.to_owned()).or_insert((None, now()));
    }
    if !state.devices.engine.is_file_requested(&state.store, transfer) {
        let _ = state.fetch_from_device(transfer);
    }
}

/// One that another of the person's devices asked for and has now is copied from there (`take`). A friend's offer goes
/// to one device: with two that take it, the second would never get the end of it.
pub(super) fn copies(state: &mut State, want: &Want, transfer: &str) {
    let sql = "UPDATE szp_media SET state='wanted',ts=?4 WHERE app=?1 AND media=?2 AND part=?3 AND state=''";
    let c = state.store.connection();
    if c.execute(sql, params![want.app, want.media, want.part, now()]).is_ok_and(|rows| rows > 0) {
        state.connects.copying.insert(transfer.to_owned(), (None, now()));
    }
}

/// Whether a copy may have lost the device it comes from (`copy`).
pub(super) fn due(state: &State) -> bool {
    state.connects.copying.values().any(|(_, since)| now() >= since + APART)
}

pub(super) fn new_id() -> String {
    let mut bytes = [0u8; 16];
    szfriends_crypto::random_bytes(&mut bytes);
    hex(&bytes)
}

/// Stops getting one.
pub(super) fn stop(state: &mut State, app: &str, media: &str) -> Result<()> {
    let known = read_held(state.store.connection(), app, media, "original")
        .map_err(internal)?.filter(|h| h.state == "wanted");
    let Some(known) = known else { return Err(IntentError::new("stale")) };
    state.store.connection().execute(
        "UPDATE szp_media SET state=?3,path='' WHERE app=?1 AND media=?2 AND part='original'",
        params![app, media, CLEARED],
    ).map_err(internal)?;
    state.connects.wants.borrow_mut().retain(|want| {
        want.app != app || want.media != media || want.part != "original"
    });
    state.changed();
    if known.transfer.is_empty() {
        return Ok(());
    }
    let result = finish_cancel(state, app, media, &known.transfer);
    if result.is_err() {
        state.connects.cancel_retry = Some(std::time::Instant::now() + CANCEL_RETRY);
    }
    result
}

/// The cleared row keeps the assigned transfer until both its transport and any own-device request stop.
fn finish_cancel(state: &mut State, app: &str, media: &str, transfer: &str) -> Result<()> {
    if state.devices.engine.file_requested(&state.store, transfer).map_err(internal)? {
        state.devices.engine.cancel_file_request(&state.store, transfer).map_err(internal)?;
        state.pull_not_wanted(transfer);
        state.pump_sync();
    }
    let active = |state: &State| {
        state.store.transfer(transfer).map(|row| row.is_some_and(|row| {
            !row.outgoing && matches!(row.state, TransferState::WaitingForYou | TransferState::Receiving)
        })).map_err(internal)
    };
    if active(state)? {
        // The generic intent first stops a pending acceptance or Get Again and returns.
        // Settle those here so the intent also stops the assigned direct transport.
        state.cancel_again(transfer);
        state.accepting.remove(transfer);
        state.act(0, Intent::CancelTransfer { transfer_id: transfer.to_owned() })?;
        if active(state)? {
            return Err(IntentError::new("internal"));
        }
    }
    state.store.connection().execute(
        "UPDATE szp_media SET transfer='' WHERE app=?1 AND media=?2 AND part='original' AND state=?3 AND transfer=?4",
        params![app, media, CLEARED, transfer],
    ).map_err(internal)?;
    Ok(())
}

/// Retry transport cancellation even when no chat client is attached.
pub(super) fn retry_cancellations(state: &mut State) {
    if state.connects.cancel_retry.is_some_and(|at| std::time::Instant::now() >= at) {
        finish_cancellations(state);
    }
}

/// Reconcile a cancellation left between the durable request and transport cleanup.
pub(super) fn finish_cancellations(state: &mut State) {
    let pending = state.store.connection()
        .prepare_cached("SELECT app,media,transfer FROM szp_media WHERE state=?1 AND part='original' AND transfer<>''")
        .and_then(|mut q| q.query_map([CLEARED], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<(String, String, String)>>>());
    let mut retry = pending.is_err();
    for (app, media, transfer) in pending.unwrap_or_default() {
        retry |= finish_cancel(state, &app, &media, &transfer).is_err();
    }
    state.connects.cancel_retry = retry.then(|| std::time::Instant::now() + CANCEL_RETRY);
}

/// The transfer that answers `reply`, when two devices asked for the same file and its row has the other one's ID.
fn asked_twice(c: &Connection, peer: &str, reply: &str) -> Option<String> {
    let sql = "SELECT x.app,x.data FROM szp_actions x JOIN szp_apps a ON a.app=x.app
        WHERE a.peer=?1 AND x.reply=?2 AND x.outgoing=0 AND x.action='fetch' AND x.result='sent'";
    let (app, data): (String, String) = c.query_row(sql, [peer, reply], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
    let data: Value = serde_json::from_str(&data).ok()?;
    held(c, &app, data["media_id"].as_str()?, data["part"].as_str()?).map(|held| held.transfer).filter(|t| !t.is_empty())
}

/// The source's own calls about files.
pub(super) fn source_call(state: &mut State, kind: &str, req: &Value) -> Answer {
    let peer = field(req, "peer_id", 256)?.to_owned();
    let reply = token(req, "reply_id")?;
    let c = state.store.connection();
    let sent: Option<String> = c
        .query_row(
            "SELECT m.transfer FROM szp_media m JOIN szp_apps a ON a.app=m.app WHERE a.peer=?1 AND m.reply=?2",
            [&peer, &reply],
            |r| r.get(0),
        )
        .optional()
        .map_err(internal)?;
    match kind {
        "plugin_media_state" => {
            let transfer = match sent {
                Some(transfer) => transfer,
                None => asked_twice(c, &peer, &reply).ok_or_else(|| IntentError::new("not_found"))?,
            };
            let state = match state.store.transfer(&transfer).ok().flatten().map(|t| t.state) {
                Some(TransferState::Delivered) => "done",
                Some(TransferState::Failed | TransferState::Declined | TransferState::Cancelled) | None => "failed",
                Some(_) => "sending",
            };
            Ok(json!({"state":state}))
        }
        "plugin_media_done" => {
            let extra: String = c
                .query_row(
                    "SELECT i.extra FROM szp_items i JOIN szp_apps a ON a.app=i.app
                    WHERE a.peer=?1 AND i.kind=1 AND i.outgoing=0 AND i.event=?2",
                    [&peer, &reply],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?
                .ok_or_else(|| IntentError::new("not_found"))?;
            let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
            let path = state.store.transfer(extra["media"]["id"].as_str().unwrap_or("")).ok().flatten();
            if let Some(path) = path.and_then(|t| t.received_path) {
                forget(state, &path);
            }
            Ok(json!({}))
        }
        "plugin_media_send" => {
            let source = ident(req, "source")?.to_owned();
            let media = more::picture_id(&req["media_id"]).ok_or_else(invalid)?.to_owned();
            let part = req["part"].as_str().filter(|p| ["original", "preview"].contains(p)).ok_or_else(invalid)?;
            if sent.is_some() {
                return Ok(json!({}));
            }
            let app = app_id(&peer, &source);
            let asked: Option<(String, String)> = c
                .query_row(
                    "SELECT thread,event FROM szp_actions WHERE app=?1 AND reply=?2 AND outgoing=0 AND action='fetch'",
                    [&app, &reply],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(internal)?;
            let (thread, event) = asked.ok_or_else(|| IntentError::field("not_found", "reply_id"))?;
            let name: Option<String> = c
                .query_row(
                    "SELECT extra FROM szp_items WHERE app=?1 AND thread=?2 AND event=?3 AND kind=0 AND outgoing=1",
                    [&app, &thread, &event],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(internal)?
                .and_then(|extra| serde_json::from_str::<Value>(&extra).ok())
                .filter(|extra| extra["media"]["id"] == media.as_str() && part == "original")
                .and_then(|extra| extra["media"]["name"].as_str().map(str::to_owned));
            let path = PathBuf::from(req["path"].as_str().ok_or_else(invalid)?);
            let transfer = state.offer_file(&peer, &path, name.as_deref(), None)?;
            let meta = json!({"kind":"media","source":source,"thread_id":thread,"event_id":event,"media_id":media,
                "part":part,"reply_id":reply,"transfer":transfer,"timestamp_ms":now()});
            state.send_text(&peer, format!("File{MARK}{meta}"), format!("szp2.media.{reply}"))?;
            sync(state.store.connection())?;
            Ok(json!({}))
        }
        _ => Err(invalid()),
    }
}

/// A file of ours that nobody needs any more, with the folder made for it.
pub(super) fn forget(state: &State, path: &Path) {
    let root = state.store.state_dir();
    let inside = ["received", "thumbnails"].iter().any(|kept| path.starts_with(root.join(kept).join("linked")));
    if inside && !path.components().any(|part| part == std::path::Component::ParentDir) {
        let _ = std::fs::remove_file(path);
        if let Some(folder) = path.parent() {
            let _ = std::fs::remove_dir(folder);
        }
    }
}
