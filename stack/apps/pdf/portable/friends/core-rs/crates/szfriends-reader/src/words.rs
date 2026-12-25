//! The words of a notification, the same ones the app's own notifications have (`presentation/notifications.rs`).
use crate::{Book, Key, Letter, Person};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use szfriends_identity::identity::verify;
use szfriends_wire::{tag, Frame, FrameType};

const LONGEST: usize = 400;
const NEW: &str = "New message";
const SEE: &str = "Open SZ Chat to see what’s new";
/// `store/groups/files.rs`
const UPDATE: &str = "To receive files in groups, update SZ Chat on all your devices.";
const LINKED: &str = "\nSZP2 ";
const POST_DOMAIN: &str = "SZFriends group post v2\0";
const VOUCH_DOMAIN: &str = "SZFriends group device v1\0";
/// `store::calls::KIND`
const CALL: u8 = 4;
const VOUCHES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    Message,
    Group,
    File,
    Linked,
    Request,
    App,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Words {
    pub kind: Said,
    /// The conversation it opens, as the app's own notifications name it.
    pub chat: String,
    /// The chat's name.
    pub title: String,
    /// Who wrote, where several people do.
    pub sender: Option<String>,
    pub body: String,
    /// The message's ID at the end of the key that the app's own notification for it has. None: only the push names it.
    pub id: Option<String>,
    /// One can answer from the notification.
    pub reply: bool,
}

pub(crate) fn only_who(person: &Person) -> Words {
    Words {
        kind: Said::Message,
        chat: person.chat.clone(),
        title: person.name.clone(),
        sender: None,
        body: NEW.into(),
        id: None,
        reply: true,
    }
}

pub(crate) fn of(book: &Book, me: &Key, person: &Person, letter: &Letter) -> Option<Words> {
    let frame = &letter.frame;
    let id = hex::encode(frame.get(tag::ID)?);
    match frame.frame_type {
        FrameType::Offer => Some(Words {
            kind: Said::File,
            body: file(book, person, frame)?,
            id: Some(id),
            reply: false,
            ..only_who(person)
        }),
        FrameType::Message if frame.get(tag::CHANGE).is_some() => {
            // A call that never rang there (`store/calls.rs`); the only change that is news.
            let head = frame.get(tag::CHANGE).filter(|head| head[0] == CALL)?;
            let video = frame.text(tag::TEXT).is_some_and(|words| words.split(' ').any(|word| word == "video"));
            let body = if video { "Missed video call" } else { "Missed voice call" };
            // As `store::calls::missed_item`.
            let item = Sha256::digest(format!("missed\0{}", hex::encode(&head[1..17])).as_bytes());
            Some(Words { body: body.into(), id: Some(hex::encode(&item[..16])), reply: false, ..only_who(person) })
        }
        FrameType::Message => match frame.get(tag::GROUP) {
            Some(event) => group(book, me, person, &serde_json::from_slice(event).ok()?, id),
            None => {
                let text = frame.text(tag::TEXT)?;
                if let Some((visible, record)) = text.rsplit_once(LINKED) {
                    if let Ok(mut record) = serde_json::from_str::<Value>(record) {
                        if record["source"].is_string() {
                            // Its words stand before the record, after a line with the names.
                            if record["kind"] == "event" || !record["text"].is_string() {
                                record["text"] = visible.split_once('\n').map_or("", |(_, words)| words).into();
                            }
                            return linked(book, person, &record, id);
                        }
                    }
                }
                let body = if book.preview { shown(own_words(text)) } else { NEW.into() };
                Some(Words { body, id: Some(id), ..only_who(person) })
            }
        },
        _ => None,
    }
}

fn file(book: &Book, person: &Person, frame: &Frame) -> Option<String> {
    let who = &person.name;
    if !book.preview {
        let what = if person.auto_accept { "sent a file" } else { "wants to send you a file" };
        return Some(format!("{who} {what}"));
    }
    if let Some(words) = frame.text(tag::TEXT).and_then(words_with_file) {
        return Some(format!("📎 {}", shown(words)));
    }
    let name = frame.text(tag::NAME)?;
    let lower = name.to_lowercase();
    let ending = lower.rsplit_once('.').map_or("", |(_, ending)| ending);
    // `presentation/previews.rs`
    let voice = lower.strip_prefix("voice").and_then(|rest| rest.strip_suffix(".m4a"));
    let counted = |m: &str| m.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '_' | ' ' | '(' | ')'));
    let what = match ending {
        _ if voice.is_some_and(counted) => "a voice message",
        "gif" | "jpeg" | "jpg" | "png" | "webp" if sticker(&lower) => "a sticker",
        "avif" | "bmp" | "gif" | "heic" | "heif" | "jpeg" | "jpg" | "png" | "tiff" | "webp" => "a photo",
        "3gp" | "avi" | "m4v" | "mkv" | "mov" | "mp4" | "mpeg" | "mpg" | "webm" => "a video",
        _ => "",
    };
    Some(match what {
        "" if person.auto_accept => format!("{who} sent {name}"),
        "" => format!("{who} wants to send you {name}"),
        what => format!("{who} sent {what}"),
    })
}

/// `store/stickers.rs`, `sides`
fn sticker(name: &str) -> bool {
    let sides = name.strip_prefix("sticker-").and_then(|rest| rest.rsplit_once('.')?.0.split_once('x'));
    let side = |text: &str| !text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit());
    sides.is_some_and(|(width, height)| side(width) && side(height))
}

fn group(book: &Book, me: &Key, person: &Person, event: &Value, id: String) -> Option<Words> {
    let gid = event[2].as_str()?;
    let group = book.groups.iter().find(|g| g.id == gid && g.from.contains(&person.chat))?;
    let (sender, text, id) = match (event[0].as_i64()?, event[1].as_str()?) {
        (1, "text") if !group.owned => (person.name.clone(), event[3].as_str()?, id),
        (2, "text") if group.owned => post(book, me, person, group.mine, event)?,
        (2, "file") if group.owned && event[3][2] == event[2] && event[3][1] == "text" => {
            let (sender, text, id) = post(book, me, person, group.mine, &event[3])?;
            (sender, of_file(text), id)
        }
        _ => return None,
    };
    let body = if book.preview { shown(own_words(text)) } else { NEW.into() };
    Some(Words {
        kind: Said::Group,
        chat: format!("group:{gid}"),
        title: group.title.clone(),
        sender: book.preview.then_some(sender),
        body,
        id: Some(id),
        reply: true,
    })
}

/// A post of a group with an owner: the author's name here, the words and the message's ID, when that author signed it.
/// In the person's own group (`mine`) it comes from its author, in another one its owner passed it on.
fn post<'e>(book: &Book, me: &Key, from: &Person, mine: bool, event: &'e Value) -> Option<(String, &'e str, String)> {
    let all = event.as_array()?;
    let named = bytes::<32>(all.get(4)?)?;
    let signature = bytes::<64>(all.get(7)?)?;
    let mut signed = all[..7].to_vec();
    let by = match all.len() {
        8 => named,
        10 => {
            signed.push(all[8].clone());
            bytes::<32>(&all[8])?
        }
        _ => return None,
    };
    let good = verify(&signature, Value::Array(signed).to_string().as_bytes(), POST_DOMAIN, &by)
        && (all.len() == 8 || by != named && vouched(&named, by, &all[9]));
    if !good {
        return None;
    }
    let friend = book.people.iter().find(|p| p.root == named || p.devices.iter().any(|d| d.device == named));
    // A device that a friend removed speaks for them no more. The person's own words are no news.
    if named == *me || book.own.contains(&named) || friend.is_some_and(|p| p.devices.iter().all(|d| d.device != by)) {
        return None;
    }
    if mine && friend.is_none_or(|p| p.root != from.root) {
        return None;
    }
    let name = friend.map(|p| p.name.as_str()).or_else(|| all[5].as_str())?;
    Some((name.to_owned(), all[6].as_str()?, all[3].as_str()?.to_owned()))
}

/// Whether a chain of the person's devices, each spoken for by the one before, leads from `named` to `device`.
fn vouched(named: &Key, device: Key, proof: &Value) -> bool {
    let mut at = device;
    for link in proof.as_array().filter(|p| p.len() <= VOUCHES).into_iter().flatten() {
        let (Some(of), Some(signer), Some(signature)) =
            (bytes::<32>(&link[0]), bytes::<32>(&link[1]), bytes::<64>(&link[2]))
        else {
            return false;
        };
        let words = [named.as_slice(), &at].concat();
        if at == *named || of != at || !verify(&signature, &words, VOUCH_DOMAIN, &signer) {
            return false;
        }
        at = signer;
    }
    at == *named
}

fn bytes<const N: usize>(value: &Value) -> Option<[u8; N]> {
    hex::decode(value.as_str()?).ok()?.try_into().ok()
}

fn linked(book: &Book, person: &Person, record: &Value, id: String) -> Option<Words> {
    let source = record["source"].as_str()?;
    let app = hex::encode(Sha256::digest(format!("szp2\0{}\0{source}", person.chat).as_bytes()));
    let app = book.apps.iter().find(|a| a.id == app && a.peer == person.chat)?;
    let is = |flag: &str| record[flag] == true;
    match record["kind"].as_str()? {
        "event" if ["from_me", "history", "update", "notice"].into_iter().any(is) => None,
        "event" => {
            let chat = format!("app:{}:{}", app.id, record["thread_id"].as_str()?);
            // Their name as the app shows it here. A new chat has the one it came with.
            let known = book.linked.iter().find(|c| c.chat == chat);
            let reply = known.map_or(record["can_reply"] == true, |c| c.reply);
            let title = known.map(|c| c.title.as_str()).or_else(|| record["thread"].as_str())?.to_owned();
            let sender = record["sender"].as_str().filter(|s| book.preview && record["group"] == true && !s.is_empty());
            let body = if book.preview { shown(&linked_words(record)) } else { NEW.into() };
            Some(Words { kind: Said::Linked, chat, title, sender: sender.map(str::to_owned), body, id: Some(id), reply })
        }
        "request" if record["state"] == "waiting" => {
            let chat = format!("request:{}:{}", app.id, record["event_id"].as_str()?);
            let body = format!("Wants to add you on {}", app.name);
            let title = shown(record["name"].as_str()?);
            Some(Words { kind: Said::Request, title, sender: None, body, id: Some(chat.clone()), chat, reply: false })
        }
        "app" if is("alert") => {
            let chat = format!("needs:{}", app.id);
            Some(Words { kind: Said::App, title: app.name.clone(), sender: None, body: SEE.into(), id: None, chat, reply: false })
        }
        _ => None,
    }
}

/// `linked_said` and `card::words`: what a message of a linked app says in a line.
fn linked_words(record: &Value) -> String {
    let text = record["text"].as_str().unwrap_or("");
    let of = |kind: &str| match kind {
        "photo" => "Photo",
        "video" => "Video",
        "voice" => "Voice message",
        "sticker" => "Sticker",
        _ => "",
    };
    let media = &record["media"];
    if media.is_object() && media["caption"] == false {
        let kind = if media["sticker"] == true { "sticker" } else { media["kind"].as_str().unwrap_or("") };
        let said = of(kind);
        return if said.is_empty() { media["name"].as_str().unwrap_or(text) } else { said }.to_owned();
    }
    let text = match record["quote"].is_object() {
        true => text.split_once("\n\n").map_or(text, |(_, body)| body),
        false => own_words(text),
    };
    match text {
        "[Photo]" => "Photo",
        "[Video]" => "Video",
        "[Voice message]" | "[Voice]" => "Voice message",
        "[Sticker]" => "Sticker",
        "[File]" => "File",
        _ => ["[File] ", "[Link] "].iter().find_map(|mark| text.strip_prefix(mark)).unwrap_or(text),
    }
    .to_owned()
}

/// Without the lines it answers (`store/quotes.rs`).
fn own_words(text: &str) -> &str {
    let Some((quote, body)) = text.split_once("\n\n") else { return text };
    let mut lines = quote.lines().map(|l| l.strip_prefix('>'));
    let quoted = lines.clone().all(|l| l.is_some()) && lines.any(|l| l.is_some_and(|l| !l.trim().is_empty()));
    if quoted && !body.trim().is_empty() {
        body
    } else {
        text
    }
}

/// `store::quotes::words_with_file`
fn words_with_file(text: &str) -> Option<&str> {
    let own = own_words(text);
    let only_quote = own.len() == text.len() && own.trim().lines().all(|line| line.starts_with('>'));
    (!only_quote).then_some(own)
}

/// A file's post in a group: its own words, else what it is, without the line for apps that cannot take files there.
fn of_file(text: &str) -> &str {
    let Some(line) = text.strip_suffix(UPDATE) else { return text };
    let line = line.trim_end();
    let (said, label) = line.rsplit_once("\n\n").unwrap_or(("", line));
    words_with_file(said).unwrap_or(label.strip_suffix('.').unwrap_or(label))
}

/// Mentions as the names in them, and no longer than a notification has room for.
fn shown(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("](szfriends:") {
        let (before, after) = rest.split_at(at);
        let (Some(open), Some(close)) = (before.rfind('['), after.find(')')) else { break };
        plain.push_str(&before[..open]);
        plain.extend(before[open + 1..].chars().filter(|c| *c != '\\'));
        rest = &after[close + 1..];
    }
    plain.push_str(rest);
    let plain = plain.trim();
    match plain.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &plain[..end]),
        None => plain.to_owned(),
    }
}
