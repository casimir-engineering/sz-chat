//! Three independent stores and client/server pairs using encrypted loopback links.
mod clients;
mod support;
use clients::{Client, Temp};
use serde_json::{json, Value};
use std::sync::Mutex;
use szfriends_helper::{
    service::{seed, Service, ENV_TEST_LOOPBACK},
    state::ENV_STATE_DIR,
};
static TEST: Mutex<()> = Mutex::new(());

#[test]
fn distribution_resumes_on_start_retries_store_errors_and_rearms_on_new_groups() {
    use std::time::{Duration, Instant};
    use szfriends_core::store::{OutboxKind, Person, Relation, Store};
    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, net) = (Temp::new("gd"), Temp::new("ge"), Temp::new("gdist"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let (ab, _) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let mut contacts = vec![ab];
    let mut store = Store::open(&a.0).unwrap();
    for _ in 0..520 {
        let friend = szfriends_identity::Identity::generate();
        let mut person = Person::new(Relation::Friend);
        person.identity_key = Some(friend.public_key());
        person.static_key = Some(friend.static_public_key());
        person.name = Some("Friend".into());
        store.save_person(&person).unwrap();
        contacts.push(person.conversation_id);
    }
    let (gid, targets) = store.create_owner_group("First", &contacts, "first-group-token").unwrap();
    assert_eq!(targets.len(), 128);
    let db = rusqlite::Connection::open(store.database_path()).unwrap();
    drop(store);
    // Simulate a process exit after the initial page, and a temporary error on restart.
    db.execute_batch("CREATE TRIGGER pause_jobs BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT,'pause'); END;")
        .unwrap();
    let count = || {
        db.query_row("SELECT count(*) FROM outbox WHERE kind=?1", [OutboxKind::Group as i64], |r| r.get::<_, i64>(0).map(|n| n as usize))
            .unwrap()
    };
    let wait = |expected| {
        let start = Instant::now();
        while count() != expected {
            assert!(start.elapsed() < Duration::from_secs(10), "expected {expected} jobs, got {}", count());
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut ada = Client::connect(&a.0);
    let page = ada.send("group_members", json!({"group_id":gid,"offset":0}));
    assert_eq!(page["members"].as_array().unwrap().len(), 500);
    assert_eq!(page["has_more_members"], true);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(count(), 128);
    db.execute_batch("DROP TRIGGER pause_jobs").unwrap();
    wait(contacts.len());
    let action = json!({"title":"Second","conversation_ids":contacts,"distribution":"owner","client_token":"second-group-token"});
    let other = ada.send("create_group", action.clone())["group_id"].clone();
    assert_ne!(gid, other);
    let page = ada.send("group_members", json!({"group_id":other,"offset":500}));
    assert_eq!(page["member_offset"], 500);
    assert_eq!(page["members"].as_array().unwrap().len(), 22);
    assert_eq!(page["has_more_members"], false);
    assert_eq!(ada.send("create_group", action)["group_id"], other);
    wait(contacts.len() * 2);
}

fn list(c: &mut Client) -> String {
    c.send("subscribe", json!({"view":"groups"}))["subscription"].as_str().unwrap().to_owned()
}
fn thread(c: &mut Client, gid: &Value) -> String {
    c.send("subscribe", json!({"view":"group_conversation","params":{"group_id":gid}}))["subscription"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn group(c: &mut Client, s: &str, gid: &Value, state: &str) {
    c.snapshot(s, state, |d| {
        d["groups"].as_array().unwrap().iter().any(|g| g["group_id"] == *gid && g["state"] == state)
    });
}
fn members(a: &Temp, b: &Temp, c: &Temp) -> (String, String, String, String) {
    let (ab, ba) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (ac, _) = seed::befriend(&a.0, &c.0, ("Ada", "Cheng")).unwrap();
    let (bc, _) = seed::befriend(&b.0, &c.0, ("Bo", "Cheng")).unwrap();
    (ab, ba, ac, bc)
}

fn notices(home: &Temp) -> Vec<Value> {
    let text = std::fs::read_to_string(home.0.join("notifications.jsonl")).unwrap_or_default();
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

fn chat(home: &Temp) -> Client {
    let service = Service::start(&home.0, seed::test_key_store(&home.0)).unwrap();
    let server = Client::server(service.clone());
    let client = Client::join_as(
        &server, service, &["notifications.focus", "szchat.notifications", "groups", "mesh.relay"],
        ("app.shenzhen.szchat.local", "SZ Chat", None),
    );
    std::mem::forget(server);
    client
}

#[test]
fn live_helpers_require_unanimous_membership_and_keep_group_history_separate() {
    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, c, net) = (Temp::new("ga"), Temp::new("gb"), Temp::new("gc"), Temp::new("gnet"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let (ab, ba, ac, _) = members(&a, &b, &c);
    let (mut ada, mut bo, mut cheng) = (chat(&a), chat(&b), chat(&c));
    for client in [&mut ada, &mut bo, &mut cheng] {
        client.send("activate", json!({}));
    }
    let (la, lb, lc) = (list(&mut ada), list(&mut bo), list(&mut cheng));
    let mut create = json!({"title":"Sunday plan","conversation_ids":[ab,ac],"client_token":"group-create-000001"});
    let gid = ada.send("create_group", create.clone())["group_id"].clone();
    assert_eq!(ada.send("create_group", create.clone())["group_id"], gid);
    group(&mut ada, &la, &gid, "waiting");
    group(&mut bo, &lb, &gid, "invited");
    group(&mut cheng, &lc, &gid, "invited");
    let (ta, tb, tc) = (thread(&mut ada, &gid), thread(&mut bo, &gid), thread(&mut cheng, &gid));
    let text = json!({"group_id":gid,"client_token":"group-message-00001","text":"Which trail?"});
    assert_eq!(ada.refused("send_group_message", text.clone()), "stale");
    bo.send("accept_group", json!({"group_id":gid}));
    assert_eq!(bo.refused("send_group_message", text.clone()), "stale");
    cheng.send("accept_group", json!({"group_id":gid}));
    for (cl, s) in [(&mut ada, &ta), (&mut bo, &tb), (&mut cheng, &tc)] {
        cl.snapshot(s, "all members joined", |d| d["can_send"] == true && d["members"].as_array().unwrap().len() == 3);
    }
    let route = format!("group:{}", gid.as_str().unwrap());
    cheng.send("set_focus", json!({"conversation_id": route}));
    let id = ada.send("send_group_message", text.clone())["message_id"].clone();
    assert_eq!(ada.send("send_group_message", text)["message_id"], id);
    for (cl, s) in [(&mut bo, &tb), (&mut cheng, &tc)] {
        cl.snapshot(s, "incoming group message", |d| {
            d["messages"][0]["message_id"] == id
                && d["messages"][0]["sender"] == "Ada"
                && d["messages"][0]["state"] == "received"
        });
    }
    ada.snapshot(&ta, "two independent ACKs", |d| d["messages"][0]["state"] == "delivered");
    assert!(!notices(&c).iter().any(|n| n["kind"] == "group"));
    assert!(!notices(&a).iter().any(|n| n["kind"] == "group"));
    let cards: Vec<_> = notices(&b).into_iter().filter(|n| n["kind"] == "group").collect();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["title"], "Sunday plan");
    assert_eq!(cards[0]["thread"], route);
    assert_eq!(cards[0]["body"], "Ada: Which trail?");
    bo.send("set_focus", json!({"conversation_id":route}));
    assert!(notices(&b).iter().any(|n| n["withdraw"]["thread"] == route));
    cheng.send("set_focus", json!({"conversation_id":null}));
    cheng.send("set_notifications", json!({"preview":false}));
    bo.send("send_group_message", json!({"group_id":gid,"text":"The south loop","client_token":"group-response-001"}));
    cheng.snapshot(&tc, "Bo replies", |d| {
        d["messages"][1]["sender"] == "Bo" && d["messages"][1]["text"] == "The south loop"
    });
    assert!(notices(&c).iter().any(|n| n["thread"] == route && n["body"] == "New message"));
    ada.snapshot(&ta, "Bo replies", |d| d["messages"][1]["sender"] == "Bo");
    let direct = bo.send("open_conversation", json!({"conversation_id":ba}))["subscription"].clone();
    bo.snapshot(direct.as_str().unwrap(), "no group items in direct thread", |d| {
        d["items"].as_array().unwrap().is_empty()
    });
    create["client_token"] = json!("group-create-000002");
    let other = ada.send("create_group", create)["group_id"].clone();
    group(&mut bo, &lb, &other, "invited");
    bo.send("decline_group", json!({"group_id":other}));
    group(&mut ada, &la, &other, "declined");
    group(&mut cheng, &lc, &other, "declined");
    assert_eq!(bo.refused("accept_group", json!({"group_id":other})), "stale");
    let query = json!({"group_id":gid, "query":"TRÁIL"});
    let hit = bo.send("search_messages",query.clone())["results"][0].clone();
    assert_eq!(hit["sender_label"], "Ada");
    assert_eq!(hit["conversation_title"], "Sunday plan");
    assert_eq!(hit["group_id"],gid);
    assert!(hit["message_id"].as_str().unwrap().starts_with('h'));
    assert_eq!(bo.send("search_messages",json!({"query":"trail"}))["results"],json!([]));
    assert_eq!(bo.send("search_messages",json!({"query":"trail","include_groups":true}))["results"][0],hit);
    let anchor = json!({"group_id":gid,"message_id":hit["message_id"]});
    let target = bo.subscribe("group_conversation",anchor.clone());
    bo.snapshot(&target,"search jumps using local id",|d| {
        d["highlight_item_id"]==hit["message_id"] && d["messages"][0]["history_id"]==hit["message_id"]
    });
    assert_eq!(bo.refused("subscribe",json!({"view":"group_conversation","params":{
        "group_id":other, "message_id":hit["message_id"]}})), "not_found");
    assert_eq!(bo.refused("search_messages",json!({"group_id":gid,"conversation_id":ba,"query":"trail"})), "invalid_field");
    assert_eq!(bo.refused("search_messages",json!({"group_id":gid,"offset":-1,"query":"trail"})), "invalid_field");
    bo.send("delete_history", json!({"conversation_id":ba}));
    let bo_again = thread(&mut bo, &gid);
    bo.snapshot(&bo_again, "direct deletion preserves groups", |d| {
        d["messages"].as_array().unwrap().len() == 2 && d["state"] == "active"
    });
    bo.send("delete_history", json!({}));
    bo.snapshot(&bo_again, "global deletion erases group text", |d| {
        d["messages"].as_array().unwrap().is_empty() && d["state"] == "active"
    });
    assert_eq!(bo.send("search_messages",query)["results"],json!([]));
    assert_eq!(bo.refused("subscribe",json!({"view":"group_conversation","params":anchor})), "not_found");
    drop(cheng);
    let mut cheng = Client::connect(&c.0);
    let tc = thread(&mut cheng, &gid);
    cheng.snapshot(&tc, "restart", |d| {
        d["messages"].as_array().unwrap().len() == 2 && d["messages"][0]["text"] == "Which trail?"
    });
}

#[cfg(feature = "online")]
#[test]
#[ignore = "needs the Node host (npm ci), set SZFRIENDS_HOST_SERVER_DIR"]
fn offline_group_with_no_overlapping_clients() {
    offline_group(false)
}

#[cfg(feature = "online")]
#[test]
#[ignore = "needs the Node host (npm ci), set SZFRIENDS_HOST_SERVER_DIR"]
fn offline_creator_forwards_signed_guest_post_after_restart() {
    offline_group(true)
}

#[cfg(feature = "online")]
fn offline_group(owner: bool) {
    use std::time::{Duration, Instant};
    use szfriends_helper::service::{ENV_TEST_HOST_KEYS, ENV_TEST_HOST_LIST};
    use szfriends_interop::host::{self, LocalHost};
    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, c, dir) = (Temp::new("oga"), Temp::new("ogb"), Temp::new("ogc"), Temp::new("oghost"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::remove_var(ENV_TEST_LOOPBACK);
    let (ab, _) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (ac, _) = seed::befriend(&a.0, &c.0, ("Ada", "Cheng")).unwrap();
    if !owner {
        seed::befriend(&b.0, &c.0, ("Bo", "Cheng")).unwrap();
    }
    let server = host::server_dir().unwrap();
    std::env::set_var("SZFRIENDS_TEST_MAILBOX", "on");
    let host = LocalHost::start(&server, &dir.0, false);
    std::env::set_var(ENV_TEST_HOST_LIST, &host.list_path);
    std::env::set_var(ENV_TEST_HOST_KEYS, &host.keys_path);
    let home = dir.0.join("host-data/mailbox");
    let wait = |condition: &str, n: i64| {
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            let rows = rusqlite::Connection::open_with_flags(
                home.join("index.sqlite"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .and_then(|db| db.query_row(&format!("SELECT count(*) FROM {condition}"), [], |r| r.get::<_, i64>(0)))
            .unwrap_or(-1);
            if rows == n {
                break;
            }
            assert!(Instant::now() < end, "{condition}: expected {n}, have {rows}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let friends = if owner { 1 } else { 2 };
    for (home, n) in [(&b, friends), (&c, 2 * friends)] {
        let _client = Client::connect(&home.0);
        wait("grants", n);
    }
    let gid;
    {
        let mut ada = Client::connect(&a.0);
        let mut fields = json!({"title":"Island walk","conversation_ids":[ab,ac],"client_token":"offline-create-0001"});
        if owner {
            fields["distribution"] = json!("owner");
        }
        gid = ada.send("create_group", fields)["group_id"].clone();
        wait("items WHERE state='ready'", 2);
    }
    for (home, n) in [(&b, 2 + friends), (&c, 2 + 2 * friends)] {
        let mut peer = Client::connect(&home.0);
        let sub = list(&mut peer);
        group(&mut peer, &sub, &gid, "invited");
        peer.send("accept_group", json!({"group_id":gid}));
        wait("items WHERE state IN ('ready','delivered')", n);
    }
    let message = "Meet us at 7 am.";
    if owner {
        // At no point do two helpers overlap. Only the creator may relay signed text
        // to another guest, and their mailbox receipt never stands for the guest's.
        {
            let mut ada = Client::connect(&a.0);
            let sub = thread(&mut ada, &gid);
            ada.snapshot(&sub, "both joins committed", |d| d["joined_count"] == 3);
            wait("items WHERE state='delivered'", 4);
        }
        {
            let mut bo = Client::connect(&b.0);
            let sub = thread(&mut bo, &gid);
            bo.snapshot(&sub, "guest join reached the owner", |d| d["can_send"] == true);
            bo.send("send_group_message", json!({"group_id":gid,"text":message,"client_token":"offline-guest-post1"}));
            wait("items WHERE state='ready'", 1);
        }
        {
            let mut ada = Client::connect(&a.0);
            let sub = thread(&mut ada, &gid);
            ada.snapshot(&sub, "guest message reached owner", |d| d["messages"][0]["text"] == message);
            wait("items WHERE state='delivered'", 5);
            wait("items WHERE state='ready'", 1);
            for path in std::fs::read_dir(home.join("spool")).unwrap() {
                let bytes = std::fs::read(path.unwrap().path()).unwrap();
                assert!(bytes.starts_with(b"SZME"));
                assert!(!bytes.windows(message.len()).any(|w| w == message.as_bytes()));
            }
        }
        {
            let mut bo = Client::connect(&b.0);
            let sub = thread(&mut bo, &gid);
            bo.snapshot(&sub, "owner receipt only", |d| d["messages"][0]["state"] == "accepted_by_owner");
            wait("items WHERE state='ready'", 1);
        }
        {
            let mut cheng = chat(&c);
            let sub = thread(&mut cheng, &gid);
            let received = cheng.snapshot(&sub, "creator forwarded signed guest message", |d| {
                d["messages"][0]["text"] == message
                    && d["messages"][0]["sender"].as_str().is_some_and(|s| s.starts_with("Bo"))
            });
            let trace = cheng.send("message_info",json!({"group_id":gid,
                "message_id":received["data"]["messages"][0]["history_id"]}));
            assert_eq!(trace, json!({"prior_route":"mailbox","route":"mailbox","hops":4}));
            wait("items WHERE state='delivered'", 6);
            assert_eq!(std::fs::read_dir(home.join("spool")).unwrap().count(), 0);
        }
        std::env::remove_var(ENV_TEST_HOST_LIST);
        std::env::remove_var(ENV_TEST_HOST_KEYS);
        return;
    }
    {
        let mut ada = Client::connect(&a.0);
        let sub = list(&mut ada);
        group(&mut ada, &sub, &gid, "active");
        ada.send("send_group_message", json!({"group_id":gid,"text":message,"client_token":"offline-message-001"}));
        wait("items WHERE state IN ('ready','delivered')", 8);
        for path in std::fs::read_dir(home.join("spool")).unwrap() {
            let bytes = std::fs::read(path.unwrap().path()).unwrap();
            assert!(bytes.starts_with(b"SZME"));
            assert!(!bytes.windows(message.len()).any(|w| w == message.as_bytes()));
            assert!(!bytes.windows(32).any(|w| w == gid.as_str().unwrap().as_bytes()));
        }
    }
    for peer in [&b, &c] {
        let mut reader = Client::connect(&peer.0);
        let sub = thread(&mut reader, &gid);
        reader.snapshot(&sub, "received offline group text", |d| d["messages"][0]["text"] == message);
        if peer.0 == c.0 {
            wait("items WHERE state='delivered'", 8);
        }
    }
    let mut ada = Client::connect(&a.0);
    let sub = thread(&mut ada, &gid);
    ada.snapshot(&sub, "both offline copies delivered", |d| d["messages"][0]["state"] == "delivered");
    assert_eq!(std::fs::read_dir(home.join("spool")).unwrap().count(), 0);
    std::env::remove_var(ENV_TEST_HOST_LIST);
    std::env::remove_var(ENV_TEST_HOST_KEYS);
}

#[test]
fn failed_invitation_does_not_claim_group_delivery() {
    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, c, net) = (Temp::new("ga"), Temp::new("gb"), Temp::new("gc"), Temp::new("gnet"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let (ab, _) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (ac, _) = seed::befriend(&a.0, &c.0, ("Ada", "Cheng")).unwrap();
    let (mut ada, mut bo) = (Client::connect(&a.0), Client::connect(&b.0));
    for client in [&mut ada, &mut bo] {
        client.send("activate", json!({}));
    }
    let sub = list(&mut ada);
    let mut create = json!({"title":"Team","conversation_ids":[ab,ab],"client_token":"bad-members-000001"});
    assert_eq!(ada.refused("create_group", create.clone()), "invalid_field");
    create["conversation_ids"] = json!([ab, ac]);
    let gid = ada.send("create_group", create)["group_id"].clone();
    group(&mut ada, &sub, &gid, "unavailable");
    assert_eq!(bo.refused("subscribe", json!({"view":"group_conversation","params":{"group_id":gid}})), "not_found");
    assert_eq!(
        ada.refused("send_group_message", json!({"group_id":gid,"text":"test","client_token":"must-not-send-0001"})),
        "stale"
    );
}

#[test]
fn linked_friend_prevents_creation_with_specific_client_error_and_no_invites() {
    use szfriends_core::store::{devices, Person, Relation, Store};
    use szfriends_identity::chain::{device_consent, DeviceChain};
    use szfriends_identity::Identity;

    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, net) = (Temp::new("guard-a"), Temp::new("guard-b"), Temp::new("guard-net"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let (ab, _) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (phone, tablet) = (Identity::generate(), Identity::generate());
    let chain = DeviceChain::genesis(&phone, "Phone", "iOS", 1.0e9).unwrap();
    let consent = device_consent(&tablet, chain.root_key());
    let chain = chain
        .adding(&tablet.public_key(), &tablet.static_public_key(), &consent, "Tablet", "Android", &phone, 1.0e9 + 1.0)
        .unwrap();
    let mut friend = Person::new(Relation::Friend);
    friend.name = Some("Cheng".to_owned());
    friend.identity_key = Some(phone.public_key());
    friend.static_key = Some(phone.static_public_key());
    let mut store = Store::open(&a.0).unwrap();
    store.save_person(&friend).unwrap();
    devices::merge_friend_chain(store.connection(), chain.encoded(), &phone.public_key()).unwrap();
    drop(store);

    let mut ada = Client::connect(&a.0);
    ada.send("activate", json!({}));
    let create =
        json!({"title":"Team","conversation_ids":[ab, friend.conversation_id],"client_token":"group-no-link-001"});
    assert_eq!(ada.refused("create_group", create), "group_single_device");
    let sub = list(&mut ada);
    ada.snapshot(&sub, "no group was created", |data| data["groups"] == json!([]));
    drop(ada);
    let store = Store::open(&a.0).unwrap();
    for conv in [ab, friend.conversation_id] {
        assert!(store.pending_outbox(&conv).unwrap().is_empty());
    }
}

#[test]
fn creator_distributes_signed_posts_without_guest_friendships_or_backfill() {
    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, c, net) = (Temp::new("owner"), Temp::new("guest"), Temp::new("late"), Temp::new("ownernet"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let (ab, _) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    let (ac, _) = seed::befriend(&a.0, &c.0, ("Ada", "Cheng")).unwrap();
    let (mut ada, mut bo, mut cheng) = (chat(&a), chat(&b), chat(&c));
    for client in [&mut ada, &mut bo, &mut cheng] {
        client.send("activate", json!({}));
    }
    let (lb, lc) = (list(&mut bo), list(&mut cheng));
    let create = json!({"distribution":"owner","title":"Walking group","conversation_ids":[ab,ac],"client_token":"create-owner-00001"});
    let gid = ada.send("create_group", create.clone())["group_id"].clone();
    assert_eq!(ada.send("create_group", create.clone())["group_id"], gid);
    let ta = thread(&mut ada, &gid);
    ada.snapshot(&ta, "waiting for one guest", |d| {
        d["distribution"] == "owner"
            && d["state"] == "waiting"
            && d["is_creator"] == true
            && d["member_count"] == 3
            && d["joined_count"] == 1
    });
    group(&mut bo, &lb, &gid, "invited");
    group(&mut cheng, &lc, &gid, "invited");
    let (tb, tc) = (thread(&mut bo, &gid), thread(&mut cheng, &gid));
    let page = ada.send("group_members", json!({"group_id":gid,"offset":1}));
    assert_eq!(page["members"].as_array().unwrap().len(), 2);
    assert_eq!(page["member_offset"], 1);
    assert_eq!(page["has_more_members"], false);
    let peer_page = bo.send("group_members", json!({"group_id":gid}));
    assert_eq!(peer_page["members"].as_array().unwrap().len(), 2);
    assert!(!peer_page.to_string().contains("Cheng"));
    bo.send("accept_group", json!({"group_id":gid}));
    bo.snapshot(&tb, "owner acknowledged guest", |d| d["can_send"] == true && d["creator_name"] == "Ada");
    ada.snapshot(&ta, "second guest still pending", |d| d["can_send"] == true && d["joined_count"] == 2);
    let early = json!({"text":"Before the join","group_id":gid,"client_token":"owner-early-00001"});
    assert!(cheng.request("send_group_message", early.clone())["ok"] == false);
    ada.send("send_group_message", early);
    bo.snapshot(&tb, "first guest sees post", |d| d["messages"][0]["text"] == "Before the join");
    cheng.send("accept_group", json!({"group_id":gid}));
    cheng.snapshot(&tc, "new guest sees no history", |d| d["can_send"] == true && d["messages"] == json!([]));
    ada.snapshot(&ta, "two guests joined", |d| d["joined_count"] == 3);
    cheng.send("set_mesh", json!({"debug":true}));
    let msg = json!({"text":"Where should we meet?","group_id":gid,"client_token":"guest-post-000001"});
    let mid = bo.send("send_group_message", msg.clone())["message_id"].clone();
    assert_eq!(bo.send("send_group_message", msg)["message_id"], mid);
    let accepted = bo.snapshot(&tb, "accepted by creator only", |d| d["messages"][1]["state"] == "accepted_by_owner");
    let path = bo.send("message_info", json!({"group_id":gid,"message_id":accepted["data"]["messages"][1]["history_id"]}));
    assert_eq!(path, json!({"route":"lan","hops":1}));
    ada.snapshot(&ta, "creator receives signed post", |d| d["messages"][1]["text"] == "Where should we meet?");
    let last = cheng.snapshot(&tc, "second guest receives only the new signed post", |d| {
        d["messages"][0]["text"] == "Where should we meet?" && d["messages"][0]["outgoing"] == false
    });
    assert_eq!(last["data"]["messages"].as_array().unwrap().len(), 1);
    assert_eq!(last["data"]["members"].as_array().unwrap().len(), 2);
    let query = json!({"group_id":gid, "message_id":last["data"]["messages"][0]["history_id"]});
    let route = cheng.send("message_info", query.clone());
    assert_eq!(route["prior_route"], "lan", "{route}");
    assert_eq!(route["route"], "lan");
    assert_eq!(route["hops"], 2);
    let nodes = route["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0]["info"], "Author");
    assert_eq!(nodes[0]["address"].as_str().unwrap().len(), 64);
    assert_eq!(nodes[1]["name"], "Ada");
    assert_eq!(nodes[2]["name"], "You");
    cheng.send("set_mesh", json!({"debug":false}));
    cheng.send("set_mesh", json!({"debug":true}));
    assert_eq!(cheng.send("message_info",query),json!({"prior_route":"lan","route":"lan","hops":2}));
    let alerts: Vec<_> = notices(&c).into_iter().filter(|n| n["kind"] == "group").collect();
    assert_eq!(alerts.len(), 1, "No duplicate or earlier posts");
    assert_eq!(alerts[0]["title"], "Walking group");
    assert!(alerts[0]["body"].as_str().unwrap().ends_with(": Where should we meet?"));
    let page = cheng.send("search_messages",json!({"group_id":gid,"query":"meet where"}));
    assert_eq!(page["results"][0]["sender_label"],last["data"]["messages"][0]["sender"]);
    assert_eq!(page["results"][0]["message_id"],last["data"]["messages"][0]["history_id"]);
    assert!(page["results"][0].get("sender_conversation_id").is_none());
    assert_eq!(cheng.send("search_messages",json!({"include_groups":true,"query":"Before the join"}))["results"],json!([]));
    // Reply back the other way. A guest can only send through their friend, the creator.
    cheng.send("send_group_message", json!({"text":"Park gate","group_id":gid,"client_token":"guest-post-000002"}));
    bo.snapshot(&tb, "reply without a guest session", |d| d["messages"][2]["text"] == "Park gate");
    let mut ids = vec![];
    for offset in 0..2 {
        let page = bo.send("search_messages",json!({"include_groups":true,"query":"e","limit":1,"offset":offset}));
        assert_eq!(page["next_offset"],offset+1);
        assert_eq!(page["more"],true);
        ids.push(page["results"][0]["message_id"].clone());
    }
    assert_ne!(ids[0],ids[1]);
    let mut another = create;
    another["client_token"] = json!("create-owner-00002");
    let next = ada.send("create_group", another)["group_id"].clone();
    group(&mut bo, &lb, &next, "invited");
    group(&mut cheng, &lc, &next, "invited");
    cheng.send("decline_group", json!({"group_id":next}));
    bo.send("accept_group", json!({"group_id":next}));
    let next_sub = thread(&mut ada, &next);
    ada.snapshot(&next_sub, "a decline cannot veto other members", |d| d["can_send"] == true && d["joined_count"] == 2);
    group(&mut cheng, &lc, &next, "declined");
}

#[test]
fn recorded_routes_are_local_to_history_and_group_read_stops_at_visible_post() {
    let _lock = TEST.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b, c, net) = (Temp::new("ra"), Temp::new("rb"), Temp::new("rc"), Temp::new("rnet"));
    std::env::set_var(ENV_STATE_DIR, &a.0);
    std::env::set_var(ENV_TEST_LOOPBACK, &net.0);
    let (ab, ba, ac, _) = members(&a, &b, &c);
    let (mut ada, mut bo, mut cheng) = (chat(&a), chat(&b), chat(&c));
    for client in [&mut ada, &mut bo, &mut cheng] {
        client.send("activate", json!({}));
    }
    assert_eq!(ada.send("set_mesh", json!({"debug":true}))["debug"], true);
    let direct = ada.send("open_conversation", json!({"conversation_id":ab}))["subscription"].clone();
    let id = ada
        .send("send_message", json!({"conversation_id":ab,"text":"First","client_token":"recorded-direct-0001"}))
        ["message_id"]
        .clone();
    ada.snapshot(direct.as_str().unwrap(), "direct delivery", |d| clients::texts(d).contains("\"delivered\""));
    let query = json!({"conversation_id":ab,"message_id":id});
    let outbound = ada.send("message_info", query.clone());
    assert_eq!(outbound["route"], "lan");
    assert_eq!(outbound["hops"], 1);
    assert_eq!(outbound["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(ada.send("message_info", json!({"conversation_id":ac,"message_id":id})), json!({"route":"unknown"}));
    assert_eq!(bo.send("message_info", json!({"conversation_id":ba,"message_id":id})), json!({"route":"lan","hops":1}));

    let lb = list(&mut bo);
    let lc = list(&mut cheng);
    let gid = ada.send(
        "create_group",
        json!({"title":"Delivery","conversation_ids":[ab,ac],"client_token":"recorded-group-0001"}),
    )["group_id"]
        .clone();
    for (client, list) in [(&mut bo, &lb), (&mut cheng, &lc)] {
        group(client, list, &gid, "invited");
        client.send("accept_group", json!({"group_id":gid}));
    }
    let ta = thread(&mut ada, &gid);
    let tb = thread(&mut bo, &gid);
    ada.snapshot(&ta, "ready", |d| d["can_send"] == true);
    for text in ["One", "Two"] {
        ada.send(
            "send_group_message",
            json!({"group_id":gid,"text":text,"client_token":format!("recorded-post-{text}")}),
        );
    }
    let delivered = ada.snapshot(&ta, "all recipients acknowledged", |d| {
        d["messages"][0]["state"] == "delivered" && d["messages"][1]["state"] == "delivered"
    });
    let sent = json!({"group_id":gid,"message_id":delivered["data"]["messages"][0]["history_id"]});
    let path = ada.send("message_info", sent.clone());
    assert_eq!(path["route"], "lan");
    assert_eq!(path["hops"], 1);
    assert_eq!(path["nodes"].as_array().unwrap().len(), 3);
    let received = bo.snapshot(&tb, "two unread messages", |d| d["unread_count"] == 2);
    let first = &received["data"]["messages"][0]["history_id"];
    let second = &received["data"]["messages"][1]["history_id"];
    assert_eq!(bo.send("message_info", json!({"group_id":gid,"message_id":first})), json!({"route":"lan","hops":1}));
    let withdrawn =
        || notices(&b).iter().any(|n| n["withdraw"]["thread"] == format!("group:{}", gid.as_str().unwrap()));
    assert!(!withdrawn());
    bo.send("mark_group_read", json!({"group_id":gid,"through_history_id":first}));
    bo.snapshot(&tb, "one unread message", |d| d["unread_count"] == 1);
    assert!(!withdrawn());
    bo.send("mark_group_read", json!({"group_id":gid,"through_history_id":second}));
    bo.snapshot(&tb, "all read", |d| d["unread_count"] == 0);
    assert!(withdrawn());

    ada.send("set_mesh", json!({"debug":false}));
    ada.send("set_mesh", json!({"debug":true}));
    for key in [sent.clone(), query.clone()] {
        assert_eq!(ada.send("message_info", key), json!({"route":"lan","hops":1}));
    }
    ada.send("delete_history", json!({}));
    for key in [sent, query] {
        assert_eq!(ada.send("message_info", key), json!({"route":"unknown"}));
    }
}
