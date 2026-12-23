//! Offline means never online together. Plaintext and reservation status
//! are checked independently at both ends and in the loopback server spool.
#![cfg(feature = "online")]
mod clients;
mod support;
use clients::{texts, Client, Temp};
use serde_json::json;
use std::time::{Duration, Instant};
use szfriends_helper::service::{seed, ENV_TEST_HOST_KEYS, ENV_TEST_HOST_LIST, ENV_TEST_LOOPBACK};
use szfriends_helper::state::ENV_STATE_DIR;
use szfriends_interop::host::{self, LocalHost};

fn until(label: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(35);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {label}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "needs the Node host (npm ci), set SZFRIENDS_HOST_SERVER_DIR"]
fn offline_text_and_file() {
    let server = host::server_dir().expect("SZFRIENDS_HOST_SERVER_DIR");
    assert_eq!(host::unavailable(&server, false), None);
    let dir = Temp::new("mail-host");
    std::env::set_var("SZFRIENDS_TEST_MAILBOX", "on");
    let host = LocalHost::start(&server, &dir.0, false);
    std::env::set_var(ENV_TEST_HOST_LIST, &host.list_path);
    std::env::set_var(ENV_TEST_HOST_KEYS, &host.keys_path);
    std::env::remove_var(ENV_TEST_LOOPBACK);
    let a = Temp::new("mail-sender");
    let b = Temp::new("mail-receiver");
    std::env::set_var(ENV_STATE_DIR, &a.0);
    let (to, from) = seed::befriend(&a.0, &b.0, ("Ada", "Bo")).unwrap();
    use szfriends_core::store::{devices, Store};
    use szfriends_identity::{
        chain::{device_consent, DeviceChain},
        Identity,
    };
    let c = Temp::new("mail-second");
    let second_from = from.clone();
    let identity = |home: &Temp| {
        Identity::from_secret_item(&seed::test_key_store(&home.0).secret("identity").unwrap().unwrap()).unwrap()
    };
    let root = identity(&b);
    let second = Identity::generate();
    seed::test_key_store(&c.0).store("identity", &second.secret_item()).unwrap();
    let genesis = DeviceChain::genesis(&root, "Bo's phone", "Android", 1.0e9).unwrap();
    let chain = genesis
        .adding(
            &second.public_key(),
            &second.static_public_key(),
            &device_consent(&second, genesis.root_key()),
            "Bo's tablet",
            "iOS",
            &root,
            1.0e9 + 1.0,
        )
        .unwrap();
    {
        let sender = Store::open(&a.0).unwrap();
        let phone = Store::open(&b.0).unwrap();
        let mut tablet = Store::open(&c.0).unwrap();
        tablet.record_identity(&second.public_key()).unwrap();
        tablet.connection().execute("INSERT INTO profile (id,name) VALUES (1,'Bo')", []).unwrap();
        devices::adopt_own_chain(phone.connection(), &chain, &root.public_key()).unwrap();
        devices::adopt_own_chain(tablet.connection(), &chain, &second.public_key()).unwrap();
        devices::merge_friend_chain(sender.connection(), chain.encoded(), &root.public_key()).unwrap();
        let mut friend = phone.person_with_conversation(&from).unwrap().unwrap();
        friend.conversation_id = second_from.clone();
        tablet.save_person(&friend).unwrap();
    }
    let home = dir.0.join("host-data/mailbox");
    let count = |condition: &str| -> i64 {
        let db = rusqlite::Connection::open_with_flags(
            home.join("index.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        db.query_row(&format!("SELECT count(*) FROM {condition}"), [], |r| r.get(0)).unwrap()
    };
    {
        let _bo = Client::connect(&b.0);
        until("recipient published key and grant", || count("grants") == 1);
    }
    {
        let _tablet = Client::connect(&c.0);
        until("both recipients published keys", || count("roster WHERE package IS NOT NULL") == 2);
    }
    let source = a.0.join("Private-test.stl");
    let mut data = b"compressible test content".repeat(9000);
    let mut noise = vec![0; 148000];
    szfriends_crypto::random_bytes(&mut noise);
    data.extend(noise);
    std::fs::write(&source, &data).unwrap();
    let message = "a mailbox note for Bo";
    let withdrawn;
    let withdrawn_file;
    let transfer;
    let sent;
    {
        let mut ada = Client::connect(&a.0);
        let chat =
            ada.send("open_conversation", json!({"conversation_id":to}))["subscription"].as_str().unwrap().to_owned();
        withdrawn = ada.send(
            "send_message",
            json!({
                "conversation_id":to, "text":"withdrawn text", "client_token":"aaaa1111ffff0000"
            }),
        )["message_id"]
            .clone();
        ada.send("cancel_message", json!({"message_id":withdrawn}));
        withdrawn_file = ada.send(
            "send_files",
            json!({
                "conversation_id":to, "files":[{"path":source}], "client_token":"aaaa1111ffff0001"
            }),
        )["transfer_ids"][0]
            .clone();
        ada.send("cancel_transfer", json!({"transfer_id":withdrawn_file}));
        sent = ada.send("send_message", json!({"conversation_id":to,"text":message,"client_token":"aaaabbbbccccdddd"}))
            ["message_id"]
            .clone();
        transfer = ada.send(
            "send_files",
            json!({"conversation_id":to,"files":[{"path":source}],"client_token":"ddddccccbbbbaaaa"}),
        )["transfer_ids"][0]
            .clone();
        until("both items stored", || count("items WHERE state='ready'") == 2);
        ada.snapshot(&chat, "encrypted relay status", |d| {
            texts(d).matches("Encrypted on relay").count() >= 2 && !texts(d).contains("\"delivered\"")
        });
        assert_eq!(ada.refused("cancel_message", json!({"message_id":sent})), "stale");
        assert_eq!(ada.refused("cancel_transfer", json!({"transfer_id":transfer})), "stale");
        assert_eq!(count("items"), 2);
        let mut sizes = 0;
        for file in std::fs::read_dir(home.join("spool")).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(bytes.starts_with(b"SZME"));
            assert!(!bytes.windows(message.len()).any(|w| w == message.as_bytes()));
            sizes += bytes.len();
        }
        assert!(sizes < data.len() / 2, "compressed encrypted sizes: {sizes}");
    }
    {
        let mut ada = Client::connect(&a.0);
        // Replaying the original button press (e.g. after a lost IPC reply) must not send a second copy.
        assert_eq!(
            ada.send(
                "send_message",
                json!({"conversation_id":to, "text":"withdrawn text",
            "client_token":"aaaa1111ffff0000"})
            )["message_id"],
            withdrawn
        );
        assert_eq!(
            ada.send(
                "send_files",
                json!({"conversation_id":to, "files":[{"path":source}],
            "client_token":"aaaa1111ffff0001"})
            )["transfer_ids"][0],
            withdrawn_file
        );
        // Restart before the receiver connects. Cancellation must already be disallowed before the first poll.
        assert_eq!(ada.refused("cancel_message", json!({"message_id":sent})), "stale");
        assert_eq!(ada.refused("cancel_transfer", json!({"transfer_id":transfer})), "stale");
        let chat =
            ada.send("open_conversation", json!({"conversation_id":to}))["subscription"].as_str().unwrap().to_owned();
        ada.snapshot(&chat, "withdrawal survives restart", |d| {
            let view = texts(d);
            view.contains("\"cancelled\"") && !view.contains("cancel_message") && !view.contains("cancel_transfer")
        });
    }
    for (home_device, conversation, last) in [(&b, &from, false), (&c, &second_from, true)] {
        let mut bo = Client::chat_profile(&home_device.0,&["drop.files","mentions"]);
        let chat = bo.send("open_conversation", json!({"conversation_id":conversation}))["subscription"]
            .as_str()
            .unwrap()
            .to_owned();
        bo.snapshot(&chat, "message and file appear", |d| {
            texts(d).contains(message) && texts(d).contains("accept_offer") && !texts(d).contains("withdrawn text")
        });
        let info=bo.send("message_info",json!({"conversation_id":conversation,"message_id":sent}));
        assert_eq!(info,json!({"route":"mailbox","hops":2}));
        until("unaccepted file retained", || count("pending") == if last { 1 } else { 3 });
        bo.send("accept_offer", json!({"transfer_id":transfer}));
        bo.snapshot(&chat, "file published", |d| texts(d).contains("open_file"));
        if !last {
            until("first phone acknowledged both", || count("pending") == 2);
            assert_eq!(count("items WHERE state='ready'"), 2);
            assert_eq!(std::fs::read_dir(home.join("spool")).unwrap().count(), 2);
            continue;
        }
        until("final signed receipt deletes both", || count("items WHERE state='delivered'") == 2);
        assert_eq!(std::fs::read_dir(home.join("spool")).unwrap().count(), 0);
    }
    for device in [&b, &c] {
        let store = Store::open(&device.0).unwrap();
        let file = store.transfer(transfer.as_str().unwrap()).unwrap().unwrap();
        assert_eq!(std::fs::read(file.received_path.unwrap()).unwrap(), data);
    }
    {
        let mut ada = Client::connect(&a.0);
        let chat =
            ada.send("open_conversation", json!({"conversation_id":to}))["subscription"].as_str().unwrap().to_owned();
        ada.snapshot(&chat, "signed delivery status on restart", |d| texts(d).matches("\"delivered\"").count() >= 2);
    }
}
