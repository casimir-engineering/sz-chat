//! macOS (ADR 0028 § 1, stage 1a): the Objective-C helper's lock, socket, peer checks, signing policy and Keychain
//! item, so this helper serves the apps' C client unchanged; and (stage 1d) the lifecycle pieces only a Mac helper
//! has: stepping aside when an update removes its app or its clients' checks stall. The Apple calls are `szfriends-helper-sys::macos`'s
//! (Objective-C glue); the rules are here.

pub mod ipc;
pub mod keystore;
pub mod nearby;
mod radio;
pub mod signing;
pub mod step_aside;
mod streams;
