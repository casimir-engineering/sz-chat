//! The signing policy of a team-signed helper (ADR 0002 § Peer checks; `SZFriendsEnvironmentPolicy.m`,
//! `SZFriendsPeerCheck.m`): a helper signed by a team obeys no `SZFRIENDS_*` variable, since another process
//! running as the person could set them for its next launch and move the identity into a plaintext file of its
//! choosing; and it admits only clients signed by its own team. Ad hoc and unsigned builds (development, tests)
//! keep the overrides and check the uid alone.

use std::sync::OnceLock;

/// The team this helper is signed by, read once: any non-empty team counts as signed (fail closed).
fn own_team() -> Option<&'static str> {
    static TEAM: OnceLock<Option<String>> = OnceLock::new();
    TEAM.get_or_init(szfriends_helper_sys::macos::own_team).as_deref()
}

/// Whether this build honours `SZFRIENDS_*` overrides: only when no team signed it.
pub fn overrides_allowed() -> bool {
    own_team().is_none()
}

/// Apple Team IDs are ten capitals and digits; anything else never reaches a requirement string.
pub fn team_is_valid(team: &str) -> bool {
    team.len() == 10 && team.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The team every client must be signed by: this helper's own, when it is a valid one (`SZFriendsOwnTeamIdentifier`);
/// `None` for ad hoc and unsigned builds, which check the uid only.
pub fn peer_team() -> Option<String> {
    own_team().filter(|team| team_is_valid(team)).map(str::to_owned)
}

/// `anchor apple generic and certificate leaf[subject.OU] = "<team>"` (`SZFriendsPeerRequirementForTeam`).
pub fn requirement(team: &str) -> String {
    format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\"")
}

static DROPPED: OnceLock<Vec<String>> = OnceLock::new();

/// In a team-signed build, removes every `SZFRIENDS_*` variable from this process's environment, so nothing that
/// reads the environment later sees one. Call first in `main`, before any thread starts.
pub fn drop_overrides_if_signed() {
    let mut dropped = Vec::new();
    if !overrides_allowed() {
        dropped = std::env::vars_os()
            .filter_map(|(name, _)| name.into_string().ok())
            .filter(|name| name.starts_with("SZFRIENDS_"))
            .collect();
        for name in &dropped {
            std::env::remove_var(name);
        }
    }
    let _ = DROPPED.set(dropped);
}

/// The variables [`drop_overrides_if_signed`] removed, for the log.
pub fn dropped() -> &'static [String] {
    DROPPED.get().map_or(&[], Vec::as_slice)
}
