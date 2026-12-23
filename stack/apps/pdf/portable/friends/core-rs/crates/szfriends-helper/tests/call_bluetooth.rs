//! Two authenticated helpers on simulated L2CAP only. No OS Bluetooth APIs.
mod clients;
mod support;

use base64::{engine::general_purpose::STANDARD, Engine};
use clients::{Client, Temp};
use serde_json::json;
use std::{
    collections::BTreeSet,
    sync::Mutex,
    thread::sleep,
    time::{Duration, Instant},
};
use szfriends_helper::{nearby::test_air::ENV_TEST_BLUETOOTH, service::seed, state::ENV_STATE_DIR};

// Helpers sample process-wide test settings during startup.
static RADIO_SETTINGS: Mutex<()> = Mutex::new(());

#[test]
fn adaptive_voice_on_authenticated_radio() {
    let _settings = RADIO_SETTINGS.lock().unwrap_or_else(|poison| poison.into_inner());
    radio(true);
    radio(false);
}

fn configure_radio(bytes_per_second: u32) {
    for setting in [
        "SZFRIENDS_TEST_LOOPBACK",
        "SZFRIENDS_TEST_REAL_NEARBY",
        "SZFRIENDS_TEST_REAL_HOST",
        "SZFRIENDS_TEST_HOST_LIST",
        "SZFRIENDS_TEST_ROUTE_BUFFERS",
        "SZFRIENDS_TEST_ROUTE_DELAYS",
        "SZFRIENDS_TEST_ROUTE_SILENCE",
    ] {
        std::env::remove_var(setting);
    }
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    std::env::set_var("SZFRIENDS_TEST_ROUTE_RATES", format!("bluetooth={bytes_per_second}"));
}

fn radio(constrained: bool) {
    configure_radio(if constrained { 2000 } else { 60000 });
    let (a, b, air) = (Temp::new("voice-a"), Temp::new("voice-b"), Temp::new("voice-air"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_BLUETOOTH, &air.0);
    let (ab, ba) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let mut a = Client::connect_with(&a.0, &["calls.direct"]);
    let mut b = Client::connect_with(&b.0, &["calls.direct"]);
    for c in [&mut a, &mut b] {
        c.send("activate", json!({}));
    }
    assert_eq!(b.send("call_poll", json!({}))["state"], "idle");
    let id = a.send("call_start", json!({"conversation_id":ab}))["call_id"].clone();
    assert!(id.is_string());
    for _ in 0..200 {
        sleep(Duration::from_millis(50));
        assert_eq!(a.send("call_poll", json!({"call_id":id}))["state"], "outgoing");
        let invite = b.send("call_poll", json!({}));
        if invite["state"] == "incoming" {
            assert_eq!(invite["call_id"], id);
            assert_eq!(invite["conversation_id"], ba);
            assert_eq!(invite["route"], "bluetooth");
            break;
        }
    }
    assert_eq!(b.send("call_accept", json!({"call_id":id}))["state"], "active");
    let audio = STANDARD.encode((0..960).flat_map(|i| ((i * 701) as i16).to_le_bytes()).collect::<Vec<_>>());
    let mut received = [0; 2];
    let mut video = [0; 2];
    let mut ready = [false; 2];
    let mut attempts = [0; 2];
    let mut pauses = [0; 2];
    let mut last_audio = [0; 2];
    let mut max_gap = [0; 2];
    let mut peak = [0; 2];
    let mut previous = [0; 2];
    let mut at_half = [0; 2];
    let mut image = STANDARD
        .decode("AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A=")
        .unwrap();
    image.extend_from_slice(&[0, 0, 0, 1, 12]);
    image.resize(2200, 0xff);
    image.push(0x80);
    let picture = STANDARD.encode(image);
    let ticks = if constrained { 1200 } else { 1600 };
    let mut camera_stopped = false;
    let mut voice_recovered = [false; 2];
    let start = Instant::now();
    for tick in 0..ticks {
        let due = start + Duration::from_millis((tick + 1) * 20);
        sleep(due.saturating_duration_since(Instant::now()));
        for (i, c) in [&mut a, &mut b].into_iter().enumerate() {
            let mut poll = json!({"call_id":id,"audio":audio,"video_ready":true,"video_encoders":["avc"],"video_decoders":["avc"]});
            if camera_stopped || (constrained && tick == 800) {
                // The slow control re-requests the camera later. On the fast
                // route, stop it to verify voice can reclaim the reserved bitrate.
                poll["video_kind"] = json!("off");
            } else if ready[i] && tick % 10 == 0 {
                attempts[i] += 1;
                poll["video_kind"] = json!("camera");
                poll["video_codec"] = json!("avc");
                poll["video_width"] = json!(64);
                poll["video_height"] = json!(48);
                poll["video_key"] = json!(true);
                poll["video"] = json!(picture);
            }
            let r = c.send("call_poll", poll);
            if r["state"] == "outgoing" {
                continue;
            }
            assert_eq!(r["transport"], "bluetooth");
            if tick < 30 {
                assert_eq!(r["audio_frame_ms"], 60);
                assert_eq!(r["bitrate"], 6000);
            }
            assert!(r["video_kbps"].as_u64().is_some_and(|x| (12..=256).contains(&x)));
            let rate = r["bitrate"].as_u64().unwrap();
            if previous[i] != rate {
                eprintln!("side {i} at {} ms rate {rate}, PCM received {}", tick * 20, received[i]);
                previous[i] = rate;
            }
            peak[i] = peak[i].max(rate);
            voice_recovered[i] |= camera_stopped && rate >= 12000 && r["audio_frame_ms"] == 20;
            ready[i] = r["video_send_codec"] == "avc" && r["video_paused"] == false;
            if r["video_paused"] == true {
                pauses[i] += 1;
            }
            if let Some(bytes) = r["video"].as_str() {
                assert_eq!(bytes, picture);
                assert_eq!(r["video_codec"], "avc");
                assert_eq!(r["video_kind"], "camera");
                video[i] += 1;
            }
            if let Some(samples) = r["audio"].as_array() {
                for frame in samples {
                    assert_eq!(STANDARD.decode(frame.as_str().unwrap()).unwrap().len(), 1920);
                    max_gap[i] = max_gap[i].max(tick - last_audio[i]);
                    last_audio[i] = tick;
                    received[i] += 1;
                }
            }
        }
        if tick == 599 {
            at_half = received;
        }
        if !constrained && video.iter().all(|n| *n >= 3) {
            camera_stopped = true;
            if voice_recovered == [true; 2] {
                break;
            }
        }
    }
    eprintln!("simulated Bluetooth constrained={constrained}: PCM ticks {received:?}, AVC pictures {video:?}");
    eprintln!("attempts {attempts:?} paused {pauses:?} peak {peak:?} half {at_half:?} max gap ticks {max_gap:?} last {last_audio:?}");
    if constrained {
        for i in 0..2 {
            assert!(attempts[i] >= 2 && pauses[i] >= 800, "both requests should yield to voice");
            assert_eq!(video[i], 0, "constrained links must preserve audio over video");
            // A saturated link can report pressure in every recovery window.
            // Probing upward is required on the fast path below, never forced here.
            assert!(peak[i] >= 6000 && peak[i] <= 10000, "unexpected sustained-link tier");
            assert!(received[i] >= 1100, "at least 22 s of decoded audio per direction");
            assert!(received[i] - at_half[i] >= 550, "audio stalled in second half");
            assert!(last_audio[i] >= 1175 && max_gap[i] <= 25, "sustained gap");
        }
    }
    assert!(received.iter().all(|count| *count >= 45), "{received:?}");
    if !constrained {
        assert_eq!(voice_recovered, [true; 2], "stopping video should restore 20 ms voice packets");
        assert!(video.iter().all(|n| *n >= 3), "{video:?}");
    }
    assert_eq!(a.send("call_end", json!({"call_id":id}))["state"], "idle");
}

const LOW_RATE_CLIPS: [&[u8]; 2] =
    [include_bytes!("fixtures/bluetooth-camera-a.h264"), include_bytes!("fixtures/bluetooth-camera-b.h264")];

const MEDIUM_RATE_CLIPS: [&[u8]; 2] =
    [include_bytes!("fixtures/bluetooth-240p-a.h264"), include_bytes!("fixtures/bluetooth-240p-b.h264")];
const FORMATS: [(u64, u64); 2] = [(128, 96), (320, 240)];

struct AccessUnit {
    encoded: String,
    key: bool,
    len: usize,
}

// The fixture streams are independent 128x96 constrained-baseline x264 encodes
// of animated testsrc2 at 2 fps, with separate hue values and an IDR every four
// pictures. The 320x240 variants use 24 kb/s at 3 fps and one IDR every six
// pictures. AUD NAL units delimit access units; SEI encoder metadata was removed.
fn access_units(clip: &[u8], medium: bool) -> Vec<AccessUnit> {
    let boundaries: Vec<_> = clip
        .windows(5)
        .enumerate()
        .filter_map(|(offset, bytes)| (bytes == [0, 0, 0, 1, 9]).then_some(offset))
        .chain(std::iter::once(clip.len()))
        .collect();
    assert_eq!(boundaries[0], 0);
    let units: Vec<_> = boundaries
        .windows(2)
        .map(|pair| {
            let bytes = &clip[pair[0]..pair[1]];
            let key = bytes.windows(4).any(|nal| nal[..3] == [0, 0, 1] && nal[3] & 31 == 5);
            AccessUnit { encoded: STANDARD.encode(bytes), key, len: bytes.len() }
        })
        .collect();
    let gop = if medium { 6 } else { 4 };
    assert_eq!(units.len(), 3 * gop);
    for (i, unit) in units.iter().enumerate() {
        assert_eq!(unit.key, i % gop == 0);
        let lengths = match (medium, unit.key) {
            (true, true) => 1700..=3360,
            (true, false) => 500..=1200,
            (false, true) => 900..=2240,
            (false, false) => 300..=800,
        };
        assert!(lengths.contains(&unit.len));
    }
    units
}

const WINDOW: usize = 200;
const WINDOWS: usize = 5;
const VIDEO_TIERS: [(u64, u64); 6] = [(12, 2240), (24, 3360), (48, 5040), (96, 7840), (160, 11200), (256, 15680)];

#[derive(Debug, Default)]
struct Delivery {
    audio: [usize; WINDOWS],
    video: [usize; WINDOWS],
    deltas: [usize; WINDOWS],
    video_bytes: usize,
    first_profile: Option<usize>,
    medium_video: [usize; WINDOWS],
    medium_deltas: [usize; WINDOWS],
    audio_gap: usize,
    last_audio: Option<usize>,
    tiers: BTreeSet<(u64, u64)>,
    paused: usize,
}

#[derive(Default)]
struct Camera {
    ready: bool,
    request_key: bool,
    medium: bool,
    next: usize,
    sent: Vec<(usize, usize, usize)>,
}

impl Camera {
    fn next_frame<'a>(&mut self, tick: usize, clip: &'a [AccessUnit], medium: bool) -> &'a AccessUnit {
        if self.medium != medium {
            self.next = 0;
            self.medium = medium;
        }
        if self.request_key {
            while !clip[self.next].key {
                self.next = (self.next + 1) % clip.len();
            }
        }
        let index = self.next;
        self.sent.push((tick, usize::from(medium), index));
        self.next = (index + 1) % clip.len();
        &clip[index]
    }
}

#[test]
fn sustained_two_way_video_on_slow_bluetooth() {
    let _settings = RADIO_SETTINGS.lock().unwrap_or_else(|poison| poison.into_inner());
    sustained_radio_video(8000, false);
}

#[test]
fn sustained_two_way_video_on_6000_bytes_bluetooth() {
    let _settings = RADIO_SETTINGS.lock().unwrap_or_else(|poison| poison.into_inner());
    sustained_radio_video(6000, false);
}

#[test]
fn sustained_two_way_240p_on_bluetooth() {
    let _settings = RADIO_SETTINGS.lock().unwrap_or_else(|poison| poison.into_inner());
    sustained_radio_video(24_000, true);
}

fn sustained_radio_video(bytes_per_second: u32, medium: bool) {
    configure_radio(bytes_per_second);
    let (a, b, air) = (Temp::new("video-a"), Temp::new("video-b"), Temp::new("video-air"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_BLUETOOTH, &air.0);
    let (ab, ba) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let mut a = Client::connect_with(&a.0, &["calls.direct"]);
    let mut b = Client::connect_with(&b.0, &["calls.direct"]);
    for client in [&mut a, &mut b] {
        client.send("activate", json!({}));
    }
    let id = a.send("call_start", json!({"conversation_id":ab}))["call_id"].clone();
    assert!(id.is_string());
    let invite_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < invite_deadline, "Bluetooth invitation never arrived");
        assert_eq!(a.send("call_poll", json!({"call_id":id}))["state"], "outgoing");
        let invite = b.send("call_poll", json!({}));
        if invite["state"] == "incoming" {
            assert_eq!(invite["call_id"], id);
            assert_eq!(invite["conversation_id"], ba);
            assert_eq!(invite["route"], "bluetooth");
            break;
        }
        sleep(Duration::from_millis(20));
    }
    assert_eq!(b.send("call_accept", json!({"call_id":id}))["state"], "active");

    let clips = [0, 1].map(|side| {
        [
            access_units(LOW_RATE_CLIPS[side], false),
            if medium { access_units(MEDIUM_RATE_CLIPS[side], true) } else { Vec::new() },
        ]
    });
    let audio = [701, 503]
        .map(|factor| STANDARD.encode((0..960).flat_map(|i| ((i * factor) as i16).to_le_bytes()).collect::<Vec<_>>()));
    let mut cameras = [Camera::default(), Camera::default()];
    let mut delivery = [Delivery::default(), Delivery::default()];
    let mut last_delivery = [None; 2];
    let mut last_rate: [Option<(u64, u64, bool, bool)>; 2] = [None; 2];
    let start = Instant::now();
    // A busy host can stall both clients. Preserve the audio/video thresholds,
    // but distinguish missed input deadlines from the emulated link's effect.
    let mut max_lag = [Duration::ZERO; WINDOWS];
    let mut late = [0usize; WINDOWS];
    for tick in 0..WINDOW * WINDOWS {
        let due = start + Duration::from_millis((tick as u64 + 1) * 20);
        sleep(due.saturating_duration_since(Instant::now()));
        let window = tick / WINDOW;
        let lag = Instant::now().saturating_duration_since(due);
        max_lag[window] = max_lag[window].max(lag);
        late[window] += usize::from(lag >= Duration::from_millis(20));
        for (side, client) in [&mut a, &mut b].into_iter().enumerate() {
            // Advertise the camera request from the first poll, including when
            // the codec has not been selected or video is admitted only as a probe.
            let mut input = json!({
                "call_id":id,"audio":audio[side],"video_ready":true,
                "video_encoders":["avc"],"video_decoders":["avc"],"video_kind":"camera"
            });
            let use_medium = medium && last_rate[side].is_some_and(|(_, rate, _, probing)| rate >= 24 && !probing);
            let frame_due = if use_medium { ((tick + side * 8) * 3) % 50 < 3 } else { tick % 25 == side * 12 };
            if cameras[side].ready && frame_due {
                let profile = usize::from(use_medium);
                let frame = cameras[side].next_frame(tick, &clips[side][profile], use_medium);
                let (width, height) = FORMATS[profile];
                input["video_codec"] = json!("avc");
                input["video_width"] = json!(width);
                input["video_height"] = json!(height);
                input["video_key"] = json!(frame.key);
                input["video"] = json!(frame.encoded);
            }
            let output = client.send("call_poll", input);
            if tick < 30 && output["state"] == "outgoing" {
                continue;
            }
            assert_eq!(output["state"], "active");
            assert_eq!(output["transport"], "bluetooth");

            let measured = &mut delivery[side];
            let video_rate = output["video_kbps"].as_u64().expect("video rate");
            let frame_budget = output["video_frame_bytes"].as_u64().unwrap_or(0);
            let paused = output["video_paused"] == true;
            let probing = output["video_probing"] == true;
            let audio_rate = output["bitrate"].as_u64().expect("audio rate");
            let rates = (audio_rate, video_rate, paused, probing);
            if last_rate[side] != Some(rates) {
                eprintln!("side {side} at {} ms: audio {audio_rate} b/s, video {video_rate} kb/s, paused {paused}, probing {probing}", tick * 20);
                last_rate[side] = Some(rates);
            }
            measured.tiers.insert((video_rate, frame_budget));
            measured.paused += usize::from(paused);
            cameras[side].ready = output["video_send_codec"] == "avc" && output["video_paused"] == false;
            cameras[side].request_key = output["video_request_idr"] == true;

            if let Some(bytes) = output["video"].as_str() {
                let sender = 1 - side;
                let (sent_at, profile, index) = cameras[sender]
                    .sent
                    .iter()
                    .copied()
                    .find(|(sent_at, profile, index)| {
                        tick - sent_at <= 100
                            && last_delivery[side].is_none_or(|last| *sent_at > last)
                            && clips[sender][*profile][*index].encoded == bytes
                    })
                    .expect("fresh byte-exact video from the opposite helper");
                let frame = &clips[sender][profile][index];
                let (width, height) = FORMATS[profile];
                assert_eq!(output["video_codec"], "avc");
                assert_eq!(output["video_kind"], "camera");
                assert_eq!(output["video_width"], width);
                assert_eq!(output["video_height"], height);
                assert_eq!(output["video_key"], frame.key);
                last_delivery[side] = Some(sent_at);
                measured.first_profile.get_or_insert(profile);
                measured.video[window] += 1;
                measured.deltas[window] += usize::from(!frame.key);
                measured.video_bytes += frame.len;
                if profile == 1 {
                    measured.medium_video[window] += 1;
                    measured.medium_deltas[window] += usize::from(!frame.key);
                }
            }
            if let Some(frames) = output["audio"].as_array() {
                for frame in frames {
                    let samples = STANDARD.decode(frame.as_str().unwrap()).unwrap();
                    assert_eq!(samples.len(), 1920);
                    if !samples.chunks_exact(2).any(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs() > 1000) {
                        continue;
                    }
                    measured.audio[window] += 1;
                    measured.audio_gap = measured.audio_gap.max(tick - measured.last_audio.unwrap_or(tick));
                    measured.last_audio = Some(tick);
                }
            }
        }
    }
    eprintln!(
        "{bytes_per_second} B/s per direction, four-second windows; camera inputs {:?}; received {delivery:#?}",
        cameras.each_ref().map(|camera| camera.sent.len()),
    );
    eprintln!("{bytes_per_second} B/s peak scheduler lag {max_lag:?}, missed 20 ms deadlines {late:?}");
    for (direction, measured) in delivery.iter().enumerate() {
        assert!(
            measured.video[2..].iter().all(|frames| *frames >= 4)
                && measured.deltas[2..].iter().all(|deltas| *deltas > 0),
            "{bytes_per_second} B/s direction {direction}: video must sustain at least 1 fps including deltas"
        );
        assert!(measured.tiers.iter().all(|tier| VIDEO_TIERS.contains(tier)), "{:?}", measured.tiers);
        assert!(measured.tiers.contains(&VIDEO_TIERS[0]), "initial low-bandwidth camera tier is missing");
        if medium {
            assert_eq!(
                measured.first_profile,
                Some(0),
                "direction {direction} did not begin at 128×96 before switching to 240p"
            );
            assert!(
                measured.medium_video[3..].iter().all(|frames| *frames >= 8)
                    && measured.medium_deltas[3..].iter().all(|deltas| *deltas > 0),
                "direction {direction} did not sustain 240p at 2 fps: {:?}",
                measured.medium_video
            );
        }
        assert!(measured.audio[1..].iter().all(|frames| *frames >= 185), "{:?}", measured.audio);
        assert!(measured.last_audio.unwrap_or(0) >= WINDOW * WINDOWS - 25 && measured.audio_gap <= 25);
    }
    assert_eq!(a.send("call_end", json!({"call_id":id}))["state"], "idle");
}
