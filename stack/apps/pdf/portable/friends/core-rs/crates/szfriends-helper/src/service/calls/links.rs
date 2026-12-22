//! Call media is pinned to the authenticated stream and its original carrier.
use super::{Call, SocketAddr, State};
use crate::service::nearby::LinkMeta;
use std::time::Duration;
use szfriends_core::wire::RouteMethod;

fn path(meta: &LinkMeta, declared: RouteMethod) -> Option<(Option<SocketAddr>, &'static str)> {
    use RouteMethod::*;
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
        display_route(call.route, self.path_route(call.peer))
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
                    && s.channel.initiator_route() == route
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
        if !channel.direct_calls() || !channel.is_established() || channel.is_closed() {
            return None;
        }
        path(&session.meta, channel.initiator_route())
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
        assert!(path(&meta, RouteMethod::Bluetooth).is_none());
        meta.transport = Some("L2CAP");
        assert_eq!(path(&meta, RouteMethod::Bluetooth), Some((None, "bluetooth")));
        assert!(path(&meta, RouteMethod::Lan).is_none());
        meta.voice_path = Some(PathWatch(Arc::new(|| "127.0.0.1:1".parse().ok())));
        assert!(path(&meta, RouteMethod::Bluetooth).is_none());
        meta.dialed_route = RouteMethod::Relay;
        assert!(path(&meta, RouteMethod::Bluetooth).is_none());
        assert!(path(&meta, RouteMethod::Internet).is_none());
        assert!(path(&meta, RouteMethod::Relay).is_none());
        meta.transport = None;
        meta.dialed_route = RouteMethod::Internet;
        assert!(path(&meta, RouteMethod::Internet).is_some());
        meta.iroh_peer = Some([1; 32]);
        assert!(path(&meta, RouteMethod::Internet).is_none());
        meta.iroh_peer = None;
        meta.voice_path = Some(PathWatch(Arc::new(|| None)));
        assert!(path(&meta, RouteMethod::Internet).is_none());
        meta.native_tcp = true;
        meta.dialed_route = RouteMethod::Lan;
        assert_eq!(path(&meta, RouteMethod::Lan), Some((None, "lan")));
        meta.superseded = true;
        assert!(path(&meta, RouteMethod::Lan).is_none());
    }
}
