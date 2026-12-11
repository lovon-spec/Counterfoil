# The network layer and the processes (M4)

Engineering notes for `crates/node`. Standard library only: `std::net`
sockets and `std::thread`, no async runtime, no external crate.

## Shape

A validator is a set of threads in one process:

- **One driver thread** owns the consensus node and the ledger and handles
  one event at a time: a message from a peer, a request from a client, a
  timer. Their logic is the same single-threaded state machine as in the
  simulator.
- **One link per peer validator and per client**, each with a reading
  thread and a writing thread.
- **One accepting thread** on the listening socket.

A client is a link to every validator and a thread that counts matching
notices.

Among validators the lower id dials the higher. Clients always dial. The
accepting side reads the first frame of a new connection, takes the sender
id from its header to pick the link, and hands the connection over; the
link's handshake then checks the claim against that party's pad.

Key material and durable state live under one directory (`deploy`):

    <root>/validator-<i>/peer-<j>/      pads and fp.key shared with validator j
    <root>/validator-<i>/client-<a>/    pads shared with the client of account a
    <root>/validator-<i>/state/         durable round fence and ledger snapshots
    <root>/client-<a>/validator-<i>/    the client's copy

`fp.key` is the pair's fingerprint key for reliable broadcast: one nonzero
field element, the same at both ends, created with the pads, wiped from
memory on drop. It is not consumed; rotating it is not implemented.

## What is on the wire

Every channel frame is authenticated with a Wegman-Carter MAC under a
one-time mask (16 bytes of pad). A frame's body is either encrypted with
one-time pad, byte for byte, or sent in the clear. Inside the body:

| Channel type | Body |
|---|---|
| consensus | 4-byte link number, then the consensus message |
| request | 4-byte link number, then one ledger operation |
| notice | 4-byte link number, then one notice |
| state | 4-byte link number, then one state-transfer message |
| sync | 32 bytes of link bookkeeping, in the clear |

All encodings are fixed-width little-endian with explicit lengths. Decoders
check every bound and refuse trailing bytes.

**Which messages are encrypted** is decided by the codec, not by the
sender, and enforced at the receiver: a message that had to be encrypted
and arrives in the clear is refused and counted.

| Message | Encrypted | Why |
|---|---|---|
| `Echo`, `Ready` | always | They carry pairwise fingerprints. Seen in the clear, a fingerprint would leak information about the pair's key. |
| `Init`, `Content` | yes, in v1 | They carry blocks. Ledger contents stay off the wire, at one pad byte per block byte and recipient. |
| `Pull`, `Commit`, `Raise`, `Accept` | no | A round number and nothing else. Authenticated only, which saves 13 bytes of pad each. |
| `StateMsg::Offer`, `StateMsg::Data` | always | `Offer` carries a pairwise fingerprint; `Data` carries a ledger snapshot. |
| `StateMsg::Query`, `StateMsg::Pull` | no | A round number and nothing else. Authenticated only. |
| client requests, notices | always | An account's operations and receipts are its own business. |

Leaving blocks in the clear would save pad on a public ledger, since
validators see everything anyway; it would also show the whole ledger to
anyone on the path. v1 keeps them encrypted, as the primer asks.

## Reliable links

Consensus assumes a message between two correct parties is never lost for
good. TCP does not give that across a broken connection, and the pad
channel refuses anything older than its newest frame. The link closes the
gap:

- Each message gets a number, per link and direction, sent with it.
- The receiver delivers in order, exactly once, and reports the next number
  it expects in a `sync` frame: when a connection starts, after every 64
  messages, and after 25 ms of quiet.
- The sender keeps a message until it is acknowledged. After a reconnect it
  sends again only what was not, each time under a fresh frame with a new
  mask and new pad. Acknowledged messages are dropped and never resent.
- The dialing side reconnects for as long as the link lives. Each new
  connection starts with the pad channel's hello exchange, which also
  brings the two ends' pad positions back in step.

A party that restarts loses its numbering, so each incarnation has an epoch.
A `sync` carries the sender's epoch and the peer's epoch as the sender knows
it; numbers in it count only if it names the receiver's current epoch. When
a peer appears with a new epoch, both directions start from zero and what
is still held is sent again. Delivery is exactly-once while both ends stay
up, and at-least-once across a receiver's restart.

One thread per link seals and writes, in that order, so frames reach the
socket in mask order. Another reads. A slow peer therefore cannot stall its
own acknowledgements, and two ends sending large volumes at each other
cannot block each other. The link sits on the pad `Channel` directly: the
blocking `Session` in `itl-pad` cannot read while it writes.

Up to 100,000 unacknowledged messages are held for a peer that is away;
beyond that the oldest are given up, and the peer is told so on return.
While a peer is disconnected, consensus messages for rounds already pruned
locally (`< floor`) are also dropped from the front of its outbox so pad is
not wasted re-sending dead history when it returns.

## Persistence, checkpoints and state transfer

Each validator persists its non-secret state under `<root>/validator-<i>/state/`:

- **`fence.rec`**: a double-buffered `DurableRecord` holding `[round_fence, clean]`.
  Before sending any safety-relevant consensus message (`Init`, `Echo`,
  `Ready`, `Commit`, `Raise`, `Accept`) for a round `>= round_fence`, the
  fence is durably advanced by 32 rounds (`FENCE_CHUNK`). After an unclean
  crash (`clean == 0`), consensus stays muted through `round_fence` so it can
  never equivocate on any round it may have touched before dying.
- **`snapshot.0` / `snapshot.1`**: two alternating CRC32-checked files storing
  `last_delivered_round`, `height`, the canonical ledger snapshot (accounts,
  nonces, open escrows, pending candidates and authorized operations), the
  validator's accepted client requests (preserving the one-request-per-nonce
  rule across restarts), and the last 4 checkpoints. Each save writes to the
  older slot and calls `sync_all`, so a torn write leaves the previous intact
  snapshot untouched. On clean shutdown, active uncommitted consensus rounds
  are included and `[max_acted_round, 1]` is committed to `fence.rec` so even
  a full-committee restart resumes cleanly.

**Checkpoints and catch-up without hashes.** Every validator takes a
checkpoint at the first committed round in each bucket of 32 rounds
(`CHECKPOINT_INTERVAL`) and keeps the last 4 (`RETAIN_CHECKPOINTS`). Because
Simple-IT delivers the same committed round sequence to every honest
validator and `Ledger::encode_snapshot` is canonical, all honest validators
produce byte-identical checkpoints.

When a validator sees peer traffic ahead of its delivered log:

1. It broadcasts `StateMsg::Query { after_round }` (authenticated only).
2. Each peer replies with encrypted `StateMsg::Offer { round, height, fp }`
   for every retained checkpoint above `after_round`, where `fp` is the
   pairwise polynomial fingerprint under their shared `fp.key`.
3. Once at least `f + 1` distinct peers offer the same `(round, height)`, the
   lagging validator sends `StateMsg::Pull { round }` to *one* offering peer.
4. When `StateMsg::Data { round, height, data }` arrives, the validator
   verifies that `data` matches the pairwise fingerprints offered by at least
   `f + 1` distinct peers (guaranteeing at least one honest peer vouches for
   those exact bytes) and decodes cleanly into a valid ledger conserving the
   genesis supply. If the pulled peer sends bogus data or times out, the next
   offering peer is pulled instead.
5. On verification, the ledger is replaced, the snapshot is persisted, and
   consensus jumps to `round` via `Node::install_checkpoint`, retaining any
   buffered messages for rounds above `round` and rejoining active consensus.

## Pad cost, measured

Four validators and their clients on localhost TCP, pads in files, from
`crates/node/tests/tcp.rs`. Figures are sums over every party's sending
side.

| What | Pad |
|---|---|
| One round with nothing to say | about 1,590 bytes |
| The payer's side of a payment (the request to four validators) | 212 bytes: 64 of masks, 148 of encryption pad |
| A payment, start to finality, including the 4 to 5 rounds it rode in | 6,800 to 8,200 bytes |
| A bond opened, a refused refund and a ruling, including 11 to 12 rounds | 20,800 to 21,900 bytes |

Where an idle round's 1,590 bytes go: three `Init` frames (41 bytes each),
twelve `Echo` and twelve `Ready` (45 each, of which 29 are encryption pad),
twelve `Commit` (16 each, masks only), and about a dozen `sync` frames.

What a payment adds on top of the rounds it rides in, by construction: the
request (212), the 34-byte entry in three leaders' blocks sent to three
peers each (306), a receipt and a credit notice from each of four
validators (500), and a few `sync` frames on the client links: roughly
1,100 bytes. The test's own estimate, which subtracts idle rounds measured
separately, came out lower (300 to 500 bytes) and is not reliable to better
than that.

So at this committee size the rounds dominate, not the payments. A payment
was final 58 to 85 ms after the request in these runs.

**Idle cost.** Rounds run whether or not anyone has anything to say. The
tests use an idle delay of 40 ms, which is about 40 KB of pad per second
for the committee. A deployment would set it much higher: at one round per
second, an idle four-validator committee spends about 140 MB of pad a day.
A way to stop rounds entirely while idle does not exist yet.

## Faults, tested

`crates/node/tests/tcp.rs` and `tests/link.rs` watch every frame every
party seals and fail if a mask or a pad byte is ever used twice.

- Every connection of one validator is cut while a payment is in flight:
  links reconnect, the payment settles.
- One validator is stopped: the other three are a quorum and payments
  settle, more slowly, because the rounds it should have led time out.
- It is started again from its pads and state on disk: its channels resume
  beyond everything its first life used, all its links come back, it catches
  up via fingerprint-verified checkpoints to the exact ledger state (balances
  and open escrows), and it participates in a quorum after another validator
  is stopped.
- A simulated crash (dirty write-ahead fence) recovers via muted checkpoint
  catch-up with open escrows intact, and a full four-validator committee
  shuts down cleanly, restarts from disk and settles further operations.
- On a single link cut five times under load, every message arrived exactly
  once and in order, and 144 of 4,100 had to be sent a second time.

## Limits

- **No deadlines beyond the handshake and writes** (5 seconds each). A peer
  that goes silent without closing its connection is not detected by the
  link; consensus timers cover the consequences.
- **Fingerprint keys do not rotate**, and mismatches are not counted.
- **The idle cost** above.
- **Separate processes exist only on one machine so far.** The tests here
  run all parties as threads of one process over real sockets;
  `counterfoil-validator` runs a validator as its own process, and the demo
  starts four of them on localhost (`docs/demo.md`).
