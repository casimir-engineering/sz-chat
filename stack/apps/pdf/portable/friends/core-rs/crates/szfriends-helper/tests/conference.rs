//! Three independent stores and IPC sessions on the test-only loopback network.
mod clients;
mod support;

use base64::{engine::general_purpose::STANDARD, Engine};
use clients::{Client, Temp};
use serde_json::{json, Value};
use std::{thread::sleep, time::Duration};
use szfriends_helper::{
    nearby::test_air::ENV_TEST_BLUETOOTH,
    service::{seed, ENV_TEST_LOOPBACK},
    state::ENV_STATE_DIR,
};

const CAPS: &[&str] = &["groups", "groups.owner", "calls.direct", "calls.group"];
const BLOCK_UDP: &str = "SZFRIENDS_TEST_BLOCK_AUDIO_UDP";
// A synthetic constrained-baseline, 64x48 blue key picture, as in tests/clients/codecs.rs.
const AVC: &str = "AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A=";

const HEVC: &str = "AAAAAUABDAH//wFgAAADAJAAAAMAAAMAHroCQAAAAAFCAQEBYAAAAwCQAAADAAADAB6gECBhZbpKTC8BaAgAAAMACAAAAwB4QAAAAAFEAcBzwIkAAAEoAaxmIEv/py0/bTD0VXFOLrF8wweaAw==";

fn connect(home: &Temp) -> Client {
    let mut c = Client::connect_with(&home.0, CAPS);
    assert!(c.welcome["capabilities"].as_array().unwrap().contains(&json!("calls.group")));
    c.send("activate", json!({}));
    c
}

fn invite(host: &mut Client, gid: &Value) -> Value {
    let out = host.send("call_start", json!({"group_id":gid}));
    assert_eq!(out["state"], "outgoing", "{out}");
    assert_eq!(out["conference"], true);
    assert_eq!(out["host"], true);
    assert_eq!(out["participants"], 1);
    assert_eq!(out["transport"], "mixed");
    assert_eq!(out["group_id"], *gid);
    assert!(out["call_id"].is_string());
    out["call_id"].clone()
}

fn incoming(host: &mut Client, room: &Value, guest: &mut Client, gid: &Value) -> Value {
    for _ in 0..200 {
        let state = host.send("call_poll", json!({"call_id":room}));
        assert_ne!(state["state"], "idle");
        let out = guest.send("call_poll", json!({}));
        if out["state"] == "incoming" {
            assert_eq!(out["conference"], true);
            assert_eq!(out["host"], false);
            assert_eq!(out["name"], "Devices");
            assert_eq!(out["host_name"], "Ada");
            assert_eq!(out["group_id"], *gid);
            assert_eq!(out["conversation_id"], *gid);
            assert!(out["call_id"].is_string());
            assert_ne!(out["call_id"], *room);
            return out["call_id"].clone();
        }
        sleep(Duration::from_millis(20));
    }
    panic!("no conference invitation");
}

fn accept(c: &mut Client, id: &Value) {
    let out = c.send("call_accept", json!({"call_id":id}));
    assert_eq!(out["state"], "active");
    assert_eq!(out["call_id"], *id);
    assert_eq!(out["host"], false);
}

fn end(c: &mut Client, id: &Value) {
    assert_eq!(c.send("call_end", json!({"call_id":id}))["state"], "idle");
}

fn wait_pair(host: &mut Client, room: &Value, guest: &mut Client, id: &Value) {
    for _ in 0..100 {
        let h = host.send("call_poll", json!({"call_id":room}));
        let g = guest.send("call_poll", json!({"call_id":id}));
        assert_ne!(h["state"], "idle");
        assert_eq!(g["state"], "active");
        if h["participants"] == 2 && g["participants"] == 2 {
            assert_eq!(h["state"], "active");
            return;
        }
        sleep(Duration::from_millis(20));
    }
    panic!("host and remaining guest did not agree about the count");
}

fn hangup(host: &mut Client, room: &Value, guest: &mut Client, id: &Value) {
    end(host, room);
    for _ in 0..100 {
        if guest.send("call_poll", json!({"call_id":id}))["state"] == "idle" {
            return;
        }
        sleep(Duration::from_millis(20));
    }
    panic!("host hangup did not reach the remaining guest");
}

fn audible(out: &Value) -> bool {
    out["audio"].as_array().into_iter().flatten().any(|chunk| {
        let bytes = STANDARD.decode(chunk.as_str().unwrap()).unwrap();
        assert_eq!(bytes.len(), 1920);
        bytes.chunks_exact(2).filter(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs() > 900).count() > 80
    })
}

fn picture(poll: &mut Value, kind: &str) {
    poll["video_kind"] = json!(kind);
    let (codec, w, h, bytes) = if kind == "screen" { ("hevc", 128, 96, HEVC) } else { ("avc", 64, 48, AVC) };
    poll["video_codec"] = json!(codec);
    poll["video_width"] = json!(w);
    poll["video_height"] = json!(h);
    poll["video_key"] = json!(true);
    poll["video"] = json!(bytes);
}

fn media(mut peers: [&mut Client; 3], ids: [&Value; 3], radio: bool) {
    let tone = STANDARD.encode(
        (0..960)
            .flat_map(|i| ((f64::sin(i as f64 * 500. * std::f64::consts::TAU / 48000.) * 16000.) as i16).to_le_bytes())
            .collect::<Vec<_>>(),
    );
    let mut heard = [0; 3];
    let mut mixed = false;
    for (kind, codec) in [("camera", "avc"), ("screen", "hevc")] {
        let mut common = false;
        let mut received = [false; 2];
        let mut counts = [0; 3];
        for tick in 0..180 {
            sleep(Duration::from_millis(20));
            let mut paths = [String::new(), String::new()];
            for (i, client) in peers.iter_mut().enumerate() {
                let mut poll = json!({"call_id":ids[i],"video_ready":true,"video_encoders":["avc","hevc"],"video_decoders":["avc"]});
                if i == 0 {
                    // Host stays muted. Only the first guest contributes audio.
                    poll["video_decoders"] = json!([]);
                    if common && tick % 7 == 0 {
                        picture(&mut poll, kind);
                    }
                } else {
                    if i == 1 {
                        poll["audio"] = json!(tone);
                    }
                    if i == 1 || kind == "screen" {
                        poll["video_decoders"] = json!(["hevc", "avc"]);
                    }
                    // A guest attempting to transmit must never reach the host.
                    if tick % 8 == 0 {
                        picture(&mut poll, "camera");
                    }
                }
                let out = client.send("call_poll", poll);
                assert_eq!(out["call_id"], *ids[i]);
                assert_eq!(out["state"], "active");
                assert_eq!(out["host"], i == 0);
                counts[i] = out["participants"].as_u64().unwrap();
                if audible(&out) {
                    heard[i] += 1;
                }
                if i == 0 {
                    assert_eq!(out["transport"], "mixed");
                    assert!(out["video"].is_null());
                    assert_eq!(out["video_receive_codec"], "");
                    common = out["video_send_codec"] == codec;
                } else {
                    paths[i - 1] = out["transport"].as_str().unwrap().to_owned();
                    assert_eq!(out["video_send_codec"], "");
                    if radio && i == 1 {
                        assert_eq!(out["route"], "bluetooth");
                        assert_eq!(out["audio_frame_ms"], 60);
                    }
                    if out["video_kind"] == kind && out["video"].is_string() {
                        let mut expected = json!({});
                        picture(&mut expected, kind);
                        for key in ["video_codec", "video_width", "video_height", "video_key", "video"] {
                            assert_eq!(out[key], expected[key], "{key} for guest {i}");
                        }
                        received[i - 1] = true;
                    }
                }
            }
            mixed |= paths[0] == if radio { "bluetooth" } else { "tcp" } && paths[1] == "udp";
            if received == [true; 2] && counts == [3; 3] && mixed && heard[2] >= 10 {
                break;
            }
        }
        assert_eq!(counts, [3; 3]);
        assert_eq!(received, [true; 2], "host {kind}, common={common}, heard={heard:?}");
    }
    assert!(mixed, "one guest needs a stream and one must negotiate UDP");
    assert!(heard[0] >= 10 && heard[2] >= 10, "host and listener must hear the speaker: {heard:?}");
    assert_eq!(heard[1], 0, "speaker heard their own contribution");
}

#[test]
fn owner_conference() {
    std::env::remove_var("SZFRIENDS_TEST_REAL_NEARBY");
    scenario(false);
    scenario(true);
}

fn scenario(radio: bool) {
    let (a, b, c, net) = (Temp::new("host"), Temp::new("speaker"), Temp::new("listener"), Temp::new("conference"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    let air = Temp::new("radio");
    if radio {
        std::env::set_var(ENV_TEST_BLUETOOTH, &air.0);
    } else {
        std::env::remove_var(ENV_TEST_BLUETOOTH);
        std::env::set_var(BLOCK_UDP, "1");
    }
    let (ab, _) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (ac, _) = seed::befriend(&a.0, &c.0, ("Ada", "Cheng")).unwrap();
    let mut host = connect(&a);
    if radio {
        std::env::remove_var(ENV_TEST_LOOPBACK);
    }
    let mut speaker = connect(&b);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    std::env::remove_var(ENV_TEST_BLUETOOTH);
    let mut listener = connect(&c);
    let invites = [speaker.subscribe("groups", json!({})), listener.subscribe("groups", json!({}))];
    let gid = host.send(
        "create_group",
        json!({"distribution":"owner","title":"Devices",
        "conversation_ids":[ab,ac],"client_token":"conference-create-0001"}),
    )["group_id"]
        .clone();
    let roster = host.subscribe("group_conversation", json!({"group_id":gid}));
    for (guest, subscription) in [&mut speaker, &mut listener].into_iter().zip(invites) {
        guest.snapshot(&subscription, "owner invitation", |s| {
            s["groups"][0]["group_id"] == gid && s["groups"][0]["state"] == "invited"
        });
        guest.send("accept_group", json!({"group_id":gid}));
        let group = guest.subscribe("group_conversation", json!({"group_id":gid}));
        guest.snapshot(&group, "creator confirmation", |d| {
            d["state"] == "active" && d["members"].as_array().unwrap().len() == 2
        });
        assert_eq!(guest.request("call_start", json!({"group_id":gid}))["ok"], false);
    }
    host.snapshot(&roster, "all joined", |d| d["joined_count"] == 3 && d["state"] == "active");

    // UDP policy is sampled when each leg is created. Bring the second guest back after the first accepts.
    let listener = if radio {
        listener.send("call_poll", json!({}));
        Some(listener)
    } else {
        drop(listener);
        sleep(Duration::from_millis(350));
        None
    };
    speaker.send("call_poll", json!({}));
    let room = invite(&mut host, &gid);
    let first = incoming(&mut host, &room, &mut speaker, &gid);
    accept(&mut speaker, &first);
    wait_pair(&mut host, &room, &mut speaker, &first);
    std::env::remove_var(BLOCK_UDP);
    let mut listener = listener.unwrap_or_else(|| connect(&c));
    listener.send("call_poll", json!({}));
    let second = incoming(&mut host, &room, &mut listener, &gid);
    assert_ne!(first, second);
    accept(&mut listener, &second);
    media([&mut host, &mut speaker, &mut listener], [&room, &first, &second], radio);
    end(&mut listener, &second);
    wait_pair(&mut host, &room, &mut speaker, &first);
    hangup(&mut host, &room, &mut speaker, &first);

    // The host must remain active when one guest leaves before the other answers.
    let pending = invite(&mut host, &gid);
    let joined = incoming(&mut host, &pending, &mut speaker, &gid);
    let ringing = incoming(&mut host, &pending, &mut listener, &gid);
    accept(&mut speaker, &joined);
    wait_pair(&mut host, &pending, &mut speaker, &joined);
    end(&mut speaker, &joined);
    let mut alone = false;
    for _ in 0..80 {
        let h = host.send("call_poll", json!({"call_id":pending}));
        let g = listener.send("call_poll", json!({"call_id":ringing}));
        assert_eq!(h["state"], "active");
        assert_eq!(g["state"], "incoming");
        if h["participants"] == 1 {
            alone = true;
            break;
        }
        sleep(Duration::from_millis(20));
    }
    assert!(alone);
    accept(&mut listener, &ringing);
    wait_pair(&mut host, &pending, &mut listener, &ringing);
    hangup(&mut host, &pending, &mut listener, &ringing);

    let next = invite(&mut host, &gid);
    let first = incoming(&mut host, &next, &mut speaker, &gid);
    let second = incoming(&mut host, &next, &mut listener, &gid);
    end(&mut listener, &second);
    accept(&mut speaker, &first);
    wait_pair(&mut host, &next, &mut speaker, &first);
    hangup(&mut host, &next, &mut speaker, &first);
}
