//! Adding a contact in a linked app: the page that looks for them, and the request afterwards. The same words tell what
//! became of it in both places.
use super::linked::{app, person, picture};
use super::{LinkedApp, SnapshotBuilder, Strings};
use serde_json::{json, Value};

/// What an app takes to find somebody, and what goes with a request to them.
#[derive(Clone, Debug, Default)]
pub struct AddingOffers {
    /// `username` or `phone`, and what the app calls it, or empty.
    pub by: Vec<(String, String)>,
    /// The other one has to accept first.
    pub asks: bool,
    pub greeting: i64,
    pub own_greeting: bool,
    pub remark: i64,
}

/// Where it stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Adding {
    #[default]
    Idle,
    Searching,
    Found,
    Nobody,
    Later,
    NeedsYou,
    Refused,
    Offline,
    NoAnswer,
    Sending,
    Waiting,
    Added,
    Declined,
    RanOut,
    Changed,
    Expired,
    Unsure,
}

/// The one that was found.
#[derive(Clone, Debug, Default)]
pub struct AddingPerson {
    pub found_id: String,
    pub name: String,
    pub picture: Option<String>,
    pub line: String,
    pub me: bool,
    pub contact: bool,
    pub asked: bool,
    /// An earlier request may have gone out.
    pub unsure: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AddingFacts {
    pub app: LinkedApp,
    pub offers: AddingOffers,
    pub state: Adding,
    pub person: Option<AddingPerson>,
    /// The search was for a number.
    pub phone: bool,
    /// Milliseconds.
    pub until: Option<i64>,
    /// The app's own.
    pub words: String,
    /// It is about the request, not the search.
    pub asked: bool,
    /// The list, and their place in it.
    pub message: Option<(String, String)>,
}

/// A request that the person sent.
#[derive(Clone, Debug, Default)]
pub struct AddingRequest {
    pub id: String,
    pub app: LinkedApp,
    pub name: String,
    pub picture: Option<String>,
    pub at: i64,
    pub state: Adding,
    /// Nothing was sent, for they are one, or were asked before.
    pub contact: bool,
    pub asked: bool,
    pub until: Option<i64>,
    pub words: String,
    pub opened: Option<String>,
}

impl Strings {
    /// "today at 14:30", "tomorrow at 14:30", "on 3 Oct at 09:10".
    fn coming_phrase(&self, at: f64, now: f64) -> String {
        let day = if self.is_same_day(at, now + 86_400.0) { self.text("time.tomorrow_lower") } else { self.day_phrase(at, now) };
        self.text_with("time.moment", &[("day", &day), ("time", &self.clock_label(at))])
    }

    fn adding_later(&self, what: &str, until: Option<i64>, now: f64) -> String {
        match until.map(|at| at as f64 / 1000.0) {
            None => self.text("linked.add.later"),
            Some(at) if at <= now => self.text(&format!("linked.add.later.{what}.now")),
            Some(at) => self.text_with(&format!("linked.add.later.{what}"), &[("moment", &self.coming_phrase(at, now))]),
        }
    }

    /// The title and the text for what became of a search or, with `asked`, of a request.
    #[allow(clippy::too_many_arguments)]
    fn adding_words(
        &self, state: Adding, asked: bool, phone: bool, app: &str, name: &str, until: Option<i64>, words: &str, now: f64,
    ) -> (Option<String>, Option<String>) {
        let values = [("app", app), ("first", name), ("words", words)];
        let say = |key: &str| Some(self.text_with(key, &values));
        let what = if asked { "asked" } else { "search" };
        let nothing = |title: &str| say(if asked { "linked.add.nothing" } else { title });
        match state {
            Adding::Idle | Adding::Found => (None, None),
            Adding::Searching => (say("linked.add.searching"), say("linked.add.searching.text")),
            Adding::Nobody => (say("linked.add.none"), say(if phone { "linked.add.none.phone" } else { "linked.add.none.username" })),
            Adding::Later => (nothing("linked.add.later.title"), Some(self.adding_later(what, until, now))),
            Adding::NeedsYou => {
                let then = match until {
                    Some(_) => self.adding_later(what, until, now),
                    None => self.text(&format!("linked.add.needs_you.{what}")),
                };
                let first = self.text_with("linked.add.needs_you.text", &values);
                (nothing("linked.add.needs_you.title"), Some(format!("{first} {then}")))
            }
            Adding::Refused => {
                let own = match (words.is_empty(), asked) {
                    (false, _) => "linked.add.refused.words",
                    (true, false) => "linked.add.refused.search",
                    (true, true) => "linked.add.refused.asked",
                };
                (nothing("linked.add.refused.title"), say(own))
            }
            Adding::Offline => (say("linked.add.offline"), say("linked.add.offline.text")),
            Adding::NoAnswer => (say("linked.add.no_answer"), say("linked.add.no_answer.text")),
            Adding::Sending => (say("linked.add.sending"), None),
            Adding::Waiting => (say("linked.add.waiting"), say("linked.add.waiting.text")),
            Adding::Added => (say("linked.add.added"), None),
            Adding::Declined => (say("linked.add.declined"), None),
            Adding::RanOut => (say("linked.add.ran_out"), say("linked.add.ran_out.text")),
            Adding::Changed => (say("linked.add.nothing"), say("linked.add.changed.text")),
            Adding::Expired => (say("linked.add.nothing"), say("linked.add.expired.text")),
            Adding::Unsure => (say("linked.add.unsure"), say("linked.add.unsure.text")),
        }
    }
}

impl Adding {
    /// As the page is told it.
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Searching => "searching",
            Self::Found => "found",
            Self::Nobody => "none",
            Self::Later => "later",
            Self::NeedsYou => "needs_you",
            Self::Refused | Self::Declined | Self::RanOut => "refused",
            Self::Offline => "offline",
            Self::NoAnswer => "no_answer",
            Self::Sending => "sending",
            Self::Waiting => "waiting",
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Expired => "expired",
            Self::Unsure => "unsure",
        }
    }
}

impl SnapshotBuilder {
    /// How somebody can be found, for the apps.
    pub fn adding_by(&self, offers: &AddingOffers) -> Value {
        let label = |by: &str, own: &str| if own.is_empty() { self.strings.text(&format!("linked.add.by.{by}")) } else { own.to_owned() };
        offers.by.iter().map(|(by, own)| json!({"by": by, "label": label(by, own)})).collect()
    }

    pub fn adding_view(&self, facts: &AddingFacts, now: f64) -> Value {
        let s = &self.strings;
        let name = facts.person.as_ref().map_or("", |p| p.name.as_str());
        let values = [("app", facts.app.name.as_str()), ("first", name)];
        let (title, mut text) =
            s.adding_words(facts.state, facts.asked, facts.phone, &facts.app.name, name, facts.until, &facts.words, now);
        let mut data = json!({"app": app(&facts.app), "by": self.adding_by(&facts.offers), "state": facts.state.name()});
        let mut actions = vec![];
        let mut adds = false;
        if let Some(p) = facts.person.as_ref().filter(|_| facts.state == Adding::Found) {
            let said = match p {
                _ if p.me => Some("me"),
                _ if p.contact => Some("contact"),
                _ if p.asked => Some("asked"),
                _ if p.unsure => Some("unsure"),
                _ => None,
            };
            text = said.map(|said| s.text_with(&format!("linked.add.found.{said}"), &values));
            adds = !(p.me || p.contact || p.asked);
            let mut shown = json!({"found_id": p.found_id, "name": p.name,
                "avatar": self.avatar_for_picture(&picture(&p.picture), &p.found_id, &p.name)});
            if !p.line.is_empty() {
                shown["line"] = json!(p.line);
            }
            data["person"] = shown;
        }
        if adds {
            let label = if facts.offers.asks { "linked.add.send" } else { "linked.add.add" };
            actions.push(Value::Object(self.action("add_contact", s.text(label), "primary")));
            if facts.offers.greeting > 0 {
                data["greeting"] = json!({"max": facts.offers.greeting});
                if facts.offers.own_greeting {
                    data["greeting"]["text"] = json!(s.text_with("linked.add.own_greeting", &values));
                }
            }
            if facts.offers.remark > 0 {
                data["remark"] = json!({"max": facts.offers.remark});
            }
        }
        if let Some((list, member)) = facts.message.as_ref().filter(|_| matches!(facts.state, Adding::Found | Adding::Added)) {
            data["message"] = json!({"conversation_id": list, "member_id": member});
            actions.push(Value::Object(self.action("message", s.text("linked.add.message"), "primary")));
        }
        if facts.state == Adding::NeedsYou {
            actions.push(Value::Object(self.action("show_needs_you", s.text("linked.add.show"), "primary")));
        }
        for (key, words) in [("title", title), ("text", text)] {
            if let Some(words) = words {
                data[key] = json!(words);
            }
        }
        data["actions"] = json!(actions);
        data
    }

    /// Its line in the list, and what stands on its card.
    fn sent_words(&self, r: &AddingRequest, now: f64) -> (String, Option<String>) {
        let values = [("app", r.app.name.as_str()), ("first", r.name.as_str())];
        let say = |key: &str| self.strings.text_with(key, &values);
        let told = |key: &str| (say("linked.add.nothing"), Some(say(key)));
        match r.state {
            _ if r.contact => told("linked.add.found.contact"),
            _ if r.asked => told("linked.add.found.asked"),
            Adding::Waiting => (say("linked.add.waiting.row"), Some(say("linked.add.waiting.text"))),
            state => {
                let (title, text) = self.strings.adding_words(state, true, false, &r.app.name, &r.name, r.until, &r.words, now);
                (title.unwrap_or_default(), text)
            }
        }
    }

    fn sent_actions(&self, r: &AddingRequest) -> Vec<Value> {
        if matches!(r.state, Adding::Sending | Adding::Added) {
            return vec![];
        }
        let mut action = self.action("dismiss_request", self.strings.text("linked.add.remove"), "secondary");
        if r.state == Adding::Waiting && !r.contact && !r.asked {
            action.insert("note".into(), json!(self.strings.text_with("linked.add.remove.note", &[("first", &r.name)])));
        }
        vec![Value::Object(action)]
    }

    pub fn sent_request_row(&self, r: &AddingRequest, now: f64) -> Value {
        let s = &self.strings;
        let (subtitle, _) = self.sent_words(r, now);
        json!({
            "conversation_id": r.id,
            "avatar": self.avatar_for_picture(&picture(&r.picture), &r.id, &r.name),
            "title": r.name,
            "subtitle": subtitle,
            "time_label": s.time_label(r.at as f64 / 1000.0, now),
            "timestamp_ms": r.at,
            "route": self.route_for_kind(super::RouteKind::None, super::RouteMethod::None),
            "unread": false,
            "waiting": {"kind": "request", "label": subtitle},
            "request_direction": "outgoing",
            "unconfirmed_answer": false,
            "blocked": false,
            "id_confirmed": false,
            "id_confirmed_label": Value::Null,
            "style": "normal",
            "drop_label": Value::Null,
            "drop_refusal": Value::Null,
            "accessibility_label": format!("{}, {subtitle}", r.name),
            "actions": self.sent_actions(r),
            "app": app(&r.app),
        })
    }

    pub fn sent_request_view(&self, r: &AddingRequest, waiting_elsewhere: i64, now: f64) -> Value {
        let this = person(&r.id, &r.name, &r.picture, false);
        let mut data = self.build_conversation(&this, &[], false, None, waiting_elsewhere, now);
        let (subtitle, footnote) = self.sent_words(r, now);
        data["header"]["details_available"] = json!(false);
        data["header"]["subtitle"] = Value::Null;
        data["composer"]["visible"] = json!(false);
        data["composer"]["note"] = Value::Null;
        data["app"] = json!(app(&r.app));
        data["open_conversation_id"] = json!(r.opened);
        data["request"] = json!({
            "direction": "outgoing",
            "avatar": self.avatar_for_picture(&picture(&r.picture), &r.id, &r.name),
            "title": r.name,
            "subtitle": subtitle,
            "text": Value::Null,
            "code_prompt": Value::Null,
            "comparison_code": Value::Null,
            "comparison_code_accessibility_label": Value::Null,
            "actions": self.sent_actions(r),
            "busy": r.state == Adding::Sending,
            "error": Value::Null,
            "footnote": footnote,
        });
        data
    }

    /// Under the name of somebody who accepted.
    pub fn accepted_line(&self, app: &str) -> String {
        self.strings.text_with("linked.add.accepted", &[("app", app)])
    }
}
