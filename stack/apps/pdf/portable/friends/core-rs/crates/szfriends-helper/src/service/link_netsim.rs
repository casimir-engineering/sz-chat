//! A test build's network conditions on a session's link (`crate::netsim`). A link of a blocked kind, or of LAN or
//! direct Wi-Fi while Wi-Fi is dropped, is refused. Over TCP, a platform's stream (Bluetooth, a Mac's or a phone's own
//! connections) and a data channel, the bytes each way go through a pacer and a line: the pacer holds them while the
//! kind is blocked and carries them at its rate, the line hands them on after the delay and jitter, in order. Loss is
//! not applied to these reliable streams. Every such link can be ended from outside, as a lost route ends it: drop-wifi
//! ends LAN and direct Wi-Fi links at once, a block ends its kind's links after its close time. An iroh link is none of
//! that: its connection runs on every path at once, whatever route it was dialed on, so the endpoint's sockets judge
//! each datagram by its own address (`szfriends-iroh`'s `netsim`), and a path a condition takes away is abandoned while
//! the connection goes on over the others, as on a real network.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::nearby::stream::LinkStream;
use crate::netsim::{self, Dir, Gate, Kind};

use super::{Emulated, Link, LinkEvent, WriterMessage};

/// Received bytes are paced in pieces of at most this, so a large read is not carried as one burst.
const PIECE: usize = 16 * 1024;
/// How often a stalled pacer looks whether its kind is open again.
const STALL_TICK: Duration = Duration::from_millis(50);

impl Link {
    pub(super) fn start_netsim<E: Send + 'static>(
        kind: Kind,
        id: u64,
        stream: LinkStream,
        (events, wrap): (Sender<E>, fn(LinkEvent) -> E),
        emulated: Option<Emulated>,
        flags: (bool, bool),
    ) -> std::io::Result<Self> {
        if netsim::gate(kind) != Gate::Open {
            // Ended, not only dropped: the online attempt that opened a data channel hears of it and moves on (to the
            // relay), as when a real path fails; a dropped channel would leave it waiting on a handshake for good.
            match &stream {
                LinkStream::Tcp(tcp) => {
                    let _ = tcp.shutdown(std::net::Shutdown::Both);
                }
                #[cfg(feature = "online")]
                LinkStream::Online(online) => online.writer.close(),
                #[cfg(feature = "quic")]
                LinkStream::Quic(quic) => quic.closer()(),
                _ => {}
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::NetworkUnreachable,
                format!("netsim: {} is blocked", kind.name()),
            ));
        }
        // What ends the transport itself, besides telling the session.
        let hard_close: Option<Box<dyn Fn() + Send + Sync>> = match &stream {
            LinkStream::Tcp(tcp) => tcp.try_clone().ok().map(|tcp| {
                Box::new(move || {
                    let _ = tcp.shutdown(std::net::Shutdown::Both);
                }) as Box<dyn Fn() + Send + Sync>
            }),
            _ => None,
        };
        if quic_like(&stream) {
            return Self::start_plain(id, stream, events, wrap, emulated, flags);
        }
        let closed = Arc::new(AtomicBool::new(false));
        let (proxy, from_link) = channel::<LinkEvent>();
        let mut link = Self::start_plain(id, stream, proxy, |e| e, emulated, flags)?;
        receive_side(kind, closed.clone(), from_link, events.clone(), wrap);
        let writer = std::mem::replace(&mut link.writer, channel().0);
        link.writer = send_side(kind, closed.clone(), writer);
        let events = Mutex::new(events);
        let close = Arc::new(move || {
            closed.store(true, Ordering::SeqCst);
            if let Some(hard_close) = &hard_close {
                hard_close();
            }
            let _ = events.lock().unwrap_or_else(|e| e.into_inner()).send(wrap(LinkEvent::Eof(id)));
        });
        link.netsim = Some(netsim::register(kind, close));
        Ok(link)
    }
}

/// iroh is shaped at its sockets, not here.
fn quic_like(stream: &LinkStream) -> bool {
    #[cfg(feature = "quic")]
    if matches!(stream, LinkStream::Quic(_)) {
        return true;
    }
    let _ = stream;
    false
}

/// Waits while `kind` is blocked; `false` once the link is closed or its kind is gone (the bytes are dropped).
fn wait_open(kind: Kind, closed: &AtomicBool) -> bool {
    loop {
        if closed.load(Ordering::SeqCst) {
            return false;
        }
        match netsim::gate(kind) {
            Gate::Open => return true,
            Gate::Down => return false,
            Gate::Blocked => std::thread::sleep(STALL_TICK),
        }
    }
}

fn sleep_until(at: Instant) {
    if let Some(wait) = at.checked_duration_since(Instant::now()) {
        std::thread::sleep(wait);
    }
}

/// The line: hands each item on at its time, in order.
fn line<T: Send + 'static>(deliver: impl Fn(T) + Send + 'static) -> Sender<(Instant, T)> {
    let (to_line, items) = channel::<(Instant, T)>();
    std::thread::spawn(move || {
        for (at, item) in items {
            sleep_until(at);
            deliver(item);
        }
    });
    to_line
}

/// What the link reads, on to the session: bytes through the pacer and the line, the end after them, and the
/// writer's completions at once (they say what was sent, not what arrived).
fn receive_side<E: Send + 'static>(
    kind: Kind,
    closed: Arc<AtomicBool>,
    from_link: Receiver<LinkEvent>,
    events: Sender<E>,
    wrap: fn(LinkEvent) -> E,
) {
    let (to_pacer, pacer_inbox) = channel::<LinkEvent>();
    let direct = events.clone();
    std::thread::spawn(move || {
        for event in from_link {
            let sent = match event {
                LinkEvent::Written(_) | LinkEvent::FileWaits(..) => direct.send(wrap(event)).is_ok(),
                _ => to_pacer.send(event).is_ok(),
            };
            if !sent {
                return;
            }
        }
    });
    let to_line = line(move |event| {
        let _ = events.send(wrap(event));
    });
    std::thread::spawn(move || {
        let mut last = Instant::now();
        for event in pacer_inbox {
            match event {
                LinkEvent::Bytes(id, bytes) => {
                    for piece in bytes.chunks(PIECE) {
                        if !wait_open(kind, &closed) {
                            break;
                        }
                        let (carried, due) = netsim::pace(kind, Dir::Down, piece.len());
                        sleep_until(carried);
                        last = last.max(due);
                        if to_line.send((last, LinkEvent::Bytes(id, piece.to_vec()))).is_err() {
                            return;
                        }
                    }
                }
                other => {
                    let _ = to_line.send((last.max(Instant::now()), other));
                }
            }
        }
    });
}

/// What the session writes, on to the link's writer: each write through the pacer and the line, `Finish` after them.
fn send_side(kind: Kind, closed: Arc<AtomicBool>, writer: Sender<WriterMessage>) -> Sender<WriterMessage> {
    let (to_pacer, inbox) = channel::<WriterMessage>();
    let to_line = line(move |message| {
        let _ = writer.send(message);
    });
    std::thread::spawn(move || {
        let mut last = Instant::now();
        for message in inbox {
            let at = match &message {
                WriterMessage::Write(write) => {
                    if !wait_open(kind, &closed) {
                        continue;
                    }
                    let (carried, due) = netsim::pace(kind, Dir::Up, write.len());
                    sleep_until(carried);
                    last.max(due)
                }
                WriterMessage::Finish => last.max(Instant::now()),
            };
            last = at;
            if to_line.send((at, message)).is_err() {
                return;
            }
        }
    });
    to_pacer
}
