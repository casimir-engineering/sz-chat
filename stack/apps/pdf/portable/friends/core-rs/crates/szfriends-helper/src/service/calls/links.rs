//! Call media is pinned to the authenticated stream and its original carrier. An iroh connection is one carrier
//! whichever path it takes: the local network, the Internet, or a relay server when nothing else works. When the
//! session a call runs on gives way to another one with the same device, the call goes on there.
use super::{Call, SocketAddr, State};
use crate::service::nearby::LinkMeta;
use std::time::Duration;
use szfriends_core::wire::RouteMethod;

/// Two of the pulses that come every 0.8 s, and half a second.
const SILENT: Duration = Duration::from_millis(2100);
/// Until the caller has heard of the answer and let its other invitations go.
const ANSWERED: Duration = Duration::from_secs(3);

/// How long a call stays where it went before it looks for something better. Each fall to a slower route costs two
/// seconds of sound, so after a second one it waits longer; two good minutes forget them.
fn steady(falls: u8) -> Duration {
    Duration::from_secs(match falls {
        0 | 1 => 3,
        2 => 20,
        _ => 60,
    })
}
const FORGOTTEN: Duration = Duration::from_secs(120);
/// How long the better one has to be up, and how lately heard.
const UP: Duration = Duration::from_secs(1);
const HEARD: Duration = Duration::from_millis(1500);

fn path(meta: &LinkMeta, declared: RouteMethod, anywhere: bool) -> Option<(Option<SocketAddr>, &'static str)> {
    use RouteMethod::*;
    if anywhere && !meta.superseded && !meta.token_admitted && (meta.iroh_peer.is_some() || declared == Relay) {
        return match declared {
            Lan => Some((Option::None, "lan")),
            PeerToPeerWifi => Some((Option::None, "p2p_wifi")),
            Internet | Relay => Some((Option::None, "internet")),
            _ => Option::None,
        };
    }
    if meta.superseded || meta.token_admitted || meta.dialed_route != declared || meta.iroh_peer.is_some() {
        return Option::None;
    }
    if declared == Bluetooth {
        return (meta.transport == Some("L2CAP") && !meta.native_tcp && meta.voice_path.is_none())
            .then_some((Option::None, "bluetooth"));
    }
    let route = match declared {
        Lan => "lan",
        PeerToPeerWifi => "p2p_wifi",
        Internet => "internet",
        _ => return Option::None,
    };
    let peer = (meta.voice_path.as_ref()?.0)();
    if meta.native_tcp {
        // A Bonjour endpoint may have no numeric address. Only its original
        // authenticated stream is then usable, with no UDP negotiation.
        if !matches!(declared, Lan | PeerToPeerWifi) {
            return Option::None;
        }
    } else if peer.is_none() {
        return Option::None;
    }
    Some((peer, route))
}

fn slowness(route: &str) -> u8 {
    match route {
        "lan" => 0,
        "p2p_wifi" => 1,
        "internet" => 2,
        _ => 3,
    }
}

/// ICE is negotiated through the online service but can select a pair on
/// the same LAN. This label never changes the pinned carrier or its policy.
fn display_route(carrier: &'static str, path: RouteMethod) -> &'static str {
    match (carrier, path) {
        ("internet", RouteMethod::Lan) => "lan",
        ("internet", RouteMethod::PeerToPeerWifi) => "p2p_wifi",
        _ => carrier,
    }
}

impl State {
    pub(super) fn call_display_route(&self, call: &Call) -> &'static str {
        let iroh = self.sessions.map.get(&call.link).filter(|s| s.meta.iroh_peer.is_some());
        if let Some(watch) = iroh.and_then(|s| s.meta.iroh_path.as_ref()) {
            return match (watch.0)().map(|at| self.path_route(Some(at))) {
                Some(RouteMethod::Lan) => "lan",
                Some(RouteMethod::PeerToPeerWifi) => "p2p_wifi",
                _ => "internet",
            };
        }
        display_route(call.route, self.path_route(call.peer))
    }

    /// Another session with the same device that takes this call.
    fn other_link(&self, c: &Call) -> Option<u64> {
        if !c.anywhere || c.guest.is_some() {
            return None;
        }
        (self.sessions.map.iter())
            .filter(|(&link, s)| link != c.link && s.channel.remote_identity() == Some(&c.device))
            .filter(|(&link, _)| self.takes_call(link, c))
            // One that was heard just now first: of several silent ones, the call would go back and forth past it.
            .min_by_key(|(&link, s)| (self.quiet(link, SILENT), self.line_rank(s), link))
            .map(|(&link, _)| link)
    }

    /// Whether nothing at all came on this session for so long.
    pub(super) fn quiet(&self, link: u64, long: Duration) -> bool {
        self.sessions.map.get(&link).is_none_or(|s| {
            szfriends_core::session::monotonic_now().saturating_sub(s.channel.last_heard()) > long
        })
    }

    /// Whether `link` is a session with the device of `c` on which the call can go on.
    pub(super) fn takes_call(&self, link: u64, c: &Call) -> bool {
        c.anywhere
            && c.guest.is_none()
            && self.sessions.map.get(&link).is_some_and(|s| {
                s.channel.remote_identity() == Some(&c.device) && s.channel.calls_anywhere()
            })
            && self.direct_peer(link).is_some()
            && self.trusted_caller(link).is_some_and(|(conversation, _)| conversation == c.conversation)
    }

    /// Nothing heard on its connection for a while: a network that went away says so only much later.
    fn silent(c: &Call) -> bool {
        // Sound and pictures that come are a sign of life too, sooner after a gap than the next pulse.
        let heard = if c.keeps() && c.line.pulse_due(c.heard) { c.line.last().max(c.heard) } else { c.heard };
        c.phase == super::Phase::Active && heard.elapsed() > SILENT && c.moved.elapsed() > SILENT
    }

    pub(super) fn on_its_link(&self, c: &Call) -> bool {
        self.direct_peer(c.link) == Some((c.peer, c.route))
    }

    pub(super) fn move_call(&mut self, c: &mut Call, link: u64) {
        let Some((peer, route)) = self.direct_peer(link) else { return };
        crate::log!("call: goes on over session #{link} instead of #{}", c.link);
        if c.moved.elapsed() > FORGOTTEN {
            c.falls = 0;
        }
        c.falls = c.falls.saturating_add(u8::from(slowness(route) > slowness(c.route)));
        (c.link, c.peer, c.route, c.moved) = (link, peer, route, std::time::Instant::now());
        c.moves += 1;
        c.datagrams = self.sessions.map.get(&link).and_then(|s| s.meta.datagrams.clone());
        if let Some(media) = c.media.as_mut().filter(|_| route != "bluetooth") {
            media.leaves_bluetooth();
        }
        if c.phase == super::Phase::Active {
            if c.keeps() {
                self.call_send(link, &c.resume());
            }
            c.open_path();
            for frame in c.to_say_again() {
                self.call_send(link, &frame);
            }
        }
    }

    /// The current call goes on over another session with the device when its own is gone.
    pub(super) fn follow_call(&mut self) {
        let Some(mut c) = self.calls.current.take() else { return };
        if !self.on_its_link(&c) || Self::silent(&c) {
            // Its own session on another path counts too, for a call that waits.
            let same = || (c.waits() && !self.on_its_link(&c) && self.takes_call(c.link, &c)).then_some(c.link);
            if let Some(link) = self.other_link(&c).or_else(same) {
                self.move_call(&mut c, link);
                // The invitation may have gone with the other session: whoever has it already lets a second one pass.
                if c.phase == super::Phase::Outgoing && !c.conference && c.heard == c.started && c.link == link {
                    self.call_send(link, &super::control(c.id, super::INVITE));
                }
            }
        } else if let Some(link) = self.better_link(&c) {
            self.move_call(&mut c, link);
        }
        self.line_seen(&mut c);
        self.calls.current = Some(c);
    }

    /// How good a session is for a call, the best first: iroh by the way it takes now, which can have changed since it
    /// began. The relay before Bluetooth, which has no room for a picture. A data channel only after iroh, which is
    /// about to replace it.
    pub(in crate::service) fn line_rank(&self, s: &crate::service::sessions::Session) -> (u8, bool) {
        let watch = s.meta.iroh_path.as_ref().filter(|_| s.meta.iroh_peer.is_some());
        let route = watch.map_or(s.channel.initiator_route(), |watch| self.path_route((watch.0)()));
        let rank = match route {
            RouteMethod::Lan => 0,
            RouteMethod::PeerToPeerWifi => 1,
            RouteMethod::Internet => 2,
            RouteMethod::Relay => 3,
            _ => 4,
        };
        (rank, s.channel.iroh_first() && s.meta.iroh_peer.is_none())
    }

    /// A session on a better route than the call's own, up for a moment and heard just now: a call does not stay on
    /// Bluetooth once the network is back. One side decides, the lower device; the other follows its word. Not again
    /// right after a move, and ever later after each fall (`steady`).
    fn better_link(&self, c: &Call) -> Option<u64> {
        if !c.keeps() || c.phase != super::Phase::Active || c.moved.elapsed() < steady(c.falls) || self.identity.public_key() > c.device {
            return None;
        }
        let rank = |link: &u64| self.sessions.map.get(link).map(|s| self.line_rank(s));
        let now = szfriends_core::store::unix_now();
        let up = |s: &crate::service::sessions::Session| s.meta.live_at.is_some_and(|at| now - at > UP.as_secs_f64());
        let own = rank(&c.link)?;
        (self.sessions.map.iter())
            .filter(|(&link, s)| link != c.link && up(s) && self.takes_call(link, c) && !self.quiet(link, HEARD))
            .filter_map(|(link, _)| Some((rank(link)?, *link)))
            .filter(|(better, _)| better.0 < own.0)
            .min()
            .map(|(_, link)| link)
    }

    /// Whether a group's call runs on this session, or an invitation came on it that no app has seen yet.
    pub(in crate::service) fn group_call_on(&self, link: u64) -> bool {
        self.calls.room.as_ref().is_some_and(|room| room.has_leg(link))
            || self.calls.early.as_ref().is_some_and(|early| early.link == link)
            || self.calls.current.as_ref().is_some_and(|c| {
                c.link == link && (c.guest.is_some() || c.conference)
                    || c.guest.as_ref().is_some_and(|guest| guest.runs_on(link))
            })
    }

    /// The other side of `c` says something about it on `link`: it moved there. When both moved at once, to different
    /// ones, the lower device's choice stands.
    pub(super) fn follow_peer(&mut self, c: &mut Call, link: u64, step: u8) {
        if c.link == link || !self.takes_call(link, c) {
            return;
        }
        // A call that waits may just have moved to a session as dead as the one before.
        let dead = c.keeps() && self.quiet(c.link, SILENT);
        let stays = self.on_its_link(c) && !Self::silent(c) && !dead;
        if stays && step == super::PULSE {
            return;
        }
        if stays && step == super::gap::RESUME && self.identity.public_key() < c.device {
            self.call_send(c.link, &c.resume());
            return;
        }
        // The caller gave up another of the connections it rang on, not the call: that END comes on this one too.
        let answered = self.calls.answered.is_some_and(|at| at.elapsed() < ANSWERED);
        if stays && step == super::END && (c.phase == super::Phase::Incoming || c.phase == super::Phase::Active && answered) {
            return;
        }
        if stays && matches!(step, super::PATH | super::ACCEPT) && c.their_moves.is_some() {
            // Their numbered word says where they go on; these may be from before the gap.
            return;
        }
        if stays && step == super::PATH && self.identity.public_key() < c.device {
            if let Some(offer) = c.offer() {
                self.call_send(c.link, &offer);
            }
            return;
        }
        self.move_call(c, link);
    }

    /// Allow a newly accepted local friend time to establish an IK lane.
    /// A direct ICE pair already on the LAN can be used immediately. Read
    /// only the ordinary path watcher here; the voice watcher pins a call.
    pub(super) fn defer_call_link(&self, link: u64, conversation: &str, elapsed: Duration) -> bool {
        let session = &self.sessions.map[&link];
        let route = session.channel.initiator_route();
        // Two L2CAP dials can cross. The higher initiator key loses the
        // race (nearby/links.rs), sometimes just after its first INVITE.
        // Give only that newly opened stream a moment to settle.
        if route == RouteMethod::Bluetooth
            && session.meta.live_at.is_some_and(|since| szfriends_core::store::unix_now() - since < 0.45)
            && session.channel.remote_identity().is_some_and(|peer| {
                (self.identity.public_key() > *peer) == session.channel.is_initiator()
            })
        {
            return true;
        }
        if session.channel.calls_anywhere() && route != RouteMethod::Bluetooth {
            return false;
        }
        if elapsed >= Duration::from_millis(1250) || !matches!(route, RouteMethod::Internet | RouteMethod::Bluetooth) {
            return false;
        }
        let local = |r| matches!(r, RouteMethod::Lan | RouteMethod::PeerToPeerWifi);
        if route == RouteMethod::Internet
            && session.meta.iroh_path.as_ref().is_some_and(|watch| local(self.path_route((watch.0)())))
        {
            return false;
        }
        self.sessions.open_for(conversation).iter().any(|id| local(self.sessions.map[id].channel.initiator_route()))
            || self.nearby.merger.candidates().iter().any(|candidate| {
                candidate.conversation_id.as_deref() == Some(conversation)
                    && candidate.sightings.iter().any(|s| local(s.route))
            })
    }

    /// A fresh Nearby acceptance retains the XX chat channel. Even an IK
    /// session can be running on a migrating carrier. Neither can take a call.
    pub(crate) fn needs_call_lane(&self, head: u64, conversation: &str, route: RouteMethod) -> bool {
        self.calls.dialing(conversation)
            && matches!(route, RouteMethod::Lan | RouteMethod::PeerToPeerWifi)
            && !self.sessions.map.iter().any(|(&link, s)| {
                self.head_of(link) == head
                    && (s.channel.initiator_route() == route || s.meta.iroh_peer.is_some())
                    && self.direct_peer(link).is_some()
                    && (self.calls.room.is_none() || s.channel.group_calls())
            })
    }

    pub(super) fn direct_peer(&self, link: u64) -> Option<(Option<SocketAddr>, &'static str)> {
        if let Some(p) = self.calls.pipes.get(&link) {
            return (p.channel.group_media() && p.channel.is_established() && !p.channel.is_closed())
                .then_some((Some(p.peer), "lan"));
        }
        let session = self.sessions.map.get(&link)?;
        let channel = &session.channel;
        if !(channel.direct_calls() || channel.calls_anywhere()) || !channel.is_established() || channel.is_closed() {
            return None;
        }
        path(&session.meta, channel.initiator_route(), channel.calls_anywhere())
    }

    pub(super) fn audio_backlog(&self, link: u64) -> usize {
        if let Some(p) = self.calls.pipes.get(&link) {
            return p.channel.control_backlog();
        }
        self.sessions.map.get(&link).map_or(0, |s| s.channel.control_backlog())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nearby::stream::PathWatch;
    use std::sync::Arc;

    #[test]
    fn only_direct_online_carrier_follows_local_path_label() {
        use RouteMethod::*;
        assert_eq!(display_route("internet", Lan), "lan");
        assert_eq!(display_route("internet", PeerToPeerWifi), "p2p_wifi");
        assert_eq!(display_route("internet", Internet), "internet");
        assert_eq!(display_route("internet", Relay), "internet");
        assert_eq!(display_route("bluetooth", Lan), "bluetooth");
        assert_eq!(display_route("p2p_wifi", Lan), "p2p_wifi");
        assert_eq!(display_route("lan", Internet), "lan");
    }

    #[test]
    fn remote_declaration_never_changes_the_actual_carrier() {
        let mut meta = LinkMeta { dialed_route: RouteMethod::Bluetooth, ..Default::default() };
        assert!(path(&meta, RouteMethod::Bluetooth, false).is_none());
        meta.transport = Some("L2CAP");
        assert_eq!(path(&meta, RouteMethod::Bluetooth, false), Some((None, "bluetooth")));
        assert!(path(&meta, RouteMethod::Lan, false).is_none());
        meta.voice_path = Some(PathWatch(Arc::new(|| "127.0.0.1:1".parse().ok())));
        assert!(path(&meta, RouteMethod::Bluetooth, false).is_none());
        meta.dialed_route = RouteMethod::Relay;
        assert!(path(&meta, RouteMethod::Bluetooth, false).is_none());
        assert!(path(&meta, RouteMethod::Internet, false).is_none());
        assert!(path(&meta, RouteMethod::Relay, false).is_none());
        meta.transport = None;
        meta.dialed_route = RouteMethod::Internet;
        assert!(path(&meta, RouteMethod::Internet, false).is_some());
        meta.iroh_peer = Some([1; 32]);
        assert!(path(&meta, RouteMethod::Internet, false).is_none());
        meta.iroh_peer = None;
        meta.voice_path = Some(PathWatch(Arc::new(|| None)));
        assert!(path(&meta, RouteMethod::Internet, false).is_none());
        meta.native_tcp = true;
        meta.dialed_route = RouteMethod::Lan;
        assert_eq!(path(&meta, RouteMethod::Lan, false), Some((None, "lan")));
        meta.superseded = true;
        assert!(path(&meta, RouteMethod::Lan, false).is_none());
    }
}
