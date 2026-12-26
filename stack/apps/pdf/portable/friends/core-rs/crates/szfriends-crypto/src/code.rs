//! Comparison codes (ADR 0001 § Comparison codes): commit-then-reveal over the session's handshake hash, so neither
//! side, nor anyone between them, can grind the six digits. The responder commits to its nonce, the initiator reveals
//! its own, then the responder reveals and the initiator checks the commitment.

use subtle::ConstantTimeEq;

const COMMIT_LABEL: &[u8] = b"SZFriends code commit v1";
const CODE_LABEL: &[u8] = b"SZFriends code v1";
pub const NONCE_LEN: usize = 32;

/// `BLAKE2b-256("SZFriends code commit v1" || h || responder_nonce)`.
pub fn commitment(handshake_hash: &[u8], responder_nonce: &[u8]) -> [u8; 32] {
    crate::blake2b::<32>(None, &[COMMIT_LABEL, handshake_hash, responder_nonce])
}

/// Whether a revealed nonce matches the commitment received earlier, in constant time.
pub fn commitment_matches(commitment_received: &[u8], handshake_hash: &[u8], responder_nonce: &[u8]) -> bool {
    commitment_received.len() == 32
        && bool::from(commitment(handshake_hash, responder_nonce).ct_eq(commitment_received))
}

/// First 8 bytes of `BLAKE2b-256("SZFriends code v1" || h || initiator_nonce || responder_nonce)` as a big-endian
/// integer mod 1,000,000, as six ASCII digits. Presentation groups them for display.
pub fn comparison_code(handshake_hash: &[u8], initiator_nonce: &[u8], responder_nonce: &[u8]) -> String {
    let digest = crate::blake2b::<32>(None, &[CODE_LABEL, handshake_hash, initiator_nonce, responder_nonce]);
    let value = u64::from_be_bytes(digest[..8].try_into().expect("8 bytes"));
    format!("{:06}", value % 1_000_000)
}

const NUMBER_LABEL: &[u8] = b"SZFriends comparison number v1";
/// How often a person's half is hashed: what one try costs somebody looking for a key with the same digits.
const NUMBER_ROUNDS: usize = 4096;

/// One person's half of the comparison number: 20 digits from the two keys they are reached with, their identity and
/// their connection (static) key. Four groups of five, each 8 bytes of the last digest mod 100,000.
fn person_digits(identity: &[u8; 32], connection: &[u8; 32]) -> String {
    let mut digest = crate::blake2b::<32>(None, &[NUMBER_LABEL, identity, connection]);
    for _ in 1..NUMBER_ROUNDS {
        digest = crate::blake2b::<32>(None, &[NUMBER_LABEL, &digest, identity, connection]);
    }
    let group = |part: &[u8]| u64::from_be_bytes(part.try_into().expect("8 bytes")) % 100_000;
    digest.chunks_exact(8).map(|part| format!("{:05}", group(part))).collect()
}

/// The 40 digits two friends compare (ADR 0001 § Comparison number): both halves, the smaller identity key's first, so
/// both sides get the same. It depends on nothing but the keys in use, so it needs no connection and no agreement;
/// it is long because, unlike the six digits, somebody may try keys against it at leisure. Two halves rather than one
/// digest over all four keys: a key that fits must then equal one given person's digits. `None` for one identity.
pub fn comparison_number(one: (&[u8; 32], &[u8; 32]), other: (&[u8; 32], &[u8; 32])) -> Option<String> {
    let (first, second) = match one.0.cmp(other.0) {
        std::cmp::Ordering::Less => (one, other),
        std::cmp::Ordering::Greater => (other, one),
        std::cmp::Ordering::Equal => return None,
    };
    Some(person_digits(first.0, first.1) + &person_digits(second.0, second.1))
}

/// One person as others reach them: identity key, then the connection key of their first device.
pub type PersonKeys = [u8; 64];

/// What a contact code carries of the person who shows it.
pub fn contact_digest(shower: &PersonKeys) -> [u8; 32] {
    crate::blake2b::<32>(None, &[b"SZFriends contact code v1", shower])
}

/// What the scanner's device tells the shower's: it saw `secret` on the screen, and these are the two people it knows.
pub fn scan_proof(secret: &[u8; 16], scanner: &PersonKeys, shower: &PersonKeys) -> [u8; 32] {
    crate::blake2b::<32>(None, &[b"SZFriends contact scan v1", secret, scanner, shower])
}

/// One round of comparing words (ADR 0001 § Words), the same bytes on both sides: the connection's handshake hash, both
/// people with the smaller identity key first, and both rounds' numbers in that order.
#[derive(Clone, Copy)]
pub struct WordsRound<'a> {
    pub handshake_hash: &'a [u8; 64],
    pub people: [&'a PersonKeys; 2],
    pub rounds: [&'a [u8; 16]; 2],
}

impl WordsRound<'_> {
    fn hash(&self, label: &[u8], first: &[u8], second: &[u8]) -> [u8; 32] {
        let ([a, b], [ra, rb]) = (self.people, self.rounds);
        crate::blake2b::<32>(None, &[label, self.handshake_hash, a, b, ra, rb, first, second])
    }

    /// The second person's word on their nonce, before they know the first one's.
    pub fn commitment(&self, second_nonce: &[u8; 32]) -> [u8; 32] {
        self.hash(b"SZFriends words commit v1", second_nonce, &[])
    }

    pub fn commitment_matches(&self, commitment_received: &[u8; 32], second_nonce: &[u8; 32]) -> bool {
        self.commitment(second_nonce).ct_eq(commitment_received).into()
    }

    /// Three of 64: 18 bits, enough only because of the commitment.
    pub fn words(&self, first_nonce: &[u8; 32], second_nonce: &[u8; 32]) -> [usize; 3] {
        let digest = self.hash(b"SZFriends words v1", first_nonce, second_nonce);
        let bits = u32::from_be_bytes([0, digest[0], digest[1], digest[2]]) >> 6;
        [12, 6, 0].map(|at| (bits >> at & 63) as usize)
    }
}
