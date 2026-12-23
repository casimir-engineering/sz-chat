# Adding a physical packet link to Friends

The Rust helper exports [`service::sealed_radio`](../core-rs/crates/szfriends-helper/src/service/mailbox/radio.rs)
when built with `online`. The feature brings in the existing mailbox envelope code. Sending over this adapter
does not require an Internet connection once friends, device chains and encryption certificates are provisioned.

## Driver boundary

Implement `DatagramLink` for the packet interface. A simple queue for a radio worker looks like this.

```rust
use std::{io, sync::mpsc::SyncSender};
use szfriends_helper::service::sealed_radio::{DatagramLink, SealedDatagram};

struct PacketQueue(SyncSender<Vec<u8>>);

impl DatagramLink for PacketQueue {
    fn mtu(&self) -> usize { 51 }

    fn transmit(&mut self, packet: SealedDatagram<'_>) -> io::Result<()> {
        self.0.try_send(packet.bytes().to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))
    }
}
```

The driver handles scheduling, frequency, power, hardware addressing, local airtime limits, link retries and CRC.
The MTU is the usable packet size after hardware framing. Both endpoints must select the same value from 32
to 1,024 bytes. Budget for the full batch before queueing or use a dedicated bounded worker and backpressure.
A short message to one device needs roughly 1.4 kB before fragmentation. At a 51-byte MTU roughly 40 packets are
needed. Low data rates and duty-cycle restrictions can make even short messages slow. Test actual hardware and
airtime budgets before shipping.

1. In the trusted Friends process, select a queued outgoing text entry. Call `send_message` with the driver,
   store, local identity, entry ID and every current recipient device's signed mailbox certificate.
   Both the profile and the exact device set must match the local Friends chain. A successful return counts
   transmitted fragments. It cannot mark the message delivered.
2. Provision the receive slot or pairing locally. Create one `Receiver::new(sender_root, mtu)` per scheduled
   pairing. The driver receives no root key or conversation ID. Hand incoming packet bytes to `Receiver::ingest`
   in the trusted process, outside database batches.
3. `Intake::Stored` authorizes a UI refresh. `Partial` and `Duplicate` need no new bubble. A lost packet
   prevents publication. A fresh send uses new encryption and the same durable message ID. The normal Friends
   live/host paths still own delivery receipts. Version 1 supports text, with no radio-specific ACK or file path.
4. Re-pair or refresh device chains and certificates over a trusted channel after membership changes. The receiver
   reconstructs the original signed envelope only if it knows the same authorized device roster. An unknown or
   revoked signer, wrong roster, unsupported suite or malformed envelope fails closed.

## Data visible to the link

A packet starts with a 14-byte transport header. Its fields are version 1 (one byte), an eight-byte BLAKE2b tag
of the current randomized batch, the total batch length (three bytes, big endian), and a zero-based fragment
index (two bytes, big endian). The tag detects assembly errors. It confers no trust.

The body is the random 32-byte envelope ID followed by the encrypted key slots, signatures and encrypted record
of a single-record SZME v1 mailbox item. Device labels and the envelope prefix are omitted. The service restores
them by sorting the active device keys lexicographically and inferring the record length. It verifies the unchanged
mailbox header and record signatures and authenticates the content before storing it. Only the service sees user
text, names, stable identifiers, certificates and identity keys. The safe Rust driver API takes a sealed packet
with a private constructor. An untrusted native plugin still needs process isolation to keep it out of app memory.

Packet length, timing, retransmissions, approximate device count and radio-layer addresses can remain observable.
An observer who already knows both parties' public keys and the roster could test a proposed sender against
the signature. The format makes no anonymity or traffic-analysis guarantee. Avoid identifying hardware labels
and user-derived radio addresses. Never log payloads or keys.

Each receiver holds at most four batches of 128 KiB each plus receipt bitmaps. Assemblies expire 30 minutes
after their first fragment on the next ingest. Reordered fragments work. Conflicting duplicates, malformed lengths
and out-of-range indices fail. Limit the total number of pairings and the incoming packet rate in the host,
since an unauthenticated transmitter can occupy these slots or interfere with the channel.

The tests use an in-memory 32-byte link with real Friends identities, databases, device chains and encryption.
Run `cargo test --locked -p szfriends-helper --lib service::mailbox::radio` from `portable/friends/core-rs`.
No LoRa hardware, regulatory settings or mobile radio discovery are configured by this interface.

## Friends over Bluetooth

This is a separate online-capable helper path in [mailbox/mesh.rs](../core-rs/crates/szfriends-helper/src/service/mailbox/mesh.rs). It can run without an Internet connection. A live Bluetooth link between trusted Friends sessions must already exist at each hop. Version negotiation requires IK, minor 4 and both sides advertising CAPABILITY_RADIO_RELAY. A public discovery connection is ineligible. Ordinary calls and call media are ineligible.

* A random request ID binds a short-lived reverse route to a destination device. Each relay bounds the remaining distance and fan-out, filters repeat probes, and only accepts the return path through an offered neighbor. Each native endpoint applies its own policy. Connection loss expires the path. The outbox owns retries.
* The selected recipient returns a signed mailbox certificate. The sender checks current device membership, packs the ordinary Friends frame and optional picture with fast block compression when it saves bytes, then seals it for the selected device. Radio forwarding never needs the plaintext. There is no second mailbox on an intermediary.
* Body frames carry a seal ID, total size, exact offset and at most 4096 ciphertext bytes. Three pieces may be outstanding. Cumulative credit controls the next window. Transit queues are bounded in RAM. A full queue or lost link cannot produce a delivery receipt.
* The receiver rechecks the sender and local device, opens and verifies the ordinary mailbox envelope, and applies normal history and file acceptance rules. The sender requires a signed receipt bound to that request, item and result from each currently authorized destination before completing relay delivery. Disabling forwarding drops volatile routes. A sender process restart may cause a new attempt, deduplicated by item ID.
* Control and data frames travel inside the authenticated channel. Intermediate peers see routing metadata including device public keys, timing, lengths and the declared picture size. They do not need decryption keys for the item. A reported hop count depends on participating peers and can be incomplete. Message Info stores only a transport class, a bounded hop count when known and a forwarding flag. Debug mode never adds fields to radio frames or retains node details.

The shared settings use set_mesh with optional fields friends, bitchat, hops (1–7), picture_kib (0–256), budget_kib_hour (16–16384) and debug. The discovery and hourly limits are separate from hosted mailbox storage. There is no periodic keepalive for this feature. New routes wait while the media engine is busy.

## BitChat forwarding

[BitChat's packet encoder](https://github.com/permissionlesstech/bitchat/blob/7f70a62b58d64a605f830c9ebd60ade38e7c4a8f/localPackages/BitFoundation/Sources/BitFoundation/BinaryProtocol.swift) and its [group envelope](https://github.com/permissionlesstech/bitchat/blob/7f70a62b58d64a605f830c9ebd60ade38e7c4a8f/bitchat/Services/Groups/GroupProtocol.swift) define the packet fixtures. The relay admits a subset of versions 1 and 2, preserves ciphertext and padding, and reduces TTL. It does not decrypt, authenticate opaque payloads as an endpoint, originate BitChat text, or translate between protocols. The helper rejects stale or duplicate frames, unsupported flags, plain text types, malformed lengths, calls and unknown types. A malicious sender could mislabel arbitrary bytes. Do not use a BitChat type code as proof of origin or encryption.

## Future links

A LoRa driver could implement DatagramLink directly. An adapter for [Reticulum](https://reticulum.network/manual/interfaces.html) would use a Reticulum destination and its negotiated payload capacity. Map addresses in the adapter, keep receipt verification in Friends, and enforce the underlying link's airtime and energy limits before queuing. Reticulum's network path may include several physical links. Record only the hops the driver can observe. Neither adapter ships in this build.

Run the following from portable/friends/core-rs to check packet handling and three isolated helper instances over simulated L2CAP.

```sh
cargo test --locked -p szfriends-helper --lib service::mesh
cargo test --locked -p szfriends-helper --test radio_mesh
```
