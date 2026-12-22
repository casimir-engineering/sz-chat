//! Two authenticated helpers on simulated L2CAP only. No OS Bluetooth APIs.
mod clients;
mod support;

use base64::{engine::general_purpose::STANDARD, Engine};
use clients::{Client, Temp};
use serde_json::json;
use std::{
    thread::sleep,
    time::{Duration, Instant},
};
use szfriends_helper::{nearby::test_air::ENV_TEST_BLUETOOTH, service::seed, state::ENV_STATE_DIR};

#[test]
fn adaptive_voice_on_authenticated_radio() {
    // Helpers sample process-wide test settings during startup.
    radio(true);
    radio(false);
}

fn radio(constrained: bool) {
    std::env::remove_var("SZFRIENDS_TEST_LOOPBACK");
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    std::env::set_var("SZFRIENDS_TEST_ROUTE_RATES", if constrained { "bluetooth=2000" } else { "bluetooth=60000" });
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
    image.resize(2300, 0xff);
    image.push(0x80);
    let picture = STANDARD.encode(image);
    let ticks = 1200;
    let start = Instant::now();
    for tick in 0..ticks {
        let due = start + Duration::from_millis((tick + 1) * 20);
        sleep(due.saturating_duration_since(Instant::now()));
        for (i, c) in [&mut a, &mut b].into_iter().enumerate() {
            let mut poll = json!({"call_id":id,"audio":audio,"video_ready":true,"video_encoders":["avc"],"video_decoders":["avc"]});
            if constrained && tick == 800 {
                // An explicit stop and fresh request after the initial rate probes.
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
            assert!(r["video_kbps"].as_u64().is_some_and(|x| (96..=256).contains(&x)));
            let rate = r["bitrate"].as_u64().unwrap();
            if previous[i] != rate {
                eprintln!("side {i} at {} ms rate {rate}, PCM received {}", tick * 20, received[i]);
                previous[i] = rate;
            }
            peak[i] = peak[i].max(rate);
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
            break;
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
        assert!(peak.iter().all(|rate| *rate >= 12000), "headroom should restore 20 ms packets");
        assert!(video.iter().all(|n| *n >= 3), "{video:?}");
    }
    assert_eq!(a.send("call_end", json!({"call_id":id}))["state"], "idle");
}
