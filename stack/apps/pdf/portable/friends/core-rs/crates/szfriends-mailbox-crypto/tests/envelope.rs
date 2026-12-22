use szfriends_identity::Identity;
use szfriends_mailbox_crypto::*;

const ID: [u8; 32] = [8; 32];

fn person(i: u8) -> Identity {
    Identity::from_secrets(&[i; 32], &[i + 17; 32])
}

fn device(id: &Identity) -> ([u8; 32], Vec<u8>) {
    (id.public_key(), certificate(id))
}

#[test]
fn certificate_identity_and_version() {
    let alice = person(1);
    let (pk, cert) = device(&alice);
    assert_eq!(cert.len(), CERTIFICATE_LEN);
    assert_eq!(cert, certificate(&Identity::from_secret_item(&alice.secret_item()).unwrap()));
    assert!(verify_certificate(&pk, &cert));
    assert!(!verify_certificate(&person(2).public_key(), &cert));
    for position in [4, 5, 6, 1100, CERTIFICATE_LEN - 1] {
        let mut damaged = cert.clone();
        damaged[position] ^= 1;
        assert!(!verify_certificate(&pk, &damaged));
    }
    assert!(!verify_certificate(&pk, &cert[1..]));
}

#[test]
fn every_device_can_read_every_record_boundary() {
    let (alice, bob, tablet) = (person(1), person(2), person(3));
    let devices = [device(&bob), device(&tablet)];
    for len in [0, 1, 65535, 65536, 65537, 131072, 524289] {
        let msg = vec![37; len];
        let envelope = seal(&alice, &bob.public_key(), &ID, &devices, &msg).unwrap();
        assert_eq!(sealed_len(2, len as u64).unwrap(), envelope.len() as u64);
        for recipient in [&bob, &tablet] {
            assert_eq!(open(recipient, &alice.public_key(), &bob.public_key(), &ID, &envelope).unwrap(), msg);
        }
    }
}

#[test]
fn no_unauthorized_devices_or_substituted_account_sender_or_id() {
    let (alice, bob, stranger) = (person(1), person(2), person(3));
    let (a, b, c) = (alice.public_key(), bob.public_key(), stranger.public_key());
    let envelope = seal(&alice, &b, &ID, &[device(&bob)], b"secret").unwrap();
    assert_ne!(envelope, seal(&alice, &b, &ID, &[device(&bob)], b"secret").unwrap());
    assert!(open(&bob, &a, &b, &[0; 32], &envelope).is_err());
    assert!(open(&bob, &a, &c, &ID, &envelope).is_err());
    assert!(open(&bob, &c, &b, &ID, &envelope).is_err());
    assert!(open(&stranger, &a, &b, &ID, &envelope).is_err());
    assert!(seal(&alice, &b, &ID, &[(b, certificate(&stranger))], b"hi").is_err());
    assert!(seal(&alice, &b, &ID, &[device(&bob), device(&bob)], b"hi").is_err());
}

#[test]
fn reject_changed_slots_headers_records_truncation_and_trailing_bytes() {
    let (alice, bob, tablet) = (person(1), person(2), person(3));
    let devices = [device(&bob), device(&tablet)];
    let envelope = seal(&alice, &bob.public_key(), &ID, &devices, &vec![0; 131072]).unwrap();
    let rejects = |buf: &[u8]| open(&bob, &alice.public_key(), &bob.public_key(), &ID, buf).is_err();
    let header_size = sealed_len(2, 0).unwrap() as usize;
    for at in [0, 4, 5, 6, 13, 14, 15, 100, 1300, header_size - 1, header_size, envelope.len() - 1] {
        let mut bytes = envelope.clone();
        bytes[at] ^= 1;
        assert!(rejects(&bytes), "changed at {at}");
        assert!(rejects(&bytes[..at]), "truncated at {at}");
    }
    let mut changed = envelope.clone();
    changed[header_size..].rotate_left((envelope.len() - header_size) / 2);
    assert!(rejects(&changed));
    changed = envelope;
    changed.push(9);
    assert!(rejects(&changed));
}

#[test]
fn bad_sizes_and_short_writes_are_errors() {
    let (alice, bob) = (person(1), person(2));
    let devices = [device(&bob)];
    for size in [2, 4] {
        assert!(seal_reader(&alice, &bob.public_key(), &ID, &devices, size, &b"msg"[..], std::io::sink()).is_err());
    }
    assert!(seal_reader(&alice, &bob.public_key(), &ID, &devices, 3, &b"msg"[..], &mut [0u8; 16][..]).is_err());
    assert!(sealed_len(0, 10).is_err());
    assert!(sealed_len(MAX_DEVICES + 1, 10).is_err());
    assert!(sealed_len(1, u64::MAX).is_err());
}
