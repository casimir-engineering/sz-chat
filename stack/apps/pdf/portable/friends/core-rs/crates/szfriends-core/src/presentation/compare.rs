//! "Is this really Ada?": the person's own code as others scan it, what a scan found, and the page with three words.

use std::sync::OnceLock;

use serde_json::{json, Map, Value};

use super::facts::PersonFacts;
use super::qrcodegen::{Mask, QrCode, QrCodeEcc, Version};
use super::strings::{Strings, Values};
use super::SnapshotBuilder;

/// The app's word for it, and the helper's.
pub const COMPARE: &str = "compare";

/// What stands behind the username in a contact code, where readers skip it: a mark, the version, whose keys
/// (`crypto::code::contact_digest`) and the secret of the page it is shown on.
const MARK: [u8; 3] = [b'S', b'Z', 1];
const BEHIND: usize = 3 + 32 + 16;
/// Data bytes of the versions 1 to 9 with error correction M (ISO/IEC 18004, table 7).
const ROOM: [usize; 9] = [16, 28, 44, 64, 86, 108, 124, 154, 182];

/// A person's own code: the username for every reader, and behind it, for this app, who it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactCode {
    pub digest: [u8; 32],
    pub secret: [u8; 16],
}

impl ContactCode {
    /// The code's squares, `size` a side, dark ones as 1, row by row, eight to a byte.
    pub fn draw(&self, friends_id: &str) -> Option<(i32, Vec<u8>)> {
        let id = friends_id.as_bytes();
        // Version 9 and below: 4 bits "bytes follow", 8 bits how many, the bytes, 4 bits "the end".
        let used = id.len() + 2 + BEHIND;
        let version = ROOM.iter().position(|room| *room >= used)?;
        let mut nibbles = vec![4, id.len() as u8 >> 4, id.len() as u8 & 15];
        nibbles.extend(id.iter().flat_map(|b| [b >> 4, b & 15]));
        nibbles.push(0);
        let mut data: Vec<u8> = nibbles.chunks(2).map(|n| n[0] << 4 | n[1]).collect();
        data.extend(MARK);
        data.extend(self.digest);
        data.extend(self.secret);
        data.extend([0xEC, 0x11].iter().cycle().take(ROOM[version] - data.len()));
        let code = QrCode::encode_codewords(Version::new(version as u8 + 1), QrCodeEcc::Medium, &data, None::<Mask>);
        let size = code.size();
        let mut squares = vec![0u8; (size * size) as usize / 8 + 1];
        for (at, (x, y)) in (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).enumerate() {
            if code.get_module(x, y) {
                squares[at / 8] |= 0x80 >> (at % 8);
            }
        }
        Some((size, squares))
    }

    /// From a reader's raw data bytes. None when nothing of ours is behind the username it read.
    pub fn read(raw: &[u8], friends_id: &str) -> Option<Self> {
        let id = friends_id.as_bytes();
        let nibble = |at: usize| raw.get(at / 2).map(|b| if at % 2 == 0 { b >> 4 } else { b & 15 });
        let byte = |at: usize| Some(nibble(at)? << 4 | nibble(at + 1)?);
        let written = nibble(0)? == 4
            && usize::from(byte(1)?) == id.len()
            && id.iter().enumerate().all(|(i, b)| byte(3 + 2 * i) == Some(*b))
            && nibble(3 + 2 * id.len())? == 0;
        let behind = raw.get(id.len() + 2..id.len() + 2 + BEHIND).filter(|_| written)?;
        let rest = behind.strip_prefix(&MARK)?;
        Some(Self { digest: rest[..32].try_into().ok()?, secret: rest[32..].try_into().ok()? })
    }
}

/// The 64 pictures of the Matrix specification with their names in many languages (Apache-2.0, `sas-emoji.json`), in
/// their order there: chosen because they are hard to mix up. Both sides see the same picture, each its own name.
fn words() -> &'static [Value] {
    static ALL: OnceLock<Vec<Value>> = OnceLock::new();
    ALL.get_or_init(|| serde_json::from_str(include_str!("compare_words.json")).expect("compiled in"))
}

/// The list's name for a language the app gave ("zh-Hans-CN", "pt_BR", "fr").
fn language(locale: &str) -> String {
    let parts: Vec<String> = locale.split(['-', '_']).map(str::to_lowercase).collect();
    let has = |part: &str| parts.iter().any(|p| p == part);
    match parts[0].as_str() {
        "zh" if ["hant", "tw", "hk", "mo"].into_iter().any(has) => "zh_Hant".into(),
        "zh" => "zh_Hans".into(),
        "pt" if has("br") => "pt_BR".into(),
        "nb" | "no" => "nb_NO".into(),
        other => other.into(),
    }
}

fn word(index: usize, locale: &str) -> Value {
    let word = &words()[index % 64];
    let name = word["names"].get(language(locale)).unwrap_or(&word["names"]["en"]);
    json!({"emoji": word["emoji"], "name": name})
}

/// Where the page with the words is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordsStage {
    /// The other one isn't on the page yet.
    Waiting,
    Words([usize; 3]),
    /// The person found them the same.
    Same,
    /// Different, for the first time: a slip is more likely than anything else.
    DifferentOnce,
    Different,
    /// The other one found them different.
    TheySayDifferent,
    /// The connection went, somebody left, or the other one started again.
    Ended,
    /// Too often within a few minutes.
    Rest,
    /// Nothing to compare right now.
    Unavailable,
}

/// What the views say of comparing with a friend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompareFacts {
    /// An app of theirs knows it.
    pub offered: bool,
    /// The last comparison failed; `true`: a scan.
    pub warning: Option<bool>,
    /// They are on the page with the words now.
    pub waiting: bool,
    /// Somebody scanned the person's code, and it seems to have been this friend.
    pub scanned: bool,
    /// The person scanned this friend's code just now: what became of it on the friend's side.
    pub answer: Option<ScanAnswer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanAnswer {
    NotYet,
    Confirmed,
    /// Somebody else had scanned the same code just before.
    ScanAgain,
}

/// What a scanned code turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scanned<'a> {
    Checked,
    /// Somebody else's code: theirs whose name this is, if the person knows them, else the username.
    Other(&'a str),
    Wrong,
    Unavailable,
    /// A code without anything to compare, of a friend.
    Friend,
}

impl SnapshotBuilder {
    /// The page with the three words.
    pub fn compare_words(&self, person: &PersonFacts, stage: WordsStage, round: &str) -> Value {
        let s = &self.strings;
        let first = self.first_name_for_person(person);
        let who: Values = &[("first", &first)];
        let name = match stage {
            WordsStage::Waiting => "waiting",
            WordsStage::Words(_) => "words",
            WordsStage::Same => "same",
            WordsStage::DifferentOnce => "different_once",
            WordsStage::Different => "different",
            WordsStage::TheySayDifferent => "they_say_different",
            WordsStage::Ended => "ended",
            WordsStage::Rest => "rest",
            WordsStage::Unavailable => "unavailable",
        };
        let answer = |same: bool, key: &str, style: &str| {
            let mut action = self.action("compare_answer", s.text(key), style);
            action.insert("round".into(), json!(round));
            action.insert("same".into(), json!(same));
            Value::Object(action)
        };
        let actions = match stage {
            WordsStage::Words(_) => vec![
                answer(true, "compare.words.yes", "primary"),
                answer(false, "compare.words.no", "secondary"),
            ],
            WordsStage::DifferentOnce | WordsStage::TheySayDifferent | WordsStage::Ended => {
                vec![Value::Object(self.action("compare_again", s.text("compare.words.again"), "primary"))]
            }
            _ => vec![],
        };
        let shown = match stage {
            WordsStage::Words(words) => json!(words.map(|index| word(index, &s.audience().locale))),
            _ => json!([]),
        };
        json!({
            "conversation_id": person.conversation_id,
            "state": name,
            "title": s.text_with(&format!("compare.words.{name}.title"), who),
            "text": s.text_with(&format!("compare.words.{name}.text"), who),
            "words": shown,
            "round": round,
            "actions": actions,
        })
    }

    /// Above the chat, while the friend is on the page with the words and the person isn't.
    pub fn compare_waiting(&self, person: &PersonFacts) -> Value {
        let first = self.first_name_for_person(person);
        let text = self.strings.text_with("compare.waiting", &[("first", &first)]);
        json!({"text": text, "action": self.action("compare", self.strings.text("compare.waiting.action"), "primary")})
    }

    /// "Did Ben just scan your code?"
    pub fn scan_question(&self, person: &PersonFacts) -> Value {
        let s = &self.strings;
        let first = self.first_name_for_person(person);
        let who: Values = &[("first", &first)];
        let answer = |yes: bool, key: &str, style: &str| {
            let mut action = self.action("scan_answer", s.text(key), style);
            action.insert("yes".into(), json!(yes));
            Value::Object(action)
        };
        json!({
            "conversation_id": person.conversation_id,
            "title": s.text_with("compare.scan.asks.title", who),
            "text": s.text_with("compare.scan.asks.text", who),
            "actions": [answer(true, "compare.scan.asks.yes", "primary"), answer(false, "compare.scan.asks.no", "secondary")],
        })
    }

    /// What the scanner's page says.
    pub fn scan_result(&self, person: &PersonFacts, found: Scanned) -> Value {
        let s = &self.strings;
        let first = self.first_name_for_person(person);
        let (name, other) = match found {
            Scanned::Checked => ("checked", ""),
            Scanned::Other(other) => ("other", other),
            Scanned::Wrong => ("wrong", ""),
            Scanned::Unavailable => ("unavailable", ""),
            Scanned::Friend => ("friend", ""),
        };
        let who: Values = &[("first", &first), ("other", other)];
        json!({
            "result": name,
            "conversation_id": person.conversation_id,
            "title": s.text_with(&format!("compare.scan.{name}.title"), who),
            "text": s.text_with(&format!("compare.scan.{name}.text"), who),
        })
    }

    /// The contact page's part for an app that knows it, over what an older one gets (`verification`).
    pub(super) fn compare_details(&self, person: &PersonFacts, now: f64, verification: &mut Value) {
        let s = &self.strings;
        let first = self.first_name_for_person(person);
        let who: Values = &[("first", &first)];
        let facts = person.compare;
        // While a new key waits there is no connection to show words on, so the long code stays beside the scan.
        let offered = facts.offered && person.comparison_number.is_some();
        let words = offered && !person.key_change_pending;
        let Some(view) = verification.as_object_mut() else { return };
        view.insert("scan".into(), json!(offered));
        view.insert("compare".into(), json!(words));
        view.insert("waiting".into(), json!(words && facts.waiting));
        view.insert("question".into(), if facts.scanned { self.scan_question(person) } else { Value::Null });
        let marked = person.verified && !person.key_change_pending;
        view.insert("checked_at".into(), json!(person.verified_at.filter(|_| marked).map(|at| (at * 1000.0) as i64)));
        view.insert("label".into(), json!(match person.verified_at.filter(|_| marked) {
            Some(at) => s.text_with("compare.checked", &[("moment", &s.checked_phrase(at, now))]),
            None if marked => s.text("compare.checked.before"),
            None => s.text("compare.unchecked"),
        }));
        if words {
            let body = match facts.answer.filter(|_| marked) {
                Some(ScanAnswer::NotYet) => Some("compare.scan.checked.text"),
                Some(ScanAnswer::Confirmed) => Some("compare.scan.confirmed.text"),
                Some(ScanAnswer::ScanAgain) => Some("compare.scan.again.text"),
                None => (!marked).then_some("compare.how"),
            };
            let body = body.map(|key| s.text_with(key, who));
            for (field, value) in [("body", json!(body)), ("comparison_code", Value::Null),
                ("comparison_code_accessibility_label", Value::Null), ("action", Value::Null)] {
                view.insert(field.into(), value);
            }
        }
    }

    /// Said on the contact page of every app until a comparison succeeds.
    pub(super) fn compare_warning(&self, person: &PersonFacts) -> Option<String> {
        let scan = person.compare.warning?;
        let first = self.first_name_for_person(person);
        let key = if scan { "compare.warning.scan" } else { "compare.warning.words" };
        Some(self.strings.text_with(key, &[("first", &first)]))
    }

    /// The page with the person's own code. `code`: none while their username isn't theirs for sure.
    pub fn my_code(&self, friends_id: &str, code: Option<&ContactCode>, asks: Option<&PersonFacts>, encode: fn(&[u8]) -> String) -> Value {
        let mut data = Map::new();
        let drawn = code.and_then(|code| code.draw(friends_id));
        data.insert("friends_id".into(), json!(drawn.as_ref().map(|_| friends_id)));
        data.insert("size".into(), json!(drawn.as_ref().map(|(size, _)| size)));
        data.insert("squares".into(), json!(drawn.as_ref().map(|(_, squares)| encode(squares))));
        data.insert("question".into(), asks.map_or(Value::Null, |person| self.scan_question(person)));
        Value::Object(data)
    }
}

impl Strings {
    /// "today at 14:32", "on 26 December at 14:32".
    fn checked_phrase(&self, at: f64, now: f64) -> String {
        self.text_with("time.moment", &[("day", &self.day_phrase(at, now)), ("time", &self.clock_label(at))])
    }
}
