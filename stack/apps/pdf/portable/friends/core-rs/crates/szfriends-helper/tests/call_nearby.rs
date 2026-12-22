//! Real Nearby request rather than seeding an already-established friendship.
mod clients;
mod support;
use clients::{Client, Temp};
use serde_json::json;
use szfriends_helper::{service::ENV_TEST_LOOPBACK, state::ENV_STATE_DIR};

#[test]
fn direct_call_immediately_after_nearby_acceptance() {
    scenario(true, false);
    scenario(true, true);
    scenario(false, true);
}

fn scenario(network: bool, radio: bool) {
    println!("Nearby introduction: LAN {network}, radio {radio}");
    let air = Temp::new("air");
    let (a, b, net) = (Temp::new("accept"), Temp::new("request"), Temp::new("network"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    if network {
        std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    } else {
        std::env::remove_var(ENV_TEST_LOOPBACK);
    }
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    std::env::remove_var("SZFRIENDS_TEST_REAL_NEARBY");
    if radio {
        std::env::set_var("SZFRIENDS_TEST_BLUETOOTH", &air.0);
    } else {
        std::env::remove_var("SZFRIENDS_TEST_BLUETOOTH");
    }
    let caps = &["drop.files", "calls.direct", "nearby.requests", "nearby.found"];
    let mut ada = Client::connect_with(&a.0, caps);
    let mut bo = Client::connect_with(&b.0, caps);
    for (c, name) in [(&mut ada, "Ada"), (&mut bo, "Bo")] {
        c.send("set_name", json!({"name":name}));
        c.send("activate", json!({}));
    }
    ada.send("start_visibility", json!({}));
    let nearby = bo.subscribe("nearby", json!({}));
    let card = bo.snapshot(&nearby, "Ada visible", |d| {
        d["people"][0]["title"] == "Ada"
            && (!network || !radio || d["people"][0]["found"]["methods"] == json!(["lan", "bluetooth"]))
    });
    bo.send("send_request", json!({"nearby_id":card["data"]["people"][0]["nearby_id"]}));
    let list_a = ada.subscribe("list", json!({}));
    let request = ada.snapshot(&list_a, "Bo asks", |d| d["rows"][0]["title"] == "Bo");
    let ab = request["data"]["rows"][0]["conversation_id"].as_str().unwrap();
    ada.send("accept_request", json!({"conversation_id":ab}));
    ada.send("stop_visibility", json!({}));
    let list_b = bo.subscribe("list", json!({}));
    let accepted = bo.snapshot(&list_b, "Ada accepts", |d| d["rows"][0]["drop_label"].is_string());
    let ba = accepted["data"]["rows"][0]["conversation_id"].as_str().unwrap();
    if network {
        if radio {
            // The requester's peer just withdrew the public entry used to introduce them.
            std::thread::sleep(std::time::Duration::from_millis(1200));
            clients::voice(&mut bo, &mut ada, ba, ab);
            clients::voice(&mut ada, &mut bo, ab, ba);
        } else {
            clients::voice(&mut ada, &mut bo, ab, ba);
            clients::voice(&mut bo, &mut ada, ba, ab);
        }
    } else {
        bo.send("call_poll", json!({}));
        let id = ada.send("call_start", json!({"conversation_id":ab}))["call_id"].clone();
        for _ in 0..120 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let outgoing = ada.send("call_poll", json!({"call_id":id}));
            assert_eq!(outgoing["state"], "outgoing");
            let incoming = bo.send("call_poll", json!({}));
            if incoming["state"] == "incoming" {
                assert_eq!(incoming["route"], "bluetooth");
                assert_eq!(incoming["call_id"], id);
                assert_eq!(bo.send("call_accept", json!({"call_id":id}))["state"], "active");
                ada.send("call_end", json!({"call_id":id}));
                return;
            }
        }
        panic!("No incoming call over L2CAP");
    }
}
