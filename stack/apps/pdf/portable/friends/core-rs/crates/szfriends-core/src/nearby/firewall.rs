//! Whether the desktop helper listens for nearby connections (ADR 0015 § 15). Nothing in Friends may cause a firewall
//! prompt: on Windows, Defender Firewall prompts the first time a program listens on a network address, and on a
//! standard account dismissing that prompt leaves block rules behind. So the helper listens only when the firewall of
//! the current profile already admits it, read without elevation; otherwise every nearby route works outbound first
//! (whoever finds the other dials) and the Nearby page says so in one line. The same holds for UDP (Friends protocol
//! 3's iroh endpoint, ADR 0028 § 2): it takes a UDP port only where a rule admits UDP. Pure: the facts are the
//! platform's.

/// A Windows firewall profile (`NET_FW_PROFILE2_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Domain,
    Private,
    Public,
}

impl Profile {
    /// The `NET_FW_PROFILE2_*` bit.
    pub fn bit(self) -> i32 {
        match self {
            Self::Domain => 0x1,
            Self::Private => 0x2,
            Self::Public => 0x4,
        }
    }
}

/// What a listener takes: a TCP port (the nearby listeners) or a UDP port (the iroh endpoint).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    /// The `NET_FW_IP_PROTOCOL_*` number.
    pub fn number(self) -> i32 {
        match self {
            Self::Tcp => 6,
            Self::Udp => 17,
        }
    }

    fn netsh(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }
}

/// One inbound rule as `INetFwRule` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub enabled: bool,
    /// `true` for Allow.
    pub allow: bool,
    /// `NET_FW_PROFILE2_*` bits; `0x7fffffff` for all.
    pub profiles: i32,
    /// `NET_FW_IP_PROTOCOL_*`: 6 TCP, 17 UDP, 256 any.
    pub protocol: i32,
    /// "*", or a list such as "5353,49152-49160"; empty means any.
    pub local_ports: String,
    /// The program the rule is for, or empty for any.
    pub application: String,
    /// The service the rule is for: empty for any process; anything else (a name, or "*" for every service) covers
    /// services only, never the helper.
    pub service: String,
    /// The app package (an AppContainer) or user the rule is scoped to: either set, it is not the helper's.
    pub package: String,
    pub user: String,
}

/// What the helper learnt about the firewall of the profile in force now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The current profiles (several on a computer with networks of different kinds).
    pub profiles: Vec<Profile>,
    /// Profiles whose firewall is on.
    pub enabled: Vec<Profile>,
    /// Profiles that block all inbound traffic whatever the rules say.
    pub block_all_inbound: Vec<Profile>,
    pub inbound_rules: Vec<Rule>,
}

fn port_listed(list: &str, port: u16) -> bool {
    let list = list.trim();
    if list.is_empty() || list == "*" {
        return true;
    }
    list.split(',').map(str::trim).any(|item| match item.split_once('-') {
        Some((low, high)) => match (low.trim().parse::<u16>(), high.trim().parse::<u16>()) {
            (Ok(low), Ok(high)) => (low..=high).contains(&port),
            _ => false,
        },
        None => item.parse::<u16>() == Ok(port),
    })
}

fn same_program(rule: &str, program: &str) -> bool {
    let rule = rule.trim();
    rule.is_empty() || rule.eq_ignore_ascii_case(program)
}

/// The ports the Windows installer's rules open for people nearby, TCP and UDP, on private and domain networks only
/// ([`RULE_NAME`]): the hidden listener moves within them, and the iroh endpoint takes one of them. A per-user install
/// can add no rule by itself, so the installer asks Windows once (an administrator's confirmation) and the Nearby page
/// offers the same step later.
pub const FRIENDS_PORTS: (u16, u16) = (48_250, 48_257);
/// The installer's rule, by the name Windows Defender Firewall lists it under.
pub const RULE_NAME: &str = "Shenzhen Friends (people nearby)";

/// The `netsh` arguments that add the installer's TCP rule: inbound TCP on [`FRIENDS_PORTS`], from the local subnet,
/// on private and domain networks, for any program (each helper build runs from a copy of its own, so a rule naming
/// one path would not outlive an update).
pub fn rule_arguments() -> String {
    protocol_rule_arguments(Protocol::Tcp)
}

/// The `netsh` arguments that add the installer's rule for `protocol`: the TCP rule's scope, for that protocol. The
/// UDP rule has the same name, so one `delete rule` removes both.
pub fn protocol_rule_arguments(protocol: Protocol) -> String {
    format!(
        "advfirewall firewall add rule name=\"{RULE_NAME}\" dir=in action=allow protocol={} localport={}-{} \
         remoteip=localsubnet profile=private,domain",
        protocol.netsh(),
        FRIENDS_PORTS.0,
        FRIENDS_PORTS.1
    )
}

/// The `netsh` arguments that remove the installer's rules (both protocols).
pub fn delete_arguments() -> String {
    format!("advfirewall firewall delete rule name=\"{RULE_NAME}\"")
}

/// Why nobody nearby can connect to this computer, when the helper does not listen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inbound {
    /// It listens: people nearby connect.
    #[default]
    Open,
    /// No rule admits Friends: the installer's step was declined or never ran.
    NoRule,
    /// A rule admits Friends on private networks, and this network is public.
    PublicNetwork,
    /// The firewall is set to block every incoming connection on this network.
    BlockedAll,
    /// An enabled Block rule covers Friends (Windows applies it over any Allow rule).
    BlockRule,
}

fn covers(rule: &Rule, protocol: Protocol, profile: Profile, port: u16, program: &str) -> bool {
    rule.enabled
        && rule.profiles & profile.bit() != 0
        && (rule.protocol == protocol.number() || rule.protocol == 256)
        && port_listed(&rule.local_ports, port)
        && same_program(&rule.application, program)
        && rule.service.trim().is_empty()
        && rule.package.trim().is_empty()
        && rule.user.trim().is_empty()
}

/// `true` when listening on `port` from `program` meets no prompt and no block: every current profile's firewall is
/// off, or admits the port by an enabled Allow rule for TCP that names this program or none, and no enabled Block
/// rule covers it (Windows lets a Block rule win). A profile that blocks all inbound traffic admits nothing.
pub fn may_listen(facts: &Facts, port: u16, program: &str) -> bool {
    may_listen_on(facts, Protocol::Tcp, port, program)
}

/// As [`may_listen`], for a port of `protocol`.
pub fn may_listen_on(facts: &Facts, protocol: Protocol, port: u16, program: &str) -> bool {
    if facts.profiles.is_empty() {
        return false; // nothing known: fail closed (no prompt)
    }
    facts.profiles.iter().all(|profile| {
        if !facts.enabled.contains(profile) {
            return true;
        }
        if facts.block_all_inbound.contains(profile) {
            return false;
        }
        let rules = || facts.inbound_rules.iter().filter(|rule| covers(rule, protocol, *profile, port, program));
        rules().any(|rule| rule.allow) && !rules().any(|rule| !rule.allow)
    })
}

/// Why `program` cannot listen, for the Nearby page's line; [`Inbound::Open`] when [`listen_plan`] lets it.
pub fn inbound(facts: &Facts, program: &str) -> Inbound {
    if listen_plan(facts, program) != Listen::Nowhere {
        return Inbound::Open;
    }
    let on: Vec<Profile> = facts.profiles.iter().copied().filter(|p| facts.enabled.contains(p)).collect();
    if on.iter().any(|p| facts.block_all_inbound.contains(p)) {
        return Inbound::BlockedAll;
    }
    let port = FRIENDS_PORTS.0;
    let blocking =
        |p: Profile| facts.inbound_rules.iter().any(|r| !r.allow && covers(r, Protocol::Tcp, p, port, program));
    if on.iter().any(|p| blocking(*p)) {
        return Inbound::BlockRule;
    }
    let private_allows =
        facts.inbound_rules.iter().any(|r| r.allow && covers(r, Protocol::Tcp, Profile::Private, port, program));
    if on.contains(&Profile::Public) && private_allows {
        return Inbound::PublicNetwork;
    }
    Inbound::NoRule
}

/// Where the helper may listen (the hidden listener moves to a fresh port every window, ADR 0004 Review amendments,
/// 3): anywhere, within the port ranges the rules admit (a fixed-port rule from a per-machine install keeps one port),
/// or nowhere, when it connects outbound only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listen {
    Anywhere,
    Within(Vec<(u16, u16)>),
    Nowhere,
}

fn ranges(list: &str) -> Vec<(u16, u16)> {
    let list = list.trim();
    if list.is_empty() || list == "*" {
        return vec![(1, u16::MAX)];
    }
    list.split(',')
        .filter_map(|item| match item.trim().split_once('-') {
            Some((low, high)) => Some((low.trim().parse().ok()?, high.trim().parse().ok()?)),
            None => item.trim().parse().ok().map(|port| (port, port)),
        })
        .filter(|(low, high)| low <= high)
        .collect()
}

/// The listen plan for `program` from the firewall facts (see [`may_listen`] for what admits a port).
pub fn listen_plan(facts: &Facts, program: &str) -> Listen {
    listen_plan_on(facts, Protocol::Tcp, program)
}

/// As [`listen_plan`], for ports of `protocol`.
pub fn listen_plan_on(facts: &Facts, protocol: Protocol, program: &str) -> Listen {
    if facts.profiles.is_empty() {
        return Listen::Nowhere;
    }
    if facts.profiles.iter().all(|p| !facts.enabled.contains(p)) {
        return Listen::Anywhere;
    }
    // A rule's range counts when its ports pass for every current profile: checked port by port up to 4,096 ports,
    // at both ends beyond that (such wide ranges come from rules for any port).
    let mut admitted: Vec<(u16, u16)> = Vec::new();
    for rule in &facts.inbound_rules {
        if rule.protocol != protocol.number() && rule.protocol != 256 {
            continue;
        }
        for (low, high) in ranges(&rule.local_ports) {
            let span = u32::from(high) - u32::from(low);
            let all = if span <= 4096 {
                (low..=high).all(|port| may_listen_on(facts, protocol, port, program))
            } else {
                may_listen_on(facts, protocol, low, program) && may_listen_on(facts, protocol, high, program)
            };
            if all && !admitted.contains(&(low, high)) {
                admitted.push((low, high));
            }
        }
    }
    if admitted.is_empty() {
        Listen::Nowhere
    } else {
        Listen::Within(admitted)
    }
}

/// Whether a rule admits `protocol` for `program` on some network, whatever the current one: an enabled Allow rule for
/// that protocol (or any), for this program or any, not scoped to a service, package or user. On Windows the helper
/// speaks protocol 3 only where the installer's UDP rule (or another such) exists; whether its endpoint runs on the
/// network of the moment is [`listen_plan_on`]'s.
pub fn rule_admits(facts: &Facts, protocol: Protocol, program: &str) -> bool {
    let all = [Profile::Domain, Profile::Private, Profile::Public];
    facts.inbound_rules.iter().any(|rule| {
        rule.allow
            && all.iter().any(|p| ranges(&rule.local_ports).iter().any(|r| covers(rule, protocol, *p, r.0, program)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_plans() {
        assert_eq!(listen_plan(&facts(&[], vec![]), HELPER), Listen::Anywhere);
        assert_eq!(listen_plan(&facts(&[Profile::Private], vec![]), HELPER), Listen::Nowhere);
        let fixed = facts(&[Profile::Private], vec![rule(0x2, "47810"), rule(0x4, "9000")]);
        assert_eq!(listen_plan(&fixed, HELPER), Listen::Within(vec![(47_810, 47_810)]));
    }

    fn rule(profiles: i32, ports: &str) -> Rule {
        Rule {
            enabled: true,
            allow: true,
            profiles,
            protocol: 6,
            local_ports: ports.into(),
            application: String::new(),
            service: String::new(),
            package: String::new(),
            user: String::new(),
        }
    }

    fn facts(enabled: &[Profile], rules: Vec<Rule>) -> Facts {
        Facts {
            profiles: vec![Profile::Private],
            enabled: enabled.to_vec(),
            block_all_inbound: Vec::new(),
            inbound_rules: rules,
        }
    }

    const HELPER: &str = r"C:\Users\a\AppData\Local\Shenzhen Friends\helper\1\szfriends-helper.exe";

    #[test]
    fn profile_off_listens() {
        assert!(may_listen(&facts(&[], vec![]), 47_810, HELPER));
    }

    #[test]
    fn rule_present_listens() {
        assert!(may_listen(&facts(&[Profile::Private], vec![rule(0x2, "47810")]), 47_810, HELPER));
        assert!(may_listen(&facts(&[Profile::Private], vec![rule(0x7fff_ffff, "47000-48000")]), 47_810, HELPER));
    }

    #[test]
    fn disabled_rule_does_not() {
        let mut off = rule(0x2, "47810");
        off.enabled = false;
        assert!(!may_listen(&facts(&[Profile::Private], vec![off]), 47_810, HELPER));
        let mut block = rule(0x2, "47810");
        block.allow = false;
        assert!(!may_listen(&facts(&[Profile::Private], vec![block]), 47_810, HELPER));
    }

    #[test]
    fn other_profile_or_port_or_program_does_not() {
        assert!(!may_listen(&facts(&[Profile::Private], vec![rule(0x4, "47810")]), 47_810, HELPER));
        assert!(!may_listen(&facts(&[Profile::Private], vec![rule(0x2, "47811,5000-5010")]), 47_810, HELPER));
        let mut other = rule(0x2, "*");
        other.application = r"C:\Program Files\Other\other.exe".into();
        assert!(!may_listen(&facts(&[Profile::Private], vec![other]), 47_810, HELPER));
        let mut udp = rule(0x2, "*");
        udp.protocol = 17;
        assert!(!may_listen(&facts(&[Profile::Private], vec![udp]), 47_810, HELPER));
        for service in ["*", "Dnscache"] {
            let mut services = rule(0x2, "*");
            services.service = service.into();
            assert!(!may_listen(&facts(&[Profile::Private], vec![services]), 47_810, HELPER), "{service}");
        }
        // A Store app's rule admits that app package alone (the VM's Microsoft Store, Teams, Game Bar...).
        let mut package = rule(0x7, "");
        package.protocol = 256;
        package.package = "S-1-15-2-1609473798-1231923017-684268153".into();
        assert!(!may_listen(&facts(&[Profile::Private], vec![package]), 47_810, HELPER));
    }

    #[test]
    fn block_all_inbound_and_unknown_fail_closed() {
        let mut blocked = facts(&[Profile::Private], vec![rule(0x2, "*")]);
        blocked.block_all_inbound = vec![Profile::Private];
        assert!(!may_listen(&blocked, 47_810, HELPER));
        let unknown = Facts { profiles: vec![], enabled: vec![], block_all_inbound: vec![], inbound_rules: vec![] };
        assert!(!may_listen(&unknown, 47_810, HELPER));
    }

    #[test]
    fn a_block_rule_wins_over_an_allow_rule() {
        let mut block = rule(0x2, "48250-48257");
        block.allow = false;
        let both = facts(&[Profile::Private], vec![rule(0x2, "48250-48257"), block]);
        assert!(!may_listen(&both, 48_250, HELPER));
        assert_eq!(listen_plan(&both, HELPER), Listen::Nowhere);
        assert_eq!(inbound(&both, HELPER), Inbound::BlockRule);
    }

    #[test]
    fn why_nobody_nearby_can_connect() {
        let ours = || rule(0x3, &format!("{}-{}", FRIENDS_PORTS.0, FRIENDS_PORTS.1));
        assert_eq!(inbound(&facts(&[Profile::Private], vec![]), HELPER), Inbound::NoRule);
        assert_eq!(inbound(&facts(&[Profile::Private], vec![ours()]), HELPER), Inbound::Open);
        assert_eq!(listen_plan(&facts(&[Profile::Private], vec![ours()]), HELPER), Listen::Within(vec![FRIENDS_PORTS]));
        let mut public = facts(&[Profile::Public], vec![ours()]);
        public.profiles = vec![Profile::Public];
        assert_eq!(inbound(&public, HELPER), Inbound::PublicNetwork);
        public.inbound_rules.clear();
        assert_eq!(inbound(&public, HELPER), Inbound::NoRule);
        let mut shields = facts(&[Profile::Private], vec![ours()]);
        shields.block_all_inbound = vec![Profile::Private];
        assert_eq!(inbound(&shields, HELPER), Inbound::BlockedAll);
        assert!(rule_arguments().contains("localport=48250-48257"));
        assert!(rule_arguments().contains("profile=private,domain"));
    }

    #[test]
    fn every_current_profile_must_admit() {
        let mut two = facts(&[Profile::Private, Profile::Public], vec![rule(0x2, "*")]);
        two.profiles = vec![Profile::Private, Profile::Public];
        assert!(!may_listen(&two, 47_810, HELPER));
        two.inbound_rules.push(rule(0x4, "*"));
        assert!(may_listen(&two, 47_810, HELPER));
    }
}
