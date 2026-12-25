//! A link, a mini app, a place or a contact that someone shared, shown as a card. All of it was written by the source,
//! so all of it is checked here, whatever the source's side checked: the web address is https at a name of the public
//! net, and a link into the app has the one scheme the app gave for itself. This library opens neither and asks nothing
//! of them; the picture came with the message or comes from the source.
use super::chats::App;
use super::media::Look;
use super::*;
use szfriends_core::presentation::{linked_kind, SnapshotBuilder};

const KINDS: [&str; 6] = ["link", "app", "place", "contact", "record", "other"];
const ADDRESS: usize = 2048;
/// A card's picture is small. One that says it is larger could fill the memory of whoever draws it.
const SIDE: u32 = 1024;
/// The app has this long to find a card's address.
const ASKED: i64 = 120_000;
/// Schemes that belong to the system, the web or a kind of app, never to one linked app: with these, a tap would call,
/// pay, install, open a file, or connect something here. The same list is in the bridge and in PROTOCOL.md.
const NEVER: &str =
    "about addressbook afp aim applescript bitcoin blob callto calshow cid content data dav davs dict ed2k \
    ethereum facetime feed file filesystem ftp ftps geo git help http https im intent itms jar javascript ldap \
    ldaps lightning magnet mailto maps market message mms mmsto nfs openvpn otpauth package prefs rdp resource \
    rtsp shortcuts sip sips smb sms smsto ssh svn szchat szfriends tel telnet telprompt upi vbscript view-source \
    vnc webcal wifi wireguard workflow ws wss xmpp ymsgr";
/// And all that begin with one of these.
const FAMILIES: &str = "android app- chrome com.apple edge facetime- itms- macappstore moz- ms- otpauth- safari- x-";

fn letters(v: &Value) -> Option<&str> {
    let fits = |s: &&str| s.len() <= ADDRESS && s.bytes().all(|b| b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b));
    v.as_str().filter(fits)
}

/// The server that an https address leads to, as the person has to see it. `None`: not an address a card may have.
fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let place = rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())].to_ascii_lowercase();
    let (name, port) = place.split_once(':').map_or((place.as_str(), None), |(name, port)| (name, Some(port)));
    let digits = |p: &str| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    let part = |p: &str| {
        (1..=63).contains(&p.len())
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && !p.starts_with('-')
            && !p.ends_with('-')
    };
    let (_, last) = name.rsplit_once('.')?;
    let public = last.starts_with(|c: char| c.is_ascii_lowercase())
        && !["arpa", "home", "internal", "lan", "local", "localhost"].contains(&last);
    (name.len() <= 253 && name.split('.').all(part) && public && port.is_none_or(digits)).then_some(place)
}

/// The scheme an app gives for itself, if it may have that one.
pub(super) fn scheme(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        (2..=32).contains(&s.len())
            && s.starts_with(|c: char| c.is_ascii_lowercase())
            && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+.-".contains(&b))
            && !NEVER.split(' ').any(|n| n == *s)
            && !FAMILIES.split(' ').any(|f| s.starts_with(f))
    })
}
/// A link into the app whose scheme is `own`. `#Intent;` is how Android writes a call of any part of any app.
fn into_app<'a>(v: &'a Value, own: &str) -> Option<&'a str> {
    let link = letters(v)?;
    let (scheme, rest) = link.split_once(':')?;
    (!own.is_empty() && scheme == own && !rest.is_empty() && !link.to_ascii_lowercase().contains("#intent;"))
        .then_some(link)
}

/// The checked card of an event.
pub(super) fn take(v: &Value) -> Option<Value> {
    let kind = v["kind"].as_str().map(|k| if KINDS.contains(&k) { k } else { "other" })?;
    let mut out = json!({"kind":kind,"title":more::line(v, "title", 200)?});
    for (key, most) in [("description", 500), ("site", 80)] {
        if let Some(text) = more::line(v, key, most) {
            out[key] = json!(text);
        }
    }
    if let Some(url) = letters(&v["url"]).filter(|url| host(url).is_some()) {
        out["url"] = json!(url);
    }
    if let Some(link) = letters(&v["open"]) {
        out["open"] = json!(link); // against the app's scheme when it is shown: that may come later
    }
    if let Some(id) = more::picture_id(&v["id"]) {
        if let Some(data) = v["preview"].as_str().filter(|d| !d.is_empty() && d.len() <= more::PREVIEW) {
            out["id"] = json!(id);
            out["preview"] = json!(data);
        } else if v["has_preview"] == true || v["preview"].is_string() {
            out["id"] = json!(id);
            out["has_preview"] = json!(true);
        }
    }
    if v["resolve"] == true {
        out["resolve"] = json!(true);
    }
    if v["caption"] == false {
        out["caption"] = json!(false);
    } else if let Some(words) = more::line(v, "caption", ADDRESS) {
        out["caption"] = json!(words);
    }
    Some(out)
}

/// What a message says in a line: its words, or what it is where `text` only stands in for that.
pub(super) fn words(extra: &Value, text: &str) -> String {
    let (card, media) = (&extra["card"], &extra["media"]);
    if let Some(title) = card["title"].as_str().filter(|_| !card["caption"].is_null()) {
        return title.to_owned();
    }
    if media["caption"] == false {
        let kind = if media["sticker"] == true { "sticker" } else { media["kind"].as_str().unwrap_or("") };
        return linked_kind(kind).or_else(|| media["name"].as_str().map(str::to_owned)).unwrap_or_default();
    }
    unmarked(text)
}

/// The name of a file, where the chat shows it: a photo, a video or a voice message has none a reader knows.
pub(super) fn file_name(media: &Value) -> Option<&str> {
    let kind = media["kind"].as_str().unwrap_or("");
    media["name"].as_str().filter(|_| media["sticker"] != true && linked_kind(kind).is_none())
}

/// Bridges from before wrote what has no words in brackets, and such messages stay in the history.
pub(super) fn unmarked(text: &str) -> String {
    let kind = match text {
        "[Photo]" => "photo",
        "[Video]" => "video",
        "[Voice message]" | "[Voice]" => "voice",
        "[Sticker]" => "sticker",
        "[File]" => return "File".to_owned(),
        _ => return ["[File] ", "[Link] "].iter().find_map(|mark| text.strip_prefix(mark)).unwrap_or(text).to_owned(),
    };
    linked_kind(kind).unwrap_or_else(|| text.to_owned())
}

/// The name its small picture has among the files here.
pub(super) fn picture_name(app: &str, id: &str) -> String {
    format!("{}-{id}", &app[..16])
}

/// `null`: it has none. `path` is empty while it is not here yet.
fn picture(state: &State, app: &str, thread: &str, event: &str, card: &Value) -> Value {
    let Some(id) = card["id"].as_str() else { return Value::Null };
    let path = match card["preview"].as_str() {
        Some(data) => media::inline(state, &picture_name(app, id), data),
        None => {
            let held = media::held(state.store.connection(), app, id, "preview");
            let found = media::here(&held);
            if found.is_none() {
                media::want(state, app, id, "preview", thread, event, &held);
                if held.is_none_or(|h| matches!(h.state.as_str(), "" | "wanted")) {
                    return json!({"path":"","width":0,"height":0});
                }
            }
            found
        }
    };
    let Some(path) = path else { return Value::Null };
    match media::sides(&path).filter(|(w, h)| *w <= SIDE && *h <= SIDE) {
        Some((width, height)) => json!({"path":path,"width":width,"height":height}),
        None => Value::Null,
    }
}

fn leads(app: &App, card: &Value) -> bool {
    card["url"].is_string() || into_app(&card["open"], &app.facts.scheme).is_some()
}

#[derive(PartialEq)]
enum Asked {
    Never,
    Now(i64),
    Failed,
    /// The app looked, and there is no address.
    None,
}
fn asked(state: &State, app: &str, thread: &str, event: &str) -> Asked {
    let last: Option<(String, i64)> = state
        .store
        .connection()
        .query_row(
            "SELECT result,ts FROM szp_actions WHERE app=?1 AND thread=?2 AND event=?3 AND action='resolve' AND outgoing=1
            ORDER BY ts DESC,seq DESC LIMIT 1",
            [app, thread, event],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    match last {
        None => Asked::Never,
        Some((result, at)) if result.is_empty() && now() - at <= ASKED => Asked::Now(at + ASKED),
        Some((result, _)) if matches!(result.as_str(), "" | "failed" | "expired") => Asked::Failed,
        Some(_) => Asked::None,
    }
}

/// The item's `card`, and whether its address can be asked for.
pub(super) fn show(
    state: &State,
    builder: &SnapshotBuilder,
    app: &App,
    thread: &str,
    event: &str,
    extra: &Value,
    text: &str,
    look: Look,
) -> (Value, bool) {
    let (id, name) = (app.facts.id.as_str(), app.facts.name.as_str());
    let card = &extra["card"];
    let caption = match &card["caption"] {
        Value::Null => json!(text),
        Value::String(address) if look != Look::Row => json!(address),
        _ => Value::Null,
    };
    let mut out = json!({"kind":card["kind"],"title":card["title"],"description":card["description"],
        "site":card["site"],"caption":caption});
    if look == Look::Row {
        return (out, false);
    }
    out["picture"] = picture(state, id, thread, event, card);
    out["url"] = card["url"].clone();
    out["host"] = json!(card["url"].as_str().and_then(host));
    out["open"] = into_app(&card["open"], &app.facts.scheme).map_or(Value::Null, |link| {
        // Nothing after the scheme: it starts the app, and does not show what this is about.
        let starts = link.split_once(':').is_some_and(|(_, rest)| rest.chars().all(|c| c == '/'));
        let label = builder.linked_card(if starts { "open.app" } else { "open" }, name);
        json!({"url":link,"label":label,"failed":builder.linked_card("open.failed", name)})
    });
    (out["state"], out["note"]) = (Value::Null, Value::Null);
    if card["resolve"] != true || leads(app, card) {
        return (out, false);
    }
    let (said, ask) = match asked(state, id, thread, event) {
        Asked::Never => return (out, true),
        Asked::Now(until) => {
            let mut due = state.connects.due.borrow_mut();
            *due = Some(due.map_or(until, |d| d.min(until)));
            ("asking", false)
        }
        Asked::Failed => ("failed", true),
        Asked::None => ("none", false),
    };
    out["state"] = json!(said);
    out["note"] = json!(builder.linked_card(said, name));
    (out, ask)
}

/// Whether the app is to be asked now for the address of the card in `extra`. An error: there is nothing to ask for.
pub(super) fn ask(state: &State, app: &App, thread: &str, event: &str, extra: &Value) -> Result<bool> {
    let card = &extra["card"];
    if card["resolve"] != true || leads(app, card) {
        return Err(IntentError::new("stale"));
    }
    match asked(state, &app.facts.id, thread, event) {
        Asked::None => Err(IntentError::new("unavailable")),
        Asked::Now(_) => Ok(false),
        Asked::Never | Asked::Failed => Ok(true),
    }
}
