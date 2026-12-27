//! Finding a name by what a person types: as it is written, and Chinese also as it is spoken. 张三 is found by
//! "zhang", "zhangsan", "zhang san", "zs", "zhangs" and "zsan", 曾 by "zeng" and "ceng", 吕 by "lv" and "lu".
//!
//! The apps filter their lists themselves, at every letter. They ask once for [`READINGS`] and do the same as
//! [`find`]; `name_readings` in PROTOCOL.md describes it for them.

use std::sync::OnceLock;

use crate::store::fold;

/// A line for each set of readings: "zeng,ceng:" and every character read so. Without tones, ü as v, how a character
/// is read as a surname first. From mozillazg/pinyin-data 0.13.0 (MIT), traditional and rare characters with it.
pub const READINGS: &str = include_str!("names_readings.txt");

/// Longer words are found only as they are written.
const SPOKEN_MAX: usize = 63;
/// No search field takes more.
const TYPED_MAX: usize = 120;

/// How `c` is read: "zeng,ceng", or empty.
fn readings(c: char) -> &'static str {
    static ALL: OnceLock<Vec<(char, &'static str)>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let lines = READINGS.lines().filter_map(|line| line.split_once(':'));
        let mut all: Vec<_> = lines.flat_map(|(said, of)| of.chars().map(move |c| (c, said))).collect();
        all.sort_unstable_by_key(|(c, _)| *c);
        all
    });
    if c < '\u{3007}' {
        return "";
    }
    all.binary_search_by_key(&c, |(c, _)| *c).map_or("", |at| all[at].1)
}

/// One character of a name.
struct Letter {
    /// Where it stands, in UTF-16.
    at: usize,
    end: usize,
    /// In lower case, without accents.
    plain: Vec<char>,
    said: &'static str,
}

/// How much of `word` from `at` on is `text`, all of it or as far as the word goes.
fn step(word: &[char], at: usize, text: impl Iterator<Item = char>, spoken: bool) -> Option<usize> {
    let mut to = at;
    for c in text {
        let Some(typed) = word.get(to) else { break };
        if *typed != c && !(spoken && c == 'v' && *typed == 'u') {
            return None;
        }
        to += 1;
    }
    (to > at).then_some(to)
}

/// Where a match of `word` that begins with the first of `name` ends.
fn from_here(name: &[Letter], word: &[char], spoken: bool) -> Option<usize> {
    // The places in the word up to which the letters so far may have come, as bits.
    let mut reached = 1u128;
    let mut chinese = false;
    for (n, letter) in name.iter().enumerate() {
        let mut next = 0u128;
        for at in (0..word.len()).filter(|at| reached >> at & 1 == 1) {
            next |= step(word, at, letter.plain.iter().copied(), false).map_or(0, |to| 1 << to);
            for said in letter.said.split(',').filter(|said| spoken && !said.is_empty()) {
                next |= step(word, at, said.chars(), true).map_or(0, |to| 1 << to);
                // Only how it begins: z, and zh too.
                next |= step(word, at, said.chars().take(1), true).map_or(0, |to| 1 << to);
                if said[1..].starts_with('h') {
                    next |= step(word, at, said.chars().take(2), true).map_or(0, |to| 1 << to);
                }
            }
        }
        if next >> word.len() & 1 == 1 {
            return Some(letter.end);
        }
        // An accent of its own, and what stands between two characters or beside one: 张 三, 李·John.
        let between = letter.plain.iter().all(|c| !c.is_alphanumeric());
        let after = name[n + 1..].iter().find(|l| l.plain.iter().any(|c| c.is_alphanumeric()));
        let beside = chinese || after.is_some_and(|l| !l.said.is_empty());
        if n > 0 && between && (letter.plain.is_empty() || spoken && beside) {
            next |= reached;
        } else {
            chinese = !letter.said.is_empty();
        }
        if next == 0 {
            return None;
        }
        reached = next;
    }
    None
}

/// Where `query` is found in `name`: every word of it somewhere, as (start, length) in UTF-16. `None`: not at all. An
/// empty query is found everywhere, at no place.
pub fn find(name: &str, query: &str) -> Option<Vec<(usize, usize)>> {
    // A Chinese keyboard writes zhang'san while one types.
    let typed = fold(query).replace(['\'', '\u{2019}'], "");
    if typed.trim().is_empty() && !query.trim().is_empty() {
        return None; // Only an apostrophe or an accent.
    }
    let mut letters = Vec::new();
    let mut at = 0;
    for c in name.chars() {
        let end = at + c.len_utf16();
        let plain = fold(c.encode_utf8(&mut [0; 4])).chars().filter(|c| !matches!(c, '\'' | '\u{2019}')).collect();
        letters.push(Letter { at, end, plain, said: readings(c) });
        at = end;
    }
    let mut found = Vec::new();
    for word in typed.split_whitespace() {
        let word: Vec<char> = word.chars().take(TYPED_MAX).collect();
        let spoken = word.len() <= SPOKEN_MAX && word.iter().any(char::is_ascii_lowercase);
        let look = |spoken| (0..letters.len()).find_map(|n| Some((letters[n].at, from_here(&letters[n..], &word, spoken)?)));
        let (from, to) = look(false).or_else(|| spoken.then(|| look(true)).flatten())?;
        found.push((from, to - from));
    }
    Some(found)
}
