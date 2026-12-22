mod support;

use support::*;
use szfriends_core::session::{ChannelConfig, HandshakeOptions, SecureChannel};
use szfriends_core::wire::{
    consts::{
        CAPABILITY_ADAPTIVE_AUDIO as LOW, CAPABILITY_DIRECT_CALLS as CALL, CAPABILITY_GROUP_CALLS as GROUP,
        CAPABILITY_GROUP_MEDIA as MEDIA,
    },
    tag, Frame, FrameType, Pattern, RouteMethod,
};

fn pair(features: u32) -> Pipe {
    let (a, b) = (identity("alice"), identity("bob"));
    let mut options = HandshakeOptions::new(Pattern::IK, RouteMethod::Bluetooth);
    options.remote_static = Some(b.static_public_key());
    options.expected_identity = Some(b.public_key());
    let key = a.public_key();
    let mut tx = SecureChannel::initiator(keys(&a), options);
    tx.set_config(ChannelConfig { capabilities: CALL | LOW | GROUP | MEDIA, ..Default::default() });
    let mut rx = SecureChannel::responder(keys(&b), None, Box::new(move |peer, _, _| peer == Some(&key)));
    rx.set_config(ChannelConfig { capabilities: features, ..Default::default() });
    Pipe::new(tx, rx)
}

#[test]
fn adaptive_media_and_conference_require_both_handshakes() {
    for mask in [
        0,
        LOW | GROUP,
        CALL,
        CALL | LOW,
        CALL | GROUP,
        CALL | LOW | GROUP,
        CALL | MEDIA,
        GROUP | MEDIA,
        CALL | GROUP | MEDIA,
        CALL | LOW | GROUP | MEDIA,
    ] {
        let pipe = pair(mask);
        for side in [&pipe.initiator, &pipe.responder] {
            assert_eq!(side.direct_calls(), mask & CALL != 0);
            assert_eq!(side.adaptive_audio(), mask & (CALL | LOW) == CALL | LOW);
            assert_eq!(side.group_calls(), mask & (CALL | GROUP) == CALL | GROUP);
            assert_eq!(side.group_media(), mask & (CALL | GROUP | MEDIA) == CALL | GROUP | MEDIA);
        }
    }
}

#[test]
fn encrypted_voice_budget_including_heartbeat_and_fastest_video_feedback() {
    let mut pipe = pair(CALL | LOW);
    let frame =
        |step, bytes| Frame::new(FrameType::Call).with(tag::ID, [1; 16]).with(tag::STEP, [step]).with(tag::DATA, bytes);
    let start = pipe.sent_by_initiator.len();
    // Steady state, 12 seconds. Opus CBR 6000 bits/s for 60 ms is exactly
    // 45 bytes per packet, confirmed by the helper codec unit test.
    for _ in 0..200 {
        assert!(pipe.send(Side::Initiator, &frame(4, vec![0x55; 8 + 45])));
    }
    for _ in 0..15 {
        assert!(pipe.send(Side::Initiator, &frame(5, vec![0])));
    }
    for _ in 0..48 {
        assert!(pipe.send(Side::Initiator, &frame(10, vec![2, 0, 0, 7, 7])));
    }
    let bits = (pipe.sent_by_initiator.len() - start) * 8;
    assert_eq!(Pipe::frames(&pipe.responder_events).len(), 263);
    assert!(bits <= 16000 * 12, "{} bits/s", bits / 12);
    eprintln!("sealed steady voice + heartbeat + video reports: {} bits/s", bits / 12);
}
