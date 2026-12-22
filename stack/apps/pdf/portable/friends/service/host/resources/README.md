# Host resources the helper bundles

`FRIENDS_HOST_RESOURCES` in `../host.mk` lists these for the helper bundle's Resources.

| File | What |
|---|---|
| `pinned-keys.json` | The host-list signing keys the helper pins: primary and backup public keys (ADR 0005) |
| `bootstrap-hosts.json` | The signed list the helper starts from and never goes below: `wss://friends.meerkat.orgabots.com/v1` |

The deployment uses the existing main-hk host key and pinned public signing keys. Signed list v4 includes main-hk's TURN endpoints, its original iroh relay and an additional stateless iroh relay at https://friends-iroh.numberslabs.com/. The modern client reads both `iroh_relay` and `iroh_relays`. Older clients can keep using the first.

Before packaging, verify the envelope with `friends-hostlist release-check` in the server package. Keep the Rust and native resources byte-identical. Sign an increasing version when changing the relay set. Keep private keys outside the source tree. A transport relay does not hold any mailbox secrets.
