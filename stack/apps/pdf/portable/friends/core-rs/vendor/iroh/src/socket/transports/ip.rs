use std::{
    io,
    net::{IpAddr, SocketAddr, SocketAddrV4, SocketAddrV6},
    num::NonZeroUsize,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use ipnet::{Ipv4Net, Ipv6Net};
use n0_watcher::Watchable;
use netwatch::{UdpSender, UdpSocket};
use pin_project::pin_project;
use tracing::{debug, info, trace};

use super::{RecvInfo, Transmit};
use crate::metrics::{EndpointMetrics, SocketMetrics};

#[derive(Debug)]
pub(crate) struct IpTransport {
    config: Config,
    socket: Arc<UdpSocket>,
    local_addr: Watchable<SocketAddr>,
    metrics: Arc<SocketMetrics>,
    /// szf: datagrams the shaper holds on the way in (`crate::szf`, change 2).
    arrivals: crate::szf::Arrivals,
    /// szf: the second socket, only beside the IPv4 one for any address (`crate::szf`, change 15).
    away: Option<Arc<crate::szf::Away>>,
    /// Its state as last seen, and what the shaper holds of it.
    away_now: (u64, Option<Arc<UdpSocket>>, crate::szf::Arrivals),
}

impl std::fmt::Display for IpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let version = if self.config.is_ipv4() { "v4" } else { "v6" };
        write!(f, "IpTransport({version})")
    }
}

/// IP transport configuration
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum Config {
    /// General IPv4 binding
    V4 {
        /// The IP address to bind on
        ip_net: Ipv4Net,
        /// The port to bind on
        port: u16,
        /// Is binding mandatory?
        is_required: bool,
        /// Is this a default route?
        is_default: bool,
    },
    /// General IPv6 binding
    V6 {
        /// The IP address to bind on
        ip_net: Ipv6Net,
        /// The scope id.
        scope_id: u32,
        /// The port to bind on
        port: u16,
        /// Is binding mandatory?
        is_required: bool,
        /// Is this a default route?
        is_default: bool,
    },
}

impl Config {
    /// Is this a v4 config.
    pub(crate) fn is_ipv4(&self) -> bool {
        matches!(self,  | Self::V4 { .. })
    }

    /// Is this a v6 config.
    pub(crate) fn is_ipv6(&self) -> bool {
        matches!(self, | Self::V6 { .. })
    }

    /// Returns the prefix len for the address.
    pub(crate) fn prefix_len(&self) -> u8 {
        match self {
            Self::V4 { ip_net, .. } => ip_net.prefix_len(),
            Self::V6 { ip_net, .. } => ip_net.prefix_len(),
        }
    }

    /// Is this a default config?
    pub(crate) fn is_default(&self) -> bool {
        match self {
            Self::V4 { is_default, .. } => *is_default,
            Self::V6 { is_default, .. } => *is_default,
        }
    }

    /// Is this required to bind.
    pub(crate) fn is_required(&self) -> bool {
        match self {
            Self::V4 { is_required, .. } => *is_required,
            Self::V6 { is_required, .. } => *is_required,
        }
    }

    pub(crate) fn is_valid_default_addr(&self, src: Option<IpAddr>, dst: SocketAddr) -> bool {
        match src {
            Some(src) => match (self, src) {
                (Self::V4 { is_default, .. }, IpAddr::V4(_)) => *is_default,
                (Self::V6 { is_default, .. }, IpAddr::V6(_)) => *is_default,
                _ => false,
            },
            None => match (self, dst) {
                (Self::V4 { is_default, .. }, SocketAddr::V4(_)) => *is_default,
                (Self::V6 { is_default, .. }, SocketAddr::V6(_)) => *is_default,
                _ => false,
            },
        }
    }

    /// Does this configuration match to send to the given `src` and `dst` address.
    pub(crate) fn is_valid_send_addr(&self, src: Option<IpAddr>, dst: SocketAddr) -> bool {
        match src {
            Some(src) => match (self, src) {
                (Self::V4 { ip_net, .. }, IpAddr::V4(src)) => {
                    ip_net.addr().is_unspecified() || ip_net.addr() == src
                }
                (Self::V6 { ip_net, .. }, IpAddr::V6(src)) => {
                    ip_net.addr().is_unspecified() || ip_net.addr() == src
                }
                _ => false,
            },
            None => {
                match (self, dst) {
                    (Self::V4 { ip_net, .. }, SocketAddr::V4(dst_v4)) => {
                        ip_net.contains(dst_v4.ip())
                    }
                    (
                        Self::V6 {
                            ip_net, scope_id, ..
                        },
                        SocketAddr::V6(dst_v6),
                    ) => {
                        if ip_net.contains(dst_v6.ip()) {
                            return true;
                        }
                        if dst_v6.ip().is_unicast_link_local() {
                            // If we have a link local interface, use the scope id
                            if *scope_id == dst_v6.scope_id() {
                                return true;
                            }
                        }
                        false
                    }
                    _ => false,
                }
            }
        }
    }
}

impl From<Config> for SocketAddr {
    fn from(value: Config) -> Self {
        match value {
            Config::V4 { ip_net, port, .. } => {
                SocketAddr::V4(SocketAddrV4::new(ip_net.addr(), port))
            }
            Config::V6 {
                ip_net,
                scope_id,
                port,
                ..
            } => SocketAddr::V6(SocketAddrV6::new(ip_net.addr(), port, 0, scope_id)),
        }
    }
}

impl IpTransport {
    pub(crate) fn bind(config: Config, metrics: Arc<SocketMetrics>) -> io::Result<Self> {
        let addr: SocketAddr = config.into();
        debug!(?addr, "binding");
        // szf: on Apple platforms a socket on one interface's own address shares the port of the unspecified one, in
        // either order of binding (a network change binds them again) (`crate::szf`, change 8).
        let socket = if !cfg!(target_vendor = "apple") || addr.ip().is_loopback() {
            netwatch::UdpSocket::bind_full(addr)
        } else {
            let opts = netwatch::BindOptions::new()
                .configure_socket(|socket, _| socket2::SockRef::from(&socket).set_reuse_address(true));
            netwatch::UdpSocket::bind_with(addr, opts)
        }
        .inspect_err(|err| {
            debug!(%addr, "failed to bind: {err:#}");
        })?;
        let local_addr = socket.local_addr()?;
        debug!(%addr, %local_addr, "successfully bound");
        // Currently gets updated on manual rebind
        // TODO: update when UdpSocket under the hood rebinds automatically
        let any_v4 = local_addr.is_ipv4() && local_addr.ip().is_unspecified();
        let local_addr = Watchable::new(local_addr);

        Ok(Self {
            away: any_v4.then(Default::default),
            away_now: Default::default(),
            config,
            socket: Arc::new(socket),
            local_addr,
            metrics,
            arrivals: Default::default(),
        })
    }

    /// NOTE: Receiving on a closed socket will return [`Poll::Pending`] indefinitely.
    pub(super) fn poll_recv(
        &mut self,
        cx: &mut Context,
        bufs: &mut [io::IoSliceMut<'_>],
        metas: &mut [noq_udp::RecvMeta],
        recv_infos: &mut [RecvInfo],
    ) -> Poll<io::Result<usize>> {
        assert_eq!(bufs.len(), metas.len(), "non matching bufs & metas");
        assert_eq!(
            bufs.len(),
            recv_infos.len(),
            "non matching bufs & recv_infos"
        );
        // szf: through the shaper when one is installed (`crate::szf`, change 2).
        let polled = match crate::szf::shaper() {
            Some(shaper) => {
                crate::szf::poll_recv(shaper, &mut self.arrivals, &self.socket, cx, bufs, metas)
            }
            None => self.socket.poll_recv_noq(cx, bufs, metas),
        };
        let (polled, second) = match polled {
            Poll::Pending => (self.poll_recv_away(cx, bufs, metas), true),
            ready => (ready, false),
        };
        if let (Some(away), Poll::Ready(Ok(n))) = (&self.away, &polled) {
            for (buf, meta) in bufs.iter().zip(metas.iter()).take(*n) {
                away.outside.hear(&buf[..meta.len]);
                away.note_heard(meta.addr, second);
            }
        }
        match polled {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(n)) => {
                for i in 0..n {
                    let meta = &mut metas[i];
                    let recv_info = &mut recv_infos[i];
                    if meta.addr.is_ipv4() {
                        // The AsyncUdpSocket is an AF_INET6 socket and needs to show this
                        // as coming from an IPv4-mapped IPv6 addresses, since Noq will
                        // use those when sending on an INET6 socket.
                        let v6_ip = match meta.addr.ip() {
                            IpAddr::V4(ipv4_addr) => ipv4_addr.to_ipv6_mapped(),
                            IpAddr::V6(ipv6_addr) => ipv6_addr,
                        };
                        meta.addr = SocketAddr::new(v6_ip.into(), meta.addr.port());
                    }
                    // The transport addresses are internal to iroh and we always want those
                    // to remain the canonical address.
                    *recv_info = RecvInfo::from_addr(
                        SocketAddr::new(meta.addr.ip().to_canonical(), meta.addr.port()).into(),
                    );
                }
                Poll::Ready(Ok(n))
            }
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
        }
    }

    /// szf: what the second socket received (`crate::szf`, change 15).
    fn poll_recv_away(
        &mut self,
        cx: &mut Context,
        bufs: &mut [io::IoSliceMut<'_>],
        metas: &mut [noq_udp::RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let Some(away) = &self.away else {
            return Poll::Pending;
        };
        let changes = away.changes();
        if changes != self.away_now.0 {
            self.away_now = (changes, away.socket(), Default::default());
        }
        let (_, socket, arrivals) = &mut self.away_now;
        let polled = match (socket, crate::szf::shaper()) {
            (Some(socket), Some(shaper)) => crate::szf::poll_recv(shaper, arrivals, socket, cx, bufs, metas),
            (Some(socket), None) => socket.poll_recv_noq(cx, bufs, metas),
            (None, _) => Poll::Pending,
        };
        match polled {
            Poll::Ready(Ok(n)) => Poll::Ready(Ok(n)),
            // Its troubles are not the endpoint's: the next try replaces it.
            Poll::Ready(Err(err)) => {
                debug!("the second IPv4 socket failed: {err:#}");
                away.close();
                away.wake_on_change(cx, changes);
                Poll::Pending
            }
            Poll::Pending => {
                away.wake_on_change(cx, changes);
                Poll::Pending
            }
        }
    }

    pub(super) fn local_addr_watch(&self) -> n0_watcher::Direct<SocketAddr> {
        self.local_addr.watch()
    }

    pub(super) fn max_receive_segments(&self) -> NonZeroUsize {
        self.socket.gro_segments()
    }

    pub(super) fn may_fragment(&self) -> bool {
        self.socket.may_fragment()
    }

    pub(crate) fn bind_addr(&self) -> SocketAddr {
        self.config.into()
    }

    pub(super) fn create_network_change_sender(&self) -> IpNetworkChangeSender {
        IpNetworkChangeSender {
            socket: self.socket.clone(),
            local_addr: self.local_addr.clone(),
            away: self.away.clone(),
        }
    }

    pub(super) fn create_sender(&self) -> IpSender {
        let sender = self.socket.clone().create_sender();
        IpSender {
            config: self.config,
            sender,
            metrics: self.metrics.clone(),
            socket: self.socket.clone(),
            away: self.away.clone(),
            away_now: (0, None),
        }
    }
}

#[derive(Debug)]
pub(super) struct IpNetworkChangeSender {
    socket: Arc<UdpSocket>,
    local_addr: Watchable<SocketAddr>,
    away: Option<Arc<crate::szf::Away>>,
}

impl IpNetworkChangeSender {
    pub(super) fn rebind(&self) -> io::Result<()> {
        let old_addr = self.local_addr.get();
        // szf: another network starts on the endpoint's own port again (`crate::szf`, change 15).
        if let Some(away) = &self.away {
            away.close();
        }
        self.socket.rebind()?;
        let addr = self.socket.local_addr()?;
        self.local_addr.set(addr).ok();
        trace!("rebound from {} to {}", old_addr, addr);

        Ok(())
    }

    /// szf: opens the second socket on another port, where this transport has one (`crate::szf`, change 15).
    pub(super) fn try_elsewhere(&self) -> Option<io::Result<u16>> {
        self.away.as_ref().map(|away| away.open())
    }

    /// szf: asks for the outside address of the socket that Internet tries go out on (`crate::szf`, change 16).
    /// `afresh`: what was heard before no longer counts.
    pub(super) fn ask_outside(&self, afresh: bool) {
        if let Some(away) = &self.away {
            if afresh {
                away.outside.forget();
            }
            let socket = away.socket().unwrap_or_else(|| self.socket.clone());
            away.outside.ask(&socket);
        }
    }

    /// szf: the outside address heard last, if any (`crate::szf`, change 16).
    pub(super) fn outside(&self) -> Option<Arc<crate::szf::Outside>> {
        self.away.as_ref().map(|away| away.outside.clone())
    }

    pub(super) fn on_network_change(&self, _info: &crate::socket::Report) {
        // Nothing to do for now
    }
}

#[derive(Debug, Clone)]
#[pin_project]
pub(super) struct IpSender {
    config: Config,
    #[pin]
    sender: UdpSender,
    metrics: Arc<SocketMetrics>,
    /// szf: what the shaper's held datagrams go out on (`crate::szf`, change 2).
    socket: Arc<UdpSocket>,
    /// szf: the second socket (`crate::szf`, change 15), and as last seen.
    away: Option<Arc<crate::szf::Away>>,
    away_now: (u64, Option<(UdpSender, Arc<UdpSocket>)>),
}

impl IpSender {
    pub(super) fn max_transmit_segments(&self) -> NonZeroUsize {
        self.sender.max_transmit_segments()
    }

    pub(super) fn is_valid_send_addr(&self, src: Option<IpAddr>, dst: &SocketAddr) -> bool {
        self.config.is_valid_send_addr(src, *dst)
    }

    pub(super) fn is_valid_default_addr(&self, src: Option<IpAddr>, dst: &SocketAddr) -> bool {
        self.config.is_valid_default_addr(src, *dst)
    }

    /// Creates a canonical socket address.
    ///
    /// We may be asked to send IPv4-mapped IPv6 addresses.  But our sockets are configured
    /// to only send their actual family.  So we need to map those back to the canonical
    /// addresses.
    #[inline]
    fn canonical_addr(addr: SocketAddr) -> SocketAddr {
        SocketAddr::new(addr.ip().to_canonical(), addr.port())
    }

    /// szf: whether what goes to `dst` leaves by the second socket (`crate::szf`, change 15).
    pub(super) fn goes_away(&mut self, dst: SocketAddr) -> bool {
        let Some(away) = &self.away else {
            return false;
        };
        let changes = away.changes();
        if changes != self.away_now.0 {
            self.away_now = (changes, away.socket().map(|socket| (socket.clone().create_sender(), socket)));
        }
        self.away_now.1.is_some() && crate::szf::public_v4(dst) && !away.own_port_only(dst)
    }

    pub(super) fn poll_send(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context,
        dst: SocketAddr,
        src: Option<IpAddr>,
        transmit: &Transmit<'_>,
    ) -> Poll<io::Result<()>> {
        if !self.goes_away(dst) {
            return self.poll_send_on(cx, dst, src, transmit);
        }
        if self.away.as_ref().is_some_and(|away| away.unheard(dst)) {
            // Best effort: the second socket's result stands.
            let _ = self.as_mut().poll_send_on(cx, dst, src, transmit);
        }
        self.swap_sockets();
        let polled = self.as_mut().poll_send_on(cx, dst, src, transmit);
        self.swap_sockets();
        polled
    }

    fn swap_sockets(&mut self) {
        let Self { sender, socket, away_now: (_, Some((away_sender, away_socket))), .. } = self else {
            return;
        };
        std::mem::swap(sender, away_sender);
        std::mem::swap(socket, away_socket);
    }

    fn poll_send_on(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context,
        dst: SocketAddr,
        src: Option<IpAddr>,
        transmit: &Transmit<'_>,
    ) -> Poll<io::Result<()>> {
        let total_bytes = transmit.contents.len() as u64;
        // szf: through the shaper when one is installed and active (`crate::szf`, change 2).
        if let Some(shaper) = crate::szf::shaper() {
            let peer = crate::szf::canonical(dst);
            if shaper.active() {
                let destination = Self::canonical_addr(dst);
                let size = transmit
                    .segment_size
                    .unwrap_or(transmit.contents.len())
                    .max(1);
                for (index, datagram) in transmit.contents.chunks(size).enumerate() {
                    match shaper.datagram(peer, true, datagram.len()) {
                        crate::szf::Verdict::Drop => {}
                        crate::szf::Verdict::At(at) => crate::szf::send_later(
                            at,
                            &self.socket,
                            destination,
                            src,
                            transmit.ecn,
                            datagram,
                        ),
                        crate::szf::Verdict::Pass => {
                            let one = noq_udp::Transmit {
                                destination,
                                ecn: transmit.ecn,
                                contents: datagram,
                                segment_size: None,
                                src_ip: src,
                            };
                            match Pin::new(&mut self.sender).poll_send(&one, cx) {
                                Poll::Ready(_) => {}
                                // Nothing went yet: noq tries again when woken. Later datagrams of a batch are
                                // lost, as a full queue would lose them.
                                Poll::Pending if index == 0 => return Poll::Pending,
                                Poll::Pending => break,
                            }
                        }
                    }
                }
                return Poll::Ready(Ok(()));
            }
        }
        let res = Pin::new(&mut self.sender).poll_send(
            &noq_udp::Transmit {
                destination: Self::canonical_addr(dst),
                ecn: transmit.ecn,
                contents: transmit.contents,
                segment_size: transmit.segment_size,
                src_ip: src,
            },
            cx,
        );

        match res {
            Poll::Ready(Ok(res)) => {
                // szf: counted for the shaper's byte counts (`crate::szf`, change 2).
                if let Some(shaper) = crate::szf::shaper() {
                    shaper.passed(crate::szf::canonical(dst), true, total_bytes as usize);
                }
                match dst {
                    SocketAddr::V4(_) => {
                        self.metrics.send_ipv4.inc_by(total_bytes);
                    }
                    SocketAddr::V6(_) => {
                        self.metrics.send_ipv6.inc_by(total_bytes);
                    }
                }
                Poll::Ready(Ok(res))
            }
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
            Poll::Pending => Poll::Pending,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct IpTransportsSender {
    /// Stored sorted by prefix len
    v4: Vec<IpSender>,
    default_v4_index: Option<usize>,
    /// Stored sorted by prefix len
    v6: Vec<IpSender>,
    default_v6_index: Option<usize>,
}

impl IpTransportsSender {
    pub(super) fn max_transmit_segments(&self) -> Option<NonZeroUsize> {
        self.v4
            .iter()
            .chain(&self.v6)
            .map(IpSender::max_transmit_segments)
            .min()
    }

    pub(super) fn v4_iter_mut(&mut self) -> impl Iterator<Item = &mut IpSender> {
        self.v4.iter_mut()
    }

    pub(super) fn v4_default_mut(&mut self) -> Option<&mut IpSender> {
        if let Some(i) = self.default_v4_index {
            return Some(&mut self.v4[i]);
        }
        None
    }

    pub(super) fn v6_iter_mut(&mut self) -> impl Iterator<Item = &mut IpSender> {
        self.v6.iter_mut()
    }

    pub(super) fn v6_default_mut(&mut self) -> Option<&mut IpSender> {
        if let Some(i) = self.default_v6_index {
            return Some(&mut self.v6[i]);
        }
        None
    }
}

#[derive(Debug)]
pub(super) struct IpTransports {
    v4: Vec<IpTransport>,
    default_v4_index: Option<usize>,
    v6: Vec<IpTransport>,
    default_v6_index: Option<usize>,
}

impl IpTransports {
    pub(super) fn create_sender(&self) -> IpTransportsSender {
        let ip_v4 = self.v4.iter().map(|t| t.create_sender()).collect();
        let ip_v6 = self.v6.iter().map(|t| t.create_sender()).collect();

        IpTransportsSender {
            v4: ip_v4,
            default_v4_index: self.default_v4_index,
            v6: ip_v6,
            default_v6_index: self.default_v6_index,
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &IpTransport> {
        self.v4.iter().chain(self.v6.iter())
    }

    pub(super) fn bind(
        configs: impl Iterator<Item = Config>,
        metrics: &EndpointMetrics,
    ) -> io::Result<Self> {
        let mut has_v4_default = false;
        let mut ip_v4 = Vec::new();

        let mut has_v6_default = false;
        let mut ip_v6 = Vec::new();

        for config in configs {
            match IpTransport::bind(config, metrics.socket.clone()) {
                Ok(transport) => {
                    if config.is_ipv4() {
                        if config.is_default() {
                            if has_v4_default {
                                return Err(io::Error::other(
                                    "can only have a single IPv4 default transport",
                                ));
                            }
                            has_v4_default = true;
                        }
                        ip_v4.push(transport);
                    } else if config.is_ipv6() {
                        if config.is_default() {
                            if has_v6_default {
                                return Err(io::Error::other(
                                    "can only have a single IPv6 default transport",
                                ));
                            }
                            has_v6_default = true;
                        }
                        ip_v6.push(transport);
                    }
                }
                Err(err) => {
                    if config.is_required() {
                        return Err(err);
                    }
                    info!("ignoring non required bind failure: {:?}", err);
                }
            }
        }

        // Sort in descending order by prefix len
        ip_v4.sort_by_key(|i| std::cmp::Reverse(i.config.prefix_len()));
        ip_v6.sort_by_key(|i| std::cmp::Reverse(i.config.prefix_len()));

        let default_v4_index = ip_v4.iter().position(|i| i.config.is_default());
        let default_v6_index = ip_v6.iter().position(|i| i.config.is_default());

        Ok(Self {
            v4: ip_v4,
            default_v4_index,
            v6: ip_v6,
            default_v6_index,
        })
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = &mut IpTransport> {
        self.v4.iter_mut().chain(self.v6.iter_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_bind_sorting() -> n0_error::Result {
        let has_ipv6 = tokio::net::UdpSocket::bind("[::1]:0").await.is_ok();
        eprintln!("testing with ipv6? {has_ipv6}");

        let metrics = EndpointMetrics::default();
        let config = vec![
            Config::V4 {
                ip_net: Ipv4Net::new("127.0.0.1".parse().unwrap(), 8).unwrap(),
                port: 2222,
                is_required: true,
                is_default: false,
            },
            Config::V4 {
                ip_net: Ipv4Net::new("127.0.0.1".parse().unwrap(), 24).unwrap(),
                port: 1111,
                is_required: true,
                is_default: true,
            },
            Config::V4 {
                ip_net: Ipv4Net::new("127.0.0.1".parse().unwrap(), 0).unwrap(),
                port: 9999,
                is_required: true,
                is_default: false,
            },
            Config::V6 {
                ip_net: Ipv6Net::new("::1".parse().unwrap(), 4).unwrap(),
                port: 2228,
                scope_id: 0,
                is_required: has_ipv6,
                is_default: false,
            },
            Config::V6 {
                ip_net: Ipv6Net::new("::1".parse().unwrap(), 2).unwrap(),
                port: 9998,
                scope_id: 0,
                is_required: has_ipv6,
                is_default: true,
            },
            Config::V6 {
                ip_net: Ipv6Net::new("::1".parse().unwrap(), 32).unwrap(),
                port: 1118,
                scope_id: 0,
                is_required: has_ipv6,
                is_default: false,
            },
        ];

        let transports = IpTransports::bind(config.into_iter(), &metrics)?;
        assert_eq!(transports.v4[0].config.prefix_len(), 24);
        assert_eq!(transports.v4[1].config.prefix_len(), 8);
        assert_eq!(transports.v4[2].config.prefix_len(), 0);

        assert_eq!(transports.default_v4_index, Some(0));

        if has_ipv6 {
            assert_eq!(transports.v6[0].config.prefix_len(), 32);
            assert_eq!(transports.v6[1].config.prefix_len(), 4);
            assert_eq!(transports.v6[2].config.prefix_len(), 2);

            assert_eq!(transports.default_v6_index, Some(2));
        }
        Ok(())
    }
}
