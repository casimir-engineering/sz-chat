//! Three or five mutually isolated clients. Guests know the creator but not each other.
mod clients;
mod support;

use base64::{engine::general_purpose::STANDARD, Engine};
use clients::{Client, Temp};
use serde_json::{json, Value};
use std::{thread::sleep, time::Duration};
use szfriends_helper::{
    service::{seed, ENV_TEST_LOOPBACK},
    state::ENV_STATE_DIR,
};

const CAP: &[&str] = &["groups", "groups.owner", "calls.direct", "calls.group", "calls.group.media"];

fn client(home: &Temp) -> Client {
    let mut c = Client::connect_with(&home.0, CAP);
    c.send("activate", json!({}));
    c
}

fn picture(bytes: usize) -> String {
    let mut image = STANDARD
        .decode("AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A=")
        .unwrap();
    image.extend_from_slice(&[0, 0, 0, 1, 12]);
    image.resize(bytes - 1, 0xff);
    image.push(0x80);
    STANDARD.encode(image)
}

fn publish(i: usize) -> [String; 3] {
    [1400, 1900, 2400].map(|base| picture(base + i * 100))
}

fn capture<'a>(frames: &'a [String; 3], state: &Value, screen: bool, tick: usize) -> Option<&'a str> {
    if state["video_send_codec"] != "avc" || state["video_paused"] == true {
        return None;
    }
    let (profile, camera_fps, screen_fps) = match state["video_kbps"].as_u64().unwrap_or(96) {
        ..=32 => (0, 2, 1),
        ..=48 => (1, 3, 1),
        _ => (2, 8, 5),
    };
    let fps = if screen { screen_fps } else { camera_fps };
    ((tick * fps) % 50 < fps).then_some(frames[profile].as_str())
}

fn publisher(frames: &[[String; 3]], data: &str) -> usize {
    frames.iter().position(|sizes| sizes.iter().any(|bytes| bytes == data)).unwrap()
}

fn setup(count: usize) -> (Vec<Temp>, Vec<Client>, Vec<Value>) {
    let mut homes: Vec<_> = (0..count).map(|i| Temp::new(&format!("camera{i}"))).collect();
    homes.push(Temp::new("stage"));
    std::env::set_var(ENV_STATE_DIR, &homes[0].0);
    std::env::set_var(ENV_TEST_LOOPBACK, &homes[count].0);
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    let contacts: Vec<_> = homes[1..count]
        .iter()
        .enumerate()
        .map(|(i, g)| seed::befriend(&homes[0].0, &g.0, ("Anna", &format!("Private {i}"))).unwrap().0)
        .collect();
    let mut host = client(&homes[0]);
    let mut guests: Vec<_> = homes[1..count].iter().map(client).collect();
    for (guest, name) in guests.iter_mut().zip(["Mei", "Leo", "Lin", "Max"]) {
        guest.send("set_name", json!({"name":name}));
    }
    let views: Vec<_> = guests.iter_mut().map(|g| g.subscribe("groups", json!({}))).collect();
    let id=host.send("create_group",json!({"distribution":"owner","title":"Studio","conversation_ids":contacts,"client_token":"studio-create-0000001"}))["group_id"].clone();
    let roster = host.subscribe("group_conversation", json!({"group_id":id}));
    for (guest, view) in guests.iter_mut().zip(views) {
        guest.snapshot(&view, "invitation", |s| s["groups"][0]["state"] == "invited");
        guest.send("accept_group", json!({"group_id":id}));
        let confirmed = guest.subscribe("group_conversation", json!({"group_id":id}));
        guest.snapshot(&confirmed, "joined", |s| s["state"] == "active");
        guest.send("call_poll", json!({}));
    }
    host.snapshot(&roster, "all joined", |s| s["joined_count"] == count);
    let mut ids = vec![Value::Null; count];
    ids[0] = host.send("call_start", json!({"group_id":id}))["call_id"].clone();
    for _ in 0..200 {
        sleep(Duration::from_millis(20));
        let h = host.send("call_poll", json!({"call_id":ids[0]}));
        if h["participants"] == count {
            break;
        }
        for (i, g) in guests.iter_mut().enumerate() {
            let r = g.send("call_poll", json!({}));
            if r["state"] == "incoming" {
                ids[i + 1] = r["call_id"].clone();
                assert_eq!(g.send("call_accept", json!({"call_id":ids[i+1]}))["state"], "active");
            }
        }
    }
    assert!(ids.iter().all(Value::is_string));
    guests.insert(0, host);
    (homes, guests, ids)
}

fn scenario() {
    let (_homes, mut peers, ids) = setup(3);
    let frames = [publish(0), publish(1), publish(2)];
    let mut tokens = [String::new(), String::new(), String::new()];
    let mut last = [Value::Null, Value::Null, Value::Null];
    // Three concurrent publishers. Each viewer chooses a different guest,
    // switches between same-kind cameras, then follows one source stopping.
    for phase in 0..6 {
        if phase == 3 {
            // Aliases are frozen for the active publication.
            peers[1].send("set_name", json!({"name":"Changed"}));
        }
        let mut delivered = [false; 3];
        for tick in 0..180 {
            sleep(Duration::from_millis(20));
            for (i, peer) in peers.iter_mut().enumerate() {
                let target = match phase {
                    1 | 3 => (i + 1) % 3,
                    // Both the creator and the other guest follow Mei.
                    4 => {
                        if i == 1 {
                            0
                        } else {
                            1
                        }
                    }
                    2 => (i + 2) % 3,
                    _ => 0,
                };
                let mut req = json!({"call_id":ids[i],"video_ready":true,"video_encoders":["avc"],"video_decoders":["avc"],"video_focus":if phase==0||phase==5 {""} else {&tokens[target]}});
                let screen = i == 2 && phase >= 3;
                if phase == 5 && i == 2 {
                    req["video_kind"] = json!("off");
                } else if let Some(frame) = capture(&frames[i], &last[i], screen, tick) {
                    req["video_kind"] = json!(if screen { "screen" } else { "camera" });
                    req["video_key"] = json!(true);
                    req["video_codec"] = json!("avc");
                    req["video_width"] = json!(64);
                    req["video_height"] = json!(48);
                    req["video"] = json!(frame);
                }
                let r = peer.send("call_poll", req);
                assert_eq!(r["state"], "active");
                assert_eq!(r["conference_media"], true);
                let sources = r["video_sources"].as_array().unwrap();
                for source in sources {
                    let (name, number) = source["name"].as_str().unwrap().split_once(" · ").unwrap();
                    assert!(["Anna", "Mei", "Leo"].contains(&name));
                    assert_eq!(
                        number.parse::<u32>().unwrap(),
                        u32::from_str_radix(&source["id"].as_str().unwrap()[16..], 16).unwrap()
                    );
                    assert_eq!(source["id"].as_str().unwrap().len(), 24);
                    assert!(!source.to_string().contains("Private"));
                }
                if let Some(bytes) = r["video"].as_str() {
                    let origin = publisher(&frames, bytes);
                    assert_ne!(i, origin, "self echo");
                    let source = sources.iter().find(|s| s["id"] == r["video_source"]).unwrap();
                    assert_eq!(
                        source["name"].as_str().unwrap().split_once(" · ").unwrap().0,
                        ["Anna", "Mei", "Leo"][origin]
                    );
                    assert_eq!(source["kind"], r["video_kind"]);
                    assert_eq!(source["name"], r["video_source_name"]);
                    if phase > 0 {
                        assert_eq!(tokens[origin], source["id"], "a delayed packet crossed a switch");
                    }
                    if phase == 5 {
                        if origin != 2 && sources.len() == if i == 2 { 2 } else { 1 } {
                            delivered[i] = true;
                        }
                    } else if phase > 0
                        && origin == target
                        && (phase != 3 || origin != 2 || r["video_kind"] == "screen")
                    {
                        delivered[i] = true;
                    }
                }
                if phase == 0 && sources.len() == 2 {
                    delivered[i] = true;
                }
                last[i] = r;
            }
            if delivered.iter().all(|b| *b) {
                break;
            }
        }
        assert_eq!(
            delivered,
            [true; 3],
            "phase {phase}: {}",
            last.each_mut()
                .map(|v| {
                    v.as_object_mut().unwrap().remove("video");
                    v.to_string()
                })
                .join(" ")
        );
        if phase == 0 {
            for (origin, token) in tokens.iter_mut().enumerate() {
                let others = &last[(origin + 1) % 3]["video_sources"];
                *token = others
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|s| !last[origin]["video_sources"].as_array().unwrap().contains(s))
                    .unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .into();
            }
        }
    }
    peers[0].send("call_end", json!({"call_id":ids[0]}));
}

#[test]
fn simultaneous_sources_and_independent_viewers() {
    for blocked in [true, false] {
        if blocked {
            std::env::set_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP", "1");
        } else {
            std::env::remove_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP");
        }
        scenario();
        gallery();
        five();
    }
}

fn gallery() {
    let (_homes, mut peers, ids) = setup(3);
    let frames = [publish(0), publish(1), publish(2)];
    let names = ["Anna", "Mei", "Leo"];
    let mut last = [Value::Null, Value::Null, Value::Null];
    let mut mei = String::new();
    let mut baseline = 0;
    // Everyone publishes simultaneously. Anna pins Mei while Leo continues
    // to watch both. Then Leo shares a screen, Anna unpins, and the grid
    // override restores the other cameras alongside Leo’s presentation.
    for phase in 0..6 {
        let mut seen = [[false; 3]; 3];
        let mut widths = [0; 3];
        let mut complete = false;
        for tick in 0..130 {
            sleep(Duration::from_millis(20));
            for (i, peer) in peers.iter_mut().enumerate() {
                let pin = i == 0 && matches!(phase, 1 | 2);
                let grid = phase == 4;
                let mut input = json!({"call_id":ids[i],"video_ready":true,"video_encoders":["avc"],"video_decoders":["avc"],
                    "video_gallery":true,"video_focus":if pin {mei.as_str()} else {""},"video_grid":grid});
                let screen = i == 2 && (2..=4).contains(&phase);
                if let Some(frame) = capture(&frames[i], &last[i], screen, tick) {
                    input["video"] = json!(frame);
                    input["video_codec"] = json!("avc");
                    input["video_width"] = json!(64);
                    input["video_height"] = json!(48);
                    input["video_kind"] = json!(if screen { "screen" } else { "camera" });
                    input["video_key"] = json!(true);
                }
                let r = peer.send("call_poll", input);
                assert_eq!(r["state"], "active");
                let sources = r["video_sources"].as_array().unwrap();
                if let Some(s) = sources.iter().find(|s| s["name"].as_str().unwrap().starts_with("Mei")) {
                    mei = s["id"].as_str().unwrap().to_owned();
                }
                let tiles = r["video_tiles"].as_array().unwrap();
                if pin {
                    assert!(tiles.is_empty());
                }
                if tick > 5 && sources.len() == 2 && r["video_gallery"] == true {
                    let mut current = std::collections::HashSet::new();
                    for image in std::iter::once(&r).chain(tiles) {
                        let Some(data) = image["video"].as_str() else { continue };
                        let n = publisher(&frames, data);
                        assert!(current.insert(n));
                        assert_ne!(n, i);
                        let row = sources.iter().find(|s| s["id"] == image["video_source"]).unwrap();
                        assert_eq!(row["name"], image["video_source_name"]);
                        assert!(row["name"].as_str().unwrap().starts_with(names[n]));
                        assert_eq!(row["kind"], image["video_kind"]);
                        assert_eq!(image["video_codec"], "avc");
                        assert_eq!(image["video_width"], 64);
                        if pin {
                            assert_eq!(n, 1);
                        }
                        if (2..=4).contains(&phase) && n == 2 && row["kind"] != "screen" {
                            continue;
                        }
                        if (phase == 2 || phase == 3)
                            && i != 2
                            && !(phase == 2 && i == 0)
                            && (n != 2 || !tiles.is_empty())
                        {
                            continue;
                        }
                        seen[i][n] = true;
                    }
                }
                widths[i] = r["video_kbps"].as_u64().unwrap();
                last[i] = r;
            }
            complete = (0..3).all(|i| {
                (0..3).all(|n| {
                    if i == n {
                        return true;
                    }
                    if i == 0 && matches!(phase, 1 | 2) {
                        return seen[i][1];
                    }
                    if (phase == 2 || phase == 3) && i != 2 && !(phase == 2 && i == 0) {
                        return seen[i][2];
                    }
                    seen[i][n]
                })
            });
            if complete && (phase != 0 || widths[1] <= 240) && (phase != 1 || widths[1] > baseline) {
                break;
            }
        }
        println!("gallery phase {phase} sender targets {widths:?} kbit/s, received inputs {seen:?}");
        assert!(complete, "phase {phase}, delivered {seen:?}");
        if phase == 0 {
            baseline = widths[1];
            assert!(baseline <= 240);
        }
        if phase == 1 {
            assert!(widths[1] > baseline);
        }
    }
    peers[0].send("call_end", json!({"call_id":ids[0]}));
}

// Two cameras watching two screens plus another camera should see a
// four-up gallery. With only one screen, that source takes focus for all
// viewers. When it stops the gallery recovers without changing the call.
fn five() {
    let (_homes, mut peers, ids) = setup(5);
    let names = ["Anna", "Mei", "Leo", "Lin", "Max"];
    let frames: Vec<_> = (0..5).map(publish).collect();
    let mut last = vec![Value::Null; 5];
    let mut udp = false;
    for (screens, hidden) in [(2, false), (1, false), (0, false), (0, true), (0, false)] {
        let mut delivered = [[0; 5]; 5];
        let mut ready = false;
        for tick in 0..140 {
            sleep(Duration::from_millis(20));
            for (i, peer) in peers.iter_mut().enumerate() {
                let mut req = json!({"call_id":ids[i],"video_ready":true,
                    "video_encoders":["avc"],"video_decoders":["avc"],"video_gallery":!hidden,"video_focus":""});
                let kind = |n: usize| if n >= 5 - screens { "screen" } else { "camera" };
                if let Some(frame) = capture(&frames[i], &last[i], kind(i) == "screen", tick) {
                    req["video"] = json!(frame);
                    req["video_width"] = json!(64);
                    req["video_height"] = json!(48);
                    req["video_codec"] = json!("avc");
                    req["video_key"] = json!(true);
                    req["video_kind"] = json!(kind(i));
                }
                let output = peer.send("call_poll", req);
                assert_eq!(output["state"], "active");
                assert_eq!(output["call_id"], ids[i]);
                let tiles = output["video_tiles"].as_array().unwrap();
                assert!(tiles.len() <= 3);
                if hidden {
                    assert!(tiles.is_empty());
                }
                let catalog = output["video_sources"].as_array().unwrap();
                let remote = screens - usize::from(kind(i) == "screen");
                if tick > 4 && catalog.len() == 4 && catalog.iter().filter(|s| s["kind"] == "screen").count() == remote
                {
                    let mut mask = [false; 5];
                    for frame in std::iter::once(&output).chain(tiles) {
                        let Some(bytes) = frame["video"].as_str() else {
                            continue;
                        };
                        let n = publisher(&frames, bytes);
                        assert_ne!(i, n, "self echo");
                        assert!(!mask[n], "duplicate");
                        mask[n] = true;
                        let entry = catalog.iter().find(|s| s["id"] == frame["video_source"]).unwrap();
                        assert_eq!(entry["kind"], frame["video_kind"]);
                        assert_eq!(entry["name"], frame["video_source_name"]);
                        assert!(entry["name"].as_str().unwrap().starts_with(names[n]));
                        if remote == 1 {
                            assert_eq!(frame["video_kind"], "screen");
                            assert!(tiles.is_empty());
                        }
                        if frame["video_kind"] == kind(n) {
                            delivered[i][n] += 1;
                            if !tiles.is_empty() && output["transport"] == "udp" {
                                udp = true;
                            }
                        }
                    }
                }
                last[i] = output;
            }
            ready = (0..5).all(|i| {
                if hidden {
                    return delivered[i].iter().sum::<i32>() >= 2;
                }
                let remote = screens - usize::from(i >= 5 - screens);
                (0..5).all(|n| n == i || (remote == 1 && n < 5 - screens) || delivered[i][n] >= 2)
            });
            if ready {
                break;
            }
        }
        println!("5 clients, {screens} sharing screens, hidden {hidden}, verified pictures {delivered:?}");
        assert!(ready);
    }
    assert_eq!(udp, std::env::var_os("SZFRIENDS_TEST_BLOCK_AUDIO_UDP").is_none());
    peers[0].send("call_end", json!({"call_id":ids[0]}));
}
