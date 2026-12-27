//! Prepare a second direct star while the current mixer is still present.
//! The creator only introduces already accepted participants. A link carries
//! no media until both ends independently confirm loss of the previous mixer.
mod pipe;
use super::*;
pub(in crate::service::calls) use pipe::Pipe;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddrV6, TcpListener, TcpStream, UdpSocket},
    sync::mpsc::{sync_channel, Receiver},
};
use szfriends_core::identity::Identity;
type Key = [u8; 32];
type Id = [u8; 16];
const REGISTER: u8 = 20;
const INTRO: u8 = 21;
const REMOVE: u8 = 22;
const HELLO: u8 = 23;
const TAKEOVER: u8 = 24;
const READY: u8 = 25;
const BYE: u8 = 26;
const UNREADY: u8 = 27;

#[derive(Clone)]
pub(in crate::service::calls) struct Permit {
    pub group: String,
    pub creator: String,
    pub key: Key,
}
impl Permit {
    pub fn valid(&self, state: &State) -> bool {
        state.store.conference_peer(&self.group, &self.creator, &self.key, false).unwrap_or(false)
    }
}

impl State {
    /// A direct ICE pair keeps its Internet carrier even on the same Wi-Fi.
    /// Only the platform's route for the pinned address can make it local.
    fn standby_peer(&self, carrier: &str, peer: Option<SocketAddr>) -> Option<SocketAddr> {
        let peer = peer?;
        match carrier {
            "lan" | "p2p_wifi" => {}
            "internet" if matches!(self.path_route(Some(peer)), RouteMethod::Lan | RouteMethod::PeerToPeerWifi) => {}
            _ => return None,
        }
        // Bind the listener in the same address family as the dialer, which
        // decodes IPv4-mapped introduction addresses to IPv4.
        match peer.ip().to_canonical() {
            IpAddr::V4(ip) => Some(SocketAddr::from((ip, peer.port()))),
            IpAddr::V6(_) => Some(peer),
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    registrations: BTreeMap<u64, Vec<u8>>,
    leader: Option<u64>,
    pairs: BTreeMap<u64, Id>,
    pub(super) ready: HashSet<u64>,
}
impl Room {
    pub(super) fn configure(&mut self, state: &mut State) {
        let plan = &mut self.plan;
        plan.registrations.retain(|link, _| self.legs.get(link).is_some_and(|l| l.call.phase == Phase::Active));
        // Prefer an actual listening LAN endpoint. A Bluetooth-only guest
        // can be first to answer without blocking the rest of the group.
        let live_leader = plan.leader.filter(|l| plan.registrations.contains_key(l));
        let elected = live_leader.filter(|_| !plan.ready.is_empty()).or_else(|| {
            plan.registrations
                .iter()
                .min_by_key(|(link, reg)| {
                    let c = &self.legs[link].call;
                    let listener = u16::from_be_bytes([reg[80], reg[81]]) >= 1024;
                    let lan = state.standby_peer(c.route, c.peer).is_some();
                    (!(lan && listener), c.route == "bluetooth", Some(**link) != live_leader, **link)
                })
                .map(|(&link, _)| link)
        });
        let retired = plan
            .pairs
            .iter()
            .filter_map(|(&l, &id)| (elected != plan.leader || !plan.registrations.contains_key(&l)).then_some((l, id)))
            .collect::<Vec<_>>();
        for (l, id) in retired {
            plan.pairs.remove(&l);
            plan.ready.remove(&l);
            for link in [Some(l), plan.leader].into_iter().flatten() {
                if let Some(leg) = self.legs.get(&link) {
                    state.call_send(link, &control(leg.call.id, REMOVE).with(tag::DATA, id));
                }
            }
        }
        plan.leader = elected;
        let Some(leader) = elected else { return };
        for &other in plan.registrations.keys() {
            if other == leader || plan.pairs.contains_key(&other) {
                continue;
            }
            let mut id = [0; 16];
            szfriends_crypto::random_bytes(&mut id);
            for (local, remote) in [(leader, other), (other, leader)] {
                let c = &self.legs[&local].call;
                let target = &self.legs[&remote].call;
                let mut data = id.to_vec();
                data.push(u8::from(local == leader));
                data.extend(&plan.registrations[&remote]);
                // Only a connect address observed on the authenticated LAN
                // stream may be forwarded. Guests cannot supply an address.
                let ip = state
                    .standby_peer(c.route, c.peer)
                    .and_then(|_| state.standby_peer(target.route, target.peer))
                    .map(|a| match a.ip() {
                        IpAddr::V4(ip) => ip.to_ipv6_mapped(),
                        IpAddr::V6(ip) => ip,
                    });
                data.extend(ip.unwrap_or(Ipv6Addr::UNSPECIFIED).octets());
                state.call_send(local, &control(c.id, INTRO).with(tag::DATA, data));
            }
            plan.pairs.insert(other, id);
        }
    }
    pub(super) fn plan_frame(&mut self, link: u64, id: Id, step: u8, data: &[u8]) {
        let Some(c) = self.legs.get(&link).map(|l| &l.call) else { return };
        if !c.group_media || c.id != id || c.phase != Phase::Active {
            return;
        }
        if step == UNREADY && self.plan.pairs.get(&link).is_some_and(|pair| pair == data) {
            self.plan.ready.remove(&link);
        }
        if step == REGISTER && data.len() == 82 {
            self.plan.registrations.entry(link).or_insert_with(|| data.to_vec());
        } else if step == READY && self.plan.pairs.get(&link).is_some_and(|pair| pair == data) {
            self.plan.ready.insert(link);
        }
    }
}

fn contact_tag(group: &str, key: &Key) -> Id {
    szfriends_crypto::blake2b::<16>(None, &[b"SZ Chat conference contact", group.as_bytes(), key])
}
struct Pair {
    key: Key,
    static_key: Key,
    tag: Id,
    leader: bool,
    endpoint: Option<SocketAddr>,
    connecting: Option<Receiver<Option<TcpStream>>>,
    tried: Option<Instant>,
    link: Option<u64>,
    sent: Option<Instant>,
    confirmed: bool,
    takeover: bool,
    notified: bool,
    controls: Vec<Frame>,
}

#[derive(Default)]
pub(super) struct Backup {
    keys: Option<Identity>,
    socket: Option<TcpListener>,
    pairs: HashMap<Id, Pair>,
    registered: bool,
    pub lost: Option<Instant>,
    announced: bool,
}
impl Backup {
    pub(in crate::service::calls) fn runs_on(&self, link: u64) -> bool {
        self.pairs.values().any(|pair| pair.link == Some(link))
    }
    fn register(&mut self, state: &mut State, link: u64, id: Id, group: &str) {
        if self.registered || self.lost.is_some() {
            return;
        }
        // Bind to the local interface used for this authenticated LAN path.
        // A Bluetooth or public Internet session opens no extra listener.
        let socket = state.direct_peer(link).and_then(|(peer, route)| {
            let peer = state.standby_peer(route, peer)?;
            let route = UdpSocket::bind(SocketAddr::new(
                if peer.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() },
                0,
            ))
            .ok()?;
            route.connect(peer).ok()?;
            let mut local = route.local_addr().ok()?;
            local.set_port(0);
            if local.ip().is_loopback() && !state.notify.test_home {
                return None;
            }
            if let (SocketAddr::V6(ours), SocketAddr::V6(theirs)) = (&mut local, peer) {
                if ours.ip().is_unicast_link_local() {
                    ours.set_scope_id(theirs.scope_id());
                }
            }
            TcpListener::bind(local).ok().filter(|s| s.set_nonblocking(true).is_ok())
        });
        let port = socket.as_ref().and_then(|s| s.local_addr().ok()).map_or(0, |a| a.port());
        let identity = Identity::generate();
        let mut data = identity.public_key().to_vec();
        data.extend(identity.static_public_key());
        data.extend(contact_tag(group, &state.identity.public_key()));
        data.extend(port.to_be_bytes());
        if state.call_send(link, &control(id, REGISTER).with(tag::DATA, data)) {
            self.keys = Some(identity);
            self.socket = socket;
            self.registered = true;
        }
    }
    fn introduce(&mut self, data: &[u8], test: bool, peer: Option<SocketAddr>) {
        if data.len() != 115 || self.keys.is_none() || self.lost.is_some() {
            return;
        }
        let id: Id = data[..16].try_into().unwrap();
        let leader = data[16] == 1;
        if data[16] > 1 || self.pairs.values().any(|p| p.leader != leader) || (!leader && !self.pairs.is_empty()) {
            return;
        }
        let key: Key = data[17..49].try_into().unwrap();
        if self.pairs.values().any(|p| p.key == key) {
            return;
        }
        let port = u16::from_be_bytes(data[97..99].try_into().unwrap());
        let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&data[99..]).unwrap());
        let endpoint = local_endpoint(ip, port, test, peer);
        self.pairs.entry(id).or_insert(Pair {
            key,
            leader,
            endpoint,
            static_key: data[49..81].try_into().unwrap(),
            tag: data[81..97].try_into().unwrap(),
            connecting: None,
            tried: None,
            link: None,
            sent: None,
            confirmed: false,
            takeover: false,
            notified: false,
            controls: Vec::new(),
        });
    }
}
fn local_endpoint(ip: Ipv6Addr, port: u16, test: bool, peer: Option<SocketAddr>) -> Option<SocketAddr> {
    if port < 1024 {
        return None;
    }
    let peer = peer?;
    if let Some(ip) = ip.to_ipv4_mapped() {
        let other = match peer.ip() {
            IpAddr::V4(v) => v,
            IpAddr::V6(v) => v.to_ipv4_mapped()?,
        };
        let permitted = if test {
            ip == Ipv4Addr::LOCALHOST && other.is_loopback()
        } else {
            ip.is_private() && !matches!(ip.octets()[3], 0 | 255) && other.octets()[..3] == ip.octets()[..3]
        };
        return permitted.then(|| SocketAddr::from((ip, port)));
    }
    let SocketAddr::V6(v) = peer else { return None };
    if ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_loopback()
        || test
        || v.ip().octets()[..8] != ip.octets()[..8]
        || ip.to_ipv4().is_some()
    {
        return None;
    }
    Some(SocketAddr::V6(SocketAddrV6::new(ip, port, 0, v.scope_id())))
}

impl Guest {
    pub(in crate::service::calls) fn withdraw(&self, state: &mut State) {
        for (&id, p) in &self.backup.pairs {
            if let Some(link) = p.link.filter(|&l| p.confirmed && state.matches_pair(p, l, &self.group)) {
                state.call_send(link, &control(id, BYE));
            }
        }
    }
}

impl Calls {
    pub(crate) fn preparing_conference(&self, key: &Key) -> bool {
        let Some(g) = self.current.as_ref().and_then(|c| c.guest.as_ref()) else { return false };
        if g.backup.pairs.is_empty() {
            return false;
        }
        let expected = contact_tag(&g.group, key);
        g.backup.pairs.values().any(|p| p.tag == expected && p.link.is_none())
    }
}

impl State {
    fn add_pipe(&mut self, pipe: Pipe) -> u64 {
        let link = self.reserve_session_id();
        self.calls.pipes.insert(link, pipe);
        link
    }
    fn matches_pair(&self, p: &Pair, link: u64, group: &str) -> bool {
        if self.direct_peer(link).is_none() {
            return false;
        }
        if let Some(pipe) = self.calls.pipes.get(&link) {
            return pipe.channel.remote_identity() == Some(&p.key);
        }
        self.sessions.map.get(&link).is_some_and(|s| {
            s.channel.group_media() && s.channel.remote_identity().is_some_and(|k| contact_tag(group, k) == p.tag)
        }) && self.trusted_caller(link).is_some()
    }
    // The new link can deliver TAKEOVER and its first controls in one read.
    // Keep only bounded control frames after bilateral consent, never media.
    pub(in crate::service::calls) fn early_control(&mut self, link: u64, id: Id, step: u8, f: &Frame) -> bool {
        if !matches!(step, PATH | COUNT | REGISTER | INTRO | REMOVE | 14..=18 | 28 | 29 | END) {
            return false;
        }
        let Some(g) = self.calls.current.as_mut().and_then(|c| c.guest.as_mut()) else {
            return false;
        };
        let Some(p) = g.backup.pairs.get_mut(&id) else {
            return false;
        };
        if p.link != Some(link) || !p.takeover || !p.confirmed {
            return false;
        }
        if p.controls.len() < 32 {
            p.controls.push(f.clone());
        }
        true
    }

    pub(in crate::service::calls) fn handoff_frame(&mut self, link: u64, id: Id, step: u8, data: &[u8]) {
        if let Some(room) = self.calls.room.as_mut() {
            room.plan_frame(link, id, step, data);
            return;
        }
        let mut reconsider = false;
        let Some(mut c) = self.calls.current.take() else { return };
        if c.group_media && c.phase == Phase::Active {
            if let Some(g) = c.guest.as_mut() {
                if c.link == link && c.id == id {
                    if step == INTRO {
                        let before = g.backup.pairs.len();
                        g.backup.introduce(data, self.notify.test_home, self.standby_peer(c.route, c.peer));
                        reconsider = g.backup.pairs.len() != before;
                    }
                    if step == REMOVE && data.len() == 16 {
                        g.backup.pairs.remove(data);
                    }
                } else if let Some(p) = g.backup.pairs.get_mut(&id) {
                    if data.is_empty() && self.matches_pair(p, link, &g.group) && p.link.is_none_or(|l| l == link) {
                        if step == HELLO {
                            p.link = Some(link);
                            p.confirmed = true;
                        }
                        if step == TAKEOVER && p.confirmed {
                            p.takeover = true;
                        }
                        if step == BYE {
                            g.backup.pairs.remove(&id);
                        }
                    }
                }
            }
        }
        self.calls.current = Some(c);
        if reconsider {
            self.schedule_reconsider_after(0.);
            self.reach_online();
        }
    }
    pub(in crate::service::calls) fn pump_pipes(&mut self) {
        let mut events = Vec::new();
        let mut closed = Vec::new();
        for (&link, pipe) in &mut self.calls.pipes {
            let mut frames = Vec::new();
            if !pipe.pump(&mut frames) {
                // A mixer can send END and close this call-only socket in one
                // turn. Keep the authenticated pipe for the normal call-id and
                // peer checks on final controls, never infer hangup from EOF.
                closed.push(link);
                frames.retain(|f| matches!(f.get(tag::STEP), Some(&[END]) | Some(&[BYE]) | Some(&[REMOVE])));
            }
            events.extend(frames.into_iter().map(|frame| (link, frame)));
        }
        for (link, frame) in events {
            // A standby socket is never an incoming-call listener.
            if !matches!(frame.get(tag::STEP), Some(&[INVITE]) | Some(&[INVITE_GROUP])) {
                self.call_frame(link, &frame);
            }
        }
        for link in closed {
            self.calls.pipes.remove(&link);
        }
    }
    pub(in crate::service::calls) fn trim_pipes(&mut self) {
        let calls = &mut self.calls;
        calls.pipes.retain(|&link, pipe| {
            if calls.room.as_ref().is_some_and(|r| r.legs.contains_key(&link)) {
                return true;
            }
            calls.current.as_ref().is_some_and(|c| {
                c.link == link
                    || c.guest.as_ref().is_some_and(|g| {
                        g.backup.pairs.values().any(|p| {
                            p.link == Some(link)
                                || p.link.is_none() && pipe.channel.remote_identity().is_none_or(|k| k == &p.key)
                        })
                    })
            })
        });
    }
    pub(in crate::service::calls) fn lose_mixer(&mut self) -> bool {
        let Some(c) = self.calls.current.as_mut() else {
            return false;
        };
        if !c.group_media || c.phase != Phase::Active {
            return false;
        }
        let Some(g) = c.guest.as_mut() else { return false };
        if g.backup.pairs.is_empty() {
            return false;
        }
        g.backup.lost.get_or_insert_with(Instant::now);
        c.media = None;
        c.video = Default::default();
        c.udp = None;
        true
    }
    pub(in crate::service::calls) fn old_leg_dead(&self, c: &Call) -> bool {
        self.direct_peer(c.link) != Some((c.peer, c.route)) || c.heard.elapsed() > Duration::from_secs(7)
    }
    pub(in crate::service::calls) fn is_reconnecting(&self) -> bool {
        self.calls.current.as_ref().and_then(|c| c.guest.as_ref()).is_some_and(|g| g.backup.lost.is_some())
    }
    pub(in crate::service::calls) fn backup_poll(&mut self) {
        let Some(mut c) = self.calls.current.take() else {
            return;
        };
        if !c.group_media || c.phase != Phase::Active || c.guest.is_none() {
            self.calls.current = Some(c);
            return;
        }
        let g = c.guest.as_ref().unwrap();
        let permit = g.permit.clone();
        if !permit.valid(self) || self.removed_computer() {
            self.calls.current = Some(c);
            self.end_call();
            return;
        }
        let dead = self.old_leg_dead(&c);
        let g = c.guest.as_mut().unwrap();
        let backup = &mut g.backup;
        if dead {
            c.media = None;
            c.udp = None;
            c.video = Default::default();
            backup.lost.get_or_insert_with(Instant::now);
        }
        backup.register(self, c.link, c.id, &g.group);
        backup.prepare(self, &g.group, c.link, c.id);
        let Some(lost) = backup.lost else {
            self.calls.current = Some(c);
            return;
        };
        // Every handoff, including consecutive warm takeovers, must expose
        // one explicit recovery boundary to clear the previous room’s video.
        if !backup.announced {
            backup.announced = true;
            self.calls.current = Some(c);
            return;
        }
        let ready: Vec<_> = backup
            .pairs
            .iter()
            .filter_map(|(&id, p)| (p.confirmed && p.takeover).then_some((id, p.link?, p.leader)))
            .collect();
        if ready.is_empty() || (ready.len() < backup.pairs.len() && lost.elapsed() < Duration::from_millis(450)) {
            if !backup.pairs.is_empty() && lost.elapsed() < Duration::from_secs(4) {
                self.calls.current = Some(c);
            }
            return;
        }
        let lead = ready[0].2;
        let mut legs = BTreeMap::new();
        let mut stage = stage::Stage::default();
        let public = g.local;
        let mut controls = Vec::new();
        for (id, link, _) in ready {
            let Some((peer, route)) = self.direct_peer(link) else { continue };
            let now = Instant::now();
            let mut next = Call {
                owner: c.owner,
                link,
                id,
                peer,
                device: Default::default(),
                anywhere: false,
                datagrams: None,
                phase: Phase::Active,
                name: "Participant".into(),
                conversation: g.group.clone(),
                route,
                started: now,
                polled: now,
                heard: now,
                pulse: now,
                moved: now,
                moves: 0,
                falls: 0,
                their_moves: None,
                line: gap::Line::new(false),
                unconfirmed: false,
                answered: None,
                theirs: false,
                ours: false,
                adaptive: true,
                group_media: true,
                conference: true,
                allow_udp: c.allow_udp,
                udp: None,
                media: None,
                video: Default::default(),
                permit: Some(permit.clone()),
                guest: (!lead).then(|| Guest {
                    group: g.group.clone(),
                    title: g.title.clone(),
                    count: 2,
                    permit: permit.clone(),
                    local: public,
                    backup: Default::default(),
                }),
            };
            if next.activate().is_err() {
                continue;
            }
            if let Some(p) = backup.pairs.get_mut(&id) {
                controls.extend(p.controls.drain(..).map(|f| (link, f)));
            }
            // Last reliable signal goes before any media for the new star.
            self.call_send(link, &control(id, TAKEOVER));
            if let Some(path) = next.offer() {
                self.call_send(link, &path);
            }
            if !lead {
                self.calls.current = Some(next);
                break;
            }
            next.video.hub(|| stage.guest());
            legs.insert(link, Leg { call: next, buffered: VecDeque::new() });
        }
        if !legs.is_empty() {
            let now = Instant::now();
            self.calls.room = Some(Room {
                owner: c.owner,
                waiting: Default::default(),
                group: g.group.clone(),
                title: g.title.clone(),
                id: public,
                started: now,
                seen: now,
                checked: None,
                count: 0,
                connected: true,
                last_request: None,
                stage,
                group_media: true,
                legs,
                plan: Default::default(),
                continuing: true,
            });
        }
        for (link, f) in controls {
            self.call_frame(link, &f);
        }
    }
}

impl Backup {
    fn prepare(&mut self, state: &mut State, group: &str, old: u64, call: Id) {
        let Some(local) = self.keys.as_ref() else { return };
        if let Some(server) = self.socket.as_ref() {
            // Refuse pending inbound IK handshakes beyond current invitations.
            for _ in 0..4 {
                let Ok((socket, _)) = server.accept() else { break };
                let allowed =
                    self.pairs.values().filter(|p| p.leader && p.link.is_none()).map(|p| p.key).collect::<Vec<_>>();
                if allowed.is_empty() || state.calls.pipes.len() > self.pairs.len() + 3 {
                    continue;
                }
                if let Some(pipe) = Pipe::new(socket, local, None, allowed) {
                    state.add_pipe(pipe);
                }
            }
        }
        for (&id, p) in &mut self.pairs {
            if let Some(link) = p.link {
                if !state.calls.pipes.contains_key(&link) && state.direct_peer(link).is_none() {
                    if p.notified && self.lost.is_none() {
                        state.call_send(old, &control(call, UNREADY).with(tag::DATA, id));
                    }
                    p.link = None;
                    p.controls.clear();
                    p.sent = None;
                    p.confirmed = false;
                    p.takeover = false;
                    p.notified = false;
                }
            }
            if p.link.is_none() && !p.leader {
                // Only the dialer chooses. The listener binds the matching HELLO
                // so concurrent Friends routes cannot disagree on which to use.
                p.link = state
                    .sessions
                    .map
                    .keys()
                    .copied()
                    .filter(|l| *l != old && state.matches_pair(p, *l, group))
                    .min_by_key(|l| state.line_rank(&state.sessions.map[l]));
            }
            if p.link.is_none() && !p.leader {
                if let Some(endpoint) = p.endpoint {
                    if p.connecting.is_none() && p.tried.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                        let (tx, rx) = sync_channel(1);
                        let _ = std::thread::Builder::new().name("conference-connect".into()).spawn(move || {
                            let _ = tx.send(TcpStream::connect_timeout(&endpoint, Duration::from_millis(700)).ok());
                        });
                        p.connecting = Some(rx);
                        p.tried = Some(Instant::now());
                    }
                    if let Some(result) = p.connecting.as_ref().and_then(|r| r.try_recv().ok()) {
                        p.connecting = None;
                        if let Some(pipe) = result.and_then(|s| Pipe::new(s, local, Some(p), Vec::new())) {
                            p.link = Some(state.add_pipe(pipe));
                        }
                    }
                }
            }
            let Some(link) = p.link else { continue };
            if !state.matches_pair(p, link, group) {
                continue;
            }
            if p.sent
                .is_none_or(|t| self.lost.is_some_and(|lost| t < lost) || t.elapsed() >= Duration::from_millis(350))
                && (!p.confirmed || p.sent.is_none() || self.lost.is_some())
            {
                if state.call_send(link, &control(id, HELLO)) {
                    if self.lost.is_some() && p.confirmed {
                        state.call_send(link, &control(id, TAKEOVER));
                    }
                    p.sent = Some(Instant::now());
                }
            }
            if p.confirmed && !p.notified && self.lost.is_none() && !p.leader {
                p.notified = state.call_send(old, &control(call, READY).with(tag::DATA, id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standby_addresses_are_direct_and_scoped() {
        let endpoint = |addr: &str, port| {
            local_endpoint(addr.parse().unwrap(), port, false, Some("192.168.1.2:60000".parse().unwrap()))
        };
        assert!(endpoint("::ffff:192.168.1.8", 55122).is_some());
        for ip in ["::ffff:192.168.1.255", "::ffff:192.168.2.2", "::ffff:127.0.0.1", "::ffff:8.8.8.8", "::", "::1"] {
            assert!(endpoint(ip, 55122).is_none());
        }
        assert!(endpoint("::ffff:192.168.1.8", 80).is_none());
        let v6 = Some("[fd11:5::a]:8000".parse().unwrap());
        assert!(local_endpoint("fd11:5::1".parse().unwrap(), 55122, false, v6).is_some());
        assert!(local_endpoint("fd11:6::1".parse().unwrap(), 55122, false, v6).is_none());
    }
}
