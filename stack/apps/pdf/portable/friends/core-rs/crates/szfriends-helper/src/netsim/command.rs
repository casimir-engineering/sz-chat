//! The control grammar: one command per line, one reply line, `ok …` or `error …`. Kinds are `lan`, `p2p_wifi`,
//! `internet`, `relay`, `bluetooth` or `all`; a direction (`up`: what this device sends, `down`: what it receives,
//! `both`) may follow the kind and is `both` when left out. Rates take `bit`, `kbit`, `mbit`, `gbit` (bits per second)
//! or `B`, `kB`, `MB` (bytes per second); times `ms` or `s`; loss a percentage. `off` clears that condition.
//!
//! ```text
//! rate <kind|all> [up|down|both] <rate|off>          e.g. rate all both 2mbit
//! delay <kind|all> [up|down|both] <time|off> [jitter <time>]
//! loss <kind|all> [up|down|both] <percent|off>       e.g. loss internet 2%
//! block <kind|all> [close <time>]                    links end after <time> (default 30s) if still blocked
//! unblock <kind|all>
//! drop-wifi | restore-wifi
//! cellular on|off                                    Android: the phone's real cellular network
//! status                                             conditions, live links and bytes carried per kind
//! restore                                            everything back as it was
//! ```

use std::time::Duration;

use super::{close_links, update, Dir, Kind, Shape, KINDS};

/// How long a blocked kind's links stall before they end, unless the block says otherwise: QUIC's idle timeout, so
/// every transport ends when a QUIC connection would.
pub const BLOCK_CLOSE: Duration = Duration::from_secs(30);

/// What a command changed for the service: a network change to announce.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Effect {
    pub network_changed: bool,
}

fn kinds(word: Option<&str>) -> Result<Vec<Kind>, String> {
    match word {
        Some("all") => Ok(KINDS.to_vec()),
        Some(name) => Kind::parse(name).map(|k| vec![k]).ok_or_else(|| format!("unknown kind {name:?}")),
        None => Err("a kind is missing (lan, p2p_wifi, internet, relay, bluetooth, all)".into()),
    }
}

/// The optional direction after the kind; the words left.
fn directions<'a>(words: &'a [&'a str]) -> (Vec<Dir>, &'a [&'a str]) {
    match words.first() {
        Some(&"up") => (vec![Dir::Up], &words[1..]),
        Some(&"down") => (vec![Dir::Down], &words[1..]),
        Some(&"both") => (vec![Dir::Up, Dir::Down], &words[1..]),
        _ => (vec![Dir::Up, Dir::Down], words),
    }
}

/// Bytes per second.
pub fn parse_rate(text: &str) -> Result<f64, String> {
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().map_err(|_| format!("not a rate: {text:?}"))?;
    let bytes = match unit.to_ascii_lowercase().as_str() {
        "bit" | "bps" => number / 8.0,
        "kbit" | "kbps" => number * 1e3 / 8.0,
        "mbit" | "mbps" => number * 1e6 / 8.0,
        "gbit" | "gbps" => number * 1e9 / 8.0,
        _ => match unit {
            "B" => number,
            "kB" | "KB" => number * 1e3,
            "MB" => number * 1e6,
            _ => return Err(format!("unknown rate unit in {text:?} (bit, kbit, mbit, gbit, B, kB, MB)")),
        },
    };
    if bytes > 0.0 {
        Ok(bytes)
    } else {
        Err("a rate must be above 0 (or off)".into())
    }
}

pub fn parse_time(text: &str) -> Result<Duration, String> {
    let (number, scale) = if let Some(ms) = text.strip_suffix("ms") {
        (ms, 1e-3)
    } else if let Some(s) = text.strip_suffix('s') {
        (s, 1.0)
    } else {
        return Err(format!("not a time: {text:?} (ms or s)"));
    };
    let value: f64 = number.parse().map_err(|_| format!("not a time: {text:?}"))?;
    if value.is_finite() && value >= 0.0 {
        Ok(Duration::from_secs_f64(value * scale))
    } else {
        Err(format!("not a time: {text:?}"))
    }
}

fn parse_loss(text: &str) -> Result<f64, String> {
    let number = text.strip_suffix('%').unwrap_or(text);
    match number.parse::<f64>() {
        Ok(percent) if (0.0..=100.0).contains(&percent) => Ok(percent / 100.0),
        _ => Err(format!("not a loss: {text:?} (0% to 100%)")),
    }
}

fn shape_each(kinds: &[Kind], dirs: &[Dir], change: impl Fn(&mut Shape)) {
    update(|c| {
        for kind in kinds {
            for dir in dirs {
                change(&mut c.shapes[kind.index()][*dir as usize]);
            }
        }
    });
}

fn names(kinds: &[Kind]) -> String {
    if kinds.len() == KINDS.len() {
        "all".into()
    } else {
        kinds.iter().map(|k| k.name()).collect::<Vec<_>>().join(",")
    }
}

/// Runs one command line; the reply (without `ok`/`error`) and what the service must hear.
pub fn run(line: &str) -> Result<(String, Effect), String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some((&verb, rest)) = words.split_first() else { return Err("empty command".into()) };
    let none = Effect::default();
    match verb {
        "rate" | "delay" | "loss" => {
            let kinds = kinds(rest.first().copied())?;
            let (dirs, rest) = directions(rest.get(1..).unwrap_or_default());
            let value = *rest.first().ok_or("a value is missing")?;
            match (verb, value) {
                ("rate", "off") => shape_each(&kinds, &dirs, |s| s.rate = None),
                ("rate", _) => {
                    let rate = parse_rate(value)?;
                    shape_each(&kinds, &dirs, |s| s.rate = Some(rate));
                }
                ("delay", _) => {
                    let delay = if value == "off" { Duration::ZERO } else { parse_time(value)? };
                    let jitter = match rest.get(1..) {
                        Some(["jitter", time]) => parse_time(time)?,
                        Some([]) | None => Duration::ZERO,
                        Some(other) => return Err(format!("unexpected {:?} (jitter <time>)", other.join(" "))),
                    };
                    shape_each(&kinds, &dirs, |s| {
                        s.delay = delay;
                        s.jitter = jitter;
                    });
                }
                _ => {
                    let loss = if value == "off" { 0.0 } else { parse_loss(value)? };
                    shape_each(&kinds, &dirs, |s| s.loss = loss);
                }
            }
            Ok((format!("{verb} {} {}", names(&kinds), rest.join(" ")), none))
        }
        "block" => {
            let kinds = kinds(rest.first().copied())?;
            let close = match rest.get(1..) {
                Some(["close", time]) => parse_time(time)?,
                Some([]) | None => BLOCK_CLOSE,
                Some(other) => return Err(format!("unexpected {:?} (close <time>)", other.join(" "))),
            };
            block(&kinds, close);
            Ok((format!("blocked {}: links end in {} s if still blocked", names(&kinds), close.as_secs_f64()), none))
        }
        "unblock" => {
            let kinds = kinds(rest.first().copied())?;
            update(|c| kinds.iter().for_each(|k| c.blocked[k.index()] = None));
            Ok((format!("unblocked {}", names(&kinds)), none))
        }
        "drop-wifi" => {
            update(|c| c.wifi_dropped = true);
            let closed = close_links(Kind::on_wifi);
            Ok((
                format!("wifi dropped: {closed} LAN and direct Wi-Fi link(s) ended; network change sent"),
                Effect { network_changed: true },
            ))
        }
        "leave-wifi" => {
            update(|c| c.wifi_left = true);
            let closed = close_links(|kind| kind == Kind::Lan);
            Ok((
                format!("left the Wi-Fi network (radio on): {closed} LAN link(s) ended; network change sent"),
                Effect { network_changed: true },
            ))
        }
        "repeat-sighting" => {
            let every = match rest {
                ["off"] => None,
                [time] => Some(parse_time(time)?),
                _ => return Err("repeat-sighting <time>|off".into()),
            };
            super::control::repeat_sighting(every);
            Ok((every.map_or("repeated sighting off".into(), |t| format!("one Bluetooth sighting every {t:?}")), none))
        }
        "flap-status" => {
            let times = match rest {
                ["off"] => None,
                [period, hold] => Some((parse_time(period)?, parse_time(hold)?)),
                _ => return Err("flap-status <period> <hold>|off".into()),
            };
            super::control::flap_status(times);
            let said = times.map_or("status flap off".into(), |(p, h)| format!("status bit flipped for {h:?} every {p:?}"));
            Ok((said, none))
        }
        "rejoin-wifi" => {
            update(|c| c.wifi_left = false);
            Ok(("rejoined the Wi-Fi network; network change sent".into(), Effect { network_changed: true }))
        }
        "restore-wifi" => {
            update(|c| c.wifi_dropped = false);
            Ok(("wifi restored; network change sent".into(), Effect { network_changed: true }))
        }
        "cellular" => {
            let on = match rest {
                ["on"] => true,
                ["off"] => false,
                _ => return Err("cellular on|off".into()),
            };
            let answer = super::control::cellular(on)?;
            update(|c| c.cellular = on);
            Ok((format!("{answer}; network change sent"), Effect { network_changed: true }))
        }
        "vpn-lan" | "lan-elsewhere" => {
            let on = match rest {
                ["on"] => true,
                ["off"] => false,
                _ => return Err(format!("{verb} on|off")),
            };
            update(|c| match verb {
                "vpn-lan" => c.vpn_lan = on,
                _ => c.lan_elsewhere = on,
            });
            Ok((
                format!("{verb} {}; network change sent", if on { "on" } else { "off" }),
                Effect { network_changed: true },
            ))
        }
        "status" => Ok((status(), none)),
        "restore" => {
            let (wifi, cellular) = {
                let c = super::conditions();
                (c.wifi_dropped || c.wifi_left || c.vpn_lan || c.lan_elsewhere, c.cellular)
            };
            if cellular {
                super::control::cellular(false)?;
            }
            update(|c| {
                c.shapes = [[Shape::CLEAR; 2]; 5];
                c.blocked = [None; 5];
                c.wifi_dropped = false;
                c.wifi_left = false;
                c.cellular = false;
                c.vpn_lan = false;
                c.lan_elsewhere = false;
            });
            let changed = wifi || cellular;
            let said = if changed { "; network change sent" } else { "" };
            Ok((format!("restored{said}"), Effect { network_changed: changed }))
        }
        "help" => Ok((
            "rate|delay|loss <kind|all> [up|down|both] <value|off>, delay … [jitter <time>], block <kind> \
             [close <time>], unblock <kind>, drop-wifi, restore-wifi, leave-wifi, rejoin-wifi, cellular on|off, \
             vpn-lan on|off, lan-elsewhere on|off, send <friend> <path>, nearby, request <name>, accept <name>, intent <json>, status, restore"
                .into(),
            none,
        )),
        other => Err(format!("unknown command {other:?} (help)")),
    }
}

/// Blocks `kinds`; after `close`, links of those still blocked by this same block end.
fn block(kinds: &[Kind], close: Duration) {
    let mut number = 0;
    update(|c| {
        c.blocks += 1;
        number = c.blocks;
        kinds.iter().for_each(|k| c.blocked[k.index()] = Some(number));
    });
    let kinds = kinds.to_vec();
    let _ = std::thread::Builder::new().name("szfriends-netsim-block".into()).spawn(move || {
        std::thread::sleep(close);
        let still: Vec<Kind> =
            kinds.into_iter().filter(|k| super::conditions().blocked[k.index()] == Some(number)).collect();
        if !still.is_empty() {
            let closed = close_links(|k| still.contains(&k));
            crate::log!("netsim: {} still blocked after {} s: {closed} link(s) ended", names(&still), close.as_secs());
        }
    });
}

fn describe(shape: &Shape) -> String {
    if shape.is_clear() {
        return "-".into();
    }
    let mut parts = Vec::new();
    if let Some(rate) = shape.rate {
        parts.push(format!("{:.0}kbit", rate * 8.0 / 1e3));
    }
    if !shape.delay.is_zero() || !shape.jitter.is_zero() {
        parts.push(format!("{}ms±{}ms", shape.delay.as_millis(), shape.jitter.as_millis()));
    }
    if shape.loss > 0.0 {
        parts.push(format!("{}%loss", shape.loss * 100.0));
    }
    parts.join(",")
}

/// What this device's own STATUS reads now, as `service/routes/local.rs` reads it (after a dropped Wi-Fi's mask):
/// its Wi-Fi, cable and cellular flags and which network facts it would hash for its friends.
fn local_facts() -> String {
    let platform = crate::nearby::platform::installed().and_then(|platform| platform.route_status());
    let Some(status) = platform.or_else(crate::nearby::netinfo::read) else { return "local=unknown".into() };
    let flag = |on: Option<bool>| match on {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    };
    let network = &status.network;
    format!(
        "local: wifi={} ethernet={} cellular={} validated={} ssid={} lan4={} lan6={}",
        flag(status.wifi),
        flag(status.ethernet),
        flag(status.cellular),
        flag(status.validated),
        flag(Some(network.ssid.is_some())),
        flag(Some(network.lan4.is_some())),
        flag(Some(network.lan6.is_some())),
    )
}

/// One line: Wi-Fi and cellular, what the local STATUS reads, then per kind its conditions each way, its live links
/// and the bytes it carried.
fn status() -> String {
    let facts = local_facts();
    let c = super::conditions();
    let mut out = format!(
        "wifi={} cellular={} {facts}",
        if c.wifi_dropped {
            "dropped"
        } else if c.wifi_left {
            "left"
        } else {
            "up"
        },
        if c.cellular { "on" } else { "off" }
    );
    for kind in KINDS {
        let [up, down] = &c.shapes[kind.index()];
        let blocked = if c.blocked[kind.index()].is_some() { " blocked" } else { "" };
        out.push_str(&format!(
            " | {} up={} down={}{blocked} links={} sent={} received={}",
            kind.name(),
            describe(up),
            describe(down),
            super::live_links(kind),
            super::carried(kind, Dir::Up),
            super::carried(kind, Dir::Down),
        ));
    }
    out
}
