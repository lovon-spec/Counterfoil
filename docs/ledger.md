# The public ledger (M4)

Engineering notes. Status: the state machine, the validator logic around it
and client confirmation exist and run end to end in the simulator on top of
the real consensus protocol. What M4 still needs is listed at the end.

## Operations

An account asks the ledger for one of five operations. `(sender, nonce)`
names an operation; an account's operations execute in nonce order and each
nonce is used once. Every operation carries a fee. Amounts and the total
supply are below 2^56. Each operation has one canonical binary form:
fixed-width little-endian fields, between 33 and 45 bytes.

| Operation | Effect |
|---|---|
| `Transfer { from, to, amount, fee, nonce }` | Move `amount` |
| `OpenEscrow { from, beneficiary, arbitrator, amount, fee, expires_at_round, nonce }` | Lock `amount` in a new escrow |
| `ReleaseEscrow { from, escrow_id, fee, nonce }` | Depositor pays the escrow to the beneficiary |
| `RefundEscrow { from, escrow_id, fee, nonce }` | The escrow goes back to the depositor |
| `ResolveEscrow { from, escrow_id, beneficiary_amount, fee, nonce }` | Arbitrator splits the escrow |

## Authorization without signatures

An account cannot sign. What it can do is send the operation to each
validator over its own authenticated channel with that validator. So each
validator knows what the account asked *it*, and no validator can prove that
to another.

A validator says "this account asked me for this" by putting the operation
in a block it proposes. Consensus delivers the same blocks to everyone, and
the proposer of a block is known from its round, so the log itself records
who vouched for what:

- `Propose(op)` is the first appearance of an operation in the log.
- `Attest(round, index)` vouches for the operation first proposed at that
  position. Proposing an identical operation again counts the same.

An operation is **authorized** once `q = 2f + 1` distinct validators have
vouched for it. Up to `f` of them may be lying, so at least `f + 1` honest
validators received it from its sender. To forge an operation, an attacker
working with `f` corrupt validators needs the sender's key material at
`f + 1` honest ones.

No hash is involved. A validator vouches by comparing the operation it was
sent with the one in the log, field for field, and names it by position.

**One request per nonce.** A validator takes the first operation an account
sends it under a nonce and ignores any other. Two different operations under
one nonce would each need `2f + 1` vouchers, `3f + 2` honest vouches in all
when `f` validators vouch for both, and there are only `2f + 1` honest
validators. So at most one is authorized; the other is dropped.

## Execution

When an operation is authorized and every earlier nonce of its account has
executed, it executes, at the same point in the log for every validator. In
every case the nonce is used up, so a failed operation cannot block the
account.

| Situation | Result |
|---|---|
| Balance below the fee | nothing moves: `CannotPayFee` |
| Fee paid, operation carried out | `Applied` |
| Fee paid, balance does not cover the amount | `InsufficientFunds` |
| Fee paid, operation refused | `Rejected(reason)` |

A proposal that gets no quorum within `16 n` rounds is dropped and leaves
its nonce free; the sender is told, which is also how an account learns that
someone proposed an operation in its name.

Two levels of checking. An operation enters the log only if its sender
exists, its fee is at least the minimum and its nonce is in range; a
transfer must also be well formed (a real payee, a positive amount). Escrow
operations are judged when they execute, against the state at that moment,
because whether they are allowed depends on it. A refused escrow operation
therefore still uses its nonce and pays its fee, including one whose own
fields make no sense.

## Escrows and bonds

Disputes between a custodian and its customers cannot be settled by
mathematics here: MACs are deniable, so nobody can prove to a third party
what was said. The ledger therefore offers one small native mechanism for
locking money under an arbitrator, and leaves the judging to whoever the
parties name.

`OpenEscrow` takes `amount` from the sender and holds it in an escrow
record. The record's id is `(depositor, nonce)` of the opening operation: no
hash, never reused, and known to everyone the moment the operation is
written. The record names three accounts:

- the **depositor**, who opened it;
- the **beneficiary**, who may receive it;
- the **arbitrator**, who may split it. Any account can serve. The ledger
  does not know or care whether it belongs to a person, an institution or,
  once contracts exist in M6, a contract acting as a court.

The depositor may be neither beneficiary nor arbitrator: as its own judge it
could take a bond back at will. The beneficiary and the arbitrator may be
the same account if the parties want that.

Who can close an open escrow, and how:

| Who | Operation | When | Beneficiary gets | Depositor gets |
|---|---|---|---|---|
| Depositor | `ReleaseEscrow` | any time | all | nothing |
| Beneficiary | `RefundEscrow` | any time | nothing | all |
| Depositor | `RefundEscrow` | `expires_at_round > 0` and the executing round has reached it | nothing | all |
| Arbitrator | `ResolveEscrow` | any time, `beneficiary_amount <= amount` | `beneficiary_amount` | the rest |

`expires_at_round == 0` means the depositor can never take the money back on
its own. That is the security bond of a custodian: it stays locked until the
beneficiary lets it go or the arbitrator rules. A ruling can award
everything (a full slash), a part, or nothing (dismissal).

The "executing round" is the round of the block in which the operation
executes, which every validator agrees on.

Closing removes the record, so an escrow settles exactly once. If a release
and a ruling race, whichever executes first wins and the other is refused
with `NoSuchEscrow`; it pays its fee and moves nothing.

Refusals: `InvalidParameters` (nothing to lock, an unknown party, the
depositor in a second role), `NoSuchEscrow`, `NotAuthorized` (the sender does
not hold the role), `NotExpired` (a depositor's refund too early, or on an
indefinite bond), `AmountExceedsEscrow`.

## Supply

`sum of balances + sum of open escrows == genesis supply`, always. Fees
move, escrows lock and unlock, nothing is minted or burned. The ledger
recomputes the sum after every execution in debug builds, and the tests
check it after every block.

## Fees

Every operation carries a fee of at least `min_fee`. On execution the fee is
split equally among the `q` validators that vouched, and the units that do
not divide go to the first of them. Paying the vouchers rewards being
available, and gives no validator a reason to hold an operation back. Fees
also price the pad that an operation costs the committee.

A corrupt validator can vouch for operations it was never sent and collect a
share. That is within the fault model and costs the sender nothing extra.

## Notices

After execution each validator tells the accounts concerned, over each
account's authenticated channel:

| Notice | To |
|---|---|
| `Receipt { op, outcome, round }` | the sender |
| `Credit { op, round }` | the payee of an applied transfer |
| `EscrowOpened { id, escrow, round }` | the beneficiary and the arbitrator |
| `EscrowClosed { id, to_beneficiary, to_depositor, by, round }` | the escrow's parties other than the one who acted |
| `Expired { op }` | the sender of a dropped proposal |

A client treats a notice as final when `f + 1` validators have sent the same
one: at least one is honest, and an honest validator reports only what the
agreed log contains. Notices are authenticated by MAC, so they convince the
client and no third party. That is exactly why disputes need an arbitrator.

## Measurements in the simulator

`crates/ledger/tests/payments.rs`, message delays up to one unit:

| Committee | Payment final at the payer |
|---|---|
| n = 4, all correct | 6 delays after the request |
| n = 4, one Byzantine | 6 to 7 |
| n = 7, two Byzantine | 13 |

(The Byzantine validators in the tests vouch for everything at once, which
speeds things up.) They also propose thefts, forge releases and rulings in
other accounts' names, replay every executed operation and send false
notices; none of it has any effect.

`crates/ledger/tests/escrow_sim.rs` runs one scenario on the same three
committees: a trade escrow released, one refunded by its beneficiary, a
timed escrow reclaimed too early and then after expiry, an indefinite bond
its depositor cannot withdraw, an outsider trying all three ways to settle
it, an arbitrator splitting it, and a release racing a ruling.

The latency is dominated by waiting for `q` different leaders. Consecutive
leaders vouch in consecutive rounds without waiting for the earlier block
to commit: a second proposal of the same operation counts as a vouch. (An
earlier version made a leader skip a block whose bytes matched one already
on the uncommitted chain, which cost a full rotation; these figures were 10
to 11, 8 and 19 then.)

Over real TCP with pads on disk, a payment at n = 4 was final 58 to 85 ms
after the request and cost the payer 212 bytes of pad. `docs/network.md`
has the measurements and what an idle committee spends.

## Still to do in M4

- Validators and clients as separate processes with a command to start a
  local committee. They already run over real TCP and pad channels as
  threads of one process (`crates/node`, `docs/network.md`).
- State that survives a validator restart, or state transfer.
- Opening accounts after genesis, and how validator fee accounts and the
  minimum fee are set and changed.
- A supply audit that an outside auditor can check, not just each validator.
- Checkpoints, so that executed history and consensus state can be dropped.
  Open escrows are part of the state a checkpoint must carry.
