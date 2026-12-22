//! Creator-only friendships on loopback, plus mutual friends on synthetic Bluetooth.
//! No device permissions or external routes.
mod clients;
mod support;

use base64::{engine::general_purpose::STANDARD, Engine};
use clients::{Client, Temp};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    thread::sleep,
    time::{Duration, Instant},
};
use szfriends_helper::{
    nearby::test_air::ENV_TEST_BLUETOOTH,
    service::{seed, ENV_TEST_LOOPBACK},
    state::ENV_STATE_DIR,
};

// These tests select their available routes through the process environment.
static NETWORK: Mutex<()> = Mutex::new(());
const CAPS: &[&str] = &["groups", "groups.owner", "calls.direct", "calls.group", "calls.group.media"];
// A synthetic constrained-baseline, 64x48 blue key picture, as in tests/clients/codecs.rs.
const AVC: &str = "AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A=";

fn connect(home: &Temp) -> Client {
    let mut c = Client::connect_with(&home.0, CAPS);
    assert!(c.welcome["capabilities"].as_array().unwrap().contains(&json!("calls.group")));
    assert!(c.welcome["capabilities"].as_array().unwrap().contains(&json!("calls.group.media")));
    c.send("activate", json!({}));
    c
}

fn invite(host: &mut Client, gid: &Value) -> Value {
    let out = host.send("call_start", json!({"group_id":gid}));
    assert_eq!(out["state"], "outgoing", "{out}");
    assert_eq!(out["conference"], true);
    assert_eq!(out["host"], true);
    assert_eq!(out["conference_media"], true);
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
            assert_eq!(out["conference_media"], true);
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

fn poll(id: &Value) -> Value {
    json!({"call_id":id,"video_ready":true,"video_focus":"","video_encoders":["avc"],"video_decoders":["avc"]})
}

fn assert_guest(out: &Value, id: &Value, gid: &Value) {
    assert_eq!(out["state"], "active", "Call ended or started ringing again: {out}");
    assert_eq!(out["conference"], true);
    assert_eq!(out["conference_media"], true);
    assert_eq!(out["call_id"], *id);
    assert_eq!(out["conversation_id"], *gid);
    assert_eq!(out["group_id"], *gid);
    assert_eq!(out["host"], false);
}

fn tone(hz: f64) -> String {
    STANDARD.encode(
        (0..960)
            .flat_map(|i| {
                let phase = i as f64 * hz * std::f64::consts::TAU / 48_000.;
                ((phase.sin() * 16_000.) as i16).to_le_bytes()
            })
            .collect::<Vec<_>>(),
    )
}

fn amplitude(bytes: &[u8], hz: f64) -> f64 {
    let (mut real, mut imag) = (0., 0.);
    for (i, chunk) in bytes.chunks_exact(2).enumerate() {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f64;
        let (sin, cos) = (std::f64::consts::TAU * i as f64 * hz / 48_000.).sin_cos();
        real += sample * cos;
        imag += sample * sin;
    }
    real.hypot(imag) / 480.
}

#[derive(Clone, Copy, PartialEq)]
enum Link {
    Lan,
    Udp,
    Bluetooth,
    LocalIce,
}

fn takeover(mut guests: [&mut Client; 2], ids: [&Value; 2], gid: &Value, abrupt: bool, link: Link) -> usize {
    let radio = link == Link::Bluetooth;
    let request = |id: &Value| if radio { json!({"call_id":id,"video_ready":false}) } else { poll(id) };
    let direct_route = if radio { "bluetooth" } else { "lan" };
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut resumed = [false; 2];
    let mut reset = [false; 2];
    let mut mixer = None;
    while resumed != [true; 2] {
        assert!(Instant::now() < deadline, "Handoff timed out: abrupt={abrupt}, resumed={resumed:?}");
        for (i, c) in guests.iter_mut().enumerate() {
            let out = c.send("call_poll", request(ids[i]));
            assert_guest(&out, ids[i], gid);
            if out["reconnecting"] == true {
                assert_eq!(out["video_sources"], json!([]));
                assert!(out["video"].is_null() && out["video_tiles"].is_null());
                reset[i] = true;
            }
            if out["continuing"] == true && out["reconnecting"] != true && out["participants"] == 2 {
                assert!(reset[i], "Reused the previous mixer's video consent");
                resumed[i] = true;
                if out["transport"] == "mixed" {
                    assert_eq!(*mixer.get_or_insert(i), i, "Two guests became mixers");
                }
                assert!(out["route"] == direct_route || out["route"] == "mixed", "Unexpected route {}", out["route"]);
            }
        }
        sleep(Duration::from_millis(20));
    }

    // Each guest sends a distinct tone. Count only the other person's frequency after Opus decoding.
    let mixer = mixer.expect("missing mixer");
    let hz = [500., 1100.];
    let tones = hz.map(tone);
    let mut heard = [0; 2];
    let mut ready = [false; 2];
    let mut viewed = [false; 2];
    let mut udp = false;
    let mut bluetooth = false;
    let kinds = ["camera", "screen"];
    for tick in 0..200 {
        sleep(Duration::from_millis(20));
        for (i, c) in guests.iter_mut().enumerate() {
            let mut fields = request(ids[i]);
            fields["audio"] = json!(tones[i]);
            if !radio && ready[i] && tick % 8 == 0 {
                fields["video"] = json!(AVC);
                fields["video_kind"] = json!(kinds[i]);
                fields["video_codec"] = json!("avc");
                fields["video_key"] = json!(true);
                fields["video_width"] = json!(64);
                fields["video_height"] = json!(48);
            }
            let out = c.send("call_poll", fields);
            assert_guest(&out, ids[i], gid);
            assert_eq!(out["continuing"], true);
            assert_eq!(out["participants"], 2);
            assert_ne!(out["reconnecting"], true);
            assert_eq!(out["transport"] == "mixed", i == mixer);
            if radio && i != mixer {
                assert_eq!(out["transport"], "bluetooth");
                assert_eq!(out["route"], "bluetooth");
                assert!(matches!(out["audio_frame_ms"].as_u64(), Some(20 | 40 | 60)));
                bluetooth = true;
            } else {
                assert!(matches!(out["transport"].as_str(), Some("mixed" | "tcp" | "udp")));
                udp |= out["transport"] == "udp";
            }
            ready[i] = out["video_send_codec"] == "avc";
            for encoded in out["audio"].as_array().into_iter().flatten() {
                let pcm = STANDARD.decode(encoded.as_str().unwrap()).unwrap();
                assert_eq!(pcm.len(), 1920);
                let other = amplitude(&pcm, hz[1 - i]);
                if other > 1200. && other > amplitude(&pcm, hz[i]) * 3. {
                    heard[i] += 1;
                }
            }
            if let Some(video) = out["video"].as_str() {
                assert_eq!(video, AVC);
                assert_eq!(out["video_codec"], "avc");
                assert_eq!(out["video_key"], true);
                assert_eq!(out["video_kind"], kinds[1 - i]);
                let source = out["video_source"].as_str().unwrap();
                assert!(!source.is_empty());
                assert!(out["video_sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["id"] == source && s["kind"] == kinds[1 - i]));
                viewed[i] = true;
            }
        }
        if heard.iter().all(|n| *n >= 10) && (radio || viewed == [true; 2]) && (link != Link::Udp || udp) {
            break;
        }
    }
    println!("After takeover: UDP {udp}, Bluetooth {bluetooth}");
    assert_eq!(bluetooth, radio);
    assert!(link != Link::Udp || udp, "No UDP path after takeover");
    assert!(heard.iter().all(|n| *n >= 10), "Two-way audio: {heard:?}, abrupt={abrupt}");
    assert_eq!(viewed, [!radio; 2], "Two-way video: ready={ready:?}, abrupt={abrupt}");
    mixer
}

fn finish(guests: &mut [Client], ids: &[Value], leaving: usize) {
    // End only one side. The final mixer sends END and closes its takeover
    // socket before the guest polls again, so END and EOF can arrive together.
    assert_eq!(guests[leaving].send("call_end", json!({"call_id":ids[leaving]}))["state"], "idle");
    let remaining = 1 - leaving;
    sleep(Duration::from_millis(60));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let out = guests[remaining].send("call_poll", json!({"call_id":ids[remaining]}));
        assert_ne!(out["reconnecting"], true, "Voluntary final departure triggered another takeover: {out}");
        if out["state"] == "idle" {
            break;
        }
        assert!(Instant::now() < deadline, "Final participant still in call: {out}");
        sleep(Duration::from_millis(20));
    }
}

fn successor(peers: &mut [Client], ids: &[Value], gid: &Value) -> usize {
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut next = None;
    let mut reset = [false; 3];
    loop {
        let mut ready = 0;
        let mut states = Vec::new();
        for (i, c) in peers.iter_mut().enumerate() {
            let out = c.send("call_poll", poll(&ids[i]));
            assert_guest(&out, &ids[i], gid);
            states.push((
                out["continuing"].clone(),
                out["reconnecting"].clone(),
                out["participants"].clone(),
                out["transport"].clone(),
                out["continuity_ready"].clone(),
            ));
            reset[i] |= out["reconnecting"] == true;
            if out["continuing"] != true || out["reconnecting"] == true || out["participants"] != 3 {
                continue;
            }
            assert!(reset[i], "Skipped the first video consent reset");
            ready += 1;
            if out["transport"] == "mixed" {
                assert_eq!(out["route"], "mixed");
                assert_eq!(*next.get_or_insert(i), i, "Two guests became mixers");
            }
        }
        if ready == 3 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Three-way takeover stalled (continuing,reconnecting,count,transport,backup): {states:?}"
        );
        sleep(Duration::from_millis(20));
    }
    let mixer = next.expect("missing new mixer");
    let hz = [400., 700., 1100.];
    let tones = hz.map(tone);
    let mut heard = [0; 3];
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let mut backup = false;
        for (i, c) in peers.iter_mut().enumerate() {
            let mut fields = poll(&ids[i]);
            fields["audio"] = json!(tones[i]);
            let out = c.send("call_poll", fields);
            assert_guest(&out, &ids[i], gid);
            assert_eq!(out["participants"], 3);
            assert_eq!(out["continuing"], true);
            assert_ne!(out["reconnecting"], true);
            assert_eq!(out["transport"] == "mixed", i == mixer);
            if i == mixer {
                backup = out["continuity_ready"] == true;
            }
            for encoded in out["audio"].as_array().into_iter().flatten() {
                let pcm = STANDARD.decode(encoded.as_str().unwrap()).unwrap();
                assert_eq!(pcm.len(), 1920);
                let a = amplitude(&pcm, hz[(i + 1) % 3]);
                let b = amplitude(&pcm, hz[(i + 2) % 3]);
                if a.min(b) > 900. && a.min(b) > amplitude(&pcm, hz[i]) * 3. {
                    heard[i] += 1;
                }
            }
        }
        if backup && heard.iter().all(|n| *n >= 10) {
            return mixer;
        }
        assert!(Instant::now() < deadline, "Successor not ready: backup={backup}, audio={heard:?}");
        sleep(Duration::from_millis(20));
    }
}

fn leave(mut client: Client, id: &Value, abrupt: bool) -> Option<Client> {
    if !abrupt {
        assert_eq!(client.send("call_end", json!({"call_id":id}))["state"], "idle");
        assert_eq!(client.send("call_poll", json!({}))["state"], "idle");
        Some(client)
    } else {
        None
    }
}

fn scenario(count: usize, abrupt: bool, link: Link) {
    let radio = link == Link::Bluetooth;
    println!("Participants {count}, abrupt exit {abrupt}, radio {radio}");
    let (creator, net) = (Temp::new("creator"), Temp::new("handoff"));
    std::env::set_var(ENV_STATE_DIR, &creator.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let homes: Vec<_> = ["Bo", "Cheng", "Devi"].into_iter().take(count - 1).map(|name| Temp::new(name)).collect();
    let contacts: Vec<_> = homes
        .iter()
        .zip(["Bo", "Cheng", "Devi"])
        .map(|(guest, name)| seed::befriend(&creator.0, &guest.0, ("Ada", name)).unwrap().0)
        .collect();
    let air = Temp::new("handoff-radio");
    if radio {
        seed::befriend(&homes[0].0, &homes[1].0, ("Bo", "Cheng")).unwrap();
        std::env::set_var(ENV_TEST_BLUETOOTH, &air.0);
    }
    let mut host = connect(&creator);
    let mut peers = Vec::new();
    for (i, home) in homes.iter().enumerate() {
        // The radio case has one Bluetooth-only guest. Disable discovery
        // for both ICE guests so a native LAN lane cannot hide a bad handoff.
        if (radio && i == 0) || link == Link::LocalIce {
            std::env::remove_var(ENV_TEST_LOOPBACK);
        } else {
            std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
        }
        peers.push(connect(home));
    }
    if link == Link::LocalIce {
        for (i, contact) in contacts.iter().enumerate() {
            let chat = host.send("open_conversation", json!({"conversation_id":contact}));
            host.send(
                "send_message",
                json!({"conversation_id":contact, "text":"Ready?", "client_token":format!("before-handoff-{i}")}),
            );
            host.snapshot(chat["subscription"].as_str().unwrap(), "direct receipt", |s| {
                s.to_string().contains("\"delivered\"")
            });
        }
    }
    let invites: Vec<_> = peers.iter_mut().map(|c| c.subscribe("groups", json!({}))).collect();
    let gid = host.send(
        "create_group",
        json!({"distribution":"owner","title":"Devices",
        "conversation_ids":contacts,"client_token":"conference-create-0001"}),
    )["group_id"]
        .clone();
    let roster = host.subscribe("group_conversation", json!({"group_id":gid}));
    for (guest, subscription) in peers.iter_mut().zip(invites) {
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
    host.snapshot(&roster, "all joined", |d| d["joined_count"] == count && d["state"] == "active");
    for guest in &mut peers {
        assert_eq!(guest.send("call_poll", json!({}))["state"], "idle");
    }
    let room = invite(&mut host, &gid);
    let mut ids = Vec::new();
    for guest in &mut peers {
        let id = incoming(&mut host, &room, guest, &gid);
        assert!(!ids.contains(&id));
        accept(guest, &id);
        ids.push(id);
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let h = host.send("call_poll", poll(&room));
        let mut joined = h["participants"] == count;
        for (i, (guest, id)) in peers.iter_mut().zip(&ids).enumerate() {
            let out = guest.send("call_poll", poll(id));
            assert_guest(&out, id, &gid);
            joined &= out["participants"] == count;
            if radio {
                assert_eq!(out["route"], ["bluetooth", "lan"][i], "Initial route for guest {i}");
            } else if link == Link::LocalIce {
                assert_eq!(out["transport"], "ice", "Expected direct ICE for guest {i}");
                assert_eq!(out["route"], "lan", "ICE should resolve to a local network");
            }
        }
        if h["continuity_ready"] == true && joined {
            break;
        }
        assert!(Instant::now() < deadline, "No backup path before deadline: {h}");
        sleep(Duration::from_millis(20));
    }
    let _original = leave(host, &room, abrupt);
    let _backup = if count == 4 {
        let i = successor(&mut peers, &ids, &gid);
        leave(peers.remove(i), &ids.remove(i), abrupt)
    } else {
        None
    };
    let [left, right] = peers.as_mut_slice() else { unreachable!() };
    let mixer = takeover([left, right], [&ids[0], &ids[1]], &gid, abrupt, link);
    // Test both directions after successful handoff. Loss with a backup
    // must still report recovery, as checked by takeover and successor.
    finish(&mut peers, &ids, if abrupt { 1 - mixer } else { mixer });
}

#[cfg(feature = "online")]
#[test]
#[ignore = "local Node signaling host, set SZFRIENDS_HOST_SERVER_DIR"]
fn local_ice_guests_can_take_over_without_being_friends() {
    use szfriends_helper::service::{ENV_TEST_HOST_KEYS, ENV_TEST_HOST_LIST};
    use szfriends_interop::host::{server_dir, LocalHost};
    let _guard = NETWORK.lock().unwrap();
    let home = Temp::new("ice-host");
    let host = LocalHost::start(&server_dir().expect("local test host"), &home.0, false);
    std::env::set_var(ENV_TEST_HOST_LIST, &host.list_path);
    std::env::set_var(ENV_TEST_HOST_KEYS, &host.keys_path);
    std::env::remove_var("SZFRIENDS_TEST_REAL_NEARBY");
    std::env::remove_var(ENV_TEST_BLUETOOTH);
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    std::env::set_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP", "1");
    scenario(3, false, Link::LocalIce);
    std::env::remove_var(ENV_TEST_HOST_LIST);
    std::env::remove_var(ENV_TEST_HOST_KEYS);
}

#[test]
fn creator_leaves_or_disconnects() {
    let _guard = NETWORK.lock().unwrap();
    std::env::remove_var("SZFRIENDS_TEST_REAL_NEARBY");
    std::env::remove_var(ENV_TEST_BLUETOOTH);
    std::env::remove_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP");
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    for count in [3, 4] {
        scenario(count, false, if count == 3 { Link::Udp } else { Link::Lan });
        scenario(count, true, Link::Lan);
    }
    scenario(3, false, Link::Bluetooth);
    scenario(3, true, Link::Bluetooth);
}
