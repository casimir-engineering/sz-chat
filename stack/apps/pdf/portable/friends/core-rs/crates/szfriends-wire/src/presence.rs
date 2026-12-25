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
    /// Read up to this SENT_AT of the other's own messages, in milliseconds; 0 says nothing.
    pub read_to: u64,
    /// Last here, in milliseconds, whole minutes; 0 says nothing.
    pub last_seen: u64,
}

impl Presence {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![VERSION, self.bits];
        bytes.extend(self.read_to.to_be_bytes());
        bytes.extend(self.last_seen.to_be_bytes());
        bytes
    }

    /// `None` for a later version, which says what this one cannot know.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let [VERSION, bits, rest @ ..] = bytes else { return None };
        let (read_to, last_seen) = rest.split_at_checked(8)?;
        Some(Self {
            bits: *bits,
            read_to: u64::from_be_bytes(read_to.try_into().ok()?),
            last_seen: u64::from_be_bytes(last_seen.try_into().ok()?),
        })
    }
}
