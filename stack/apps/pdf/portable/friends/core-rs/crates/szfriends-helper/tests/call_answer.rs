//! Reproduce a client blocked by a system permission sheet before Answer,
//! then by audio device startup before its first active poll. Two real
//! helper instances and authenticated TCP sockets, with disposable identities.
mod clients;
mod support;
use clients::{Client, Temp};
use serde_json::json;
use std::{thread::sleep, time::Duration};
use szfriends_helper::{
    service::{seed, ENV_TEST_LOOPBACK},
    state::ENV_STATE_DIR,
};

#[test]
fn delayed_answer_then_audio_startup() {
    let (a, b, net) = (Temp::new("caller"), Temp::new("callee"), Temp::new("network"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    std::env::set_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP", "1");
    let (ab, ba) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let mut a = Client::connect_with(&a.0, &["calls.direct"]);
    let mut b = Client::connect_with(&b.0, &["calls.direct"]);
    for c in [&mut a, &mut b] {
        c.send("activate", json!({}));
    }
    assert_eq!(b.send("call_poll", json!({}))["state"], "idle");
    // If the caller cancels during the system prompt, an old Answer
    // must never authorize the very next invitation from the same peer.
    let old = a.send("call_start", json!({"conversation_id":ab}));
    let cancelled = json!({"call_id":old["call_id"]});
    for _ in 0..120 {
        sleep(Duration::from_millis(25));
        assert_eq!(a.send("call_poll", cancelled.clone())["state"], "outgoing");
        if b.send("call_poll", json!({}))["state"] == "incoming" {
            break;
        }
    }
    assert_eq!(b.send("call_poll", cancelled.clone())["state"], "incoming");
    assert_eq!(a.send("call_end", cancelled.clone())["state"], "idle");
    let start = a.send("call_start", json!({"conversation_id":ab}));
    assert_ne!(start["call_id"], old["call_id"]);
    let key = json!({"call_id":start["call_id"]});
    let mut incoming = json!({});
    for _ in 0..120 {
        sleep(Duration::from_millis(25));
        assert_eq!(a.send("call_poll", key.clone())["state"], "outgoing");
        incoming = b.send("call_poll", json!({}));
        if incoming["state"] == "incoming" && incoming["call_id"] == key["call_id"] {
            break;
        }
    }
    assert_eq!(incoming["conversation_id"], ba);
    assert_eq!(incoming["call_id"], key["call_id"]);
    assert_eq!(b.send("call_accept", cancelled)["state"], "idle");
    for _ in 0..22 {
        sleep(Duration::from_millis(200));
        assert_eq!(a.send("call_poll", key.clone())["state"], "outgoing", "waiting for permission");
    }
    assert_eq!(b.send("call_accept", key.clone())["state"], "active");
    for _ in 0..22 {
        sleep(Duration::from_millis(200));
        assert_eq!(a.send("call_poll", key.clone())["state"], "active", "opening audio");
    }
    assert_eq!(b.send("call_poll", key.clone())["transport"], "tcp");
    clients::check_audio(&mut a, &mut b, &key["call_id"]);
    b.send("call_end", key.clone());
    for _ in 0..50 {
        sleep(Duration::from_millis(20));
        if a.send("call_poll", key.clone())["state"] == "idle" {
            return;
        }
    }
    panic!("remote hangup missing");
}
