//! Two cold starts can open both sides of L2CAP at once. Whichever
//! connection survives the session race, the invitation must survive too.
mod clients;
mod support;

use clients::{Client, Temp};
use serde_json::json;
use std::{thread::sleep, time::Duration};
use szfriends_helper::{nearby::test_air::ENV_TEST_BLUETOOTH, service::seed, state::ENV_STATE_DIR};

#[test]
fn invitation_survives_crossed_dials() {
    std::env::remove_var("SZFRIENDS_TEST_LOOPBACK");
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    std::env::set_var("SZFRIENDS_TEST_ROUTE_RATES", "bluetooth=60000");
    std::env::set_var("SZFRIENDS_TEST_ROUTE_DELAYS", "bluetooth=110");
    // Reverse which peer starts first. The tie-break depends on the
    // freshly generated identities, independent of launch order.
    for iteration in 0..8 {
        let (a, b, air) = (Temp::new("ring-a"), Temp::new("ring-b"), Temp::new("ring-air"));
        std::env::set_var(ENV_STATE_DIR, &a.0);
        std::env::set_var(ENV_TEST_BLUETOOTH, &air.0);
        let (ab, ba) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
        let connect = |home: &Temp| Client::connect_with(&home.0, &["calls.direct"]);
        let (mut a, mut b) = if iteration % 2 == 0 {
            (connect(&a), connect(&b))
        } else {
            let first = connect(&b);
            (connect(&a), first)
        };
        for c in [&mut a, &mut b] {
            c.send("activate", json!({}));
        }
        let id = a.send("call_start", json!({"conversation_id":ab}))["call_id"].clone();
        let key = json!({"call_id":id});
        let mut rings = false;
        for _ in 0..400 {
            sleep(Duration::from_millis(10));
            assert_eq!(a.send("call_poll", key.clone())["state"], "outgoing");
            let invite = b.send("call_poll", json!({}));
            if invite["state"] == "incoming" {
                assert_eq!(invite["call_id"], id);
                assert_eq!(invite["conversation_id"], ba);
                rings = true;
                break;
            }
        }
        assert!(rings);
        // The surviving link must still support acceptance once the
        // losing side's close, if any, reaches the helper.
        sleep(Duration::from_millis(250));
        assert_eq!(a.send("call_poll", key.clone())["state"], "outgoing");
        assert_eq!(b.send("call_poll", key.clone())["state"], "incoming");
        assert_eq!(b.send("call_accept", key.clone())["state"], "active");
        for _ in 0..50 {
            if a.send("call_poll", key.clone())["state"] == "active" {
                break;
            }
            sleep(Duration::from_millis(20));
        }
        assert_eq!(a.send("call_poll", key.clone())["state"], "active");
        a.send("call_end", key);
    }
}
