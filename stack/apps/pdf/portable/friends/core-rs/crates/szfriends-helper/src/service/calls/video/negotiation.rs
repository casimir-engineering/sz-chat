use super::*;

// Single blue 128x96 frames generated locally with ffmpeg libsvtav1 (low overhead)
// and libx265 (Annex B, repeated headers, no encoder info). AVC is 64x48.
const AV1: &str = "EgAKCwIAAAUZv98SvkAQMhgQAIwggUUIIEAAAAMlCqhOVtNiiWkj+3A=";
const DELTA: &str = "EgAyEjACAAAAACJGAAAAgAAAAJBTQA==";
const HEVC:&str="AAAAAUABDAH//wFgAAADAJAAAAMAAAMAHroCQAAAAAFCAQEBYAAAAwCQAAADAAADAB6gECBhZbpKTC8BaAgAAAMACAAAAwB4QAAAAAFEAcBzwIkAAAEoAaxmIEv/py0/bTD0VXFOLrF8wweaAw==";
const AVC: &str = "AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A=";

fn caps() -> Value {
    json!({"video_ready":true,"video_encoders":["avc","av1","hevc"],"video_decoders":["hevc","av1","avc"]})
}
fn picture(codec: Codec) -> Value {
    let (w, h, data) = match codec {
        Codec::Avc => (64, 48, AVC),
        Codec::Hevc => (128, 96, HEVC),
        Codec::Av1 => (128, 96, AV1),
    };
    json!({"video":data,"video_codec":codec.name(),"video_width":w,"video_height":h,"video_key":true,"video_kind":"camera","video_rotation":90})
}
fn poll(a: &mut Video, b: &mut Video, v: &Value, udp: bool) -> Value {
    let mut out = json!({});
    a.poll(v, &mut out, udp, |direct, step, data| {
        if direct {
            assert!(data.len() + 25 <= 1200);
        } else {
            assert!(data.len() <= 600);
        }
        b.receive(step, &data, direct);
        true
    });
    out
}
#[test]
fn real_access_units_reject_wrong_codec_size_and_key() {
    for codec in [Codec::Avc, Codec::Hevc, Codec::Av1] {
        let frame = picture(codec);
        let data = STANDARD.decode(frame["video"].as_str().unwrap()).unwrap();
        let fmt = Format::validate(codec, &data, None).unwrap();
        assert!(fmt.matches(&frame));
        for other in [Codec::Avc, Codec::Hevc, Codec::Av1] {
            if other != codec {
                assert_eq!(Format::validate(other, &data, None), None);
            }
        }
        for end in 0..data.len() {
            let _ = Format::validate(codec, &data[..end], None);
        }
        let mut wire = Vec::new();
        fmt.write(&mut wire);
        assert_eq!(Format::read(&wire, codec), Some(fmt));
        wire[1] = 255;
        assert_eq!(Format::read(&wire, codec), None);
    }
    let delta = STANDARD.decode(DELTA).unwrap();
    assert!(Format::validate(Codec::Av1, &delta, None).is_none());
    let prior = Format::validate(Codec::Av1, &STANDARD.decode(AV1).unwrap(), None);
    assert!(!Format::validate(Codec::Av1, &delta, prior).unwrap().key);
    for bytes in [&[0x32, 0xff, 0xff, 0xff, 0x00][..], &[0x30, 2, 0x10, 0], &[0x32, 2, 0x10, 0], &[0x80; 100]] {
        assert_eq!(Format::validate(Codec::Av1, bytes, prior), None);
    }
}
#[test]
fn asymmetric_choices_and_codec_changes_require_fresh_keys() {
    let (mut a, mut b) = (Video::default(), Video::default());
    let mut b_caps = caps();
    b_caps["video_encoders"] = json!(["avc", "hevc"]);
    let first = poll(&mut a, &mut b, &caps(), true);
    assert_eq!(first["video_send_codec"], "");
    let out = poll(&mut b, &mut a, &b_caps, true);
    assert_eq!(out["video_send_codec"], "hevc");
    assert_eq!(out["video_receive_codec"], "av1");
    let out = poll(&mut a, &mut b, &picture(Codec::Av1), true);
    assert_eq!(out["video_send_codec"], "av1");
    let out = poll(&mut b, &mut a, &picture(Codec::Hevc), false);
    assert_eq!(out["video"], AV1);
    assert_eq!(out["video_key"], true);
    assert_eq!(out["video_width"], 128);
    assert_eq!(out["video_codec"], "av1");
    let out = poll(&mut a, &mut b, &Value::Null, true);
    assert_eq!(out["video"], HEVC);
    assert_eq!(out["video_codec"], "hevc");
    b_caps["video_decoders"] = json!(["avc"]);
    let out = poll(&mut b, &mut a, &b_caps, true);
    assert_eq!(out["video_receive_codec"], "avc");
    let out = poll(&mut a, &mut b, &picture(Codec::Av1), true);
    assert_eq!(out["video_send_codec"], "avc");
    assert_eq!(out["video_request_idr"], true);
    assert!(poll(&mut b, &mut a, &Value::Null, true)["video"].is_null());
    poll(&mut a, &mut b, &picture(Codec::Avc), true);
    assert_eq!(poll(&mut b, &mut a, &Value::Null, true)["video"], AVC);
    b_caps["video_decoders"] = json!([]);
    poll(&mut b, &mut a, &b_caps, true);
    let out = poll(&mut a, &mut b, &Value::Null, true);
    assert_eq!(out["video_send_codec"], "");
    assert_eq!(out["video_receive_codec"], "hevc");
    assert_eq!(out["video_ready"], true);
    poll(&mut b, &mut a, &json!({"video_ready":false}), false);
    assert_eq!(poll(&mut a, &mut b, &Value::Null, true)["video_ready"], false);
}
#[test]
fn only_real_v1_report_enables_legacy_wire_and_its_avc_peer() {
    let (mut a, mut b) = (Video::default(), Video::default());
    let first = poll(&mut a, &mut b, &caps(), true);
    assert_eq!(first["video_ready"], false);
    assert_eq!(b.remote.unwrap().enc, 7);
    for bytes in [&[1, 101, 0][..], &[1, 0, 3], &[1, 0], &[0, 1, 2]] {
        a.receive(REPORT, bytes, false);
    }
    a.receive(REPORT, &[1, 0, 0], true);
    assert_eq!(poll(&mut a, &mut b, &Value::Null, true)["video_ready"], false);
    poll(&mut b, &mut a, &json!({"video_ready":true}), false);
    let legacy = json!({"video_kind":"camera","video":AVC});
    assert_eq!(poll(&mut a, &mut b, &legacy, true)["video_send_codec"], "avc");
    assert!(poll(&mut b, &mut a, &legacy, true)["video"].is_null());
    assert!(!a.tx.wire_v2);
    let result = poll(&mut a, &mut b, &picture(Codec::Avc), false);
    assert_eq!(result["video"], AVC);
    assert_eq!(result["video_height"], 48);
    assert_eq!(poll(&mut b, &mut a, &Value::Null, false)["video"], AVC);
    a.tx.peer = Some(Instant::now() - Duration::from_secs(4));
    assert_eq!(poll(&mut a, &mut b, &Value::Null, true)["video_ready"], false);
}

#[test]
fn no_compatible_directions_and_no_implicit_fallback() {
    let (mut a, mut b) = (Video::default(), Video::default());
    let av1 = json!({"video_ready":true,"video_encoders":["av1"],"video_decoders":["av1"]});
    let avc = json!({"video_ready":true,"video_encoders":["avc"],"video_decoders":["avc"]});
    poll(&mut a, &mut b, &av1, true);
    let r = poll(&mut b, &mut a, &avc, true);
    assert_eq!(r["video_ready"], false);
    let r = poll(&mut a, &mut b, &json!({"video_ready":true}), true);
    assert_eq!(r["video_ready"], false);
    assert_eq!(r["video_send_codec"], "");
    assert_eq!(r["video_receive_codec"], "");
    assert_eq!(b.remote.unwrap().dec, 4);
    a.receive(REPORT2, &[2, 0, 0, 255, 255], false);
    a.receive(REPORT2, &[2, 0, 0, 7, 7], true);
    assert_eq!(a.remote.unwrap().dec, 1);
    for codec in [Codec::Av1, Codec::Hevc, Codec::Avc] {
        a.poll(&picture(codec), &mut json!({}), true, |_, step, _| {
            assert!(!matches!(step, FRAME | FRAME2));
            true
        });
    }
}

#[test]
fn tampered_metadata_and_expired_selection_never_reach_decoder() {
    let (mut a, mut b) = (Video::default(), Video::default());
    poll(&mut a, &mut b, &caps(), true);
    poll(&mut b, &mut a, &caps(), true);
    for (field, value) in [
        ("video_height", json!(1081)),
        ("video_key", json!(false)),
        ("video_codec", json!("hevc")),
        ("video_width", json!(64)),
        ("video_codec", Value::Null),
    ] {
        let mut bad = picture(Codec::Av1);
        bad[field] = value;
        a.poll(&bad, &mut json!({}), true, |_, step, _| {
            assert!(!matches!(step, FRAME | FRAME2));
            true
        });
        assert!(a.tx.need);
    }
    let mut packet = vec![];
    a.poll(&picture(Codec::Av1), &mut json!({}), true, |_, step, data| {
        if step == FRAME2 {
            packet = data;
        }
        true
    });
    assert!(!packet.is_empty());
    b.receive(FRAME, &packet, true);
    assert!(b.rx.ready.is_empty());
    let mut wrong = packet.clone();
    wrong[HEADER] = 0x82;
    b.receive(FRAME2, &wrong, true);
    assert!(b.rx.ready.is_empty());
    wrong = packet.clone();
    wrong[HEADER + 2] = 127;
    b.receive(FRAME2, &wrong, true);
    assert!(b.rx.ready.is_empty() && b.rx.need);
    // A valid key sent after loss must restore the affected direction.
    packet[..8].copy_from_slice(&2u64.to_be_bytes());
    b.receive(FRAME2, &packet, true);
    assert!(!b.rx.ready.is_empty());
    let mut changed = caps();
    changed["video_decoders"] = json!(["hevc"]);
    let r = poll(&mut b, &mut a, &changed, true);
    assert!(r["video"].is_null());
    assert_eq!(r["video_kind"], "off");
    packet[..8].copy_from_slice(&3u64.to_be_bytes());
    b.receive(FRAME2, &packet, true);
    assert!(b.rx.ready.is_empty());
    assert_eq!(a.tx.selected, Some(Codec::Hevc));
    assert!(a.tx.need);
}

#[test]
fn asymmetric_failure_cancels_partial_v2_stream_without_poisoning_voice_or_other_direction() {
    let (mut a, mut b) = (Video::default(), Video::default());
    let mut cap = caps();
    cap["video_encoders"] = json!(["avc"]);
    poll(&mut a, &mut b, &cap, false);
    poll(&mut b, &mut a, &caps(), false);
    let mut frame = picture(Codec::Avc);
    frame["video"] = json!(STANDARD.encode(super::tests::image(1, 18000).bytes));
    poll(&mut a, &mut b, &frame, false);
    assert!(a.tx.pending.is_some() && b.rx.batch.is_some());
    let mut changed = caps();
    changed["video_decoders"] = json!([]);
    poll(&mut b, &mut a, &changed, false);
    assert!(a.tx.pending.is_none() && b.rx.batch.is_none());
    assert!(a.tx.selected.is_none());
    poll(&mut b, &mut a, &picture(Codec::Av1), false);
    assert_eq!(poll(&mut a, &mut b, &Value::Null, false)["video"], AV1);
}
