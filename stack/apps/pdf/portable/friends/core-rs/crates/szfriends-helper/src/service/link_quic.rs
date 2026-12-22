//! A session's link over one stream of an iroh connection (Friends protocol 3, ADR 0028 § 2): the reader takes what
//! arrived in order; the writer gathers the writes waiting, as over TCP, and QUIC's flow and congestion control (CUBIC
//! near, BBR far) pace it. Finishing sends everything, then the stream's end, and lets the peer's last bytes arrive
//! before the connection closes.

use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use szfriends_iroh::QuicStream;

use super::{gather, write_rate, Link, LinkEvent, Pace, WriteRate, WriterMessage, EMULATED_PIECE};

/// How long finishing waits for the peer to acknowledge our last bytes, and again for it to end its side.
const LINGER: Duration = Duration::from_secs(2);

impl Link {
    pub(super) fn start_quic<E: Send + 'static>(
        id: u64,
        stream: QuicStream,
        events: Sender<E>,
        wrap: fn(LinkEvent) -> E,
        mut pace: Option<Pace>,
        written: Option<Arc<WriteRate>>,
    ) -> Self {
        let (mut reader, mut out) = stream.split();
        let reader_events = events.clone();
        std::thread::spawn(move || {
            while let Some(bytes) = reader.read() {
                if reader_events.send(wrap(LinkEvent::Bytes(id, bytes))).is_err() {
                    return;
                }
            }
            let _ = reader_events.send(wrap(LinkEvent::Eof(id)));
        });
        let (writer, inbox) = channel::<WriterMessage>();
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut waiting = Instant::now();
            while let Ok(message) = inbox.recv() {
                let started = Instant::now();
                let WriterMessage::Write(first) = message else { break };
                let (writes, finish) = gather(first, &inbox, &mut buffer);
                // A test home's emulated route: piece by piece at its rate, as over TCP.
                let paced = pace.as_ref().is_some_and(|p| p.bytes_per_second.is_finite());
                let piece = if paced { EMULATED_PIECE } else { buffer.len().max(1) };
                for bytes in buffer.chunks(piece) {
                    Pace::silenced(&pace);
                    if out.write_all(bytes).is_err() {
                        let _ = events.send(wrap(LinkEvent::Eof(id)));
                        return;
                    }
                    Pace::carried(&mut pace, bytes.len());
                }
                if let Some(written) = &written {
                    written.wrote(buffer.len(), started, started.duration_since(waiting) >= write_rate::IDLE);
                }
                waiting = Instant::now();
                for _ in 0..writes {
                    if events.send(wrap(LinkEvent::Written(id))).is_err() {
                        return;
                    }
                }
                if finish {
                    break;
                }
            }
            out.finish(LINGER);
        });
        Self::with_writer(writer)
    }
}
