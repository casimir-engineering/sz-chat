//! Only the middle radio can scan. The other two cannot discover one another.
#![cfg(feature = "online")]
mod clients;
mod support;
use clients::{Client, Temp};
use serde_json::{json, Value};
use szfriends_helper::{
    nearby::test_air::*,
    service::{seed, Service},
    state::ENV_STATE_DIR,
};

fn start(home: &Temp) -> Client {
    let service = Service::start(&home.0, seed::test_key_store(&home.0)).unwrap();
    let server = Client::server(service.clone());
    let mut c = Client::join_as(
        &server,
        service,
        &["drop.files", "mesh.relay", "groups"],
        ("app.shenzhen.messenger", "SZ Chat", None),
    );
    std::mem::forget(server);
    c.send("activate", json!({}));
    c
}
fn open(c: &mut Client, id: &str) -> String {
    c.send("open_conversation", json!({"conversation_id":id}))["subscription"].as_str().unwrap().to_string()
}
#[test]
fn three_radios() {
    for name in [
        "SZFRIENDS_TEST_LOOPBACK",
        "SZFRIENDS_TEST_REAL_NEARBY",
        "SZFRIENDS_TEST_REAL_HOST",
        "SZFRIENDS_TEST_HOST_LIST",
    ] {
        std::env::remove_var(name)
    }
    let (a, b, c, air) = (Temp::new("ma"), Temp::new("mb"), Temp::new("mc"), Temp::new("mesh-air"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_BLUETOOTH, &air.0);
    std::env::set_var("SZFRIENDS_TEST_QUIC", "0");
    let (ab, ba) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (bc, cb) = seed::befriend(&b.0, &c.0, ("Bo", "Cheng")).unwrap();
    let (ac, ca) = seed::befriend(&a.0, &c.0, ("Ada", "Cheng")).unwrap();
    std::env::set_var(ENV_TEST_BLUETOOTH_SCAN_BLOCKED, &air.0);
    let mut sender = start(&a);
    let mut recipient = start(&c);
    std::env::remove_var(ENV_TEST_BLUETOOTH_SCAN_BLOCKED);
    let mut middle = start(&b);
    assert_eq!(middle.send("set_mesh", json!({"friends":false}))["debug"], false);
    recipient.send("set_mesh", json!({"debug":true}));
    let left = open(&mut sender, &ab);
    let right = open(&mut recipient, &cb);
    open(&mut middle, &ba);
    open(&mut middle, &bc);
    for (id, dest, sub) in [(&ba, &mut sender, &left), (&bc, &mut recipient, &right)] {
        middle.send("send_message", json!({"conversation_id":id,"text":"link ready","client_token":id}));
        dest.snapshot(sub, "Bluetooth neighbors", |v| v.to_string().contains("link ready"));
    }
    let out = open(&mut sender, &ac);
    let inbox = open(&mut recipient, &ca);
    sender.send(
        "send_message",
        json!({"conversation_id":ac,"text":"via an encrypted relay","client_token":"relay-message-0001"}),
    );
    std::thread::sleep(std::time::Duration::from_secs(5));
    let matches = |d: &Value| {
        d["items"].as_array().is_some_and(|rows| rows.iter().any(|i| i.to_string().contains("via an encrypted relay")))
    };
    let before = open(&mut recipient, &ca);
    let snap = recipient.snapshot(&before, "no line of sight", |_| true);
    assert!(!matches(&snap["data"]));
    middle.send("set_mesh", json!({"friends":true}));
    let m = recipient.snapshot(&inbox, "message via middle", matches);
    let mid = m["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i.to_string().contains("via an encrypted relay"))
        .unwrap()["item_id"]
        .clone();
    let query = json!({"conversation_id":ca,"message_id":mid});
    let route = recipient.send("message_info", query.clone());
    assert_eq!(route["route"], "bluetooth", "{route}");
    assert_eq!(route["hops"], 2);
    assert_eq!(route["nodes"][1]["name"], "Bo");
    sender.snapshot(&out, "destination receipt", |d| d.to_string().contains("\"delivered\""));
    assert_eq!(
        sender.send("message_info", json!({"conversation_id":ac,"message_id":mid})),
        json!({"route":"bluetooth","hops":2})
    );
    recipient.send("set_mesh", json!({"debug":false}));
    recipient.send("set_mesh", json!({"debug":true}));
    assert!(recipient.send("message_info", query)["nodes"].is_null());
    let png = include_bytes!("../resources/notify-icon.png").to_vec();
    let source = a.0.join("image.png");
    std::fs::write(&source, &png).unwrap();
    let transfer = sender
        .send("send_files", json!({"conversation_id":ac,"files":[{"path":source}],"client_token":"radio-image-0001"}))
        ["transfer_ids"][0]
        .clone();
    recipient.snapshot(&inbox, "image offer", |d| d.to_string().contains("accept_offer"));
    recipient.send("accept_offer", json!({"transfer_id":transfer}));
    let file = recipient.snapshot(&inbox, "image received", |d| {
        d["items"].as_array().unwrap().iter().any(|i| i["transfer_id"] == transfer && i["state"] == "received")
    });
    let path = file["data"]["items"].as_array().unwrap().iter().find(|i| i["transfer_id"] == transfer).unwrap()["file"]
        ["path"]
        .as_str()
        .unwrap();
    assert_eq!(std::fs::read(path).unwrap(), png);
    sender.snapshot(&out, "picture acknowledged", |d| {
        d["items"].as_array().unwrap().iter().any(|i| i["kind"] == "transfer" && i["state"] == "delivered")
    });
    for id in [&ba, &bc] {
        let sub = open(&mut middle, id);
        let data = middle.snapshot(&sub, "no relay history", |_| true);
        assert!(!matches(&data["data"]) && !data.to_string().contains("image.png"));
    }

    // Bo authors a post, Ada distributes it, then Bo carries the sealed
    // forwarded copy to Cheng. Neither role should obscure the other.
    let gid = sender.send(
        "create_group",
        json!({"title":"Radio","distribution":"owner",
        "conversation_ids":[ab,ac],"client_token":"radio-group-00001"}),
    )["group_id"]
        .clone();
    for guest in [&mut middle, &mut recipient] {
        let list = guest.send("subscribe", json!({"view":"groups"}))["subscription"].as_str().unwrap().to_string();
        guest.snapshot(&list, "radio invite", |v| v["groups"][0]["state"] == "invited");
        guest.send("accept_group", json!({"group_id":gid}));
    }
    let sub = |client: &mut Client| {
        client.send("subscribe", json!({"view":"group_conversation","params":{"group_id":gid}}))["subscription"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let owner = sub(&mut sender);
    sender.snapshot(&owner, "two guest joins", |v| v["joined_count"] == 3);
    let room = sub(&mut recipient);
    middle.send("send_group_message", json!({"group_id":gid,"text":"Meeting place","client_token":"radio-post-00001"}));
    let got =
        recipient.snapshot(&room, "signed post carried over mesh", |v| v["messages"][0]["text"] == "Meeting place");
    let info =
        recipient.send("message_info", json!({"group_id":gid,"message_id":got["data"]["messages"][0]["history_id"]}));
    assert_eq!(info["prior_route"], "bluetooth", "{info}");
    assert_eq!(info["route"], "bluetooth");
    assert_eq!(info["hops"], 3);
    let nodes = info["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 4, "{info}");
    assert_eq!(nodes[0]["info"], "Author");
    assert_eq!(nodes[1]["name"], "Ada");
    assert_eq!(nodes[2]["name"], "Bo");
    assert_eq!(nodes[0]["address"], nodes[2]["address"]);
    assert_eq!(nodes[3]["name"], "You");
}
