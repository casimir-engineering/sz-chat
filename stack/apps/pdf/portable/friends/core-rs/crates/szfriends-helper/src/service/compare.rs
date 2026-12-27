//! "Is this really Ada?": scanning a friend's code, or comparing three words with both on the page (ADR 0001 § Words).
//!
//! Both are about the same keys as the 40 digits (`review.rs`). The steps go on PING, over a friend's connection that is
//! there anyway, to devices that said they know them. A mark is written only for the keys that were compared.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use szfriends_core::intents::IntentError;
use szfriends_core::presentation::{
    Audience, CompareFacts, ContactCode, IdState, PersonFacts, ScanAnswer, Scanned, SnapshotBuilder, Strings, WordsStage,
};
use szfriends_core::session::monotonic_now;
use szfriends_core::store::{captions, compared::Before, linked, unix_now, Person, Relation};
use szfriends_core::wire::{status::shows, Pattern};
use szfriends_crypto::code::{contact_digest, scan_proof, PersonKeys, WordsRound};

use super::intents::Answer;
use super::views::{ViewKind, World};
use super::State;

/// "I am on the page", and a scan nobody answered yet, are said again as often.
const AGAIN: Duration = Duration::from_secs(3);
/// A scan after `SCAN_SOON` without an answer: only as often.
const SCAN_AGAIN: Duration = Duration::from_secs(30);
const SCAN_SOON: Duration = Duration::from_secs(30);
/// How long that counts.
const HERE_COUNTS: Duration = Duration::from_secs(8);
/// A round that began and shows no words by then is over.
const ROUND_LONG: Duration = Duration::from_secs(20);
const WORDS_LONG: Duration = Duration::from_secs(300);
/// Rounds with one friend within `REST`: what keeps somebody in between from trying until the words happen to fit.
const ROUNDS_MOST: usize = 5;
const REST: Duration = Duration::from_secs(600);
/// A code counts as long after its page closed, and a scan waits as long for the other side.
const CODE_LONG: Duration = Duration::from_secs(600);

const VERSION: u8 = 1;
/// The steps. Wire values, never renumbered.
mod step {
    pub const HERE: u8 = 1;
    pub const COMMIT: u8 = 2;
    pub const NONCE: u8 = 3;
    pub const REVEAL: u8 = 4;
    pub const LEFT: u8 = 5;
    pub const DIFFERENT: u8 = 6;
    pub const SCAN: u8 = 7;
    pub const SCAN_FITS: u8 = 8;
    pub const SCAN_USED: u8 = 9;
}

type Number = [u8; 16];
type Bytes = [u8; 32];

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    szfriends_crypto::random_bytes(&mut bytes);
    bytes
}

fn message(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut bytes = vec![VERSION, kind];
    parts.iter().for_each(|part| bytes.extend_from_slice(part));
    bytes
}

/// Mine and theirs.
fn both(keys: [Bytes; 4]) -> (PersonKeys, PersonKeys) {
    let join = |a: Bytes, b: Bytes| -> PersonKeys { [a, b].concat().try_into().expect("64 bytes") };
    (join(keys[0], keys[1]), join(keys[2], keys[3]))
}

#[derive(Clone)]
struct Round {
    session: u64,
    theirs: Number,
    /// This side has the smaller identity key: it gives its nonce only after the other's commitment.
    first: bool,
    keys: [Bytes; 4],
    handshake_hash: [u8; 64],
    nonce: Bytes,
    /// The other side's, as the first one has it.
    commitment: Bytes,
    began: Instant,
    words: Option<[usize; 3]>,
}

/// A mark that a round gave, and the one from before: the other side may still find the words different.
struct Given {
    conversation: String,
    round: [u8; 32],
    at: f64,
    before: Before,
    since: Instant,
}

impl Round {
    fn with<T>(&self, mine: &Number, act: impl FnOnce(WordsRound) -> T) -> T {
        let (me, them) = both(self.keys);
        let (people, rounds) =
            if self.first { ([&me, &them], [mine, &self.theirs]) } else { ([&them, &me], [&self.theirs, mine]) };
        act(WordsRound { handshake_hash: &self.handshake_hash, people, rounds })
    }

    /// Both numbers, the first one's first: what every step after the first names.
    fn name(&self, mine: &Number) -> [u8; 32] {
        let (a, b) = if self.first { (mine, &self.theirs) } else { (&self.theirs, mine) };
        [a.as_slice(), b.as_slice()].concat().try_into().expect("32 bytes")
    }
}

struct Page {
    mine: Number,
    stage: WordsStage,
    round: Option<Round>,
    /// When "I am here" goes next, while waiting.
    here_at: Instant,
}

/// Somebody saw the secret of the person's own code: the question waits for an answer.
struct Asked {
    conversation: String,
    keys: [Bytes; 4],
    at: Instant,
}

/// The person scanned a friend's code, and the friend's device is told.
struct Told {
    conversation: String,
    proof: Bytes,
    until: Instant,
    next: Instant,
    /// The connections it was said on: a new one hears it at once.
    on: Vec<u64>,
    answer: ScanAnswer,
}

#[derive(Default)]
pub(crate) struct CompareArea {
    pages: HashMap<String, Page>,
    /// When rounds with each friend began, lately.
    rounds: HashMap<String, Vec<Instant>>,
    /// Who found the words different once already.
    different: HashMap<String, Instant>,
    /// Friends who are on the page.
    here: HashMap<String, Instant>,
    /// The secret of the code on the person's own page, and since when the page is closed.
    secret: Option<(Number, Option<Instant>)>,
    /// Secrets that did their work, for whom, and when.
    used: Vec<(Number, String, Instant)>,
    asked: Vec<Asked>,
    given: Vec<Given>,
    told: Vec<Told>,
    /// Scanned before the two were friends: the username and the secret.
    ahead: Vec<(String, Number, Instant)>,
    /// Whether codes of people who are no friends yet may wait in the store. Looked at once at the start.
    waits: Option<bool>,
    looked: Option<Instant>,
}

impl State {
    fn one_friend(&self, conversation: &str) -> Option<Person> {
        let person = self.store.person_with_conversation(conversation).ok().flatten();
        person.filter(|p| p.relation == Relation::Friend)
    }

    /// The keys of a friend whose connection may be used, so not while a new one waits for the person's answer.
    fn keys_in_use(&self, conversation: &str) -> Option<[Bytes; 4]> {
        self.one_friend(conversation).filter(|p| !p.key_change_pending).and_then(|p| self.comparison_keys(&p))
    }

    /// The friend's connections whose app knows the steps: with each of their devices, so also those standing by beside
    /// the one that carries the chat, which bring no STATUS. That a device knows them is kept from when it said so.
    fn compare_sessions(&self, conversation: &str) -> Vec<u64> {
        let of = |id: &u64| {
            let channel = &self.sessions.map[id].channel;
            let Some(device) = channel.remote_identity().filter(|d| !self.is_own_device(d)) else { return false };
            self.head_of(*id) == *id
                && channel.pattern() == Pattern::IK
                && (self.routes.shows(*id, shows::COMPARE) || linked::compares(self.store.connection(), device))
        };
        let mut ids: Vec<u64> = self.sessions.open_for(conversation).into_iter().filter(of).collect();
        ids.sort_unstable();
        ids
    }

    fn say(&mut self, session: u64, kind: u8, parts: &[&[u8]]) -> bool {
        let Some(to) = self.sessions.map.get_mut(&session) else { return false };
        let sent = to.channel.send_compare(message(kind, parts), monotonic_now());
        if sent {
            self.flush_writes(session);
        }
        sent
    }

    fn say_to_all(&mut self, conversation: &str, kind: u8, parts: &[&[u8]]) {
        for id in self.compare_sessions(conversation) {
            self.say(id, kind, parts);
        }
    }

    // The regular pass

    pub(super) fn compare_pass(&mut self) {
        let now = Instant::now();
        self.follow_pages(now);
        self.hear_compares(now);
        self.end_what_is_over(now);
        self.say_here(now);
        self.tell_scans(now);
        self.settle_scans(now);
    }

    pub(super) fn compare_wakeup(&self) -> Option<Duration> {
        let area = &self.compare;
        let pages = area.pages.iter().filter_map(|(conversation, page)| match (&page.stage, &page.round) {
            (WordsStage::Waiting, None) => Some(page.here_at),
            (WordsStage::Waiting, Some(round)) => Some(round.began + ROUND_LONG),
            (WordsStage::Words(_), Some(round)) => Some(round.began + WORDS_LONG),
            (WordsStage::Rest, _) => area.rounds.get(conversation).and_then(|began| Some(*began.first()? + REST)),
            _ => None,
        });
        // Nobody is told while the friend has no connection, so nothing wakes for it.
        let told = area.told.iter().map(|told| match told.answer {
            ScanAnswer::NotYet if !self.compare_sessions(&told.conversation).is_empty() => told.next.min(told.until),
            _ => told.until,
        });
        let here = area.here.values().map(|at| *at + HERE_COUNTS);
        let next = pages.chain(told).chain(here).min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }

    /// A page is open while an app shows it, whoever's app that is.
    fn follow_pages(&mut self, now: Instant) {
        let (mut words, mut code) = (HashSet::new(), false);
        for subscription in self.clients.values().flat_map(|c| c.subscriptions.values()) {
            match (subscription.view, &subscription.conversation_id) {
                (ViewKind::Compare, Some(conversation)) => {
                    words.insert(conversation.clone());
                }
                (ViewKind::MyCode, _) => code = true,
                _ => {}
            }
        }
        let left: Vec<String> = self.compare.pages.keys().filter(|open| !words.contains(*open)).cloned().collect();
        for conversation in left {
            let page = self.compare.pages.remove(&conversation).expect("listed above");
            self.say_to_all(&conversation, step::LEFT, &[&page.mine]);
        }
        for conversation in words {
            self.open_words(&conversation);
            // What kept them from comparing is over: the page goes on by itself.
            let over = match self.compare.pages.get(&conversation).map(|page| page.stage) {
                Some(WordsStage::Unavailable) => self.keys_in_use(&conversation).is_some(),
                Some(WordsStage::Rest) => self.rounds_lately(&conversation, now) < ROUNDS_MOST,
                _ => false,
            };
            if over {
                self.begin(&conversation, now);
            }
        }
        if code {
            self.open_code();
        } else if let Some((_, closed)) = &mut self.compare.secret {
            closed.get_or_insert(now);
        }
    }

    /// Before the page shows anything: another time it opens, another secret.
    pub(super) fn open_code(&mut self) {
        match self.compare.secret {
            Some((_, None)) => return,
            Some((before, Some(closed))) => self.compare.used.push((before, String::new(), closed)),
            None => {}
        }
        self.compare.secret = Some((random(), None));
        self.changed();
    }

    /// Before the page shows anything.
    pub(super) fn open_words(&mut self, conversation: &str) {
        if !self.compare.pages.contains_key(conversation) {
            self.begin(conversation, Instant::now());
            self.schedule_reconsider_after(0.0);
            self.reach_online();
        }
    }

    /// The person opened the page or asked for new words.
    fn begin(&mut self, conversation: &str, now: Instant) {
        let stage = if self.rounds_lately(conversation, now) >= ROUNDS_MOST {
            WordsStage::Rest
        } else if self.keys_in_use(conversation).is_none() {
            WordsStage::Unavailable
        } else {
            WordsStage::Waiting
        };
        self.compare.pages.insert(conversation.to_owned(), Page { mine: random(), stage, round: None, here_at: now });
        self.changed();
    }

    fn rounds_lately(&mut self, conversation: &str, now: Instant) -> usize {
        let Some(began) = self.compare.rounds.get_mut(conversation) else { return 0 };
        began.retain(|at| now.duration_since(*at) < REST);
        began.len()
    }

    fn end_what_is_over(&mut self, now: Instant) {
        let live = |id: &u64| {
            self.sessions.map.get(id).is_some_and(|s| s.channel.is_established() && !s.channel.is_closed())
        };
        let mut news = false;
        for page in self.compare.pages.values_mut() {
            let Some(round) = &page.round else { continue };
            let over = match page.stage {
                WordsStage::Waiting => now.duration_since(round.began) >= ROUND_LONG || !live(&round.session),
                WordsStage::Words(_) => now.duration_since(round.began) >= WORDS_LONG,
                _ => false,
            };
            if over {
                (page.stage, page.round) = (WordsStage::Ended, None);
                news = true;
            }
        }
        let area = &mut self.compare;
        let (here, asked, told) = (area.here.len(), area.asked.len(), area.told.len());
        area.here.retain(|_, at| now.duration_since(*at) < HERE_COUNTS);
        area.asked.retain(|asked| now.duration_since(asked.at) < CODE_LONG);
        area.told.retain(|told| told.until > now);
        area.given.retain(|given| now.duration_since(given.since) < CODE_LONG);
        area.different.retain(|_, at| now.duration_since(*at) < REST);
        area.ahead.retain(|(_, _, at)| now.duration_since(*at) < CODE_LONG);
        area.used.retain(|(_, _, at)| now.duration_since(*at) < CODE_LONG);
        if area.secret.is_some_and(|(_, closed)| closed.is_some_and(|at| now.duration_since(at) >= CODE_LONG)) {
            area.secret = None;
        }
        news |= (here, asked, told) != (area.here.len(), area.asked.len(), area.told.len());
        if news {
            self.changed();
        }
    }

    fn say_here(&mut self, now: Instant) {
        let waits = |page: &Page| page.stage == WordsStage::Waiting && page.round.is_none() && page.here_at <= now;
        let due: Vec<(String, Number)> =
            self.compare.pages.iter().filter(|(_, p)| waits(p)).map(|(c, p)| (c.clone(), p.mine)).collect();
        for (conversation, mine) in due {
            self.say_to_all(&conversation, step::HERE, &[&mine]);
            if let Some(page) = self.compare.pages.get_mut(&conversation) {
                page.here_at = now + AGAIN;
            }
        }
    }

    // What friends say

    fn hear_compares(&mut self, now: Instant) {
        let ids: Vec<u64> = self.sessions.map.keys().copied().collect();
        for id in ids {
            let said = self.sessions.map.get_mut(&id).map(|s| s.channel.take_peer_compares()).unwrap_or_default();
            if said.is_empty() {
                continue;
            }
            let Some(conversation) = self.carrier_conversation(id).map(str::to_owned) else { continue };
            let device = self.sessions.map.get(&id).and_then(|s| s.channel.remote_identity().copied());
            if device.is_none_or(|d| self.is_own_device(&d)) || self.keys_in_use(&conversation).is_none() {
                continue;
            }
            for bytes in said {
                let [VERSION, kind, rest @ ..] = bytes.as_slice() else { continue };
                self.hear_step(id, &conversation, *kind, rest, now);
            }
        }
    }

    fn hear_step(&mut self, session: u64, conversation: &str, kind: u8, rest: &[u8], now: Instant) {
        match kind {
            step::HERE => {
                let Ok(theirs) = Number::try_from(rest) else { return };
                if self.compare.here.insert(conversation.to_owned(), now).is_none() {
                    self.changed();
                }
                self.other_is_here(session, conversation, theirs, now);
            }
            step::LEFT => {
                let Ok(theirs) = Number::try_from(rest) else { return };
                if self.compare.here.remove(conversation).is_some() {
                    self.changed();
                }
                // Words that are shown stay: whoever is done first may leave.
                self.end_round(conversation, |r| r.session == session && r.theirs == theirs && r.words.is_none());
            }
            step::COMMIT | step::NONCE | step::REVEAL | step::DIFFERENT => {
                let Some((name, value)) = rest.split_at_checked(32) else { return };
                let value = Bytes::try_from(value).ok();
                match (kind, value) {
                    (step::COMMIT, Some(commitment)) => self.hear_commit(session, conversation, name, commitment, now),
                    (step::NONCE, Some(nonce)) => self.hear_nonce(session, conversation, name, nonce),
                    (step::REVEAL, Some(nonce)) => self.hear_reveal(session, conversation, name, nonce),
                    (step::DIFFERENT, None) => self.hear_different(conversation, name),
                    _ => {}
                }
            }
            step::SCAN | step::SCAN_FITS | step::SCAN_USED => {
                let Ok(proof) = Bytes::try_from(rest) else { return };
                match kind {
                    step::SCAN => self.hear_scan(session, conversation, proof, now),
                    step::SCAN_FITS => self.scan_answered(conversation, proof, ScanAnswer::Confirmed),
                    _ => self.scan_answered(conversation, proof, ScanAnswer::ScanAgain),
                }
            }
            _ => {}
        }
    }

    /// Ends a round nobody answered yet. It counted, and a new one takes a tap.
    fn end_round(&mut self, conversation: &str, which: impl FnOnce(&Round) -> bool) {
        let Some(page) = self.compare.pages.get_mut(conversation) else { return };
        let open = matches!(page.stage, WordsStage::Waiting | WordsStage::Words(_));
        if open && page.round.as_ref().is_some_and(which) {
            (page.stage, page.round) = (WordsStage::Ended, None);
            self.changed();
        }
    }

    /// A round of this page with what it needs, if the page still waits for one and the connection can name itself.
    fn round_with(&self, session: u64, conversation: &str, theirs: Number, now: Instant) -> Option<(Number, Round)> {
        let page = self.compare.pages.get(conversation)?;
        if page.stage != WordsStage::Waiting || page.round.is_some() {
            return None;
        }
        let keys = self.keys_in_use(conversation)?;
        let channel = &self.sessions.map.get(&session)?.channel;
        let handshake_hash = *channel.handshake_hash().filter(|_| channel.is_established())?;
        let first = match keys[0].cmp(&keys[2]) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Greater => false,
            std::cmp::Ordering::Equal => return None,
        };
        let nonce = random();
        let round = Round {
            session, theirs, first, keys, handshake_hash, nonce, commitment: [0; 32], began: now, words: None,
        };
        Some((page.mine, round))
    }

    fn keep_round(&mut self, conversation: &str, round: Round, now: Instant) {
        self.rounds_lately(conversation, now);
        self.compare.rounds.entry(conversation.to_owned()).or_default().push(now);
        if let Some(page) = self.compare.pages.get_mut(conversation) {
            page.round = Some(round);
        }
    }

    /// The other one is on the page: the second one commits. Somebody who starts anew ends what was open with them.
    fn other_is_here(&mut self, session: u64, conversation: &str, theirs: Number, now: Instant) {
        self.end_round(conversation, |round| round.session == session && round.theirs != theirs);
        let Some((mine, round)) = self.round_with(session, conversation, theirs, now) else { return };
        if round.first {
            // Theirs is the first step, and it takes our HERE: now, not with the next repeat.
            if let Some(page) = self.compare.pages.get_mut(conversation) {
                page.here_at = now;
            }
            return;
        }
        let commitment = round.with(&mine, |words| words.commitment(&round.nonce));
        let name = round.name(&mine);
        self.keep_round(conversation, round, now);
        self.say(session, step::COMMIT, &[&name, &commitment]);
    }

    fn hear_commit(&mut self, session: u64, conversation: &str, name: &[u8], commitment: Bytes, now: Instant) {
        // A second one in a round.
        let mine = self.compare.pages.get(conversation).map(|page| page.mine);
        let Some(mine) = mine else { return };
        self.end_round(conversation, |round| round.session == session && round.name(&mine) == name);
        let Ok(theirs) = Number::try_from(&name[16..]) else { return };
        let Some((mine, mut round)) = self.round_with(session, conversation, theirs, now) else { return };
        if !round.first || round.name(&mine) != name {
            return;
        }
        round.commitment = commitment;
        let nonce = round.nonce;
        self.keep_round(conversation, round, now);
        self.say(session, step::NONCE, &[name, &nonce]);
    }

    /// The round these bytes belong to, before it shows words. One that shows them already ends.
    fn open_round(&mut self, session: u64, conversation: &str, name: &[u8], first: bool) -> Option<(Number, Round)> {
        let page = self.compare.pages.get(conversation)?;
        let fits = |round: &&Round| round.session == session && round.first == first && round.name(&page.mine) == name;
        let (mine, round) = (page.mine, page.round.as_ref().filter(fits)?.clone());
        if round.words.is_some() {
            self.end_round(conversation, |_| true);
            return None;
        }
        Some((mine, round))
    }

    fn show_words(&mut self, conversation: &str, words: [usize; 3]) {
        if let Some(page) = self.compare.pages.get_mut(conversation) {
            page.stage = WordsStage::Words(words);
            if let Some(round) = page.round.as_mut() {
                round.words = Some(words);
            }
            self.changed();
        }
    }

    fn hear_nonce(&mut self, session: u64, conversation: &str, name: &[u8], theirs: Bytes) {
        let Some((mine, round)) = self.open_round(session, conversation, name, false) else { return };
        let words = round.with(&mine, |words| words.words(&theirs, &round.nonce));
        if self.say(session, step::REVEAL, &[name, &round.nonce]) {
            self.show_words(conversation, words);
        } else {
            self.end_round(conversation, |_| true);
        }
    }

    fn hear_reveal(&mut self, session: u64, conversation: &str, name: &[u8], theirs: Bytes) {
        let Some((mine, round)) = self.open_round(session, conversation, name, true) else { return };
        if !round.with(&mine, |words| words.commitment_matches(&round.commitment, &theirs)) {
            return self.end_round(conversation, |_| true);
        }
        let words = round.with(&mine, |words| words.words(&round.nonce, &theirs));
        self.show_words(conversation, words);
    }

    /// The other one found the words different: what this round gave goes, and nothing else.
    fn hear_different(&mut self, conversation: &str, name: &[u8]) {
        let given = self.compare.given.iter().position(|g| g.conversation == conversation && g.round == name);
        if let Some(given) = given.map(|at| self.compare.given.remove(at)) {
            let _ = self.store.take_mark_back(conversation, given.at, &given.before);
            self.changed();
        }
        let Some(page) = self.compare.pages.get_mut(conversation) else { return };
        let this = page.round.as_ref().is_some_and(|round| round.name(&page.mine) == name);
        if this && matches!(page.stage, WordsStage::Words(_) | WordsStage::Same) {
            (page.stage, page.round) = (WordsStage::TheySayDifferent, None);
            self.changed();
        }
    }

    // Marks

    /// Marks the friend if `keys` are still the ones in use. `waiting`: also one that waits for the person's answer.
    fn mark(&mut self, conversation: &str, keys: [Bytes; 4], waiting: bool, at: f64) -> bool {
        let Some(person) = self.one_friend(conversation) else { return false };
        if self.comparison_keys(&person) != Some(keys) {
            return false;
        }
        if self.store.mark_compared(conversation, &keys[2], &keys[3], waiting, at).is_err() {
            return false;
        }
        self.compare.different.remove(conversation);
        self.after_comparing(conversation, person.key_change_pending);
        true
    }

    // The person's own code

    /// Somebody's device says it saw the code on this screen. A device that doesn't know the secret stays silent.
    fn hear_scan(&mut self, session: u64, conversation: &str, proof: Bytes, now: Instant) {
        let Some(keys) = self.keys_in_use(conversation) else { return };
        let (mine, theirs) = both(keys);
        let fits = |secret: &Number| scan_proof(secret, &theirs, &mine) == proof;
        if let Some((secret, closed)) = self.compare.secret.filter(|(secret, _)| fits(secret)) {
            // It did its work: the next person needs the next one.
            self.compare.used.push((secret, conversation.to_owned(), now));
            self.compare.secret = closed.is_none().then(|| (random(), None));
            self.compare.asked.retain(|asked| asked.conversation != conversation);
            self.compare.asked.push(Asked { conversation: conversation.to_owned(), keys, at: now });
            self.changed();
            self.say(session, step::SCAN_FITS, &[&proof]);
            return;
        }
        let Some(at) = self.compare.used.iter().position(|(secret, _, _)| fits(secret)) else { return };
        // From an earlier time the page was open: nobody had it yet.
        if self.compare.used[at].1.is_empty() {
            self.compare.used[at].1 = conversation.to_owned();
            self.compare.asked.retain(|asked| asked.conversation != conversation);
            self.compare.asked.push(Asked { conversation: conversation.to_owned(), keys, at: now });
            self.changed();
        }
        let same = self.compare.used[at].1 == conversation;
        self.say(session, if same { step::SCAN_FITS } else { step::SCAN_USED }, &[&proof]);
    }

    pub(super) fn my_code_view(&self, builder: &SnapshotBuilder, world: &World) -> Value {
        let certain = world.profile.friends_id_state != IdState::SettingUp && !world.profile.friends_id.is_empty();
        let code = self.compare.secret.filter(|_| certain).and_then(|(secret, _)| {
            let own = self.own_keys()?;
            Some(ContactCode { digest: contact_digest(&own), secret })
        });
        let asks = self.compare.asked.last();
        let asks = asks.and_then(|asked| world.people.iter().find(|p| p.conversation_id == asked.conversation));
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        builder.my_code(&world.profile.friends_id, code.as_ref(), asks, encode)
    }

    fn own_keys(&self) -> Option<PersonKeys> {
        let (identity, connection) = self.own_comparison_keys()?;
        [identity, connection].concat().try_into().ok()
    }

    // A friend's code

    fn tell_scans(&mut self, now: Instant) {
        for at in 0..self.compare.told.len() {
            let told = &self.compare.told[at];
            if told.answer != ScanAnswer::NotYet {
                continue;
            }
            let on = self.compare_sessions(&told.conversation);
            if on.is_empty() || (told.next > now && on.iter().all(|id| told.on.contains(id))) {
                continue;
            }
            let (proof, soon) = (told.proof, told.until.duration_since(now) > CODE_LONG - SCAN_SOON);
            for id in &on {
                self.say(*id, step::SCAN, &[&proof]);
            }
            let told = &mut self.compare.told[at];
            (told.next, told.on) = (now + if soon { AGAIN } else { SCAN_AGAIN }, on);
        }
    }

    fn scan_answered(&mut self, conversation: &str, proof: Bytes, answer: ScanAnswer) {
        let told = self.compare.told.iter_mut().find(|told| told.conversation == conversation && told.proof == proof);
        if let Some(told) = told.filter(|told| told.answer == ScanAnswer::NotYet) {
            told.answer = answer;
            self.changed();
        }
    }

    fn tell_scan(&mut self, conversation: &str, keys: [Bytes; 4], secret: &Number, now: Instant) {
        let (mine, theirs) = both(keys);
        self.compare.told.retain(|told| told.conversation != conversation);
        self.compare.told.push(Told {
            conversation: conversation.to_owned(),
            proof: scan_proof(secret, &mine, &theirs),
            until: now + CODE_LONG,
            next: now,
            on: Vec::new(),
            answer: ScanAnswer::NotYet,
        });
    }

    /// Codes scanned before the two were friends count from the scan.
    fn settle_scans(&mut self, now: Instant) {
        if self.compare.waits == Some(false) || self.compare.looked.is_some_and(|at| now.duration_since(at) < AGAIN) {
            return;
        }
        self.compare.looked = Some(now);
        self.compare.waits = Some(self.store.codes_wait().unwrap_or(false));
        for (conversation, friends_id, digest, at) in self.store.scanned_friends().unwrap_or_default() {
            let Some(keys) = self.keys_in_use(&conversation) else { continue };
            let _ = self.store.scan_settled(&friends_id);
            if contact_digest(&both(keys).1) != digest {
                let _ = self.store.compare_failed(&conversation, true);
                self.changed();
            } else if self.mark(&conversation, keys, false, at) {
                if let Some((_, secret, _)) = self.compare.ahead.iter().find(|(id, _, _)| *id == friends_id).cloned() {
                    self.tell_scan(&conversation, keys, &secret, now);
                }
            }
        }
    }

    fn scan(&mut self, builder: &SnapshotBuilder, req: &Value) -> Answer {
        let invalid = |field: &str| IntentError::field("invalid_field", field);
        let text = req["text"].as_str().map(str::trim).ok_or_else(|| invalid("text"))?;
        let id = text.strip_prefix('@').unwrap_or(text).to_lowercase();
        if !(3..=64).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
            return Err(invalid("text"));
        }
        let raw = match &req["raw"] {
            Value::Null => None,
            raw => {
                let raw = raw.as_str().and_then(|raw| base64::engine::general_purpose::STANDARD.decode(raw).ok());
                Some(raw.ok_or_else(|| invalid("raw"))?)
            }
        };
        // A picture of a code proves nothing: anybody could have sent it.
        let code = raw.filter(|_| req["camera"] == true).and_then(|raw| ContactCode::read(&raw, text));
        let s = Strings::new(builder.audience().clone());
        if self.profile_facts().friends_id == id {
            return Ok(json!({"result": "own", "title": s.text("compare.scan.own.title")}));
        }
        let friends: Vec<Person> = self.store.people_by_latest_interaction().map_err(|_| IntentError::new("internal"))?;
        let friends: Vec<Person> = friends.into_iter().filter(|p| p.relation == Relation::Friend).collect();
        let named = friends.iter().find(|p| p.friends_id.as_deref() == Some(&id));
        let owner = || {
            let code = code.as_ref()?;
            friends.iter().find(|p| self.comparison_keys(p).is_some_and(|k| contact_digest(&both(k).1) == code.digest))
        };
        // Looking for a person, nobody asked for a check: then only what became of it is said.
        let asked = !req["conversation_id"].is_null();
        let answer = |person: &Person, found: Scanned| {
            let silent = !asked && matches!(found, Scanned::Friend);
            let mut answer = builder.scan_result(&self.person_facts(person), found);
            if let Some(answer) = answer.as_object_mut().filter(|_| silent) {
                answer.remove("title");
                answer.remove("text");
            }
            Ok(answer)
        };
        let person = match &req["conversation_id"] {
            Value::Null => match named.or_else(owner) {
                Some(person) => person.clone(),
                None => {
                    if let Some(code) = code {
                        self.store.code_scanned(&id, &code.digest).map_err(|_| IntentError::new("internal"))?;
                        self.compare.ahead.retain(|(other, _, _)| *other != id);
                        self.compare.ahead.push((id.clone(), code.secret, Instant::now()));
                        (self.compare.waits, self.compare.looked) = (Some(true), None);
                    }
                    return Ok(json!({"result": "new", "friends_id": id}));
                }
            },
            wanted => {
                let wanted = wanted.as_str().ok_or_else(|| invalid("conversation_id"))?;
                let person = friends.iter().find(|p| p.conversation_id == wanted);
                let person = person.ok_or_else(|| IntentError::field("not_found", "conversation_id"))?;
                let theirs = |digest: Bytes| {
                    self.comparison_keys(person).is_some_and(|k| contact_digest(&both(k).1) == digest)
                };
                // Another person's code, however well it fits them. The same person under a new username is still them.
                if person.friends_id.as_deref() != Some(&id) && !code.as_ref().is_some_and(|c| theirs(c.digest)) {
                    let other = named.or_else(owner);
                    let other = other.map_or(format!("@{id}"), |p| s.first_name(p.name.as_deref(), p.friends_id.as_deref()));
                    return answer(person, Scanned::Other(&other));
                }
                person.clone()
            }
        };
        let Some(code) = code else { return answer(&person, Scanned::Friend) };
        let Some(keys) = self.comparison_keys(&person) else { return answer(&person, Scanned::Unavailable) };
        if contact_digest(&both(keys).1) != code.digest {
            self.store.compare_failed(&person.conversation_id, true).map_err(|_| IntentError::new("internal"))?;
            self.changed();
            return Ok(builder.scan_result(&self.person_facts(&person), Scanned::Wrong));
        }
        if !self.mark(&person.conversation_id, keys, true, unix_now()) {
            return Ok(builder.scan_result(&self.person_facts(&person), Scanned::Unavailable));
        }
        self.tell_scan(&person.conversation_id, keys, &code.secret, Instant::now());
        Ok(builder.scan_result(&self.person_facts(&person), Scanned::Checked))
    }

    // Calls and views

    pub(super) fn compare_intent(&mut self, audience: Audience, kind: &str, req: &Value) -> Answer {
        if kind == "scan_contact" {
            return self.scan(&SnapshotBuilder::new(audience, None), req);
        }
        let field = |name: &str| IntentError::field("invalid_field", name);
        let conversation = req["conversation_id"].as_str().ok_or_else(|| field("conversation_id"))?.to_owned();
        match kind {
            "scan_answer" => {
                let yes = req["yes"].as_bool().ok_or_else(|| field("yes"))?;
                let at = self.compare.asked.iter().position(|asked| asked.conversation == conversation);
                let asked = self.compare.asked.remove(at.ok_or_else(|| IntentError::new("stale"))?);
                self.changed();
                if yes && !self.mark(&conversation, asked.keys, false, unix_now()) {
                    return Err(IntentError::new("stale"));
                }
            }
            "compare_again" => {
                let page = self.compare.pages.get(&conversation).ok_or_else(|| IntentError::new("stale"))?;
                if !matches!(page.stage, WordsStage::Waiting) {
                    self.begin(&conversation, Instant::now());
                }
            }
            _ => {
                let same = req["same"].as_bool().ok_or_else(|| field("same"))?;
                self.answer_words(&conversation, req["round"].as_str().unwrap_or_default(), same)?;
            }
        }
        Ok(json!({}))
    }

    fn answer_words(&mut self, conversation: &str, shown: &str, same: bool) -> Result<(), IntentError> {
        let stale = || IntentError::new("stale");
        let page = self.compare.pages.get(conversation).ok_or_else(stale)?;
        let on_screen = matches!(page.stage, WordsStage::Words(_)) && hex::encode(page.mine) == shown;
        let (mine, round) = (page.mine, page.round.clone().filter(|_| on_screen).ok_or_else(stale)?);
        let stage = if same {
            let before = self.store.before_comparing(conversation).unwrap_or_default();
            let at = unix_now();
            if !self.mark(conversation, round.keys, false, at) {
                self.end_round(conversation, |_| true);
                return Err(stale());
            }
            let (conversation, round) = (conversation.to_owned(), round.name(&mine));
            self.compare.given.push(Given { conversation, round, at, before, since: Instant::now() });
            WordsStage::Same
        } else {
            if !self.say(round.session, step::DIFFERENT, &[&round.name(&mine)]) {
                self.say_to_all(conversation, step::DIFFERENT, &[&round.name(&mine)]);
            }
            if self.compare.different.insert(conversation.to_owned(), Instant::now()).is_none() {
                WordsStage::DifferentOnce
            } else {
                self.store.compare_failed(conversation, false).map_err(|_| IntentError::new("internal"))?;
                WordsStage::Different
            }
        };
        if let Some(page) = self.compare.pages.get_mut(conversation) {
            page.stage = stage;
        }
        self.changed();
        Ok(())
    }

    pub(super) fn compare_view(&self, builder: &SnapshotBuilder, person: &PersonFacts) -> Value {
        let page = self.compare.pages.get(&person.conversation_id);
        let stage = page.map_or(WordsStage::Waiting, |page| page.stage);
        let round = page.map_or(String::new(), |page| hex::encode(page.mine));
        builder.compare_words(person, stage, &round)
    }

    /// Whether the friend is on the page with the words, and the person isn't.
    pub(super) fn compares_now(&self, conversation: &str) -> bool {
        self.compare.here.contains_key(conversation) && !self.compare.pages.contains_key(conversation)
    }

    pub(super) fn compare_facts(&self, conversation: &str) -> CompareFacts {
        let Some(root) = self.one_friend(conversation).and_then(|p| p.identity_key) else { return CompareFacts::default() };
        CompareFacts {
            offered: captions::compared_by(self.store.connection(), &root),
            warning: self.store.compare_warning(conversation).ok().flatten(),
            waiting: self.compares_now(conversation),
            scanned: self.compare.asked.iter().any(|asked| asked.conversation == conversation),
            answer: self.compare.told.iter().find(|told| told.conversation == conversation).map(|told| told.answer),
        }
    }
}
