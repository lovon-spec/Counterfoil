# Decision log

Decisions that depart from, or settle an open point in, the project primer.
Newest last. Each entry says who decided and why, so it can be revisited.

## D1. Committee sizes (owner, 2026-12-03)

- Public ledger (M0 to M4): `n = 3f + 1`. Development `n = 4`, target `n = 7`.
- Private layer (M5 onward): `n = 4f + 1`. Development `n = 5`, target `n = 9`.

Why: consensus is specified for partial synchrony, but BGW-style sharing and
MPC are synchronous protocols. Under delay, a slow honest validator is treated
as faulty and the complaint step publishes its share, so privacy would depend
on timing. Perfectly secure sharing that tolerates delay needs `n >= 4f + 1`.
With `4f + 1` validators, `3f + 1` shares can be awaited and `f` wrong ones
among them corrected.

## D2. Static corruption in v1 (owner, 2026-12-03)

The mobile adversary is out of scope for v1. The model is: at most `f`
validators are ever compromised between full re-key ceremonies.

Why: a compromised validator's unused pads with every peer and client are
known to the attacker, and refreshing Shamir shares does not change that.
Recovering such a validator means physically re-keying it with everyone.
Share refresh stays as hygiene; it is not a recovery mechanism.

## D3. Fields (proposed and implemented, not yet confirmed by the owner)

- Authentication: GF(2^127 - 1).
- Sharing and MPC: GF(2^61 - 1), amounts limited to 56 bits.

Why: Mersenne primes give simple branch-free reduction without carry-less
multiply hardware. The smaller MPC field halves pad use per multiplication,
and perfect-security protocols lose nothing from it. Any statistical check
added later must account for the 2^-61 soundness per repetition.

## D4. MAC definition (implemented)

`hash_k(m) = b_1 k^L + ... + b_L k`, with `b_1` the byte length and the rest
15-byte chunks. No `k^0` term: with one, shifting that block and the tag
together forges with certainty. The primer's formula left the lower index
open.

## D5. Channel behaviour (implemented)

- Sequence numbers strictly increase; there is no reorder window. A reordering
  adversary can also drop, so nothing is lost, and the receiver keeps no
  window state.
- Failed verifications never close a channel. They are counted, and past a
  threshold (default 2^40) the receiver asks for a hash-key rotation. This
  replaces the primer's "fail closed on MAC failures above threshold", which
  would let any network attacker cut a link by injecting garbage.
- Stored keys and masks are never zero, so an erased slot cannot pass for key
  material. Cost: each mask is 2^-127 from uniform.
- A restarting sender skips one extra chunk of sequence numbers so that it
  lands beyond its receiver's durable ceiling. Both ends must use the same
  `seq_chunk`.
- The opening hello of a connection is the one frame sent before the peer
  has proven anything. It is reused, at the cost of a single mask, until a
  frame from the peer is accepted, so opening connections cannot drain a pad.
- A key rotation is requested only while a spare key exists, and a request
  that cannot be met is ignored. `needs_key_rotation` then stays raised: the
  relationship has to be re-keyed. The failure count is kept in memory only,
  so a restart forgets it.
- Sixteen or more zero bytes of encryption pad are treated as an erased
  region and refused, as zero keys and masks already were.
- Erasures reach the medium with the next cursor update, at most a chunk
  later, or at once with `flush`. After a restart the receiver syncs its
  first erasure immediately, because that one covers what a power loss may
  have undone.
- Pad files are created owner-only, synced before use, and locked while open.

Known limits of the blocking `Session` in `transport.rs`: it sets no
deadlines and `send` does not read, so a silent peer can hold a channel and
two ends sending large volumes at once can block each other. It is a test
and tooling layer; the validator's network layer will replace it.

## D6. Test randomness is isolated by the crate graph (implemented)

The deterministic RNG lives in `itl-testkit`, which release crates may name
only under `[dev-dependencies]`. `ci/check-release-graph.sh` enforces it, and
also rejects any dependency not on its allowlist. A cargo feature flag cannot
give this guarantee, because features can be enabled in release builds.

## D7. Scope of v1 (owner, 2026-12-03)

v1 is the public ledger (M0 to M4) plus public contracts. The private layer
(Shamir-shared state, MPC) comes later. The MPC field stays GF(2^61 - 1) for
now and is revisited at the start of M5.

## D8. Economics (owner, 2026-12-03)

A native unit, with transaction fees paid to validators, designed into M4. A
wrapped-token bridge is a later module.

## D9. Consensus protocol (proposed and implemented, 2026-12-03)

Simple-IT (arXiv 2606.14404), non-speculative, over Bracha reliable broadcast
with pairwise fingerprints in place of digests. The comparison with TetraBFT
and Generic Simplex / 1/3-VA, the protocol, and the fingerprint argument are
in `docs/consensus.md`; the safety properties are model-checked in `spec/`.

Why: its consensus messages name rounds, never content, so the absence of a
collision-resistant hash is confined to reliable broadcast. It costs one
message delay over the optimum, which is not this system's bottleneck.

## D10. Ledger rules (proposed and implemented, 2026-12-05)

Design in `docs/ledger.md`. The choices that are not forced:

- A validator vouches for an operation by putting it, or a reference to it,
  in a block it proposes. No separate attestation messages.
- Authorization quorum `q = 2f + 1`; a client treats a notice as final after
  `f + 1` matching ones. Both are the primer's defaults.
- The fee is split equally among the `q` validators that vouched, with the
  remainder to the first. There is a minimum fee and no fee market.
- An operation that fails on execution still uses up its nonce, and pays its
  fee if the balance covers it.
- A proposal without a quorum after `16 n` rounds is dropped.

## D11. Native escrow with a pluggable arbitrator (owner, 2026-12-08)

v1 includes a small native escrow and bond mechanism in the ledger, ahead of
contracts (M6). Requests to the ledger are a fixed set of five operations:
`Transfer`, `OpenEscrow`, `ReleaseEscrow`, `RefundEscrow`, `ResolveEscrow`.
Rules and rationale are in `docs/ledger.md`.

Why: with deniable MACs and one-time pads, a dispute with a custodian cannot
be resolved by mathematics. The ledger can hold money under an arbitrator
and stay agnostic about who that is; the arbitrator is an ordinary account,
which later can belong to a contract acting as a court.

Fixed by the owner: the authorization and nonce rules are unchanged; escrow
ids are `(depositor, nonce)`, with no hash; `expires_at_round == 0` is an
indefinite bond the depositor cannot withdraw; balances plus open escrows
equal the genesis supply at every step.

Chosen in implementation, open to change:

- The depositor may not also be the beneficiary or the arbitrator. The
  beneficiary and the arbitrator may coincide.
- Escrow operations are judged at execution, so a refused one, even a
  nonsensical one, uses its nonce and pays its fee. Malformed transfers are
  still kept out of the log, as before.
- A depositor may open a timed escrow whose expiry round has already passed;
  it can then be reclaimed at once.

## D12. README and licence (owner, 2026-12-08)

`README.md` is written by the owner and is not edited by tooling; human-facing
documents stay hand-written. Files under `docs/` are engineering notes. The
project is under the MIT licence.

## D13. Network layer (owner scope, 2026-12-08; details chosen in implementation)

`crates/node` runs validators and clients over real TCP with pads on disk.
Design and measurements are in `docs/network.md`. Choices made while
building it, open to change:

- `Echo` and `Ready` are always encrypted, as are blocks (`Init`,
  `Content`), requests and notices. `Pull`, `Commit`, `Raise` and `Accept`
  carry only a round number and are authenticated without encryption. The
  codec decides and the receiver enforces it.
- The reliable link is built on the pad `Channel`, not on the blocking
  `Session`, which cannot read while it writes.
- An idle leader waits before proposing an empty block (`idle_delay_ms`).
  An idle committee still spends pad on every round.
- Consensus state below 256 rounds under the delivered log is pruned.
- A restarted validator reconnects and catches up from persisted state and
  checkpoints (see D14).

## D14. Validator persistence, checkpoints and state transfer (implemented)

Design in `docs/network.md`. Choices made in implementation, open to change:

- Durable state lives under `<root>/validator-<i>/state/`: a write-ahead
  consensus round fence (`fence.rec`, double-buffered `DurableRecord`) and
  two alternating CRC32-checked snapshots (`snapshot.0`, `snapshot.1`).
- Before sending any safety-relevant consensus message (`Init`, `Echo`,
  `Ready`, `Commit`, `Raise`, `Accept`) for a round at or beyond the fence,
  the fence advances durably by `FENCE_CHUNK = 32` rounds. After a crash,
  consensus stays muted through the fence so the validator cannot equivocate.
  On clean shutdown, active uncommitted rounds are saved in the snapshot and
  the fence is marked clean so even a full-committee restart resumes without
  stalling.
- Every validator takes a canonical checkpoint at the first committed round
  in each bucket of `CHECKPOINT_INTERVAL = 32` rounds (keeping the last 4),
  driven by `Output::Committed` from consensus. Because every honest
  validator observes the same committed chain and `Ledger::encode_snapshot`
  is canonical, honest validators produce byte-identical checkpoints.
- Catch-up uses `MSG_STATE` (`Query`, `Offer`, `Pull`, `Data`) without
  cryptographic hashes: peers reply to `Query` with pairwise fingerprints
  (`Offer`, encrypted); the lagging validator pulls full bytes (`Data`,
  encrypted) from *one* peer once `f + 1` peers offer the same `(round,
  height)` and accepts it only if at least `f + 1` offering peers' pairwise
  fingerprints match and the snapshot passes ledger/supply validation. On
  mismatch or timeout it pulls the next offering peer.

## Open

- Client inputs through validator-generated masks instead of client-dealt VSS.
  Needed from M5.
- Storage medium for pads. Overwriting does not erase on flash or on
  copy-on-write file systems; production pads need media that write in place.
- Authorization quorum `q`, receipt threshold, epoch length, key delivery.
