//! One attempt's iroh connection (ADR 0028 § 2), beside its data channels and under the same order.
//!
//! - Only toward a friend whose Hello said `QUIC` with iroh. The offerer sends where its endpoint is (an Iroh item:
//!   endpoint id, direct addresses, relay) once IK message 2 authenticated the friend; the answerer replies with its
//!   own. The endpoint ids come through the authenticated signalling, so a connection from the friend's endpoint id is
//!   the friend's.
//! - One connection covers every IP path: iroh tries the direct addresses and the relay together, punches holes
//!   through the relay, and moves the connection between paths as they come and go.
//! - The client is the phone when exactly one side is one (its network changes most), the offerer otherwise. The
//!   server takes the client's connection by its endpoint id (`szfriends_iroh::claim`) and also dials the client's
//!   addresses once, so its own NAT lets the client's packets in.
//! - A direct data channel never waits for iroh and never gives way to iroh's relay: its stream carries at once.
//!   iroh's connection that comes while a data channel carries stands by: on the relay it is held aside, carrying
//!   nothing; once its path is direct (at once, or when it moves) it joins as a session of its own beside the data
//!   channel. When the data channel that carried ends, iroh's connection carries instead of the attempt ending.
//! - Between iroh and the relay's data channel, iroh wins: the relay's data channel stream waits while the connection
//!   may still come, its failure is told to the order only if the connection fails too, and the data channels close
//!   once iroh carries. The order hears of the connection once it carries the session (as the relay's kind when it
//!   began on the relay, so it hears the move when iroh goes direct), and when it ends.

use std::net::SocketAddr;
use std::time::Duration;

use szfriends_iroh::{PeerAddr, QuicStream, Via};

use super::attempt::Attempt;
use super::{Ctx, Input, Output};
use crate::quic::QuicInput;
use crate::signal::items::{self, quic_flags, quic_versions, tag, Item};
use crate::transport::candidate::{classify_address, AddressClass};
use crate::transport::{log_line, ChannelStream, Kind, Role, Route, Technique};

/// How long a client dials (and its server waits).
const CONNECT_WITHIN: Duration = Duration::from_secs(12);
/// How long a server's own dial toward its client lasts (it only opens the way).
const PUNCH_WITHIN: Duration = Duration::from_secs(5);
/// How long a data channel's stream waits for the iroh connection.
const HOLD: f64 = 4.0;
/// A connection whose friend has not said where it is within this fails.
const START_WITHIN: f64 = 15.0;
/// How often the path a connection that carries takes is read again.
const WATCH_EVERY: f64 = 1.0;
/// How often, while the connection is still to come, this side looks whether it has other addresses than it told.
const TELL_EVERY: f64 = 0.5;

#[derive(Debug, Default)]
pub(super) struct QuicState {
    connection: Option<IrohConnection>,
    held: Option<Held>,
    /// Offerer: the first Iroh item went (once the friend's Hello said iroh).
    started: bool,
    /// The connection failed and none is pending: data channels go on without waiting.
    given_up: bool,
    /// A data channel of this kind (direct, relay) failed while the connection was pending: the order hears of it
    /// only if the connection fails too.
    deferred: [bool; 2],
    /// When this side last said where it is now (an update): one from the friend is answered with ours unless ours
    /// went this recently, so two updates never bounce.
    update_sent_at: Option<f64>,
    /// The addresses told last, and when they are next compared with this side's own.
    told: Vec<(u8, String)>,
    tell_at: f64,
}

/// An update from the friend is answered with ours only when ours is older than this.
const UPDATE_ANSWER_AFTER: f64 = 2.0;

struct IrohConnection {
    id: u64,
    remote: Option<PeerAddr>,
    remote_phone: bool,
    client: bool,
    /// Dialling or serving.
    started: bool,
    /// Its kind and route for the order, once it carries the session.
    carries: Option<(Kind, Route)>,
    /// When it fails, before it carries; when its path is read again, after.
    deadline: f64,
    closer: Option<Box<dyn Fn() + Send + Sync>>,
    watcher: Option<Box<dyn Fn() -> Option<Via> + Send + Sync>>,
    /// Came on the relay while a data channel carried: held aside, carrying nothing, until its path is direct or the
    /// data channel ends.
    standby: Option<QuicStream>,
    /// Joined beside the data channel that carries, as a session of its own, once its path was direct.
    joined: bool,
}

impl std::fmt::Debug for IrohConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IrohConnection")
            .field("id", &self.id)
            .field("client", &self.client)
            .field("started", &self.started)
            .field("carries", &self.carries)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Held {
    number: u8,
    kind: Kind,
    stream: ChannelStream,
    route: Route,
    until: f64,
}

fn slot(kind: Kind) -> usize {
    usize::from(kind == Kind::Relay)
}

/// The order's kind and route for a path: the relay's, or a direct one by the friend's address.
fn route_of(via: Option<Via>) -> (Kind, Route) {
    match via {
        Some(Via::Relay) => (Kind::Relay, Route { technique: Technique::Relay, ipv6: false }),
        Some(Via::Direct(address)) => {
            let technique = match classify_address(address.ip()) {
                AddressClass::Loopback | AddressClass::Private => Technique::HostPrivate,
                AddressClass::GlobalIpv6 => Technique::HostIpv6,
                AddressClass::PublicIpv4 => Technique::ServerReflexive,
                AddressClass::Unusable => Technique::PeerReflexive,
            };
            (Kind::Direct, Route { technique, ipv6: address.is_ipv6() })
        }
        None => (Kind::Direct, Route::NONE),
    }
}

impl Attempt {
    fn iroh_on(ctx: &Ctx<'_>) -> bool {
        ctx.context.quic.enabled && szfriends_iroh::running()
    }

    /// The Hello's `QUIC` for this side.
    pub(super) fn quic_version(&self, ctx: &Ctx<'_>) -> u8 {
        if Self::iroh_on(ctx) && !self.without_iroh {
            quic_versions::IROH | quic_versions::TELLS_DIALS
        } else {
            0
        }
    }

    pub(super) fn quic_peer(&self, ctx: &Ctx<'_>) -> bool {
        Self::iroh_on(ctx) && !self.without_iroh && self.session.as_ref().is_some_and(|s| s.remote_quic & quic_versions::IROH != 0)
    }

    /// Whether the iroh connection carries the session (the order's data channels need not open then).
    pub(super) fn quic_carries(&self) -> bool {
        self.quic.connection.as_ref().is_some_and(|c| c.carries.is_some())
    }

    /// After every input: the offerer's first Iroh item, once the friend's Hello said iroh.
    pub(super) fn quic_poll(&mut self, ctx: &mut Ctx<'_>) {
        self.quic_say_connecting(ctx);
        if self.ended || self.quic.started || self.role != Role::Offerer || !self.answered || !self.quic_peer(ctx) {
            return;
        }
        self.quic.started = true;
        self.quic_offer(ctx);
    }

    /// Whether another dial of ours to that device would break the attempt (`szfriends_iroh::connecting`): on a phone
    /// answering a computer that does not tell the two apart. The computer's attempt serves, takes the first connection
    /// for its own and starts the session on it, as our dial does too, and neither side answers the other. From the
    /// computer's Hello until iroh's connection came or was given up. In every other pair the peer's attempt dials, or
    /// waits for us to start the session, which such a dial does as well.
    fn quic_say_connecting(&self, ctx: &Ctx<'_>) {
        let pending = self.role == Role::Answerer
            && ctx.context.quic.phone
            && !self.quic.given_up
            && !self.quic.connection.as_ref().is_some_and(|c| c.remote_phone);
        let tells = self.session.as_ref().is_some_and(|s| s.remote_quic & quic_versions::TELLS_DIALS != 0);
        let on = pending && !tells && !self.ended && self.quic_peer(ctx) && !self.quic_carries() && !self.quic_beside();
        let within = Duration::from_secs_f64(START_WITHIN);
        szfriends_iroh::set_connecting(self.id, on.then(|| (self.peer(), within)));
    }

    /// The order tries direct again (a retry, a network change): a new connection, when none is pending or carries.
    pub(super) fn quic_open_direct(&mut self, ctx: &mut Ctx<'_>) {
        if self.role != Role::Offerer || !self.quic.started || self.quic.connection.is_some() {
            return;
        }
        self.quic_offer(ctx);
    }

    /// A new connection, and where this side's endpoint is to the friend; `NONE` when it cannot have one.
    fn quic_offer(&mut self, ctx: &mut Ctx<'_>) {
        let Some(id) = szfriends_iroh::local_id() else {
            log_line(&format!("online: attempt {} has no iroh connection to offer: no endpoint", self.id));
            return self.quic_send_none(ctx);
        };
        let endpoints = self.quic_local_addresses(ctx);
        let relay = szfriends_iroh::relay();
        if endpoints.is_empty() && relay.is_none() {
            log_line(&format!(
                "online: attempt {} has no iroh connection to offer: no relay and no usable direct address (of {}{})",
                self.id,
                szfriends_iroh::direct_addresses().len(),
                if ctx.context.direct_paths_blocked() { ", direct paths blocked" } else { "" }
            ));
            return self.quic_send_none(ctx);
        }
        let connection_id = ctx.context.next_connection_id();
        ctx.context.connections.insert(connection_id, (self.id, 0));
        self.quic.given_up = false;
        self.quic.connection = Some(IrohConnection {
            id: connection_id,
            remote: None,
            remote_phone: false,
            client: false,
            started: false,
            carries: None,
            deadline: ctx.context.now() + START_WITHIN,
            closer: None,
            watcher: None,
            standby: None,
            joined: false,
        });
        let flags = if ctx.context.quic.phone { quic_flags::PHONE } else { 0 };
        if self.role == Role::Offerer && !ctx.context.quic.phone {
            // We serve if the friend is a phone, which dials as soon as it answers: its connection may come first.
            szfriends_iroh::expect(connection_id, Duration::from_secs_f64(START_WITHIN));
        }
        self.send_items(vec![Item::iroh(&id, &endpoints, relay.as_deref(), flags)]);
        self.quic.tell_at = ctx.context.now() + TELL_EVERY;
        self.quic.told.clone_from(&endpoints);
        log_line(&format!(
            "online: attempt {} offers an iroh connection, {} address(es){}",
            self.id,
            endpoints.len(),
            if relay.is_some() { " and a relay" } else { "" }
        ));
    }

    /// This side's direct addresses for the friend: loopback only in tests, none while direct paths are blocked.
    fn quic_local_addresses(&self, ctx: &Ctx<'_>) -> Vec<(u8, String)> {
        if ctx.context.direct_paths_blocked() {
            return Vec::new();
        }
        let usable = |address: &SocketAddr| match classify_address(address.ip()) {
            AddressClass::Loopback => ctx.context.loopback_only,
            AddressClass::Unusable => false,
            _ => !ctx.context.loopback_only && address.port() != 0,
        };
        let mut out: Vec<(u8, String)> = Vec::new();
        for address in szfriends_iroh::direct_addresses().iter().filter(|a| usable(a)) {
            let (_, route) = route_of(Some(Via::Direct(*address)));
            let text = address.to_string();
            if !out.iter().any(|(_, t)| *t == text) {
                out.push((route.technique as u8, text));
            }
        }
        out
    }

    /// The order closes a kind: an iroh connection that carries on the relay goes with it (one pending stays, as it
    /// may still come on either).
    pub(super) fn quic_close(&mut self, kind: Kind) {
        let carries_relay = self.quic.connection.as_ref().and_then(|c| c.carries).is_some_and(|(k, _)| k == Kind::Relay);
        if kind == Kind::Relay && carries_relay {
            if let Some(close) = self.quic.connection.as_ref().and_then(|c| c.closer.as_ref()) {
                close();
            }
        }
    }

    pub(super) fn quic_close_all(&mut self) {
        szfriends_iroh::set_connecting(self.id, None);
        self.quic_remove();
        if let Some(held) = self.quic.held.take() {
            held.stream.writer.close();
        }
    }

    fn quic_remove(&mut self) {
        let Some(connection) = self.quic.connection.take() else { return };
        szfriends_iroh::expected(connection.id);
        if let Some(remote) = &connection.remote {
            szfriends_iroh::release(&remote.id);
        }
        if let Some(close) = &connection.closer {
            close();
        }
    }

    // --- What the friend sends ----------------------------------------------------------------------------------

    /// An Iroh item from the friend (authenticated: it came through the signalling session).
    pub(super) fn quic_item(&mut self, ctx: &mut Ctx<'_>, item: &Item) {
        if !self.quic_peer(ctx) {
            return;
        }
        let Some(id) = item.data(tag::ENDPOINT_ID).and_then(|d| <[u8; 32]>::try_from(d).ok()) else { return };
        let flags = item.byte(tag::QUIC_FLAGS);
        if flags & quic_flags::NONE != 0 {
            return self.quic_friend_has_none(ctx);
        }
        let direct = if ctx.context.direct_paths_blocked() { Vec::new() } else { self.quic_remote(ctx, item) };
        let relay = item.text(tag::RELAY).map(str::to_owned);
        let peer = PeerAddr { id, direct, relay };
        if flags & quic_flags::UPDATE != 0 {
            return self.quic_update(ctx, peer);
        }
        if self.quic.connection.as_ref().is_some_and(|c| c.carries.is_some()) || self.quic_beside() {
            return;
        }
        if self.role == Role::Answerer {
            // The friend's new connection: one of ours that did not carry gives way to it.
            self.quic_remove();
            self.quic_offer(ctx);
        }
        let Some(connection) = self.quic.connection.as_mut().filter(|c| !c.started) else { return };
        connection.remote = Some(peer);
        connection.remote_phone = flags & quic_flags::PHONE != 0;
        self.quic_start(ctx);
    }

    /// The addresses of `item` this side may reach: loopback only in tests, never an unusable address.
    fn quic_remote(&self, ctx: &Ctx<'_>, item: &Item) -> Vec<SocketAddr> {
        let Some(entries) = item.data(tag::ENDPOINTS).and_then(items::endpoints) else { return Vec::new() };
        let mut out: Vec<SocketAddr> = Vec::new();
        for (_, text) in entries {
            let Ok(address) = text.parse::<SocketAddr>() else { continue };
            let allowed = match classify_address(address.ip()) {
                AddressClass::Loopback => ctx.context.loopback_only,
                AddressClass::Unusable => false,
                _ => address.port() != 0,
            };
            if allowed && !out.contains(&address) {
                out.push(address);
            }
        }
        out
    }

    /// The friend moved: a dial toward where it is now opens the way there, and iroh's paths learn the addresses.
    /// While the relay carries, where the friend is now is kept for the next direct try, and this side answers with
    /// where it is (unless it just said), so both punch toward the other's current addresses.
    fn quic_update(&mut self, ctx: &mut Ctx<'_>, peer: PeerAddr) {
        if self.quic_pending() {
            // Where else the friend is, for the connection that is still to come.
            if !peer.direct.is_empty() {
                szfriends_iroh::punch(&PeerAddr { relay: None, ..peer }, PUNCH_WITHIN);
            }
            return;
        }
        if !self.quic_carries() {
            return;
        }
        szfriends_iroh::punch(&peer, PUNCH_WITHIN);
        let known = self.quic.connection.as_ref().and_then(|c| c.remote.as_ref()).map(|r| &r.direct);
        if known != Some(&peer.direct) {
            log_line(&format!(
                "online: attempt {} punches toward its friend's new addresses ({})",
                self.id,
                peer.direct.len()
            ));
        }
        let on_relay = self.quic_carries_on_relay();
        if let Some(connection) = self.quic.connection.as_mut() {
            if !peer.direct.is_empty() || connection.remote.is_none() {
                connection.remote = Some(peer);
            }
        }
        let answered_lately = self.quic.update_sent_at.is_some_and(|at| ctx.context.now() - at < UPDATE_ANSWER_AFTER);
        if on_relay && !answered_lately {
            self.quic_send_update(ctx);
        }
    }

    fn quic_carries_on_relay(&self) -> bool {
        self.quic.connection.as_ref().and_then(|c| c.carries).is_some_and(|(kind, _)| kind == Kind::Relay)
    }

    /// A direct try while iroh carries on the relay (the order's retry, the route planner's try): where this side is
    /// now goes to the friend, who punches toward it and answers with where it is; a dial toward where the friend was
    /// last opens the way from here. False when iroh does not carry on the relay.
    pub(super) fn quic_try_direct(&mut self, ctx: &mut Ctx<'_>) -> bool {
        if !self.quic_carries_on_relay() {
            return false;
        }
        if let Some(remote) = self.quic.connection.as_ref().and_then(|c| c.remote.clone()) {
            if !remote.direct.is_empty() {
                szfriends_iroh::punch(&remote, PUNCH_WITHIN);
            }
        }
        self.quic_send_update(ctx);
        true
    }

    fn quic_send_update(&mut self, ctx: &mut Ctx<'_>) {
        let Some(id) = szfriends_iroh::local_id() else { return };
        let endpoints = self.quic_local_addresses(ctx);
        let relay = szfriends_iroh::relay();
        let flags = quic_flags::UPDATE | if ctx.context.quic.phone { quic_flags::PHONE } else { 0 };
        self.quic.update_sent_at = Some(ctx.context.now());
        self.send_items(vec![Item::iroh(&id, &endpoints, relay.as_deref(), flags)]);
        self.quic.told = endpoints;
    }

    /// Whether the connection is still to come, both sides having said where they are.
    fn quic_pending(&self) -> bool {
        self.quic.connection.as_ref().is_some_and(|c| c.started && c.carries.is_none() && c.standby.is_none() && !c.joined)
    }

    /// An address this side learned after its offer (its outside one takes a moment, more without the relay) goes to
    /// the friend while the connection is still to come. An app from before does not take it then, and hears it with
    /// the next offer.
    fn quic_tell(&mut self, ctx: &mut Ctx<'_>) {
        if !self.quic_pending() || self.quic.tell_at > ctx.context.now() {
            return;
        }
        self.quic.tell_at = ctx.context.now() + TELL_EVERY;
        if self.quic_local_addresses(ctx).iter().any(|own| !self.quic.told.contains(own)) {
            self.quic_send_update(ctx);
        }
    }

    /// Dial or serve, once both sides know where the other is.
    fn quic_start(&mut self, ctx: &mut Ctx<'_>) {
        let (phone, role, now) = (ctx.context.quic.phone, self.role, ctx.context.now());
        let sink = ctx.context.inbox.clone();
        let Some(connection) = self.quic.connection.as_mut() else { return };
        let Some(remote) = connection.remote.clone().filter(|_| !connection.started) else { return };
        connection.client = match (phone, connection.remote_phone) {
            (true, false) => true,
            (false, true) => false,
            _ => role == Role::Offerer,
        };
        connection.started = true;
        connection.deadline = now + CONNECT_WITHIN.as_secs_f64() + 1.0;
        let id = connection.id;
        if connection.client {
            // Give mobile direct ICE a short head start. QUIC still runs next
            // to it for messaging if the peer has restrictive NAT.
            let delay = if phone && self.direct.is_some() {
                Duration::from_millis(350)
            } else {
                Duration::ZERO
            };
            szfriends_iroh::dial_after(
                &remote,
                CONNECT_WITHIN,
                delay,
                Box::new(move |result| sink(Input::Quic(id, QuicInput::Connected(result)))),
            );
        } else {
            // The offerer starts the session's handshake, whoever dials.
            let speaks = role == Role::Answerer;
            szfriends_iroh::claim(remote.id, speaks, Box::new(move |stream| sink(Input::Quic(id, QuicInput::Incoming(stream)))));
            // The way opens from here too, whatever the relay does meanwhile (ADR 0032).
            if !remote.direct.is_empty() {
                szfriends_iroh::punch(&PeerAddr { relay: None, ..remote.clone() }, PUNCH_WITHIN);
            }
        }
        szfriends_iroh::expected(id);
        log_line(&format!(
            "online: attempt {} iroh connection {}s, {} address(es){}",
            self.id,
            if connection.client { "dial" } else { "serve" },
            remote.direct.len(),
            if remote.relay.is_some() { " and a relay" } else { "" }
        ));
    }

    // --- What the connection reports -------------------------------------------------------------------------------

    pub(super) fn quic_input(&mut self, ctx: &mut Ctx<'_>, id: u64, input: QuicInput) {
        let current = self.quic.connection.as_ref().is_some_and(|c| c.id == id);
        match input {
            QuicInput::Connected(Ok(stream)) | QuicInput::Incoming(stream) if current && !self.ended => {
                self.quic_stream(ctx, stream);
            }
            QuicInput::Connected(Err(error)) if current && !self.ended => {
                log_line(&format!("online: attempt {}: no iroh connection ({error})", self.id));
                self.quic_failed(ctx);
            }
            QuicInput::Closed if current && !self.ended => self.quic_closed(ctx),
            _ => {}
        }
    }

    /// The session's stream: it carries, unless a data channel already does.
    fn quic_stream(&mut self, ctx: &mut Ctx<'_>, stream: QuicStream) {
        let Some(connection) = self.quic.connection.as_mut() else { return };
        if let Some(remote) = &connection.remote {
            szfriends_iroh::release(&remote.id);
        }
        let carrying = [self.direct, self.relay].into_iter().flatten().any(|n| {
            self.slots.get(&n).is_some_and(|s| s.open_streams > 0)
        });
        let (kind, route) = route_of(stream.via());
        let sink = ctx.context.inbox.clone();
        let id = connection.id;
        stream.when_closed(move || sink(Input::Quic(id, QuicInput::Closed)));
        connection.closer = Some(Box::new(stream.closer()));
        connection.watcher = Some(Box::new(stream.watcher()));
        if carrying {
            // A data channel carries: iroh stands by beside it, and joins once its path is direct.
            connection.deadline = ctx.context.now() + WATCH_EVERY;
            self.quic.deferred = [false; 2];
            if kind == Kind::Relay {
                connection.standby = Some(stream);
                log_line(&format!(
                    "online: attempt {}: a data channel carries; iroh's connection stands by on the relay",
                    self.id
                ));
            } else {
                self.quic_join(ctx, stream, route);
            }
            return;
        }
        connection.carries = Some((kind, route));
        connection.deadline = ctx.context.now() + WATCH_EVERY;
        self.quic.deferred = [false; 2];
        if let Some(held) = self.quic.held.take() {
            held.stream.writer.close();
        }
        // The data channels are no longer needed: forgotten first, so their ends report nothing.
        self.close_slot(self.direct);
        self.close_slot(self.relay);
        self.connected = true;
        let initiator = self.role == Role::Offerer;
        ctx.out.push(Output::QuicStream { attempt: self.id, friend: self.peer(), stream, route, initiator });
        log_line(&format!(
            "online: attempt {} carries the session over iroh ({}, technique {})",
            self.id,
            if kind == Kind::Relay { "relay" } else { "direct" },
            route.technique as u8
        ));
        let (now, random) = (ctx.context.now(), ctx.context.random());
        let actions = self.order.stream_opened(kind, route, now, random);
        self.perform(ctx, actions);
    }

    /// iroh's direct path beside the data channel that carries: a session of its own, which the helper's session race
    /// and groups take as another member of the pair's group.
    fn quic_join(&mut self, ctx: &mut Ctx<'_>, stream: QuicStream, route: Route) {
        let (id, friend, initiator) = (self.id, self.peer(), self.role == Role::Offerer);
        let Some(connection) = self.quic.connection.as_mut() else { return };
        connection.joined = true;
        ctx.out.push(Output::QuicStream { attempt: id, friend, stream, route, initiator });
        log_line(&format!(
            "online: attempt {}: iroh's direct path joins beside the data channel (technique {})",
            self.id,
            route.technique as u8
        ));
    }

    /// The data channel that carried is gone: iroh's connection beside it carries now, whether it stood by on the
    /// relay or had joined directly. False when there is none.
    pub(super) fn quic_take_over(&mut self, ctx: &mut Ctx<'_>) -> bool {
        let now = ctx.context.now();
        let (id, friend, initiator) = (self.id, self.peer(), self.role == Role::Offerer);
        let Some(connection) = self.quic.connection.as_mut().filter(|c| c.carries.is_none()) else { return false };
        let (kind, route) = if let Some(stream) = connection.standby.take() {
            let (kind, route) = route_of(connection.watcher.as_ref().and_then(|watch| watch()).or(stream.via()));
            ctx.out.push(Output::QuicStream { attempt: id, friend, stream, route, initiator });
            (kind, route)
        } else if connection.joined {
            connection.joined = false;
            route_of(connection.watcher.as_ref().and_then(|watch| watch()))
        } else {
            return false;
        };
        connection.carries = Some((kind, route));
        connection.deadline = now + WATCH_EVERY;
        log_line(&format!(
            "online: attempt {}: the data channel ended; iroh's connection carries ({}, technique {})",
            self.id,
            if kind == Kind::Relay { "relay" } else { "direct" },
            route.technique as u8
        ));
        self.close_slot(self.direct);
        self.close_slot(self.relay);
        let random = ctx.context.random();
        let actions = self.order.carrier_replaced(kind, route, now, random);
        self.perform(ctx, actions);
        true
    }

    /// Whether iroh's connection stands by or joined beside a data channel.
    fn quic_beside(&self) -> bool {
        self.quic.connection.as_ref().is_some_and(|c| c.standby.is_some() || c.joined)
    }

    fn quic_closed(&mut self, ctx: &mut Ctx<'_>) {
        let carried = self.quic.connection.as_ref().and_then(|c| c.carries);
        log_line(&format!("online: attempt {}: its iroh connection ended", self.id));
        self.quic_remove();
        self.quic.given_up = true;
        if let Some((kind, _)) = carried {
            let actions = self.order.stream_closed(kind);
            self.perform(ctx, actions);
        }
    }

    /// The connection did not come (its time ran out, the dial failed): the friend hears this side has none.
    fn quic_failed(&mut self, ctx: &mut Ctx<'_>) {
        log_line(&format!("online: attempt {}: its iroh connection did not connect", self.id));
        if self.quic.connection.as_ref().is_some_and(|c| c.started) {
            szfriends_iroh::search_failed();
        }
        self.quic_remove();
        self.quic_send_none(ctx);
    }

    /// Tells the friend this side has no iroh connection to offer; this side's data channels go on at once.
    fn quic_send_none(&mut self, ctx: &mut Ctx<'_>) {
        let id = szfriends_iroh::local_id().unwrap_or([0; 32]);
        self.send_items(vec![Item::iroh(&id, &[], None, quic_flags::NONE)]);
        self.quic_give_up(ctx);
    }

    /// The friend has no iroh connection to offer: ours goes, and data channels go on.
    fn quic_friend_has_none(&mut self, ctx: &mut Ctx<'_>) {
        if self.quic_carries() {
            return;
        }
        log_line(&format!("online: attempt {}: the friend has no iroh connection", self.id));
        if self.quic_pending() {
            // Their time ran out a moment before ours.
            szfriends_iroh::search_failed();
        }
        self.quic_remove();
        self.quic_give_up(ctx);
    }

    /// No iroh connection will carry: a data channel held for one goes on, and a data channel's failure held back
    /// reaches the order.
    fn quic_give_up(&mut self, ctx: &mut Ctx<'_>) {
        self.quic.given_up = true;
        self.quic_release(ctx);
        for kind in [Kind::Direct, Kind::Relay] {
            if std::mem::take(&mut self.quic.deferred[slot(kind)]) && !self.ended {
                let (now, random) = (ctx.context.now(), ctx.context.random());
                let actions = self.order.connection_failed(kind, now, random);
                self.perform(ctx, actions);
            }
        }
    }

    // --- Beside the data channels --------------------------------------------------------------------------------

    /// A data channel's stream: on to the session now, or `None` while the iroh connection may still carry (it waits,
    /// at most [`HOLD`]) or when it carries already (it closes).
    pub(super) fn quic_stream_ready(
        &mut self,
        ctx: &mut Ctx<'_>,
        number: u8,
        kind: Kind,
        stream: ChannelStream,
        route: Route,
    ) -> Option<(ChannelStream, Route)> {
        // iroh carrying on a direct path keeps carrying; on the relay it gives way to a direct data channel.
        let iroh_on_relay =
            self.quic.connection.as_ref().and_then(|c| c.carries).is_some_and(|(_, r)| r.technique == Technique::Relay);
        if self.quic_carries() && !(kind == Kind::Direct && iroh_on_relay) {
            self.close_slot(Some(number));
            stream.writer.close();
            return None;
        }
        // A direct data channel never waits for iroh (nor gives way to its relay); the relay's waits, since iroh may
        // come direct.
        let waits = self.quic_peer(ctx) && !self.quic.given_up && kind == Kind::Relay;
        if !waits || self.quic.held.is_some() {
            return Some((stream, route));
        }
        let until = ctx.context.now() + HOLD;
        self.quic.held = Some(Held { number, kind, stream, route, until });
        None
    }

    fn quic_release(&mut self, ctx: &mut Ctx<'_>) {
        let Some(held) = self.quic.held.take() else { return };
        let current = [self.direct, self.relay].contains(&Some(held.number));
        if current && !self.ended {
            self.deliver_stream(ctx, held.number, held.kind, held.stream, held.route);
        } else {
            held.stream.writer.close();
        }
    }

    /// A data channel of `kind` failed while the iroh connection may still come (the friend closes its data channels
    /// once iroh carries on its side, a moment before ours does): `true` when the order hears of it later.
    pub(super) fn quic_defers_failure(&mut self, kind: Kind) -> bool {
        let pending = self.quic.connection.as_ref().is_some_and(|c| c.carries.is_none()) && !self.quic_beside();
        if pending {
            self.quic.deferred[slot(kind)] = true;
        }
        pending
    }

    pub(super) fn quic_deadline(&self) -> f64 {
        let connection = self.quic.connection.as_ref().map_or(f64::INFINITY, |c| c.deadline);
        let connection = if self.quic_pending() { connection.min(self.quic.tell_at) } else { connection };
        self.quic.held.as_ref().map_or(connection, |h| h.until.min(connection))
    }

    pub(super) fn quic_timers(&mut self, ctx: &mut Ctx<'_>) {
        let now = ctx.context.now();
        if self.quic.held.as_ref().is_some_and(|h| h.until <= now) {
            self.quic_release(ctx);
        }
        self.quic_tell(ctx);
        let Some(connection) = self.quic.connection.as_mut().filter(|c| c.deadline <= now) else { return };
        if connection.carries.is_none() && (connection.standby.is_some() || connection.joined) {
            // Beside the data channel: the one on the relay joins once its path is direct.
            connection.deadline = now + WATCH_EVERY;
            let (kind, route) = route_of(connection.watcher.as_ref().and_then(|watch| watch()));
            if kind == Kind::Direct && route.technique != Technique::None {
                if let Some(stream) = connection.standby.take() {
                    self.quic_join(ctx, stream, route);
                }
            }
            return;
        }
        if connection.carries.is_none() {
            return self.quic_failed(ctx);
        }
        connection.deadline = now + WATCH_EVERY;
        self.quic_moved(ctx);
    }

    /// Tells the order when the connection that carries runs on another path than at the last look.
    pub(super) fn quic_moved(&mut self, ctx: &mut Ctx<'_>) {
        let Some(connection) = self.quic.connection.as_mut() else { return };
        let Some((kind, route)) = connection.carries else { return };
        let moved = connection.watcher.as_ref().map(|watch| route_of(watch()).1).filter(|r| *r != route);
        if let Some(moved) = moved.filter(|r| r.technique != Technique::None) {
            connection.carries = Some((kind, moved));
            log_line(&format!(
                "online: attempt {}: iroh's connection moved (technique {})",
                self.id,
                moved.technique as u8
            ));
            let (now, random) = (ctx.context.now(), ctx.context.random());
            let actions = self.order.route_changed(kind, moved, now, random);
            self.perform(ctx, actions);
        }
    }

    /// The network changed: iroh moves its connection itself; the friend hears this side's new addresses, toward
    /// which it dials once to open the way.
    pub(super) fn quic_network_changed(&mut self, ctx: &mut Ctx<'_>) {
        if !self.quic_carries() {
            return;
        }
        szfriends_iroh::network_changed();
        self.quic_send_update(ctx);
    }
}
