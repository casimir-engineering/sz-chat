mod clients;
mod support;
use clients::{exchange, Client, Temp};
use serde_json::json;
use szfriends_helper::{
    service::{seed, ENV_TEST_LOOPBACK},
    state::ENV_STATE_DIR,
};
#[test]
fn direct_lan_call() {
    let (a, b, net) = (Temp::new("call-a"), Temp::new("call-b"), Temp::new("call-net"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    let (bo_in_a, ada_in_b) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let caps = &["drop.files", "mentions", "calls.direct"];
    let mut ada = Client::connect_with(&a.0, caps);
    let mut bo = Client::connect_with(&b.0, caps);
    for c in [&mut ada, &mut bo] {
        c.send("activate", json!({}));
    }
    // A call without any prior message or transfer.
    let first = ada.send("call_start", json!({"conversation_id":bo_in_a}));
    assert_eq!(first["state"], "outgoing");
    assert_eq!(ada.send("call_end", json!({"call_id":first["call_id"]}))["state"], "idle");
    std::env::set_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP", "1");
    clients::voice(&mut ada, &mut bo, &bo_in_a, &ada_in_b);
    clients::codecs::codecs(&mut ada, &mut bo, &bo_in_a, false);
    std::env::remove_var("SZFRIENDS_TEST_BLOCK_AUDIO_UDP");
    exchange(&a.0, &b.0, &mut ada, &mut bo, (&bo_in_a, &ada_in_b), 300_000);
    clients::voice(&mut ada, &mut bo, &bo_in_a, &ada_in_b);
    clients::codecs::codecs(&mut ada, &mut bo, &bo_in_a, true);
}
