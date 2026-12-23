//! No public host or user profile. Two encrypted Friends clients exchange
//! the public release pair through STATUS on an established loopback link.
mod clients;
mod support;

use clients::{Client, Temp};
use serde_json::json;
use szfriends_helper::{service::{seed, ENV_TEST_LOOPBACK}, state::ENV_STATE_DIR};

#[test]
fn two_clients_receive_release_hints_from_live_friends() {
    let a = Temp::new("hint-left");
    let b = Temp::new("hint-right");
    let air = Temp::new("hint-net");
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &air.0);
    seed::befriend(&a.0, &b.0, ("One", "Two")).unwrap();
    let mut one = Client::connect_with(&a.0, &["szchat.updates"]);
    let mut two = Client::connect_with(&b.0, &["szchat.updates"]);
    let before = one.subscribe("list", json!({}));
    one.snapshot(&before, "no unconnected release hint", |v| v.get("szchat_update").is_none());
    for client in [&mut one, &mut two] {
        client.send("activate", json!({}));
    }
    let other = two.subscribe("list", json!({}));
    for (client, token) in [(&mut one, before), (&mut two, other)] {
        let snapshot = client.snapshot(&token, "peer release hint", |v| v["szchat_update"].is_object());
        assert_eq!(snapshot["data"]["szchat_update"], json!({"android":32,"macos":34}));
    }
}
