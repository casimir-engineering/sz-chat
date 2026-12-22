//! Windows: Friends' firewall rules (TCP for the nearby listeners, UDP for protocol 3's iroh endpoint), added from
//! Nearby's Allow on Private Networks when the installer's step was declined or never ran (a per-user install cannot
//! add them without an administrator's yes). The rules and their arguments are `szfriends-core`'s
//! ([`szfriends_core::nearby::firewall::protocol_rule_arguments`]), the same the installer uses.

/// Asks Windows once to put Friends' rules in place (User Account Control shows the Windows Command Processor, from
/// Microsoft, running `netsh`): any earlier rule of that name goes, then both are added. Whether they were added.
pub fn allow_nearby(owner: isize) -> bool {
    use szfriends_core::nearby::firewall::{delete_arguments, protocol_rule_arguments, Protocol};
    let commands = [delete_arguments(), protocol_rule_arguments(Protocol::Tcp), protocol_rule_arguments(Protocol::Udp)];
    match szfriends_helper::windows::firewall::netsh_elevated_all(&commands, owner) {
        Ok(added) => {
            crate::link::log(if added {
                "Friends' firewall rules were added"
            } else {
                "Friends' firewall rules were not added (declined, or netsh failed)"
            });
            added
        }
        Err(error) => {
            crate::link::log(&format!("could not ask for Friends' firewall rules: {error}"));
            false
        }
    }
}
