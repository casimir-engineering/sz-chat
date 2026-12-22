//! The route planner's scenarios (`friends/fixtures/routes/planner.json`, ADR 0027 § 3): every step of every scenario
//! through `szfriends_core::routes::evaluate`; the Objective-C planner meets the same expectations.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Map, Value};
use szfriends_core::routes::{evaluate, Dialer, Live, Path, Plan, PlannerInput, TryState, Work};
use szfriends_core::wire::status::{flag, vpn_flag, Status, Vpn, VpnKind};
use szfriends_core::wire::RouteMethod;

fn table() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/routes/planner.json");
    serde_json::from_slice(&std::fs::read(&path).expect("the planner table")).expect("JSON")
}

fn route(name: &str) -> RouteMethod {
    match name {
        "lan" => RouteMethod::Lan,
        "p2p_wifi" => RouteMethod::PeerToPeerWifi,
        "internet" => RouteMethod::Internet,
        "bluetooth" => RouteMethod::Bluetooth,
        "relay" => RouteMethod::Relay,
        other => panic!("unknown route {other}"),
    }
}

fn route_name(route: RouteMethod) -> &'static str {
    match route {
        RouteMethod::Lan => "lan",
        RouteMethod::PeerToPeerWifi => "p2p_wifi",
        RouteMethod::Internet => "internet",
        RouteMethod::Bluetooth => "bluetooth",
        RouteMethod::Relay => "relay",
        RouteMethod::None => "none",
    }
}

/// A short fixture string as an 8-byte hash: only equality matters.
fn hash(value: &Value) -> Option<[u8; 8]> {
    let text = value.as_str()?;
    let mut out = [0u8; 8];
    for (i, b) in text.bytes().take(8).enumerate() {
        out[i] = b;
    }
    Some(out)
}

fn status(value: &Value) -> Option<Status> {
    if value.is_null() {
        return None;
    }
    let mut status = Status::default();
    for name in value["flags"].as_array().into_iter().flatten() {
        status.flags |= match name.as_str().expect("flag") {
            "wifi" => flag::WIFI,
            "ethernet" => flag::ETHERNET,
            "internet" => flag::INTERNET,
            "bt_on" => flag::BT_ON,
            "bt_adv" => flag::BT_ADV,
            "bt_scan" => flag::BT_SCAN,
            "metered" => flag::METERED,
            "cellular" => flag::CELLULAR,
            "low_power" => flag::LOW_POWER,
            "background" => flag::BACKGROUND,
            "direct_wifi" => flag::DIRECT_WIFI,
            "charging" => flag::CHARGING,
            "bt_sees_you" => flag::BT_SEES_YOU,
            "bt_dials" => flag::BT_DIALS,
            other => panic!("unknown flag {other}"),
        };
    }
    status.wifi = hash(&value["wifi"]);
    status.lan = hash(&value["lan"]);
    status.lan6 = hash(&value["lan6"]);
    if value["vpn"].is_object() {
        let kind = match value["vpn"]["kind"].as_str().unwrap_or("none") {
            "full" => VpnKind::Full,
            "split" => VpnKind::Split,
            "proxy" => VpnKind::Proxy,
            _ => VpnKind::None,
        };
        let mut flags = 0;
        for name in value["vpn"]["flags"].as_array().into_iter().flatten() {
            flags |= match name.as_str().expect("vpn flag") {
                "bypassable" => vpn_flag::BYPASSABLE,
                "lan_blocked" => vpn_flag::LAN_BLOCKED,
                "around" => vpn_flag::AROUND,
                "excluded" => vpn_flag::EXCLUDED,
                other => panic!("unknown vpn flag {other}"),
            };
        }
        status.vpn = Some(Vpn { kind, flags });
    }
    Some(status)
}

fn input(now_ms: i64, step: &Map<String, Value>) -> PlannerInput {
    let work = match step["work"].as_str().unwrap_or("idle") {
        "moving" => Work::Moving,
        "open" => Work::Open,
        _ => Work::Idle,
    };
    let live = &step["live"];
    let live = Live {
        route: live["route"].as_str().map(route),
        mbit: live["mbit"].as_f64(),
        lanes: live["lanes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|lane| (route(lane["route"].as_str().expect("lane route")), lane["mbit"].as_f64()))
            .collect(),
        ..Live::default()
    };
    let mut tries = BTreeMap::new();
    for (name, t) in step.get("tries").and_then(Value::as_object).into_iter().flatten() {
        tries.insert(
            route(name) as u8,
            TryState {
                trying: t["trying"].as_bool().unwrap_or(false),
                ended_ms: t["ended_ms"].as_i64(),
                failures: t["failures"].as_u64().unwrap_or(0) as u32,
                changed: t["changed"].as_bool().unwrap_or(false),
                around_failures: t["around_failures"].as_u64().unwrap_or(0) as u32,
            },
        );
    }
    PlannerInput {
        now_ms,
        local: status(&step["local"]).expect("local status"),
        peer: status(step.get("peer").unwrap_or(&Value::Null)),
        sightings: step["sightings"].as_array().into_iter().flatten().map(|s| route(s.as_str().unwrap())).collect(),
        work,
        live,
        tries,
        host: step.get("host").and_then(Value::as_bool).unwrap_or(true),
        bluetooth_lane_ended_ms: step.get("lane_tries").and_then(|l| l["bluetooth"]["ended_ms"].as_i64()),
        lane_wanted: step.get("event").and_then(Value::as_str) == Some("lane_wanted"),
        mobile_data_off: false,
    }
}

fn names(routes: &[RouteMethod]) -> Vec<&'static str> {
    routes.iter().map(|r| route_name(*r)).collect()
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().expect("a list").iter().map(|v| v.as_str().expect("a name").to_owned()).collect()
}

/// What `plan` misses of `expect`, one line each.
fn check(plan: &Plan, expect: &Value) -> Vec<String> {
    let mut misses = Vec::new();
    let mut miss = |what: &str, wanted: &Value, got: String| misses.push(format!("{what}: wanted {wanted}, got {got}"));
    if let Some(want) = expect.get("next_eval_ms") {
        if want.as_i64() != Some(plan.next_eval_ms) {
            miss("next_eval_ms", want, plan.next_eval_ms.to_string());
        }
    }
    if let Some(want) = expect.get("same_network") {
        if want.as_bool() != plan.same_network {
            miss("same_network", want, format!("{:?}", plan.same_network));
        }
    }
    if let Some(want) = expect.get("blocked") {
        let got: BTreeMap<String, String> =
            plan.blocked.iter().map(|(r, why)| (route_name(*r).to_owned(), why.name().to_owned())).collect();
        let wanted: BTreeMap<String, String> = want
            .as_object()
            .expect("blocked")
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
            .collect();
        if got != wanted {
            miss("blocked", want, format!("{got:?}"));
        }
    }
    for (key, got) in
        [("try", &plan.try_now), ("refresh", &plan.refresh), ("lanes", &plan.lanes), ("carried", &plan.carried)]
    {
        if let Some(want) = expect.get(key) {
            if strings(want) != names(got) {
                miss(key, want, format!("{:?}", names(got)));
            }
        }
    }
    if let Some(want) = expect.get("no_try") {
        for name in strings(want) {
            if plan.try_now.contains(&route(&name)) {
                miss("no_try", want, format!("{:?}", names(&plan.try_now)));
            }
        }
    }
    if let Some(want) = expect.get("lane_dialer") {
        let got = match plan.lane_dialer {
            Some(Dialer::Us) => "us",
            Some(Dialer::Them) => "them",
            Some(Dialer::Either) => "either",
            None => "none",
        };
        if want.as_str() != Some(got) {
            miss("lane_dialer", want, got.to_owned());
        }
    }
    if let Some(want) = expect.get("relay") {
        if want.as_bool() != Some(plan.relay) {
            miss("relay", want, plan.relay.to_string());
        }
    }
    if let Some(want) = expect.get("path") {
        let got = match plan.path {
            Some(Path::Around) => Some("around"),
            Some(Path::Through) => Some("through"),
            None => None,
        };
        if want.as_str() != got {
            miss("path", want, format!("{got:?}"));
        }
    }
    if let Some(want) = expect.get("vpn") {
        let wanted = want.as_object().filter(|o| !o.is_empty()).map(|o| (o["ours"].as_bool(), o["theirs"].as_bool()));
        let got = plan.vpn.map(|v| (Some(v.ours), Some(v.theirs)));
        if wanted != got {
            miss("vpn", want, format!("{:?}", plan.vpn));
        }
    }
    misses
}

/// The fields a step inherits from the step before it (planner.json `about`).
const INHERITED: &[&str] = &["local", "peer", "sightings", "work", "live", "tries", "host", "lane_tries"];

#[test]
fn every_scenario_meets_its_expectations() {
    let table = table();
    let mut failures = Vec::new();
    let mut steps_run = 0;
    for scenario in table["scenarios"].as_array().expect("scenarios") {
        let name = scenario["name"].as_str().expect("name");
        let mut carried: Map<String, Value> = Map::new();
        for (index, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            let step = step.as_object().expect("a step");
            for key in INHERITED {
                if let Some(value) = step.get(*key) {
                    carried.insert((*key).to_owned(), value.clone());
                }
            }
            let mut current = carried.clone();
            if let Some(event) = step.get("event") {
                current.insert("event".to_owned(), event.clone());
            }
            let plan = evaluate(&input(step["t_ms"].as_i64().expect("t_ms"), &current));
            steps_run += 1;
            for miss in check(&plan, &step["expect"]) {
                failures.push(format!("{name}, step {index}: {miss}"));
            }
        }
    }
    println!("{steps_run} steps evaluated");
    assert!(steps_run > 0);
    assert!(failures.is_empty(), "{} misses:\n{}", failures.len(), failures.join("\n"));
}

/// STATUS survives its encoding, and a peer's longer or repeated fields are refused (ADR 0027 § 1).
#[test]
fn status_round_trips_within_its_limits() {
    let mut status = status(&serde_json::json!({"flags": ["wifi", "internet", "bt_on"], "lan": "a1",
        "vpn": {"kind": "full", "flags": ["lan_blocked"]}}))
    .expect("a status");
    status.seq = 7;
    status.battery = Some(80);
    status.vpn_interfaces = Some("utun4".to_owned());
    let bytes = status.encode().expect("encodes");
    assert_eq!(Status::decode(&bytes).expect("decodes"), status);
    let mut unknown = bytes.clone();
    unknown.extend_from_slice(&[200, 0, 2, 1, 2]);
    assert_eq!(Status::decode(&unknown).expect("an unknown inner tag is skipped"), status);
    let mut twice = bytes.clone();
    twice.extend_from_slice(&bytes[..7]);
    assert!(Status::decode(&twice).is_err(), "a duplicate is refused");
    assert!(Status::decode(&vec![200; 600]).is_err(), "over 512 bytes is refused");
    assert_eq!(status.for_friend().battery, None);
}

/// The STATUS byte vectors (`friends/fixtures/routes/status-vectors.json`), shared with the Objective-C helper.
#[test]
fn status_vectors() {
    use szfriends_core::routes::status::NetworkFacts;
    use szfriends_core::wire::status::{Measured, Nat};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/routes/status-vectors.json");
    let doc: Value = serde_json::from_slice(&std::fs::read(&path).expect("the vectors")).expect("JSON");
    let h = hex::decode(doc["h"].as_str().unwrap()).unwrap();
    let eight = |v: &Value| <[u8; 8]>::try_from(hex::decode(v.as_str().unwrap()).unwrap()).unwrap();
    let ip4 = |v: &Value| v.as_str().unwrap().parse::<std::net::Ipv4Addr>().unwrap().octets();
    let hashes = &doc["hashes"];
    let lan4 = &hashes["lan4"];
    let six = hashes["lan6"].as_str().unwrap().parse::<std::net::Ipv6Addr>().unwrap().octets();
    let facts = NetworkFacts {
        ssid: Some(hashes["ssid"].as_str().unwrap().as_bytes().to_vec()),
        lan4: Some((ip4(&lan4["network"]), lan4["prefix"].as_u64().unwrap() as u8, ip4(&lan4["gateway"]))),
        lan6: Some(six[..8].try_into().unwrap()),
    };
    let (wifi, lan, lan6) = facts.hashed(&h);
    assert_eq!(wifi, Some(eight(&hashes["wifi"])), "wifi hash");
    assert_eq!(lan, Some(eight(&hashes["lan"])), "lan hash");
    assert_eq!(lan6, Some(eight(&hashes["lan6_hash"])), "lan6 hash");
    let status_of = |f: &Value| Status {
        seq: f["seq"].as_u64().unwrap() as u32,
        flags: f["flags"].as_u64().unwrap() as u32,
        wifi: f.get("wifi").map(eight),
        lan: f.get("lan").map(eight),
        lan6: f.get("lan6").map(eight),
        vpn: f.get("vpn").map(|v| Vpn {
            kind: VpnKind::from_byte(v["kind"].as_u64().unwrap() as u8),
            flags: v["flags"].as_u64().unwrap() as u8,
        }),
        nat: f
            .get("nat")
            .map(|n| Nat { class: n["class"].as_u64().unwrap() as u8, step: n["step"].as_i64().unwrap() as i16 }),
        public4: f.get("public4").map(ip4),
        measured: f
            .get("measured")
            .and_then(Value::as_array)
            .map(|ms| {
                ms.iter()
                    .map(|m| Measured {
                        route: m["route"].as_u64().unwrap() as u8,
                        sent_per_second: m["sent"].as_u64().unwrap() as u32,
                        received_per_second: m["received"].as_u64().unwrap() as u32,
                        rtt_ms: m["rtt_ms"].as_u64().unwrap() as u16,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        battery: f.get("battery").map(|b| b.as_u64().unwrap() as u8),
        vpn_interfaces: f.get("vpn_interfaces").map(|s| s.as_str().unwrap().to_owned()),
        ..Status::default()
    };
    for case in doc["statuses"].as_array().unwrap() {
        let status = status_of(&case["fields"]);
        let name = case["name"].as_str().unwrap();
        assert_eq!(hex::encode(status.encode().unwrap()), case["hex"].as_str().unwrap(), "{name}: encoding");
        assert_eq!(
            Status::decode(&hex::decode(case["hex"].as_str().unwrap()).unwrap()).unwrap(),
            status,
            "{name}: decoding"
        );
        assert_eq!(
            hex::encode(status.for_friend().encode().unwrap()),
            case["friend_hex"].as_str().unwrap(),
            "{name}: to a friend"
        );
    }
    for case in doc["decode"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let decoded = Status::decode(&hex::decode(case["hex"].as_str().unwrap()).unwrap());
        if case["ok"].as_bool().unwrap() {
            assert_eq!(decoded.unwrap(), status_of(&case["fields"]), "{name}");
        } else {
            assert!(decoded.is_err(), "{name}: must be refused");
        }
    }
}
