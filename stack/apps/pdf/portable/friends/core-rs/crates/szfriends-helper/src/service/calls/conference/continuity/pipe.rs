//! A call-only IK stream. Both ephemeral public keys arrive in the accepted
//! call, and both sides confirm a separate, per-pair id after the handshake.
//! This path never enters the contacts, discovery or file transfer services.
use super::*;
use std::io::{ErrorKind, Read, Write};
use szfriends_core::{
    session::{monotonic_now, ChannelConfig, ChannelIdentity, Event, HandshakeOptions, SecureChannel},
    wire::{consts::*, Pattern},
};

pub(in crate::service::calls) struct Pipe {
    pub channel: SecureChannel,
    pub peer: SocketAddr,
    socket: TcpStream,
    write: Vec<u8>,
    offset: usize,
}
impl Pipe {
    pub(super) fn new(socket: TcpStream, local: &Identity, remote: Option<&Pair>, allowed: Vec<Key>) -> Option<Self> {
        socket.set_nonblocking(true).ok()?;
        socket.set_nodelay(true).ok()?;
        let peer = socket.peer_addr().ok()?;
        let keys = ChannelIdentity::new(local);
        let mut channel = if let Some(pair) = remote {
            let mut opts = HandshakeOptions::new(Pattern::IK, RouteMethod::Lan);
            opts.expected_identity = Some(pair.key);
            opts.remote_static = Some(pair.static_key);
            SecureChannel::initiator(keys, opts)
        } else {
            SecureChannel::responder(
                keys,
                None,
                Box::new(move |key, pat, token| {
                    pat == Pattern::IK && token.is_none() && key.is_some_and(|k| allowed.contains(k))
                }),
            )
        };
        channel.set_config(ChannelConfig {
            capabilities: CAPABILITY_DIRECT_CALLS
                | CAPABILITY_ADAPTIVE_AUDIO
                | CAPABILITY_GROUP_CALLS
                | CAPABILITY_GROUP_MEDIA,
            preferred_write_size: 4096,
            ..Default::default()
        });
        channel.start(monotonic_now());
        Some(Self { socket, peer, channel, write: Vec::new(), offset: 0 })
    }
    pub fn send(&mut self, frame: &Frame) -> bool {
        if frame.frame_type != FrameType::Call
            || !self.channel.group_media()
            || self.channel.control_backlog() > 128 * 1024
        {
            return false;
        }
        self.channel.send_frame(frame, monotonic_now()) && self.flush()
    }
    fn flush(&mut self) -> bool {
        for _ in 0..32 {
            if self.offset == self.write.len() {
                let Some(next) = self.channel.poll_transmit() else { break };
                self.write = next.bytes;
                self.offset = 0;
            }
            match self.socket.write(&self.write[self.offset..]) {
                Ok(0) => return false,
                Ok(n) => {
                    self.offset += n;
                    if self.offset == self.write.len() {
                        self.channel.write_completed(monotonic_now());
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return false,
            }
        }
        true
    }
    pub fn pump(&mut self, frames: &mut Vec<Frame>) -> bool {
        let now = monotonic_now();
        self.channel.handle_timeout(now);
        let mut data = [0; 8192];
        for _ in 0..12 {
            match self.socket.read(&mut data) {
                Ok(0) => return false,
                Ok(n) => self.channel.receive(&data[..n], now),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return false,
            }
            while let Some(event) = self.channel.poll_event() {
                match event {
                    Event::Established
                        if self.channel.group_media() && self.channel.initiator_route() == RouteMethod::Lan => {}
                    Event::Frame(f) if f.frame_type == FrameType::Call && frames.len() < 192 => frames.push(f),
                    _ => return false,
                }
            }
        }
        !self.channel.is_closed() && self.flush()
    }
}
