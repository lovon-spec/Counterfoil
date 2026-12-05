# Counterfoil

A permissioned ledger whose security rests on no computational hardness
assumption. It uses no ciphers, no cryptographic hashes, no signatures and no
key exchange in any security path. Every guarantee holds against an adversary
with unlimited computing power, as long as at most `f` of `n >= 3f + 1`
validators are corrupt and the shared key material stays secret.

The price is paid in key material. Every pair of parties shares pads of true
random bytes, delivered out of band, and every message consumes some. The
system is federated and cannot be trustless, open-membership or publicly
verifiable.

The name: a counterfoil is the half of a cheque or receipt you keep. Two
parties each hold a matching half, and that match is the proof.

## Status

| Milestone | State |
|---|---|
| M0 Simulator | done |
| M1 Primitives: fields, one-time pad, Wegman-Carter MAC, Shamir, entropy | done |
| M2 Pad store, authenticated channel, session over TCP | done |
| M3 Consensus in the simulator, TLA+ models | done; network layer open |
| M4 Public ledger with fees | in progress |

## Layout

| Path | What |
|---|---|
| `crates/primitives` | Information-theoretic primitives |
| `crates/pad` | Pad store with write-ahead cursors, channel, session |
| `crates/consensus` | Signature-free BFT consensus (Simple-IT with pairwise fingerprints) |
| `crates/sim` | Deterministic network simulator, test only |
| `crates/testkit` | Deterministic test randomness, never linked into a release crate |
| `spec/` | TLA+ models and their runner |
| `docs/` | Decision log and design notes |

The crates keep the prefix `itl-` (information-theoretic ledger).

## Checks

```
cargo test --workspace
cargo clippy --workspace --all-targets
./ci/check-release-graph.sh     # no test-only or unlisted crate in a release crate
./spec/check.sh                 # TLC model checking; needs Java and tla2tools.jar
```
