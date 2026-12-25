//! PRESENCE on PING: what one friend's app tells another of its person: how far they read, whether they write, and
//! when they were last here. Always the same size, whatever it says, and nothing in it that both don't share.

/// `bits`.
pub mod bit {
    /// Shares how far they read.
    pub const READ: u8 = 1;
    /// Shares that they write.
    pub const TYPING: u8 = 2;
    /// Shares when they were last here.
    pub const LAST_SEEN: u8 = 4;
    /// Here now.
    pub const ACTIVE: u8 = 8;
    pub const WRITING: u8 = 16;
    /// Recording a voice message.
    pub const RECORDING: u8 = 32;
}

pub const PRESENCE_LENGTH: usize = 18;
const VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presence {
    pub bits: u8,
    /// Nothing is said of the other's messages up to this SENT_AT: they were read while that wasn't shared.
    pub read_from: u64,
    /// Read up to this SENT_AT of the other's own messages, in milliseconds; 0 says nothing.
    pub read_to: u64,
    /// Last here, in milliseconds, whole minutes; 0 says nothing.
    pub last_seen: u64,
}

impl Presence {
    /// An older app would take all up to `read_to` as read, so it hears nothing where there is something to leave out.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![VERSION, self.bits];
        bytes.extend(if self.read_from == 0 { self.read_to } else { 0 }.to_be_bytes());
        bytes.extend(self.last_seen.to_be_bytes());
        bytes
    }

    pub fn span(&self) -> [u8; 16] {
        span(self.read_from, self.read_to)
    }

    /// PRESENCE, and READ_SPAN after it if there was one. `None` for a later version, which says what this one cannot
    /// know.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let [VERSION, bits, rest @ ..] = bytes else { return None };
        let (read_to, rest) = rest.split_at_checked(8)?;
        let (last_seen, rest) = rest.split_at_checked(8)?;
        let whole = (0, u64::from_be_bytes(read_to.try_into().ok()?));
        let (read_from, read_to) = if rest.is_empty() { whole } else { from_span(rest)? };
        Some(Self { bits: *bits, read_from, read_to, last_seen: u64::from_be_bytes(last_seen.try_into().ok()?) })
    }
}

/// READ_SPAN: two SENT_AT in milliseconds; both 0 say nothing.
pub fn span(from: u64, to: u64) -> [u8; 16] {
    (u128::from(from) << 64 | u128::from(to)).to_be_bytes()
}
pub fn from_span(bytes: &[u8]) -> Option<(u64, u64)> {
    let both = u128::from_be_bytes(bytes.try_into().ok()?);
    Some(((both >> 64) as u64, both as u64))
}
