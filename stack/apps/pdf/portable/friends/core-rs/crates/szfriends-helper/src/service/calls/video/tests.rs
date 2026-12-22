use super::*;

pub(super) fn image(seq: u64, length: usize) -> Picture {
    let mut bytes = STANDARD
        .decode("AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A=")
        .unwrap();
    bytes.extend_from_slice(&[0, 0, 0, 1, 12]);
    bytes.resize(length - 1, 0xff);
    bytes.push(0x80);
    Picture { meta: None, seq, kind: 2, rotation: 3, at: Instant::now(), bytes }
}

#[test]
fn max_frame_reassembles_in_reverse_order_once_and_late_udp_cannot_undo_stop() {
    let frame = image(1, MAX);
    let mut rx = Rx::default();
    for index in (0..MAX.div_ceil(DATAGRAM)).rev() {
        let part = frame.fragment(index, true);
        assert!(part.len() + 25 <= 1200);
        rx.receive(&part, true);
        rx.receive(&part, true);
    }
    let mut out = json!({});
    rx.drain(&Value::Null, &mut out);
    assert_eq!(out["video"], STANDARD.encode(&frame.bytes));
    assert_eq!(out["video_kind"], "screen");
    assert_eq!(out["video_rotation"], 270);
    rx.off(2);
    rx.receive(&image(2, 300).fragment(0, true), true);
    assert!(rx.ready.is_empty() && rx.source == 0);
    rx.receive(&image(3, 300).fragment(0, true), true);
    rx.off(2);
    assert!(!rx.ready.is_empty());
    rx.last = Some(Instant::now() - IDLE);
    rx.ready.clear();
    rx.expire();
    assert_eq!(rx.source, 0);
}

#[test]
fn malformed_mixed_duplicate_and_oversize_fragments_are_discarded() {
    let mut rx = Rx::default();
    let mut data = image(1, 1600).fragment(0, true);
    for n in 0..data.len() {
        rx.receive(&data[..n], true);
    }
    assert!(rx.batch.is_none());
    for (i, b) in [(8, 1), (13, 255), (14, 0), (15, 4)] {
        let mut invalid = data.clone();
        invalid[i] = b;
        rx.receive(&invalid, true);
        assert!(rx.batch.is_none());
    }
    rx.receive(&data, true);
    data[30] ^= 1;
    rx.receive(&data, true);
    assert!(rx.batch.is_none() && rx.ready.is_empty() && rx.need);
    let mut mixed = image(2, 1600);
    rx.receive(&mixed.fragment(0, false), false);
    mixed.kind = 1;
    rx.receive(&mixed.fragment(1, false), false);
    assert!(rx.batch.is_none() && rx.ready.is_empty());
    for junk in [vec![], vec![1; 64], vec![0, 0, 0, 1, 0x65, 0x80], vec![0, 0, 1, 0x80, 1]] {
        assert!(Format::validate(Codec::Avc, &junk, None).is_none());
    }
}

#[test]
fn timeout_and_missing_dependency_trigger_idr_and_bitrate_reduction_then_recover() {
    let mut rx = Rx::default();
    let mut tx = Tx::default();
    rx.receive(&image(1, 500).fragment(0, true), true);
    rx.drain(&Value::Null, &mut json!({}));
    rx.receive(&image(2, 5000).fragment(0, true), true);
    rx.batch.as_mut().unwrap().image.at = Instant::now() - DEADLINE;
    rx.expire();
    let mut delta = image(3, 500);
    delta.bytes = vec![0, 0, 1, 0x41, 0x80];
    rx.receive(&delta.fragment(0, true), true);
    assert!(rx.need && rx.batch.is_none() && rx.ready.is_empty());
    tx.rate.sent(Instant::now());
    tx.feedback(&rx.report().unwrap());
    assert!(tx.need);
    assert_eq!(tx.kbps(true), 32);
    rx.receive(&image(4, 400).fragment(0, true), true);
    assert!(!rx.ready.is_empty() && !rx.need);
}

#[test]
fn bounded_pacing_congestion_and_capture_stop() {
    let mut tx = Tx::default();
    tx.rate.tile_budget(480);
    let frame = json!({"video_kind":"camera","video":STANDARD.encode(image(1,MAX).bytes)});
    tx.input(&frame, true);
    assert!(tx.pending.is_none(), "an audio-only peer never receives video");
    tx.feedback(&[1, 255, 0]);
    tx.input(&frame, true);
    let mut count = 0;
    tx.pump(|udp, packet| {
        assert!(udp && packet.len() + 25 <= 1200);
        count += 1;
        true
    });
    assert_eq!(count, 12);
    assert_eq!(tx.input(&json!({"video_kind":"off"}), true), Some(1));
    tx.pump(|_, _| panic!("stopped capture must drop unsent fragments"));
    assert!(tx.pending.is_none());
    tx.feedback(&[0]);
    assert!(!tx.ready());
    tx.feedback(&[1, 255, 0]);
    assert!(tx.ready());
    tx.rate.tile_budget(480);
    tx.last = None;
    tx.input(&frame, false);
    assert!(tx.pending.is_none(), "slow stream must shed an oversized IDR");
    tx.last = None;
    tx.burst = None;
    let frame = json!({"video_kind":"screen","video":STANDARD.encode(image(2,13000).bytes),"video_rotation":180});
    tx.input(&frame, false);
    tx.pump(|udp, packet| {
        assert!(!udp && packet.len() <= 600);
        false
    });
    assert!(tx.pending.is_none() && tx.need);
    tx.last = None;
    tx.burst = None;
    tx.input(&frame, false);
    tx.pending.as_mut().unwrap().image.at = Instant::now() - DEADLINE;
    tx.input(&Value::Null, false);
    assert!(tx.pending.is_none() && tx.need);
}

#[test]
fn constrained_voice_holds_video_then_radio_recovers_below_its_cap() {
    let mut video = Video { radio: true, constrained: true, ..Default::default() };
    let mut output = json!({});
    video.poll(&json!({"video_ready":true}), &mut output, false, |_, _, _| true);
    video.receive(REPORT, &[1, 255, 0], false);
    let key = json!({"video_kind":"camera","video":STANDARD.encode(image(1, 1000).bytes)});
    video.poll(&key, &mut output, false, |_, step, _| {
        assert_ne!(step, FRAME);
        true
    });
    assert_eq!(output["video_paused"], true);
    assert_eq!(output["video_kbps"], 12);
    assert_eq!(output["video_frame_bytes"], 2240);
    assert_eq!(output["video_send_codec"], "avc");
    video.poll(&json!({"video_kind":"off"}), &mut output, false, |_, _, _| true);
    video.constrained = false;
    video.poll(&json!({}), &mut output, false, |_, _, _| true);
    let mut fragments = 0;
    video.poll(&key, &mut output, false, |udp, step, _| {
        assert!(!udp);
        if step == FRAME {
            fragments += 1;
        }
        true
    });
    assert_eq!(fragments, 1, "radio fragments must be paced");
    assert_eq!(output["video_paused"], false);
    assert_eq!(output["video_kbps"], 12);
    assert_eq!(output["video_frame_bytes"], 2240);
}

#[test]
fn gallery_visibility_fences_late_delta_and_admits_three_independent_chains() {
    use focus::Source;
    let mut guest = Video::default();
    guest.begin_guest();
    guest.local = Some(Caps { v2: true, enc: 1, dec: 1 });
    guest.tx.wire_v2 = true;
    guest.tx.peer = Some(Instant::now());
    guest.endpoint.sources = (1..=8).map(|n| Source { id: [n; 12], kind: 2 }).collect();
    guest.endpoint.selected = Some(guest.endpoint.sources[0]);
    let mut out = json!({});
    let grid = json!({"video_gallery":true});
    let request = guest.gallery_poll(&grid, &mut out).unwrap();
    assert_eq!(request.len(), 9 + 3 * 13);
    let packet = |serial: &[u8], id: u8, seq: u64, delta: bool| {
        let mut pic = image(seq, 1600);
        if delta {
            pic.bytes = vec![0, 0, 1, 0x41, 0x80];
        }
        pic.meta = Some(Format { codec: Codec::Avc, width: 64, height: 48, key: !delta });
        (0..pic.bytes.len().div_ceil(DATAGRAM))
            .rev()
            .map(|index| {
                let mut p = serial[1..5].to_vec();
                p.extend([id; 12]);
                p.extend(pic.fragment(index, true));
                assert!(p.len() + 25 <= 1200);
                p
            })
            .collect::<Vec<_>>()
    };
    for id in 1..=8 {
        for p in packet(&request, id, 1, false) {
            guest.receive(TILE, &p, true);
        }
    }
    guest.gallery_poll(&grid, &mut out);
    let frames = out["video_tiles"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    for (f, i) in frames.iter().zip(2..=4) {
        assert_eq!(f["video_source"], hex::encode([i; 12]));
        assert_eq!(f["video_key"], true);
    }
    for p in packet(&request, 3, 2, true) {
        guest.receive(TILE, &p, true);
    }
    guest.gallery_poll(&grid, &mut out);
    assert_eq!(out["video_tiles"].as_array().unwrap().len(), 1);
    assert_eq!(out["video_tiles"][0]["video_key"], false);
    guest.gallery_poll(&json!({"video_gallery":false}), &mut out);
    let fresh = guest.gallery_poll(&grid, &mut out).unwrap();
    assert_ne!(fresh, request);
    for p in packet(&request, 3, 3, false) {
        guest.receive(TILE, &p, true);
    }
    for p in packet(&fresh, 3, 1, true) {
        guest.receive(TILE, &p, true);
    }
    guest.gallery_poll(&grid, &mut out);
    assert_eq!(out["video_tiles"], json!([]));
    for p in packet(&fresh, 3, 2, false) {
        guest.receive(TILE, &p, true);
    }
    guest.gallery_poll(&grid, &mut out);
    assert_eq!(out["video_tiles"][0]["video_key"], true);
}

#[test]
fn gallery_radio_headroom_preserves_voice_then_admits_an_extra_camera() {
    let mut hub = Video::default();
    hub.radio = true;
    hub.tx.wire_v2 = true;
    hub.tx.peer = Some(Instant::now());
    hub.tx.rate.stream(true, false, true);
    hub.tx.rate.tile_budget(256);
    let cameras: Vec<_> = (1..=3).map(|n| focus::Source { id: [n; 12], kind: 1 }).collect();
    let mut available = cameras.clone();
    assert_eq!(hub.tile_rate(false, &mut available), 128);
    assert_eq!(available.len(), 1);
    hub.constrained = true;
    hub.tile_rate(false, &mut available);
    assert!(available.is_empty());
    hub.constrained = false;
    hub.tx.rate.stream(true, false, false);
    let mut available = cameras;
    hub.tile_rate(false, &mut available);
    assert!(available.is_empty());
}

#[test]
fn gallery_bounded_tx_never_backlogs_a_slow_viewer() {
    for udp in [false, true] {
        let mut tx = Tx::default();
        tx.feedback(&[1, 255, 0]);
        let frame = json!({"video_kind":"camera","video":STANDARD.encode(image(1,4_000).bytes)});
        for i in 0..100 {
            tx.rate.tile_budget(120);
            tx.last = None;
            tx.burst = None;
            tx.input(&frame, udp);
            assert!(tx.seq <= 5, "queued more than one active plus four waiting pictures at tick {i}");
        }
        assert!(tx.need);
        assert_eq!(tx.seq, 5);
        let mut total = 0;
        while tx.pending.is_some() {
            let mut fragments = 0;
            tx.pump_bounded(2, |direct, data| {
                assert_eq!(direct, udp);
                assert!(data.len() + 16 <= if udp { 1175 } else { 600 });
                fragments += 1;
                true
            });
            assert!((1..=2).contains(&fragments));
            total += fragments;
        }
        assert_eq!(total, 5 * 4000_usize.div_ceil(size(udp)));
    }
}

#[test]
fn coalesced_video_frames_keep_their_dependencies_and_do_not_report_false_loss() {
    for udp in [false, true] {
        let mut rx = Rx::default();
        for seq in 1..=3 {
            let mut picture = image(seq, 500);
            picture.rotation = seq as u8;
            if seq != 1 {
                picture.bytes = vec![0, 0, 1, 0x41, 0x80];
            }
            rx.receive(&picture.fragment(0, udp), udp);
        }
        assert_eq!(rx.report(), Some([1, 0, 0]));
        for seq in 1..=3 {
            let mut out = json!({});
            rx.drain(&json!({"video_request_idr":seq == 1}), &mut out);
            assert!(out["video"].is_string());
            assert_eq!(out["video_key"], seq == 1);
            assert_eq!(out["video_rotation"], seq * 90);
        }
        // Skip exactly one frame. Deltas which still require the missing
        // reference should request repair without multiplying that loss.
        for seq in 5..=9 {
            let mut picture = image(seq, 500);
            picture.bytes = vec![0, 0, 1, 0x41, 0x80];
            rx.receive(&picture.fragment(0, udp), udp);
        }
        assert!(rx.need);
        assert_eq!(rx.lost, 1);
        let mut out = json!({});
        rx.drain(&Value::Null, &mut out);
        assert!(out["video"].is_null());
        rx.receive(&image(10, 500).fragment(0, udp), udp);
        rx.drain(&Value::Null, &mut out);
        assert_eq!(out["video_key"], true);
        assert!(!rx.need);
    }
}

#[test]
fn video_backlog_is_bounded_and_repair_cannot_cross_a_stop_or_source_change() {
    let mut rx = Rx::default();
    rx.receive(&image(1, 500).fragment(0, true), true);
    for seq in 2..=8 {
        let mut delta = image(seq, 500);
        delta.bytes = vec![0, 0, 1, 0x41, 0x80];
        rx.receive(&delta.fragment(0, true), true);
    }
    assert_eq!(rx.ready.len(), 3);
    assert_eq!(rx.report(), Some([1, 255, 1]));
    let mut switched = image(9, 500);
    switched.kind = 1;
    rx.receive(&switched.fragment(0, true), true);
    assert_eq!(rx.ready.len(), 1);
    let mut out = json!({});
    rx.drain(&Value::Null, &mut out);
    assert_eq!(out["video_kind"], "camera");
    assert_eq!(out["video_key"], true);
    rx.receive(&image(10, 500).fragment(0, true), true);
    rx.off(10);
    rx.drain(&Value::Null, &mut json!({}));
    assert!(rx.ready.is_empty() && rx.source == 0);
}

#[test]
fn rejecting_new_capture_keeps_a_partially_sent_key_and_its_accepted_delta() {
    for udp in [false, true] {
        let mut tx = Tx::default();
        let mut rx = Rx::default();
        tx.feedback(&[1, 255, 0]);
        tx.rate.tile_budget(480);
        let key = image(1, 36_000).bytes;
        let delta = vec![0, 0, 1, 0x41, 0x80];
        let mut over_budget = delta.clone();
        over_budget.resize(24_000, 0x7f);
        let request = |bytes: &[u8]| json!({"video_kind":"camera","video":STANDARD.encode(bytes)});
        let mut send = |path, data: Vec<u8>| {
            assert_eq!(path, udp);
            rx.receive(&data, path);
            true
        };
        tx.input(&request(&key), udp);
        tx.pump(&mut send);
        assert!(tx.pending.is_some());
        tx.last = Some(Instant::now() - Duration::from_millis(20));
        tx.input(&request(&delta), udp);
        assert_eq!(tx.seq, 2);
        tx.last = Some(Instant::now() - Duration::from_millis(20));
        tx.input(&request(&over_budget), udp);
        assert!(tx.need && tx.seq == 2 && tx.kbps(udp) < 480);
        assert!(tx.pending.is_some(), "lost the in-flight key on udp={udp}");
        tx.input(&request(&delta), udp);
        assert_eq!(tx.seq, 2, "a dependent frame cannot bridge a local rejection");
        let next_key = image(3, 400).bytes;
        tx.last = Some(Instant::now() - Duration::from_millis(20));
        tx.input(&request(&next_key), udp);
        tx.last = Some(Instant::now() - Duration::from_millis(20));
        tx.input(&request(&delta), udp);
        assert!(!tx.need && tx.seq == 4);
        let mut received = Vec::new();
        for _ in 0..12 {
            tx.pump(|path, data| {
                assert_eq!(path, udp);
                rx.receive(&data, path);
                true
            });
            let mut out = json!({});
            rx.drain(&Value::Null, &mut out);
            if let Some(frame) = out["video"].as_str() {
                received.push(STANDARD.decode(frame).unwrap());
            }
        }
        assert!(tx.pending.is_none());
        assert_eq!(received.len(), 4);
        assert!(received == [key, delta.clone(), next_key, delta]);
        assert_eq!(rx.report(), Some([1, 0, 0]));
    }
}

#[test]
fn hold_survives_pause_but_cannot_reopen_or_change_a_source() {
    let mut video = Video::default();
    video.rx.receive(&image(4, 500).fragment(0, true), true);
    assert_eq!(video.rx.source, 2);
    video.rx.last = Some(Instant::now() - Duration::from_secs(3));
    let mut hold = vec![2];
    hold.extend_from_slice(&4u64.to_be_bytes());
    video.receive(HOLD, &hold, false);
    assert!(video.rx.need && video.rx.ready.is_empty());
    assert!(video.rx.last.unwrap().elapsed() < Duration::from_secs(1));
    let valid = video.rx.last;
    hold[0] = 1;
    video.receive(HOLD, &hold, false);
    hold[0] = 2;
    hold[8] = 3;
    video.receive(HOLD, &hold, false);
    assert_eq!(video.rx.last, valid);
    video.receive(OFF, &4u64.to_be_bytes(), false);
    hold[8] = 4;
    video.receive(HOLD, &hold, false);
    assert!(video.rx.last.is_none() && video.rx.source == 0);
}

#[test]
fn short_fragments_require_negotiated_radio_v2_and_one_stride_per_frame() {
    let mut picture = image(1, 1600);
    picture.meta = Some(Format::validate(Codec::Avc, &picture.bytes, None).unwrap());
    let first = picture.fragment_at(0, RADIO_SHORT);
    for (radio, short_ok, udp) in [(true, false, false), (false, true, false), (true, true, true)] {
        let mut rx = Rx { radio, short_ok, expected: Some(Codec::Avc), ..Default::default() };
        rx.receive(&first, udp);
        assert!(rx.batch.is_none() && rx.ready.is_empty());
    }
    let mut rx = Rx { radio: true, short_ok: true, expected: Some(Codec::Avc), ..Default::default() };
    rx.receive(&first, false);
    assert!(rx.batch.is_some());
    rx.receive(&picture.fragment(1, false), false);
    assert!(rx.batch.is_none() && rx.ready.is_empty() && rx.need);
    picture.seq = 2;
    for index in (0..picture.bytes.len().div_ceil(RADIO_SHORT)).rev() {
        rx.receive(&picture.fragment_at(index, RADIO_SHORT), false);
    }
    assert_eq!(rx.ready.front().unwrap().0.bytes, picture.bytes);
}
