# Friends offline envelope v1

This Rust crate seals one plaintext stream for a trusted device snapshot. Device owners authenticate their mailbox public keys with the existing Friends Ed25519 identity. The client must validate every device against the locally trusted account chain, check revocations and reject incomplete snapshots. The untrusted host cannot establish device membership by serving certificates. The client must validate the sender's membership too.

## Wire contract

All integers are big endian. Suite 1 pins [hpke 0.15.3](https://docs.rs/hpke/0.15.3/hpke/) in base mode with XWingRejectNonContrib (ML-KEM-768 and X25519), HKDF-SHA256 and ChaCha20-Poly1305. [ML-KEM is standardized](https://csrc.nist.gov/pubs/fips/203/final). The [post-quantum extension](https://datatracker.ietf.org/doc/draft-ietf-hpke-pq/) to [HPKE](https://www.rfc-editor.org/rfc/rfc9180.html) is a draft. Revisit interoperability before a dependency upgrade. New incompatible algorithms require a new suite. Unrecognized versions, suites and missing certificates fail closed.

* Certificate (1,286 bytes) carries ASCII SZMC, version byte 1, suite byte 1, 1,216-byte HPKE public key and the 64-byte device signature over all preceding bytes. To derive the key pair, expand HKDF-SHA256 over the full canonical SZFI v1 secret with no salt and info `SZFriends mailbox X-Wing v1` to 32 bytes, then call the KEM's DeriveKeyPair. Preserve this derivation for pending mail when changing identity storage.
* Prefix (15 bytes) carries ASCII SZME, version byte 1, suite byte 1, u64 plaintext length, then a u8 device count (1–64). The external context consists of the sender device key, recipient account key, random item ID (32 bytes each) and prefix.
* Each slot carries device public key (32 bytes), HPKE encapsulation (1,120 bytes) and wrapped random 32-byte content key plus 16-byte tag. HPKE info is `SZFriends mailbox content key v1`. AAD is the external context concatenated with this device public key. Devices must be distinct.
* The header signature immediately follows the last slot. It signs the external context and all slots in wire order. Let H be SHA-256 over exactly those signed bytes excluding the domain and signature.
* Records cover consecutive plaintext slices of 65,536 bytes except the final slice, which may be shorter. Empty items carry no records. ChaCha20-Poly1305 uses the item's random content key with nonce four zero bytes and u64 record index starting at zero, and H as AAD. Each ciphertext and tag is followed by the sender's Ed25519 signature on SHA-256(H || nonce || ciphertext || tag). This authenticates the original sender even to recipients sharing the same content key. Extra or missing bytes fail validation.
* The three domain strings are defined in `szfriends-identity/src/identity.rs`. Use a fresh random item ID and seal once for each item. Upload retries should transmit the original ciphertext. A receiver must deduplicate item IDs durably per sender, place plaintext only in a private temporary file, remove failed partial output and acknowledge only after successful verification and durable storage.

## Limits

The relay learns routing metadata, device keys, length and timing. This layer does not pad records, guarantee availability or prove relay deletion. The long-lived recipient secret does not provide forward secrecy after device compromise. Revocation prevents future addressing and cannot recall a copied envelope. Ed25519 signatures and live Friends handshakes remain classical. This design needs independent review before production use.

Run `cargo test --locked -p szfriends-mailbox-crypto -p szfriends-identity` in core-rs.
