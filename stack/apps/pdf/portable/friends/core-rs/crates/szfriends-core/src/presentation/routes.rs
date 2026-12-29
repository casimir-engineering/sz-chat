//! How a friend shows connected (`SZFriendsSnapshotBuilder+Routes.m`): in list rows, the conversation header, details
//! and the words about things still waiting to go. The reader wants to know whether their message can reach the
//! friend now: a live session answers by its route, joined by every other way the friend is seen nearby; without
//! one, a helper that reaches friends online also says whether it is trying or tried and failed. A helper without
//! "online" never says anything about online.

use serde_json::{json, Value};

use super::facts::{
    ItemFacts, LiveRoute, OnlineReach, PersonFacts, Relation, RouteKind, RouteMethod, RouteMoving, RouteVpn, TransferState,
};
use super::shared::route_method_name;
use super::SnapshotBuilder;

/// What carries data now (ADR 0027 rule 7), for a route's icons and words: the session's route first, then its
/// lanes', and whether a carried Internet or relay route goes through a VPN.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Carried<'a> {
    pub methods: &'a [RouteMethod],
    pub vpn: Option<RouteVpn>,
    /// Whose the other side's VPN is in words: a friend's first name, or None for one of the person's own devices
    /// ("its VPN", the row naming it).
    pub first: Option<&'a str>,
    /// The routes that moved file bytes in the last moments (the helper's route meter): the only icons drawn in their
    /// colours, the rest grey.
    pub moving: &'a RouteMoving,
    /// Every route up now (the session's, its lanes', those standing by with other devices), carrying or idle; empty
    /// when the helper does not say.
    pub live: &'a [LiveRoute],
}

/// The order route icons and words follow: the owner's route rank, whichever route carries the session, so a new
/// session or a lane coming up never reorders the icons already drawn.
const ROUTE_ORDER: [RouteMethod; 5] =
    [RouteMethod::Lan, RouteMethod::PeerToPeerWifi, RouteMethod::Internet, RouteMethod::Bluetooth, RouteMethod::Relay];

impl Carried<'_> {
    /// The routes up beside the session's own `method`: every other live route when the helper lists them, else the
    /// lanes carried beside the session.
    fn others(&self, method: RouteMethod) -> Vec<RouteMethod> {
        if self.live.is_empty() {
            return self.methods.get(1..).unwrap_or_default().to_vec();
        }
        self.live.iter().map(|r| r.method).filter(|m| *m != method).collect()
    }

    fn online_carried(&self) -> bool {
        self.methods.iter().any(|m| matches!(m, RouteMethod::Internet | RouteMethod::Relay))
    }

    /// The VPN a carried Internet or relay route goes through, when it goes through one.
    fn vpn_shown(&self) -> Option<RouteVpn> {
        self.vpn.filter(|v| (v.ours || v.theirs) && self.online_carried())
    }
}

/// PROTOCOL.md Route `live_routes`: each route once, in the route order, `carrying` or `idle`.
pub(crate) fn live_routes_value(live: &[LiveRoute]) -> Value {
    let routes: Vec<Value> = ROUTE_ORDER
        .iter()
        .filter_map(|method| {
            let carrying = live.iter().filter(|r| r.method == *method).map(|r| r.carrying).reduce(|a, b| a || b)?;
            Some(json!({"method": route_method_name(*method), "state": if carrying { "carrying" } else { "idle" }}))
        })
        .collect();
    Value::Array(routes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShownRoute {
    /// Nothing to show (a request by ID that never connected).
    None,
    /// A nearby session is up.
    Local,
    /// A session over the Internet is up, direct or through the relay.
    Online,
    /// No session; an online attempt is running.
    Connecting,
    /// No session, and nothing says more.
    Offline,
    /// No session; the last online attempt failed, relay included.
    Unreachable,
}

impl SnapshotBuilder {
    pub(crate) fn shown_route(&self, person: &PersonFacts) -> ShownRoute {
        match person.route_kind {
            RouteKind::Local | RouteKind::Online => {
                // The nearby service reports every live session as its route; one over the Internet is not nearby.
                let internet = matches!(person.route_method, RouteMethod::Internet | RouteMethod::Relay);
                if person.route_kind == RouteKind::Online || internet {
                    return ShownRoute::Online;
                }
                return ShownRoute::Local;
            }
            RouteKind::None => return ShownRoute::None,
            RouteKind::Offline => {}
        }
        if self.strings.reaches_online() && person.online_reach == OnlineReach::Untried {
            return ShownRoute::None;
        }
        // Attempts reach friends only, and never one whose new key waits for review.
        if !self.strings.reaches_online() || person.relation != Relation::Friend || person.key_change_pending {
            return ShownRoute::Offline;
        }
        match person.online_reach {
            OnlineReach::Connecting => ShownRoute::Connecting,
            OnlineReach::Unreachable => ShownRoute::Unreachable,
            OnlineReach::Unknown | OnlineReach::Untried => ShownRoute::Offline,
        }
    }

    /// PROTOCOL.md type.route for a live session that is not with a friend (one of the person's own computers, a code
    /// being checked): nearby or online by its method; None for none.
    pub(crate) fn route_for_live_method(&self, method: RouteMethod) -> Option<Value> {
        let kind = match method {
            RouteMethod::None => return None,
            RouteMethod::Internet | RouteMethod::Relay => RouteKind::Online,
            _ => RouteKind::Local,
        };
        Some(self.route_for_kind(kind, method))
    }

    /// An online route's words, saying the VPN it goes through: "Online, direct, through Mei’s VPN", "Online,
    /// through the Friends relay and your VPN"; for the person's own devices "this computer’s VPN" and "its VPN".
    fn online_route_label(&self, method: RouteMethod, carried: &Carried) -> String {
        let s = &self.strings;
        let alone = s.route_label(RouteKind::Online, method);
        let route = match method {
            RouteMethod::Internet => "internet",
            RouteMethod::Relay => "relay",
            _ => return alone,
        };
        let Some(vpn) = carried.vpn_shown() else { return alone };
        let whose = match (vpn.ours, vpn.theirs) {
            (true, true) => "both",
            (true, false) => "ours",
            _ => "theirs",
        };
        match carried.first {
            Some(first) => s.text_with(&format!("route.{route}.vpn.{whose}"), &[("first", first)]),
            None => s.text(&self.device_key(&format!("route.{route}.vpn.{whose}.device"))),
        }
    }

    /// Every way someone can be reached right now, not only the one their session took: a friend on the same Wi-Fi
    /// with Bluetooth on reads "Nearby, on your network and over Bluetooth". The ways nearby (`found`, as Nearby
    /// finds them, and the lanes carrying data beside the session) come in the order Nearby lists them, whichever
    /// carries the session; a session online keeps its words, its VPN said, and adds them after ("Online, direct,
    /// through your VPN, and nearby over Bluetooth"). A nearby session with a lane online adds that lane's words
    /// ("Nearby, over Bluetooth, and online, direct"). With nothing more than the session's own way, its words alone.
    fn live_route_label(&self, method: RouteMethod, online: bool, found: &[RouteMethod], carried: &Carried) -> String {
        let s = &self.strings;
        let order = [
            (RouteMethod::Lan, "route.way.lan"),
            (RouteMethod::PeerToPeerWifi, "route.way.p2p_wifi"),
            (RouteMethod::Bluetooth, "route.way.bluetooth"),
        ];
        let others = carried.others(method);
        let lanes = others.as_slice();
        // A single QUIC session can have both a direct path and a relay ready.
        // Keep the VPN wording on the primary path and name the other one once.
        let online_words = |primary| {
            let route = self.online_route_label(primary, carried);
            let extra = match primary {
                RouteMethod::Internet if lanes.contains(&RouteMethod::Relay) => "route.also.relay",
                RouteMethod::Relay if lanes.contains(&RouteMethod::Internet) => "route.also.direct",
                _ => return route,
            };
            s.text_with(extra, &[("route", &route)])
        };
        let seen = |m: RouteMethod| found.contains(&m) || lanes.contains(&m) || (!online && method == m);
        let ways: Vec<String> = order.iter().filter(|(m, _)| seen(*m)).map(|(_, key)| s.text(key)).collect();
        if online {
            let alone = online_words(method);
            if ways.is_empty() {
                return alone;
            }
            let joined = s.joined_list(&ways);
            return s.text_with("route.online.nearby", &[("route", &alone), ("ways", &joined)]);
        }
        let alone = s.route_label(RouteKind::Local, method);
        let nearby =
            if ways.len() < 2 { alone } else { s.text_with("route.nearby.ways", &[("ways", &s.joined_list(&ways))]) };
        match lanes.iter().find(|m| matches!(m, RouteMethod::Internet | RouteMethod::Relay)) {
            Some(lane) => {
                let lane = s.spoken_fragment(&online_words(*lane));
                s.text_with("route.local.online", &[("route", &nearby), ("online", &lane)])
            }
            None => nearby,
        }
    }

    /// `carried`, `vpn`, `moving` and `moving_label` on a live route (PROTOCOL.md § Shared objects, Route, carried and
    /// VPN): nothing when no route carries data and nothing moves, so a helper that does not know leaves the route as
    /// it was. A route moving data is always among those drawn.
    pub(crate) fn add_carried(&self, route: &mut Value, carried: &Carried) {
        if !carried.live.is_empty() {
            route["live_routes"] = live_routes_value(carried.live);
        }
        let moving: Vec<RouteMethod> =
            carried.moving.methods.iter().copied().filter(|m| *m != RouteMethod::None).collect();
        if carried.methods.is_empty() && moving.is_empty() {
            return;
        }
        let mut names: Vec<Value> = Vec::new();
        for method in carried.methods.iter().chain(&moving).filter(|m| **m != RouteMethod::None) {
            let name = route_method_name(*method);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        route["carried"] = json!(names);
        route["vpn"] = match carried.vpn.filter(|_| carried.online_carried()) {
            Some(vpn) => json!({ "ours": vpn.ours, "theirs": vpn.theirs }),
            None => Value::Null,
        };
        if let Some(label) = self.moving_label(carried.moving) {
            let names: Vec<Value> = moving.iter().map(|m| route_method_name(*m)).collect();
            route["moving"] = json!(names);
            route["moving_label"] = json!(label);
        }
    }

    /// What moves now, in words, for the coloured icons' tooltip: "Sending over Bluetooth", "Receiving on your network
    /// and over Bluetooth", "Sending and receiving over the Internet"; None while nothing moves.
    pub(crate) fn moving_label(&self, moving: &RouteMoving) -> Option<String> {
        let s = &self.strings;
        let ways: Vec<String> = [
            (RouteMethod::Lan, "route.way.lan"),
            (RouteMethod::PeerToPeerWifi, "route.way.p2p_wifi"),
            (RouteMethod::Internet, "route.way.internet"),
            (RouteMethod::Bluetooth, "route.way.bluetooth"),
            (RouteMethod::Relay, "route.way.relay"),
        ]
        .iter()
        .filter(|(m, _)| moving.methods.contains(m))
        .map(|(_, key)| s.text(key))
        .collect();
        if ways.is_empty() {
            return None;
        }
        let key = match (moving.sending, moving.receiving) {
            (true, true) => "route.moving.both",
            (false, true) => "route.moving.receiving",
            _ => "route.moving.sending",
        };
        Some(s.text_with(key, &[("ways", &s.joined_list(&ways))]))
    }

    /// A route's words read aloud, with what moves on it now after them: "nearby, over Bluetooth, sending over
    /// Bluetooth".
    pub(crate) fn spoken_with_moving(&self, spoken: String, moving: &RouteMoving) -> String {
        match self.moving_label(moving) {
            Some(label) => self.strings.text_with(
                "route.moving.spoken",
                &[("route", &spoken), ("moving", &self.strings.spoken_fragment(&label))],
            ),
            None => spoken,
        }
    }

    /// The same as route_for_live_method, its words naming every other way it is seen nearby right now too, what
    /// carries data and the VPN it goes through.
    pub(crate) fn route_for_live_method_found(
        &self,
        method: RouteMethod,
        found: &[RouteMethod],
        carried: &Carried,
    ) -> Option<Value> {
        let mut route = self.route_for_live_method(method)?;
        let online = matches!(method, RouteMethod::Internet | RouteMethod::Relay);
        route["label"] = json!(self.live_route_label(method, online, found, carried));
        self.add_carried(&mut route, carried);
        Some(route)
    }

    /// A friend's carried routes, their name for the VPN words.
    fn carried_for_person<'a>(&self, person: &'a PersonFacts, first: &'a str) -> Carried<'a> {
        let live = &person.live_routes;
        Carried { methods: &person.carried, vpn: person.vpn, first: Some(first), moving: &person.moving, live }
    }

    pub(crate) fn route_label_for_person(&self, person: &PersonFacts) -> Option<String> {
        self.route_label_for_person_ways(person, true)
    }

    /// With `all_ways` false, the session's own way alone: for a row whose `found` already names every way the
    /// friend is seen nearby (nearby.found), so the row neither says the ways twice nor reads aloud more than it shows.
    pub(crate) fn route_label_for_person_ways(&self, person: &PersonFacts, all_ways: bool) -> Option<String> {
        let s = &self.strings;
        let found: &[RouteMethod] = if all_ways { &person.found_methods } else { &[] };
        let first = self.first_name_for_person(person);
        let carried = self.carried_for_person(person, &first);
        Some(match self.shown_route(person) {
            ShownRoute::None => return None,
            ShownRoute::Local => self.live_route_label(person.route_method, false, found, &carried),
            ShownRoute::Online => self.live_route_label(person.route_method, true, found, &carried),
            ShownRoute::Connecting => {
                s.text_with("route.connecting", &[("first", &self.first_name_for_person(person))])
            }
            ShownRoute::Unreachable => s.text("route.unreachable"),
            // "Not nearby" would suggest nearby is the only way once friends are reached online too.
            ShownRoute::Offline => s.text(if s.reaches_online() { "route.offline.online" } else { "route.offline" }),
        })
    }

    /// PROTOCOL.md type.route for this person.
    pub(crate) fn route_for_person(&self, person: &PersonFacts) -> Value {
        self.route_for_person_ways(person, true)
    }

    /// The same, with route_label_for_person_ways's `all_ways`.
    pub(crate) fn route_for_person_ways(&self, person: &PersonFacts, all_ways: bool) -> Value {
        match self.shown_route(person) {
            shown @ (ShownRoute::Local | ShownRoute::Online) => {
                // The icon is the session's own way; the words name every way (live_route_label).
                let kind = if shown == ShownRoute::Online { RouteKind::Online } else { RouteKind::Local };
                let mut route = self.route_for_kind(kind, person.route_method);
                route["label"] = json!(self.route_label_for_person_ways(person, all_ways));
                let first = self.first_name_for_person(person);
                self.add_carried(&mut route, &self.carried_for_person(person, &first));
                route
            }
            ShownRoute::None => self.route_for_kind(RouteKind::None, person.route_method),
            shown => json!({
                // Connecting draws the globe in the colour of a route not up yet; offline and unreachable the dot.
                "kind": if shown == ShownRoute::Connecting { "connecting" } else { "offline" },
                "method": null,
                "label": self.route_label_for_person(person),
            }),
        }
    }

    pub(crate) fn spoken_route_for_person(&self, person: &PersonFacts) -> Option<String> {
        self.spoken_route_for_person_ways(person, true)
    }

    /// The same, with route_label_for_person_ways's `all_ways`.
    pub(crate) fn spoken_route_for_person_ways(&self, person: &PersonFacts, all_ways: bool) -> Option<String> {
        let label = self.route_label_for_person_ways(person, all_ways).filter(|l| !l.is_empty())?;
        // "connecting to Mei" inside a longer sentence: the ellipsis would read as a pause in the middle of it.
        let label = label.strip_suffix('…').unwrap_or(&label);
        let spoken = self.strings.spoken_fragment(label);
        // Only a live route moves anything.
        let live = matches!(self.shown_route(person), ShownRoute::Local | ShownRoute::Online);
        Some(if live { self.spoken_with_moving(spoken, &person.moving) } else { spoken })
    }

    /// The catalog key of something outgoing still waiting to go (`family` "message.status", "preview.status" or
    /// "transfer.status"): ".connecting" while an attempt runs, ".queued_online" when friends are reached online too,
    /// ".queued" otherwise.
    /// ".queued_cut_off" when it isn't for want of the friend (`waits_for_us`).
    pub(crate) fn waiting_key(&self, family: &str, item: &ItemFacts, person: &PersonFacts) -> String {
        if self.waits_for_us(item, person) {
            return format!("{family}.queued_cut_off");
        }
        self.awaiting_key(family, person)
    }

    /// Whether what still waits here only needs our own connection: the host would take it, but isn't reached. Its
    /// label, the list and the composer's note all ask this, so that they give the same reason.
    pub(crate) fn waits_for_us(&self, item: &ItemFacts, person: &PersonFacts) -> bool {
        // To a friend whose new key waits for review nothing goes either way.
        let takes = person.relation == Relation::Friend && !person.key_change_pending && !item.needs_them && item.mailbox_label.is_none();
        self.cut_off && takes && self.strings.reaches_online() && self.awaits_route(person)
    }

    /// Whether the friend isn't connected, nor being reached.
    pub(crate) fn awaits_route(&self, person: &PersonFacts) -> bool {
        matches!(self.shown_route(person), ShownRoute::None | ShownRoute::Offline)
    }

    fn awaiting_key(&self, family: &str, person: &PersonFacts) -> String {
        let suffix = if self.shown_route(person) == ShownRoute::Connecting {
            "connecting"
        } else if self.strings.reaches_online() {
            "queued_online"
        } else {
            "queued"
        };
        format!("{family}.{suffix}")
    }

    /// A friend's file accepted here while nobody is connected to bring it: it comes with the next session.
    pub(crate) fn file_awaits_friend(&self, item: &ItemFacts, person: &PersonFacts) -> bool {
        item.state() == TransferState::Receiving
            && !(item.outgoing || item.finishing || person.linked || self.is_you(person))
            && item.active_routes.is_empty()
            && !matches!(self.shown_route(person), ShownRoute::Local | ShownRoute::Online)
    }

    /// `waiting_key` for such a file: ".arrives" where one of the person's own says ".queued".
    pub(crate) fn arriving_key(&self, family: &str, person: &PersonFacts) -> String {
        self.awaiting_key(family, person).replace(".queued", ".arrives")
    }

    /// The composer's note about when things go, or None while a session is up or being made, and while nothing waits
    /// here: what the friend's mailbox has is sent. `waits`: something does, and whether any only
    /// needs our own connection (`waits_for_us`).
    pub(crate) fn composer_reach_note(&self, person: &PersonFacts, waits: Option<bool>) -> Option<String> {
        let s = &self.strings;
        let first = self.first_name_for_person(person);
        let named = self.name_as_set(person);
        match self.shown_route(person) {
            ShownRoute::Local | ShownRoute::Online | ShownRoute::Connecting => None,
            ShownRoute::Unreachable => Some(s.text_with("composer.note.unreachable", &[("first", &first)])),
            ShownRoute::None | ShownRoute::Offline if waits.is_none() => None,
            ShownRoute::None | ShownRoute::Offline => {
                let key = match s.reaches_online() {
                    true if waits == Some(true) => "composer.note.waiting.cut_off",
                    true => "composer.note.waiting.online",
                    false => "composer.note.waiting",
                };
                Some(s.text_with(key, &[("first", &named), ("apps", &s.apps())]))
            }
        }
    }
}
