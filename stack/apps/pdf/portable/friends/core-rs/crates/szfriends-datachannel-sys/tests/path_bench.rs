//! A data channel over an emulated Internet path (ADR 0018 § 9.9, WP3): two peers in this process on 127.0.0.1, with
//! every UDP packet between them passing a shaper that adds a one-way delay, drops a share of packets at random, and
//! holds the rate to a bottleneck with a drop-tail queue. It measures what one channel carries in a fixed time with the
//! helpers' settings (1 MiB of SCTP buffers, 1 MiB buffered in the channel) under each congestion control (ADR 0026:
//! 0 RFC 4960, 2 H-TCP, 4 BBR), and how long packets waited in the bottleneck's queue (the round trip they added).
//!
//!   cargo test --release -p szfriends-datachannel-sys --test path_bench -- --ignored --nocapture
//!   PATH_BENCH_CASES=rtt50-loss1,rtt300-loss3 PATH_BENCH_CC=0,4 PATH_BENCH_SECONDS=20 to narrow it. One JSON line
//!   per run.

mod support;

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use support::{loopback_candidate, Peer, Signal};
use szfriends_datachannel_sys::{set_sctp_settings, SctpSettings, MESSAGE_MAX};

#[derive(Clone, Copy, Debug)]
struct Path {
    name: &'static str,
    one_way: Duration,
    loss: f64,
    bytes_per_second: f64,
    /// Answers (SACKs) held and let go together on this period, as Wi-Fi aggregates frames; zero for none.
    ack_burst: Duration,
    /// A policer on the data's way, after the bottleneck: a token bucket of this many bytes per second, holding at
    /// most `police_burst` bytes, that drops what finds it empty; zero for none.
    police: f64,
    police_burst: f64,
}

/// One direction of the shaper: packets leave in order, each after the one-way delay and its turn at the bottleneck.
struct Lane {
    queue: VecDeque<(Instant, Vec<u8>, SocketAddr, Arc<UdpSocket>)>,
    free_at: Instant,
    /// Each packet's wait in the bottleneck's queue, in milliseconds.
    waits: Vec<f32>,
    /// The policer's bucket and when it was last filled.
    tokens: f64,
    filled_at: Instant,
}

/// A UDP shaper in front of `target`: what reaches its port goes on to `target` from a socket per source, and what
/// `target` answers goes back the same way, both directions delayed, thinned and rate-limited.
struct Shaper {
    port: u16,
    stop: Arc<AtomicBool>,
    lanes: Arc<Mutex<[Lane; 2]>>,
}

impl Shaper {
    fn start(target: SocketAddr, path: Path, seed: u64) -> Self {
        let front = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
        front.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        let port = front.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let lanes = Arc::new(Mutex::new([Lane::new(), Lane::new()]));
        let rng = Arc::new(Mutex::new(seed | 1));
        // The pacer: sends what is due.
        {
            let (lanes, stop) = (lanes.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    let mut due = Vec::new();
                    for lane in lanes.lock().unwrap().iter_mut() {
                        while lane.queue.front().is_some_and(|(at, ..)| *at <= now) {
                            let (_, bytes, to, socket) = lane.queue.pop_front().unwrap();
                            due.push((bytes, to, socket));
                        }
                    }
                    for (bytes, to, socket) in due {
                        let _ = socket.send_to(&bytes, to);
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
            });
        }
        let epoch = Instant::now();
        let enqueue = move |lanes: &Mutex<[Lane; 2]>,
                            rng: &Mutex<u64>,
                            direction: usize,
                            bytes: Vec<u8>,
                            to: SocketAddr,
                            socket: Arc<UdpSocket>| {
            let mut state = rng.lock().unwrap();
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            if (*state % 1_000_000) as f64 / 1e6 < path.loss {
                return;
            }
            drop(state);
            let mut lanes = lanes.lock().unwrap();
            let lane = &mut lanes[direction];
            // Drop-tail at 100 ms of the bottleneck, as a home router's queue: what waits to go through it, not what
            // is already on the way (the one-way delay).
            let now = Instant::now();
            if lane.free_at.saturating_duration_since(now) > Duration::from_millis(100) {
                return;
            }
            lane.waits.push(lane.free_at.saturating_duration_since(now).as_secs_f32() * 1e3);
            lane.free_at = lane.free_at.max(now) + Duration::from_secs_f64(bytes.len() as f64 / path.bytes_per_second);
            if direction == 0 && path.police > 0.0 {
                // The policer sees the packet as it leaves the bottleneck.
                let at = lane.free_at;
                lane.tokens = (lane.tokens + at.saturating_duration_since(lane.filled_at).as_secs_f64() * path.police)
                    .min(path.police_burst);
                lane.filled_at = lane.filled_at.max(at);
                if lane.tokens < bytes.len() as f64 {
                    return;
                }
                lane.tokens -= bytes.len() as f64;
            }
            let mut at = lane.free_at + path.one_way;
            if direction == 1 && !path.ack_burst.is_zero() {
                let (since, period) = ((at - epoch).as_nanos(), path.ack_burst.as_nanos());
                at = epoch + Duration::from_nanos(since.div_ceil(period).saturating_mul(period) as u64);
            }
            lane.queue.push_back((at, bytes, to, socket));
        };
        let shaper_lanes = lanes.clone();
        {
            let (front, stop, lanes, rng) = (front.clone(), stop.clone(), lanes.clone(), rng.clone());
            std::thread::spawn(move || {
                let mut back: HashMap<SocketAddr, Arc<UdpSocket>> = HashMap::new();
                let mut buffer = vec![0u8; 65_536];
                while !stop.load(Ordering::Relaxed) {
                    let Ok((n, from)) = front.recv_from(&mut buffer) else { continue };
                    let upstream = back.entry(from).or_insert_with(|| {
                        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
                        socket.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
                        let (socket2, front2, lanes2, rng2, stop2) =
                            (socket.clone(), front.clone(), lanes.clone(), rng.clone(), stop.clone());
                        std::thread::spawn(move || {
                            let mut buffer = vec![0u8; 65_536];
                            while !stop2.load(Ordering::Relaxed) {
                                if let Ok((n, _)) = socket2.recv_from(&mut buffer) {
                                    enqueue(&lanes2, &rng2, 1, buffer[..n].to_vec(), from, front2.clone());
                                }
                            }
                        });
                        socket
                    });
                    enqueue(&lanes, &rng, 0, buffer[..n].to_vec(), target, upstream.clone());
                }
            });
        }
        Self { port, stop, lanes: shaper_lanes }
    }

    /// The mean and 95th percentile of the queueing delay packets met going in, in milliseconds, from `skip` on.
    fn waits(&self, skip: usize) -> (f64, f64, usize) {
        let lanes = self.lanes.lock().unwrap();
        let mut waits: Vec<f32> = lanes[0].waits.iter().skip(skip).copied().collect();
        if waits.is_empty() {
            return (0.0, 0.0, 0);
        }
        let mean = waits.iter().map(|w| f64::from(*w)).sum::<f64>() / waits.len() as f64;
        waits.sort_by(|a, b| a.total_cmp(b));
        (mean, f64::from(waits[waits.len() * 95 / 100]), waits.len())
    }

    fn waits_so_far(&self) -> usize {
        self.lanes.lock().unwrap()[0].waits.len()
    }
}

impl Lane {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            free_at: Instant::now(),
            waits: Vec::new(),
            tokens: f64::INFINITY,
            filled_at: Instant::now(),
        }
    }
}

impl Drop for Shaper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// One round of signals between the two peers, each side's candidates replaced by its shaper's port.
fn pump_once(offerer: &mut Peer, answerer: &mut Peer, shapers: &(Shaper, Shaper)) {
    let rewrite = |signal: Signal, shaper: &Shaper| match signal {
        Signal::Candidate { candidate, mid } if candidate.contains(" 127.0.0.1 ") => {
            Some(Signal::Candidate { candidate: loopback_candidate(shaper.port), mid })
        }
        Signal::Candidate { .. } => None,
        other => Some(other),
    };
    for signal in offerer.pump(Duration::from_millis(1)) {
        if let Some(signal) = rewrite(signal, &shapers.0) {
            answerer.apply(signal);
        }
    }
    for signal in answerer.pump(Duration::from_millis(1)) {
        if let Some(signal) = rewrite(signal, &shapers.1) {
            offerer.apply(signal);
        }
    }
}

fn run(path: Path, seconds: f64, cc: u8) -> String {
    // The helpers' settings: the stack's 1 MiB buffers and max burst, only the congestion control chosen.
    // PATH_BENCH_BUFFER_KIB sets both SCTP buffers instead, to tell a buffer limit from the congestion control's.
    let buffer = std::env::var("PATH_BENCH_BUFFER_KIB").ok().and_then(|v| v.parse::<u32>().ok()).map(|k| k * 1024);
    set_sctp_settings(SctpSettings {
        receive_buffer: buffer,
        send_buffer: buffer,
        congestion_control: Some(cc),
        max_burst: None,
    });
    let high_water = 1 << 20; // szfriends-online's HIGH_WATER
    let mut offerer = Peer::new("offerer", false);
    let mut answerer = Peer::new("answerer", false);
    let shapers = (
        Shaper::start(format!("127.0.0.1:{}", offerer.port).parse().unwrap(), path, 0x9e37_79b9),
        Shaper::start(format!("127.0.0.1:{}", answerer.port).parse().unwrap(), path, 0x85eb_ca6b),
    );
    offerer.open_channel();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !(offerer.open && answerer.open) && Instant::now() < deadline {
        pump_once(&mut offerer, &mut answerer, &shapers);
    }
    assert!(offerer.open && answerer.open, "the channel opens through the shapers");
    // The offerer's data reaches the answerer through the answerer's shaper, lane 0.
    let skip = shapers.1.waits_so_far();
    let message = vec![7u8; MESSAGE_MAX];
    let started = Instant::now();
    let mut received = 0usize;
    let mut at_half = None;
    // The longest spell in which nothing arrived: a stall.
    let (mut last_arrival, mut longest_gap) = (Instant::now(), Duration::ZERO);
    while started.elapsed().as_secs_f64() < seconds {
        let channel = offerer.channel.as_ref().expect("open");
        while channel.buffered_amount() <= high_water {
            channel.send(&message).expect("send");
        }
        pump_once(&mut offerer, &mut answerer, &shapers);
        if !answerer.received.is_empty() {
            longest_gap = longest_gap.max(last_arrival.elapsed());
            last_arrival = Instant::now();
        }
        received += answerer.received.len();
        answerer.received.clear();
        if at_half.is_none() && started.elapsed().as_secs_f64() >= seconds / 2.0 {
            at_half = Some(received);
        }
    }
    longest_gap = longest_gap.max(last_arrival.elapsed());
    let rate = received as f64 / seconds;
    // The second half alone: the rate once past start-up.
    let steady = (received - at_half.unwrap_or(0)) as f64 / (seconds / 2.0);
    let (wait_mean, wait_p95, packets) = shapers.1.waits(skip);
    let name = match cc {
        0 => "rfc4960",
        2 => "htcp",
        4 => "bbr",
        _ => "other",
    };
    format!(
        "{{\"path\":\"{}\",\"rtt_ms\":{},\"loss\":{},\"bottleneck_mb_s\":{:.3},\"cc\":\"{name}\",\"seconds\":{seconds},\
\"mb_s\":{:.3},\"steady_mb_s\":{:.3},\"share\":{:.2},\"queue_ms_mean\":{wait_mean:.1},\"queue_ms_p95\":{wait_p95:.1},\
\"packets\":{packets},\"longest_gap_s\":{:.1}}}",
        path.name,
        path.one_way.as_millis() * 2,
        path.loss,
        path.bytes_per_second / 1e6,
        rate / 1e6,
        steady / 1e6,
        rate / path.bytes_per_second,
        longest_gap.as_secs_f64()
    )
}

#[test]
#[ignore = "a bench: minutes on emulated paths"]
fn data_channel_over_delayed_and_lossy_paths() {
    let ms = Duration::from_millis;
    // A 15 Mbit/s bottleneck (an uplink like the owner's) at 50, 150 and 300 ms with 0, 1 and 3 % random loss, and a
    // LAN-like path: 2 ms at 100 Mbit/s, clean.
    // A Wi-Fi-like one: the LAN with answers let go in 20 ms bursts.
    let mut paths = vec![
        Path {
            name: "lan2",
            one_way: ms(1),
            loss: 0.0,
            bytes_per_second: 12.5e6,
            ack_burst: Duration::ZERO,
            police: 0.0,
            police_burst: 0.0,
        },
        Path {
            name: "wifi",
            one_way: ms(1),
            loss: 0.0,
            bytes_per_second: 12.5e6,
            ack_burst: ms(20),
            police: 0.0,
            police_burst: 0.0,
        },
        // The owner's phone and Mac through his VPN (Dec 2026): 150 ms, some loss, and a policer that lets a burst of
        // a megabyte through at the link's rate, then holds the flow to 0.9 MB/s, dropping the rest.
        Path {
            name: "vpn-policed",
            one_way: ms(75),
            loss: 0.01,
            bytes_per_second: 12.5e6,
            ack_burst: Duration::ZERO,
            police: 0.9e6,
            police_burst: 1e6,
        },
    ];
    for (rtt, rtt_name) in [(50, "rtt50"), (150, "rtt150"), (300, "rtt300")] {
        for (loss, loss_name) in [(0.0, ""), (0.01, "-loss1"), (0.03, "-loss3")] {
            let name: &'static str = Box::leak(format!("{rtt_name}{loss_name}").into_boxed_str());
            paths.push(Path {
                name,
                one_way: ms(rtt / 2),
                loss,
                bytes_per_second: 1.875e6,
                ack_burst: Duration::ZERO,
                police: 0.0,
                police_burst: 0.0,
            });
        }
    }
    let wanted = std::env::var("PATH_BENCH_CASES").unwrap_or_default();
    let seconds: f64 = std::env::var("PATH_BENCH_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(20.0);
    let ccs: Vec<u8> = std::env::var("PATH_BENCH_CC")
        .unwrap_or_else(|_| "0,4".into())
        .split(',')
        .filter_map(|c| c.trim().parse().ok())
        .collect();
    for path in paths {
        if !wanted.is_empty() && !wanted.split(',').any(|w| w == path.name) {
            continue;
        }
        for &cc in &ccs {
            println!("{}", run(path, seconds, cc));
        }
    }
}
