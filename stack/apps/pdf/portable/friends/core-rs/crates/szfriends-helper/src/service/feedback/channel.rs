//! The channel SZ Chat's builds write to: what `feedback/channel.py` prints for the app. Both empty: no feedback. A test
//! build names another with SZCHAT_FEEDBACK_HOST and SZCHAT_FEEDBACK_KEY in its build environment.

/// The relay's https origin.
pub const HOST: &str = "https://friends.meerkat.orgabots.com";
/// The channel's public key, base64url.
pub const KEY: &str = "irAE7gha609pPviEMKrZY-usf9yKN059Ews-lo1as3Q";
