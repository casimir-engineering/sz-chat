//! Media packets beside the session's stream: on a UDP socket of the call's own toward the pinned address, or in the
//! datagrams of the iroh connection the session runs on, on whichever path that takes. Two independent random keys,
//! exchanged inside IK after consent. Only the port can be proposed, never an address (0: iroh's datagrams). Require
//! a fresh authenticated echo before sending audio. No rendezvous, TURN or DNS of its own.
use crate::nearby::stream::Datagrams;
use super::{media::Media, video};
use chacha20poly1305::{
    aead::{Aead, Payload},
    ChaCha20Poly1305, KeyInit, Nonce,
};
use std::{
    collections::VecDeque,
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
const PROBE: u8 = 1;
const ECHO: u8 = 2;
const AUDIO: u8 = 3;
const VIDEO: u8 = 4;
const VIDEO2: u8 = 5;
const TILE: u8 = 6;
const MTU: usize = 1200;
enum Carrier {
    Socket(UdpSocket),
    Iroh(Datagrams),
}
impl Carrier {
    fn send(&self, packet: &[u8]) -> bool {
        match self {
            Self::Socket(socket) => socket.send(packet).is_ok(),
            Self::Iroh(datagrams) => (datagrams.send)(packet),
        }
    }
    fn receive(&self, buffer: &mut [u8]) -> Option<usize> {
        match self {
            Self::Socket(socket) => socket.recv(buffer).ok(),
            Self::Iroh(datagrams) => {
                let packet = (datagrams.receive)()?;
                // One too long is as good as a damaged one.
                let len = packet.len().min(buffer.len());
                buffer[..len].copy_from_slice(&packet[..len]);
                Some(len)
            }
        }
    }
}
pub(super) struct Path {
    carrier: Carrier,
    id: [u8; 16],
    tx: Zeroizing<[u8; 32]>,
    rx: Option<Zeroizing<[u8; 32]>>,
    counter: u64,
    top: u64,
    seen: u64,
    /// Probes still without an echo, the oldest first: on a long line several are under way at once.
    probes: VecDeque<(Instant, u64)>,
    probed: Option<Instant>,
    confirmed: Option<Instant>,
    /// The newest probe was answered before the next one left: only on such a line do pictures leave the stream, which
    /// repairs a lost piece by itself. Beside it a lost piece costs a whole new picture, on a long line for seconds.
    near: Option<Instant>,
    degraded: Option<Instant>,
    stream_until: Option<Instant>,
    /// When anything of theirs last came.
    pub(super) alive: Option<Instant>,
}
impl Path {
    pub fn bind(peer: SocketAddr, id: [u8; 16]) -> Option<Self> {
        let socket = UdpSocket::bind(if peer.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
        socket.set_nonblocking(true).ok()?;
        Some(Self::on(Carrier::Socket(socket), id))
    }
    pub fn iroh(datagrams: Datagrams, id: [u8; 16]) -> Self {
        Self::on(Carrier::Iroh(datagrams), id)
    }
    fn on(carrier: Carrier, id: [u8; 16]) -> Self {
        let mut tx = Zeroizing::new([0u8; 32]);
        szfriends_crypto::random_bytes(tx.as_mut());
        Self {
            carrier,
            id,
            tx,
            rx: None,
            counter: 0,
            top: 0,
            seen: 0,
            probes: VecDeque::new(),
            probed: None,
            confirmed: None,
            near: None,
            degraded: None,
            stream_until: None,
            alive: None,
        }
    }
    /// Nothing of ours came back yet: the offer, or the one from there, may be lost.
    pub fn unanswered(&self) -> bool {
        self.confirmed.is_none()
    }
    pub fn offer(&self) -> Option<Vec<u8>> {
        let port = match &self.carrier {
            Carrier::Socket(socket) => socket.local_addr().ok()?.port(),
            Carrier::Iroh(_) => 0,
        };
        let mut b = port.to_be_bytes().to_vec();
        b.extend_from_slice(self.tx.as_ref());
        Some(b)
    }
    pub fn connect(&mut self, peer: Option<SocketAddr>, offer: &[u8]) {
        if offer.len() != 34 {
            return;
        }
        // Another one than before: they began anew. Not while ours still works with the first.
        if self.rx.as_ref().is_some_and(|rx| rx[..] == offer[2..] || self.echoed()) {
            return;
        }
        let port = u16::from_be_bytes([offer[0], offer[1]]);
        if offer[2..] == self.tx[..] {
            return;
        }
        let reached = match (&self.carrier, peer) {
            (Carrier::Socket(socket), Some(mut peer)) if port >= 1024 => {
                peer.set_port(port);
                socket.connect(peer).is_ok()
            }
            (Carrier::Iroh(_), _) => port == 0,
            _ => false,
        };
        if reached {
            self.rx = Some(Zeroizing::new(offer[2..].try_into().unwrap()));
            (self.top, self.seen) = (0, 0);
            self.confirmed = None;
        }
    }
    /// How long an echo may take, and how long one stands for the path. Over iroh the stream takes the same way as
    /// the datagrams and holds back everything behind a lost packet, so sound stays off it unless datagrams stop.
    fn patience(&self) -> (Duration, Duration) {
        match self.carrier {
            Carrier::Socket(_) => (Duration::from_millis(400), Duration::from_millis(650)),
            Carrier::Iroh(_) => (Duration::from_millis(1500), Duration::from_millis(2000)),
        }
    }
    fn echoed(&self) -> bool {
        self.confirmed.is_some_and(|t| t.elapsed() < self.patience().1)
    }
    fn ready(&self) -> bool {
        self.echoed() && self.stream_until.is_none_or(|t| Instant::now() >= t)
    }
    /// Whether pictures go beside the stream too.
    pub fn pictures(&self) -> bool {
        self.ready() && self.near.is_some_and(|t| t.elapsed() < Duration::from_millis(650))
    }
    fn sound(&self) -> bool {
        self.ready() || matches!(self.carrier, Carrier::Iroh(_)) && self.echoed()
    }
    /// Whether sound goes beside the stream while pictures stay in it: then its losses say nothing about them.
    pub fn sound_alone(&self) -> bool {
        self.sound() && !self.pictures()
    }
    // A tiny echo can succeed while actual media bursts are lost. Switch
    // just this sending direction to the existing authenticated stream.
    // Continue reading datagrams and answering probes throughout.
    pub fn degraded(&mut self, loss: u8) -> bool {
        let stays = matches!(self.carrier, Carrier::Iroh(_)) && self.sound_alone();
        if !(15..=100).contains(&loss) || !self.ready() || stays {
            return false;
        }
        let now = Instant::now();
        if let Some(at) = self.degraded {
            let elapsed = now.duration_since(at);
            if elapsed < Duration::from_millis(500) {
                return false;
            }
            if elapsed <= Duration::from_secs(3) {
                self.stream_until = Some(now + Duration::from_secs(30));
                self.degraded = None;
                return true;
            }
        }
        self.degraded = Some(now);
        false
    }
    fn seal(&mut self, kind: u8, data: &[u8]) -> Option<Vec<u8>> {
        self.counter = self.counter.checked_add(1)?;
        let mut plain = vec![kind];
        plain.extend_from_slice(data);
        let nonce = u128::from(self.counter).to_be_bytes();
        let mut packet = nonce[8..].to_vec();
        let cipher = ChaCha20Poly1305::new_from_slice(self.tx.as_ref()).ok()?;
        packet.extend(cipher.encrypt(Nonce::from_slice(&nonce[4..]), Payload { msg: &plain, aad: &self.id }).ok()?);
        Some(packet)
    }
    fn open(&mut self, b: &[u8]) -> Option<(u64, Vec<u8>)> {
        if !(25..=MTU).contains(&b.len()) {
            return None;
        }
        let n = u64::from_be_bytes(b[..8].try_into().ok()?);
        let offset = self.top.saturating_sub(n);
        if offset >= 64 || (n <= self.top && self.seen & (1 << offset) != 0) {
            return None;
        }
        let nonce = u128::from(n).to_be_bytes();
        let cipher = ChaCha20Poly1305::new_from_slice(self.rx.as_ref()?.as_ref()).ok()?;
        let p = cipher.decrypt(Nonce::from_slice(&nonce[4..]), Payload { msg: &b[8..], aad: &self.id }).ok()?;
        if n > self.top {
            self.seen <<= (n - self.top).min(63);
            if n - self.top >= 64 {
                self.seen = 0;
            }
            self.top = n;
        }
        self.seen |= 1 << offset;
        Some((n, p))
    }
    fn send(&mut self, kind: u8, data: &[u8]) -> bool {
        data.len() <= MTU - 25 && self.seal(kind, data).is_some_and(|b| self.carrier.send(&b))
    }
    pub fn audio(&mut self, p: &[u8]) -> bool {
        self.sound() && self.send(AUDIO, p)
    }
    pub fn video(&mut self, p: &[u8], v2: bool) -> bool {
        self.pictures() && self.send(if v2 { VIDEO2 } else { VIDEO }, p)
    }
    pub fn tile(&mut self, data: &[u8]) -> bool {
        self.pictures() && self.send(TILE, data)
    }
    /// Whether sound or pictures came.
    pub fn pump(&mut self, media: &mut Media, pictures: &mut video::Video) -> bool {
        let mut came = false;
        if self.rx.is_none() {
            return came;
        }
        // One spare byte exposes truncation. A bounded receive burst drains two video polls
        // plus voice and path control, even when the UI missed a poll.
        let mut b = [0; MTU + 1];
        for _ in 0..36 {
            let Some(len) = self.carrier.receive(&mut b) else { break };
            let Some((n, p)) = self.open(&b[..len]) else { continue };
            self.alive = Some(Instant::now());
            came |= !matches!(p[0], PROBE | ECHO);
            match p[0] {
                PROBE if p.len() == 1 => {
                    self.send(ECHO, &n.to_be_bytes());
                }
                ECHO if p.len() == 9 => {
                    let of = self.probes.iter().position(|(_, q)| q.to_be_bytes() == p[1..]);
                    let newest = of.is_some_and(|i| i + 1 == self.probes.len());
                    if let Some((sent, _)) = of.and_then(|i| self.probes.drain(..=i).next_back()) {
                        if sent.elapsed() < self.patience().0 {
                            self.confirmed = Some(Instant::now());
                        }
                        if newest && sent.elapsed() < Duration::from_millis(400) {
                            self.near = Some(Instant::now());
                        }
                    }
                }
                AUDIO => media.receive(&p[1..]),
                TILE => pictures.receive(video::TILE, &p[1..], true),
                VIDEO => pictures.receive(video::FRAME, &p[1..], true),
                VIDEO2 => pictures.receive(video::FRAME2, &p[1..], true),
                _ => {}
            }
        }
        if self.probed.is_none_or(|t| t.elapsed() >= Duration::from_millis(240)) {
            self.send(PROBE, &[]);
            self.probed = Some(Instant::now());
            self.probes.push_back((Instant::now(), self.counter));
            if self.probes.len() > 8 {
                self.probes.pop_front();
            }
        }
        came
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_path_requires_roundtrip_and_expires() {
        let peer = "127.0.0.1:5000".parse().unwrap();
        let mut a = Path::bind(peer, [3; 16]).unwrap();
        let mut b = Path::bind(peer, [3; 16]).unwrap();
        a.connect(Some(peer), &b.offer().unwrap());
        b.connect(Some(peer), &a.offer().unwrap());
        assert!(!a.audio(b"no path yet"));
        let mut m = Media::new().unwrap();
        let mut pictures = video::Video::default();
        for _ in 0..30 {
            a.pump(&mut m, &mut pictures);
            b.pump(&mut m, &mut pictures);
            if a.ready() && b.ready() {
                break;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        assert!(a.ready() && b.ready());
        a.confirmed = Some(Instant::now() - Duration::from_millis(700));
        assert!(!a.audio(b"fall back"));
    }
    #[test]
    fn echo_alone_does_not_override_repeated_media_loss() {
        let mut p = Path::bind("127.0.0.1:5000".parse().unwrap(), [2; 16]).unwrap();
        p.confirmed = Some(Instant::now());
        assert!(!p.degraded(255));
        assert!(!p.degraded(20));
        assert!(!p.degraded(20));
        assert!(p.ready());
        p.degraded = Some(Instant::now() - Duration::from_millis(810));
        assert!(p.degraded(18));
        p.confirmed = Some(Instant::now());
        assert!(!p.ready());
        p.stream_until = Some(Instant::now());
        assert!(p.ready());
        p.confirmed = None;
        assert!(!p.ready());
    }
    #[test]
    fn authenticated_reordering_and_replay_window() {
        let peer = "127.0.0.1:5000".parse().unwrap();
        let mut a = Path::bind(peer, [5; 16]).unwrap();
        let mut b = Path::bind(peer, [5; 16]).unwrap();
        b.connect(Some(peer), &a.offer().unwrap());
        let picture = a.seal(VIDEO, &[0x55; 1116]).unwrap();
        assert!(picture.len() < MTU);
        assert!(!picture.windows(12).any(|w| w == [0x55; 12]));
        let mut corrupt = picture.clone();
        corrupt[500] ^= 1;
        assert!(b.open(&corrupt).is_none());
        let (_, decoded) = b.open(&picture).unwrap();
        assert_eq!(decoded[0], VIDEO);
        assert_eq!(&decoded[1..], &[0x55; 1116]);
        assert!(b.open(&picture).is_none());
        let one = a.seal(AUDIO, b"example voice frame").unwrap();
        let two = a.seal(AUDIO, b"two").unwrap();
        assert!(!one.windows(7).any(|w| w == b"example"));
        let mut damaged = one.clone();
        damaged[20] ^= 1;
        assert!(b.open(&damaged).is_none());
        assert!(b.open(&two).is_some());
        assert_eq!(b.open(&one).unwrap().1[1..], *b"example voice frame");
        assert!(b.open(&one).is_none());
        let stale = a.seal(AUDIO, b"stale").unwrap();
        for _ in 0..65 {
            let next = a.seal(AUDIO, b"ok").unwrap();
            assert!(b.open(&next).is_some());
        }
        assert!(b.open(&stale).is_none());
        b.id[0] ^= 1;
        assert!(b.open(&a.seal(AUDIO, b"wrong call").unwrap()).is_none());
    }
}
