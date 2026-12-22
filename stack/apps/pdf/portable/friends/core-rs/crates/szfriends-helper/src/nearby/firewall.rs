//! Where the nearby listeners may bind (ADR 0015 § 15). On Windows the firewall decides: the helper reads the policy
//! of the current profiles (no elevation, nothing changed) and listens only where it already admits connections, so
//! no firewall prompt ever appears; otherwise it listens nowhere and reaches friends nearby by its own dials. Linux
//! never asks (firewalld and ufw need root, and a blocked port looks like an empty network).
//!
//! The iroh endpoint of Friends protocol 3 (ADR 0028 § 2) is a UDP listener and meets the same rule: on Windows the
//! helper speaks protocol 3 only where a rule admits UDP for it (the installer adds one beside the TCP rule), and its
//! endpoint takes a UDP port only where the network of the moment admits one ([`udp`]).

use std::path::Path;

use szfriends_core::nearby::firewall::Inbound;

use super::listeners::Binding;

/// The firewall facts in `szfriends-core`'s terms, from Windows' policy.
#[cfg(windows)]
pub fn facts(policy: &szfriends_helper_sys::firewall::Policy) -> szfriends_core::nearby::firewall::Facts {
    use szfriends_core::nearby::firewall::{Facts, Profile, Rule};
    let all = [Profile::Domain, Profile::Private, Profile::Public];
    let with = |list: &[(i32, bool)]| -> Vec<Profile> {
        all.iter().copied().filter(|p| list.iter().any(|(bit, on)| *bit == p.bit() && *on)).collect()
    };
    Facts {
        profiles: all.iter().copied().filter(|p| policy.current_profiles & p.bit() != 0).collect(),
        enabled: with(&policy.enabled),
        block_all_inbound: with(&policy.block_all_inbound),
        inbound_rules: policy
            .inbound_rules
            .iter()
            .map(|r| Rule {
                enabled: r.enabled,
                allow: r.allow,
                profiles: r.profiles,
                protocol: r.protocol,
                local_ports: r.local_ports.clone(),
                application: r.application.clone(),
                service: r.service.clone(),
                package: r.package.clone(),
                user: r.user.clone(),
            })
            .collect(),
    }
}

/// The binding for this computer, read again each time the LAN adapter asks (each window, each set-up, each
/// refresh).
pub fn rebind(state_dir: &Path) -> super::lan::Rebind {
    let state_dir = state_dir.to_path_buf();
    Box::new(move || binding(&state_dir))
}

/// The binding for this computer now, and why nobody nearby can connect when it is nowhere.
pub fn binding(state_dir: &Path) -> (Binding, Inbound) {
    let _ = state_dir;
    #[cfg(windows)]
    {
        use szfriends_core::nearby::firewall::{inbound, listen_plan, Listen};
        let program = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        return match szfriends_helper_sys::firewall::policy() {
            Ok(policy) => {
                let facts = facts(&policy);
                match listen_plan(&facts, &program) {
                    Listen::Anywhere => (Binding::Network, Inbound::Open),
                    Listen::Within(ranges) => (Binding::Within(ranges), Inbound::Open),
                    Listen::Nowhere => (Binding::Nowhere, inbound(&facts, &program)),
                }
            }
            Err(error) => {
                crate::log!("firewall policy unreadable, connecting outbound only: {error}");
                (Binding::Nowhere, Inbound::NoRule)
            }
        };
    }
    #[allow(unreachable_code)]
    (Binding::Network, Inbound::Open)
}

/// Friends protocol 3's UDP side on this computer now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Udp {
    /// A rule admits UDP for the helper on some network (or no firewall asks): the helper speaks protocol 3.
    pub speaks: bool,
    /// The ports the iroh endpoint may take on the network of the moment, best first; 0 for any. Empty: none now.
    pub ports: Vec<u16>,
}

/// Where the iroh endpoint may take its UDP port (read without elevation, nothing changed). Everywhere but Windows:
/// any port.
pub fn udp() -> Udp {
    #[cfg(windows)]
    {
        use szfriends_core::nearby::firewall::{listen_plan_on, rule_admits, Listen, Protocol, FRIENDS_PORTS};
        let program = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let policy = match szfriends_helper_sys::firewall::policy() {
            Ok(policy) => policy,
            Err(error) => {
                crate::log!("firewall policy unreadable, no UDP: {error}");
                return Udp { speaks: false, ports: Vec::new() };
            }
        };
        let facts = facts(&policy);
        let ours = FRIENDS_PORTS.0..=FRIENDS_PORTS.1;
        let plan = listen_plan_on(&facts, Protocol::Udp, &program);
        let ports: Vec<u16> = match &plan {
            Listen::Nowhere => Vec::new(),
            // No firewall on: Friends' own ports first (a firewall turned on later admits them with the rule).
            Listen::Anywhere => ours.chain([0]).collect(),
            Listen::Within(ranges) => {
                let within = |port: &u16| ranges.iter().any(|(low, high)| (*low..=*high).contains(port));
                let mut ports: Vec<u16> = ours.filter(within).collect();
                for (low, high) in ranges {
                    for port in (*low..=*high).take(16) {
                        if !ports.contains(&port) {
                            ports.push(port);
                        }
                    }
                }
                ports
            }
        };
        let speaks = plan == Listen::Anywhere || rule_admits(&facts, Protocol::Udp, &program);
        return Udp { speaks, ports };
    }
    #[allow(unreachable_code)]
    Udp { speaks: true, ports: vec![0] }
}

/// Whether the network of the moment still admits UDP on `port` for the helper (Windows; elsewhere always).
pub fn admits_udp(port: u16) -> bool {
    #[cfg(windows)]
    {
        use szfriends_core::nearby::firewall::{may_listen_on, Protocol};
        let program = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        return szfriends_helper_sys::firewall::policy()
            .is_ok_and(|policy| may_listen_on(&facts(&policy), Protocol::Udp, port, &program));
    }
    #[allow(unreachable_code)]
    {
        let _ = port;
        true
    }
}
