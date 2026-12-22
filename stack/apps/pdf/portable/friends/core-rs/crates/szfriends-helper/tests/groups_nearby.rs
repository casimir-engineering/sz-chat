//! Invitations must work on a fresh introduction, with or without a parallel call carrier.
mod clients;
mod support;

use clients::{Client, Temp};
use serde_json::{json, Value};
use std::time::Duration;
use szfriends_helper::{service::ENV_TEST_LOOPBACK, state::ENV_STATE_DIR};

fn row<'a>(data: &'a Value, key: &str, name: &str) -> Option<&'a Value> {
    data[key].as_array()?.iter().find(|item| item["title"] == name)
}

fn introduce(owner: &mut Client, guest: &mut Client, a: &str, b: &str) -> (String, String) {
    let requests = owner.subscribe("list", json!({}));
    let contacts = guest.subscribe("list", json!({}));
    let nearby = guest.subscribe("nearby", json!({}));
    owner.send("start_visibility", json!({}));
    std::thread::sleep(Duration::from_millis(700));
    let card = guest.snapshot(&nearby, "nearby person", |d| row(d, "people", a).is_some());
    guest.send("send_request", json!({"nearby_id":row(&card["data"],"people",a).unwrap()["nearby_id"]}));
    let request = owner.snapshot(&requests, "incoming request", |d| row(d, "rows", b).is_some());
    let ab = row(&request["data"], "rows", b).unwrap()["conversation_id"].as_str().unwrap();
    owner.send("accept_request", json!({"conversation_id":ab}));
    owner.send("stop_visibility", json!({}));
    let accepted =
        guest.snapshot(&contacts, "accepted", |d| row(d, "rows", a).is_some_and(|r| r["drop_label"].is_string()));
    let ba = row(&accepted["data"], "rows", a).unwrap()["conversation_id"].as_str().unwrap();
    (ab.to_owned(), ba.to_owned())
}

#[test]
fn owner_distribution_after_nearby_acceptance() {
    scenario(true, true, false);
    scenario(true, false, false);
    scenario(false, true, false);
}

#[cfg(feature = "online")]
#[test]
#[ignore = "local Node host, set SZFRIENDS_HOST_SERVER_DIR"]
fn mixed_calls_then_owner_group() {
    use szfriends_helper::service::{ENV_TEST_HOST_KEYS, ENV_TEST_HOST_LIST};
    use szfriends_interop::host::{server_dir, LocalHost};
    let home = Temp::new("mixed-host");
    let server = server_dir().expect("local test host");
    std::env::set_var("SZFRIENDS_TEST_MAILBOX", "on");
    let host = LocalHost::start(&server, &home.0, false);
    std::env::set_var(ENV_TEST_HOST_LIST, &host.list_path);
    std::env::set_var(ENV_TEST_HOST_KEYS, &host.keys_path);
    scenario(true, true, true);
}

fn scenario(network: bool, bluetooth: bool, mixed: bool) {
    println!("fresh group, LAN={network} Bluetooth={bluetooth}");
    let (a, b, c) = (Temp::new("Ada"), Temp::new("Bo"), Temp::new("Cy"));
    let (net, air) = (Temp::new("gn"), Temp::new("ga"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    if network {
        std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    } else {
        std::env::remove_var(ENV_TEST_LOOPBACK);
    }
    std::env::set_var("SZFRIENDS_TEST_QUIC", if mixed { "1" } else { "0" });
    std::env::remove_var("SZFRIENDS_TEST_REAL_NEARBY");
    if bluetooth {
        std::env::set_var("SZFRIENDS_TEST_BLUETOOTH", &air.0);
    } else {
        std::env::remove_var("SZFRIENDS_TEST_BLUETOOTH");
    }
    let caps = &["groups", "groups.owner", "drop.files", "calls.direct", "nearby.requests", "nearby.found"];
    let blocked = a.0.join("outgoing-silence");
    if mixed {
        std::env::set_var("SZFRIENDS_TEST_ROUTE_SILENCE", &blocked);
    }
    let mut ada = Client::connect_with(&a.0, caps);
    std::env::remove_var("SZFRIENDS_TEST_ROUTE_SILENCE");
    let (mut bo, mut cy) = (Client::connect_with(&b.0, caps), Client::connect_with(&c.0, caps));
    for (c, name) in [(&mut ada, "Ada"), (&mut bo, "Bo"), (&mut cy, "Cy")] {
        c.send("set_name", json!({"name":name}));
        c.send("activate", json!({}));
    }
    let (ab, ba) = if mixed {
        let (ba, ab) = introduce(&mut bo, &mut ada, "Bo", "Ada");
        (ab, ba)
    } else {
        introduce(&mut ada, &mut bo, "Ada", "Bo")
    };
    let conv =
        ada.send("open_conversation", json!({"conversation_id":ab}))["subscription"].as_str().unwrap().to_owned();
    if mixed {
        std::thread::sleep(Duration::from_millis(1400));
        clients::voice(&mut ada, &mut bo, &ab, &ba);
        for i in 0..16 {
            ada.send("send_message",json!({"conversation_id":ab,"client_token":format!("direct-before-group-{i}"),"text":format!("direct {i}")}));
        }
        ada.snapshot(&conv, "sixteen receipts", |d| d.to_string().matches("\"delivered\"").count() >= 16);
        clients::voice(&mut bo, &mut ada, &ba, &ab);
    } else if network && !bluetooth {
        clients::voice(&mut ada, &mut bo, &ab, &ba);
    }
    let (_, ac) = introduce(&mut cy, &mut ada, "Cy", "Ada");
    if !mixed {
        introduce(&mut bo, &mut cy, "Bo", "Cy");
        ada.send("send_message", json!({"conversation_id":ab,"client_token":"direct-before-group-01","text":"direct"}));
    }
    let incoming_ack = if mixed {
        // A single outgoing direction stalls while all carriers still
        // receive traffic. Hold it through a retry on the alternate route.
        std::thread::sleep(Duration::from_millis(1200));
        std::fs::write(&blocked, "lan bluetooth internet").unwrap();
        let chat =
            bo.send("open_conversation", json!({"conversation_id":ba}))["subscription"].as_str().unwrap().to_owned();
        bo.send(
            "send_message",
            json!({"conversation_id":ba,"client_token":"receipt-lost-0001","text":"check receipt"}),
        );
        Some(chat)
    } else {
        None
    };
    let groups_b = bo.subscribe("groups", json!({}));
    let groups_c = cy.subscribe("groups", json!({}));
    let gid = ada.send("create_group", json!({"title":"Devices","distribution":"owner","conversation_ids":[ab,ac],"client_token":"nearby-group-token-1"}))["group_id"].clone();
    if mixed {
        // Let the first receipt deadline pass. Restore all but LAN while
        // preserving the old authenticated channel and its queued bytes.
        std::thread::sleep(Duration::from_millis(3300));
        std::fs::write(&blocked, "lan").unwrap();
    }
    let room_a = ada.subscribe("group_conversation", json!({"group_id":gid}));
    for (guest, groups) in [(&mut bo, groups_b), (&mut cy, groups_c)] {
        guest.snapshot_within(&groups, "invited to Devices", Duration::from_secs(7), |d| {
            d["groups"][0]["group_id"] == gid && d["groups"][0]["state"] == "invited"
        });
        guest.send("accept_group", json!({"group_id":gid}));
    }
    if let Some(chat) = incoming_ack {
        bo.snapshot_within(&chat, "text ACK over alternate link", Duration::from_secs(8), |d| {
            d.to_string().matches("\"delivered\"").count() >= 1
        });
        std::fs::remove_file(&blocked).unwrap();
        ada.snapshot(&conv, "no duplicate", |d| {
            d["items"].as_array().unwrap().iter().filter(|item| item["text"] == "check receipt").count() == 1
        });
        for (home, kind) in [(&a, 5), (&b, 1)] {
            let db = rusqlite::Connection::open_with_flags(
                home.0.join("friends.sqlite"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let attempts: i64 =
                db.query_row("SELECT max(attempts) FROM outbox WHERE kind=?1", [kind], |row| row.get(0)).unwrap();
            assert!((2..=3).contains(&attempts), "unconfirmed kind {kind} sent {attempts} times");
        }
    } else {
        ada.snapshot(&conv, "direct receipt", |d| d.to_string().contains("\"delivered\""));
    }
    ada.snapshot(&room_a, "both guests joined", |d| d["joined_count"] == 3);
    let room_c = cy.subscribe("group_conversation", json!({"group_id":gid}));
    let room_b = bo.subscribe("group_conversation", json!({"group_id":gid}));
    bo.snapshot(&room_b, "guest can send", |d| d["can_send"] == true);
    bo.send("send_group_message", json!({"group_id":gid,"text":"Meet soon","client_token":"nearby-group-msg-01"}));
    cy.snapshot(&room_c, "forwarded post", |d| d["messages"][0]["text"] == "Meet soon");
    bo.snapshot(&room_b, "creator receipt", |d| d["messages"][0]["state"] == "accepted_by_owner");
    ada.send("send_group_message", json!({"group_id":gid,"text":"Park","client_token":"nearby-group-msg-02"}));
    ada.snapshot(&room_a, "two guest ACKs", |d| d["messages"][1]["state"] == "delivered");
    bo.snapshot(&room_b, "creator reply", |d| d["messages"][1]["text"] == "Park");
    cy.snapshot(&room_c, "creator reply", |d| d["messages"][1]["text"] == "Park");
}
