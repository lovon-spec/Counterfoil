# Consensus (M3)

## Choice: Simple-IT with Bracha reliable broadcast, non-speculative

Candidates read: TetraBFT (Yu, Losa, Wang, arXiv 2405.02615), Simple-IT (Yu,
Villacis, Losa, Xiang, Wang, arXiv 2606.14404), and "Simple and Fast
Signature-Free Blockchain Consensus" (Losa, Wang, Xiang, Yu, arXiv 2609.32985,
called Generic Simplex / 1/3-VA below). All three assume `n >= 3f + 1`,
authenticated channels and partial synchrony, and send O(n^2) messages per view.

| | TetraBFT | Simple-IT (Bracha) | Generic Simplex + 1/3-VA |
|---|---|---|---|
| Good-case commit | 5 delays | 4 delays | 3 delays (optimal) |
| View timeout | 9Δ | 5Δ in the paper, 7Δ here | 7Δ (6Δ variant) |
| What votes name | values | round numbers only | values, in four message types |
| Blocks per view | one decided | at most one deliverable | several may be prepared |
| Multi-shot protocol | informal sketch | fully specified | fully specified |
| Storage | constant | grows with rounds | grows with views |
| Lost messages before GST | tolerated | not tolerated | not tolerated |
| Evidence | TLA+ (single-shot), PODC 2024 | two implementations, 50-node testbed | preprint, proofs only |

Why Simple-IT. This system has no collision-resistant hash, so every place a
protocol compares or names a value is a place that needs special machinery. In
Simple-IT the consensus logic never compares content: a round has at most one
proposal that can be delivered, parents are named by round number, and commit
votes and timeout flags carry only a round number. Content agreement is
confined to reliable broadcast, which is exactly where pairwise fingerprints
fit. In 1/3-VA, values appear in Vote, Commit, Candidate and Ready, a view may
prepare several blocks, and blocks name parents by hash, so identity would have
to be rebuilt throughout. TetraBFT's pipelined protocol is only sketched and
its safety rules are the most intricate of the three.

Cost of the choice: one message delay more than the optimum, and state that
grows with the number of rounds (see Open points). Latency is not this
system's bottleneck. The outer structure (rounds, safe parents, disabling) is
shared with Generic Simplex, so 1/3-VA can replace the inner protocol later.

## The protocol as implemented

`n >= 3f + 1` parties. Rounds are numbered from 1; round 0 is genesis. The
leader of round `r` is party `(r - 1) mod n`. A quorum is `n - f` parties.

### Round logic (per party)

State: `curr` (starts at 1); per round `proposal[r]` (a parent round and a
block, set when reliable broadcast delivers), `safe[r]`, `disabled[r]`,
`committed[r]`; for the current round `voted` and `timed_out`.

`SafeParent(r, r')` holds when `0 <= r' < r`, `safe[r']`, and every round
strictly between `r'` and `r` is disabled. `safe[0]` is true.

1. **Enter round r.** Set `curr = r`, clear `voted` and `timed_out`, start the
   round timer (more than `7Δ`, see Timing below). If leader, propose.
2. **Propose.** Take the highest `r'` with `SafeParent(curr, r')`, pick a
   block, and reliably broadcast `(curr, r', block)`.
3. **Mark safe.** When `proposal[r] = (r', b)` and `SafeParent(r, r')`, set
   `safe[r]`.
4. **Vote.** When `safe[curr]`, not `timed_out`, not `voted`: send
   `Commit(curr)` to all, set `voted`.
5. **Timeout.** When the timer of `curr` fires and not `voted`: raise the
   timeout flag of `curr`, set `timed_out`.
6. **Disable.** When the timeout flag of `r` is confirmed, set `disabled[r]`.
7. **Commit.** On `Commit(r)` from `n - f` parties, set `committed[r]`.
8. **Deliver.** When `committed[r]` and `safe[r]`: output, in order, the
   blocks on the parent chain from genesis to `r` not yet output.
9. **Advance.** When `safe[curr]` and (`voted` or `timed_out`), or when
   `disabled[curr]`: enter `curr + 1`.

Reliable broadcast and reliable notification run for every round regardless of
`curr`.

The safety core: a correct party never sends both `Commit(r)` and the timeout
flag of `r`. A confirmed flag implies `n - 2f` correct parties raised it, a
commit needs `n - f` votes, and with `n > 3f` these sets share a correct
party. So no round is both committed and disabled, and the safe-parent rule
keeps committed rounds on one chain.

### Reliable notification (timeout flag of round r)

1. Raising: broadcast `Raise(r)`.
2. On `Raise(r)` from `n - f` parties: broadcast `Accept(r)`.
3. On `Accept(r)` from `f + 1` parties, if not yet sent: broadcast `Accept(r)`.
4. On `Accept(r)` from `2f + 1` parties: confirm.

### Reliable broadcast with pairwise fingerprints

Bracha's protocol echoes the whole message, or its digest. Here it echoes a
fingerprint that only the two ends of a channel can compute.

**Fingerprint.** Every pair of validators `{i, j}` shares a secret key
`k_ij`, a uniform element of GF(2^127 - 1). The fingerprint of content `c`
between them is the polynomial hash of `mac.rs` under `k_ij`, 16 bytes.
Content is the canonical encoding of `(round, parent round, block)`.

**Rules for round r at party j.** `known` is the set of contents `j` holds for
`r`. A fingerprint received from `i` *supports* content `c` when it equals the
fingerprint of `c` under `k_ij`. Only the first Echo and the first Ready from
each party count.

1. Leader: send `Init(r, c)` to all.
2. On the first `Init(r, c)` from the leader: add `c` to `known`, send
   `Echo(r, fp_jk(c))` to each `k`.
3. When some `c` in `known` has `ceil((n + f + 1) / 2)` supporting Echoes or
   `f + 1` supporting Readies, and no Ready was sent: send `Ready(r, fp_jk(c))`
   to each `k`.
4. When some `c` in `known` has `2f + 1` supporting Readies: deliver `c`.
5. **Pull.** When `f + 1` Readies support nothing in `known`: send `Pull(r)`
   to `f + 1` of their senders. That is enough: one of them is correct, and
   all correct parties send Ready for the same content.
6. On `Pull(r)` from `k`, having sent a Ready for `c`: send `Content(r, c)`.
7. On the first `Content(r, c)` from a pulled party `i`: if `i`'s Ready
   supports `c`, add `c` to `known`. Later answers from `i` are ignored; `i`
   knows the pair's key and could otherwise supply any number of contents
   under one fingerprint.

Rule 5 exists because a Byzantine leader can withhold the content from some
parties. If any correct party delivers, `f + 1` correct parties sent Ready, so
a party without the content sees `f + 1` unmatched Readies, pulls, and gets a
verified copy from a correct one.

**Why this is sound without a hash.** The standard argument needs only that a
correct party never counts support for content the sender did not mean. A
Byzantine party, the leader included, does not know `k_ij` for a correct pair,
so for two different contents it chooses, their fingerprints under `k_ij`
collide with probability at most `L / p`, where `L` is the block count of the
longer content. Each failed attempt rules out at most `L` keys, exactly as
with forgeries against the MAC. Fingerprints travel in encrypted frames, so
the network learns nothing about `k_ij` from them. Counting mismatches per
pair and rotating the key past a threshold, as for MAC failures, is not
implemented yet. Note that an equivocating leader can cause mismatches
between correct pairs at will, so the count bounds the adversary's attempts;
it is not evidence against either end of the pair.

**Pad cost.** Echo and Ready each carry 16 bytes, encrypted: 16 bytes of
encryption pad plus the frame's 16-byte mask. Commit, Raise and Accept carry
only a round number. The block travels once from the leader to each party,
and again on a pull: up to `f + 1` extra copies for a party whose Init is
withheld, or merely arrives after `f + 1` Readies.

**Timing.** Plain Bracha broadcast reaches everyone two delays after the
first correct delivery. With a pull it takes four (Ready, Pull, Content,
Ready). The paper's round timer of `(3 + 2)Δ` therefore becomes `(3 + 4)Δ`:
it must exceed `7Δ`, or a correct leader's block can be orphaned after a
Byzantine leader withholds content from some parties.

## Formal model

Three TLA+ modules in `spec/`, checked with TLC (`spec/check.sh`):

- `SimpleIT.tla`: the round logic over abstract reliable broadcast and
  notification. Invariants: a correct party never both votes and times out
  in a round; no round is both committed and disabled; committed rounds lie
  on one chain; a committed round is an ancestor of every later safe round
  (Lemma 3 of the paper).
- `FingerprintRBC.tla`: the broadcast above, with fingerprint equality
  modelled as content equality. Agreement, integrity, and totality and
  validity as liveness properties.
- `ReliableNotification.tla`: a confirmed flag was raised by at least
  `n - 2f` correct parties.

The round-logic model assumes exactly what the other two establish. All
three treat timers as fully asynchronous and let the Byzantine parties add
`f` to any count for any receiver.

Bounds checked exhaustively: `n = 4, f = 1` throughout (and `n = 7, f = 2`
for notification); two rounds for the round logic, under every placement of
the Byzantine leader. Two rounds already contain the dangerous case: round 2
building on genesis while round 1 commits. Three rounds with the Byzantine
party leading round 2 were also exhausted (41 million states); the other
three-round placements and four rounds have not been run to completion. See
`spec/README.md`.
Negative controls (a committee of three, and two Byzantine parties against
thresholds built for one) are reported as violations, as they must be.

## Measurements in the simulator

Good case (all correct, fixed message delay), from
`crates/consensus/tests/simple_it.rs`:

| | n = 4 | n = 7 |
|---|---|---|
| Commit latency | 4 delays | 4 delays |
| Interval between proposals | 3 delays | 3 delays |
| Messages per round | 39 | 132 |
| Pad per round, control messages | 1,284 bytes | 4,494 bytes |
| Pad per round, block of `B` bytes | 3 x (33 + B) | 6 x (33 + B) |

Control messages are Echo, Ready and Commit between every ordered pair. The
pad figures assume one frame per message with every body encrypted; batching
the messages a party sends to the same peer at the same moment would save
masks. At 1,000 transactions of 100 bytes per second and one block per
second, block dissemination (about 600 KB per second at n = 7) dwarfs the
control traffic (about 4.5 KB per second).

Under faults, 330 randomized runs with up to `f` Byzantine parties (silent,
equivocating with and without withholding, or sending random protocol
messages), random GST and delays: total order held in every run, and every
correct party delivered blocks from correct leaders within 30 round timeouts
of GST. With one Byzantine party too many, the same checker reports a split
log in every run. `tests/adversarial.rs` adds scripted attacks found in
review: withholding content so that others must pull, sending Ready to one
party only, flooding future rounds, and answering a pull more than once.

## Pruning

A party keeps full state for every round from `floor` upward and nothing
below it, where

    floor = min(last delivered round, current round) - 256

and never moves down. Messages for rounds below `floor` are ignored, so they
cannot bring pruned state back.

Why nothing below the delivered round `L` is needed for this party's own
decisions:

- A proposal is safe only if every round between its parent and itself is
  disabled. Round `L` is committed, and a committed round is never disabled,
  so no proposal with a parent below `L` can ever become safe here. Safety
  checks therefore read `safe[L]` and the disabled flags above `L` only.
- Delivery walks parent links from a newly committed round down to `L`, and
  stops there.
- Everything this party owed others for old rounds (its Echo, Ready, Commit,
  Raise and Accept) was sent when the round was live. The link layer
  retransmits until acknowledged, so no state is needed to send it again.

What old state is still good for, and why 256 rounds are kept: answering a
`Pull` from a party that was not given a block. A party that has fallen
behind works through old rounds one by one and may have to pull their
contents. Inside the window it can. A party more than 256 rounds behind
cannot rely on that and needs state transfer, which does not exist yet; the
4096-round limit on messages for future rounds already implies the same.

The window is counted from the minimum of the delivered and the current
round, so a party never prunes a round it has not itself passed.

## Idle rounds

Rounds run whether or not anyone has anything to say, and every round costs
pad. A leader with nothing to propose can be told to wait before proposing
an empty block (`set_idle_delay`), which caps an idle committee at one round
per delay. The round timeout must exceed the delay plus seven message
delays. A leader with something to propose never waits.

## Open points

- **State growth and catch-up.** Old rounds are pruned (see Pruning), which
  bounds memory, and `itl-node` now takes deterministic checkpoints every
  32 rounds (`Output::Committed` crosses a bucket boundary) and transfers
  them using pairwise fingerprints (`docs/network.md`). A lagging or
  restarted party installs a checkpoint verified by `f + 1` peers via
  `Node::install_checkpoint`, keeping buffered rounds above it and staying
  muted through its durable round fence (`Node::set_muted_through`) after a
  crash so it cannot equivocate.
- **Lost messages.** The protocol assumes every message between correct
  parties arrives. The link layer in `crates/node` provides that with
  numbering, acknowledgements and resending (`docs/network.md`). Across a
  clean shutdown a validator persists its active uncommitted rounds and
  re-emits its already-decided messages on restart; across a crash it
  catches up by checkpoint.
- **Fingerprint keys** are stored with the pads (`fp.key`). They have no
  rotation path yet.
- **Block validity** is not checked in M3; blocks are opaque bytes. A
  Byzantine leader can propose a block that was already delivered and it is
  delivered again; the paper skips repeats, which needs a record of every
  delivered block. Removing duplicates is left to execution (M4).
