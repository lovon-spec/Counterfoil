//! Escrow and bond rules, tested directly on delivered blocks. Every block
//! applied here is followed by a check that balances plus open escrows
//! still equal the genesis supply.

use itl_ledger::{
    decode_block, encode_block, AccountId, Entry, Escrow, EscrowId, Event, Ledger, Notice, Op, Outcome, Params, Reason,
    Validator,
};
use itl_testkit::TestRng;

const FEES: [AccountId; 4] = [900, 901, 902, 903];
/// Depositor, beneficiary, arbitrator, an outsider, and an account that
/// cannot even pay a fee.
const D: AccountId = 10;
const B: AccountId = 20;
const A: AccountId = 30;
const X: AccountId = 40;
const POOR: AccountId = 50;
const FEE: u64 = 5;
const SUPPLY: u128 = 1702;

fn bank() -> Ledger {
    Ledger::new(Params::new(FEES.to_vec(), 1), &[(D, 1000), (B, 500), (A, 100), (X, 100), (POOR, 2)])
}

fn open(from: AccountId, beneficiary: AccountId, arbitrator: AccountId, amount: u64, expires_at_round: u64, nonce: u64) -> Op {
    Op::OpenEscrow { from, beneficiary, arbitrator, amount, fee: FEE, expires_at_round, nonce }
}

fn release(from: AccountId, escrow_id: EscrowId, nonce: u64) -> Op {
    Op::ReleaseEscrow { from, escrow_id, fee: FEE, nonce }
}

fn refund(from: AccountId, escrow_id: EscrowId, nonce: u64) -> Op {
    Op::RefundEscrow { from, escrow_id, fee: FEE, nonce }
}

fn resolve(from: AccountId, escrow_id: EscrowId, beneficiary_amount: u64, nonce: u64) -> Op {
    Op::ResolveEscrow { from, escrow_id, beneficiary_amount, fee: FEE, nonce }
}

fn id(depositor: AccountId, nonce: u64) -> EscrowId {
    EscrowId { depositor, nonce }
}

fn apply(l: &mut Ledger, round: u64, proposer: u32, entries: &[Entry]) -> Vec<Event> {
    let events = l.apply_block(round, proposer, &encode_block(entries));
    assert_eq!(l.total(), SUPPLY, "supply changed in round {round}");
    assert_eq!(l.genesis_supply(), SUPPLY);
    events
}

/// Have validators 0, 1 and 2 vouch for `ops` in three consecutive rounds
/// starting at `*round`. The operations execute, in the order given, in the
/// third of those rounds. Returns everything that happened.
fn run_all(l: &mut Ledger, round: &mut u64, ops: &[Op]) -> Vec<Event> {
    let first = *round;
    let proposals: Vec<Entry> = ops.iter().map(|op| Entry::Propose(*op)).collect();
    let vouches: Vec<Entry> = (0..ops.len() as u32).map(|index| Entry::Attest { round: first, index }).collect();
    let mut events = apply(l, first, 0, &proposals);
    events.extend(apply(l, first + 1, 1, &vouches));
    events.extend(apply(l, first + 2, 2, &vouches));
    *round = first + 3;
    events
}

fn run(l: &mut Ledger, round: &mut u64, op: Op) -> Vec<Event> {
    run_all(l, round, &[op])
}

/// The outcome of the single operation in `events`.
fn outcome(events: &[Event]) -> Outcome {
    match events.first() {
        Some(Event::Executed { outcome, .. }) => *outcome,
        other => panic!("expected an execution, got {other:?}"),
    }
}

fn executed(op: Op, outcome: Outcome, round: u64) -> Event {
    Event::Executed { op, outcome, round }
}

#[test]
fn a_trade_escrow_is_opened_and_released_to_the_beneficiary() {
    let (mut l, mut round) = (bank(), 1);
    let terms = Escrow { depositor: D, beneficiary: B, arbitrator: A, amount: 200, expires_at_round: 0 };
    let opening = open(D, B, A, 200, 0, 0);
    assert_eq!(opening.escrow_id(), Some(id(D, 0)), "the id is known before anything executes");
    assert_eq!(
        run(&mut l, &mut round, opening),
        vec![executed(opening, Outcome::Applied, 3), Event::EscrowOpened { id: id(D, 0), escrow: terms, round: 3 }]
    );
    assert_eq!(l.balance(D), Some(1000 - FEE - 200));
    assert_eq!(l.balance(B), Some(500), "nothing reaches the beneficiary yet");
    assert_eq!(l.escrowed(), 200);
    assert_eq!(l.escrow(id(D, 0)), Some(&terms));
    // The fee of 5 goes to the three vouchers: 1 each and the odd 2 to the first.
    assert_eq!([l.balance(900), l.balance(901), l.balance(902), l.balance(903)], [Some(3), Some(1), Some(1), Some(0)]);

    let releasing = release(D, id(D, 0), 1);
    assert_eq!(
        run(&mut l, &mut round, releasing),
        vec![
            executed(releasing, Outcome::Applied, 6),
            Event::EscrowClosed { id: id(D, 0), escrow: terms, to_beneficiary: 200, to_depositor: 0, by: D, round: 6 },
        ]
    );
    assert_eq!((l.balance(D), l.balance(B)), (Some(790), Some(700)));
    assert_eq!(l.escrowed(), 0);
    assert_eq!(l.escrow(id(D, 0)), None);
}

#[test]
fn the_beneficiary_can_refund_at_any_time() {
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 200, 0, 0));
    run(&mut l, &mut round, open(D, B, A, 100, 5000, 1));
    for (escrow, nonce, amount) in [(id(D, 0), 0, 200), (id(D, 1), 1, 100)] {
        let events = run(&mut l, &mut round, refund(B, escrow, nonce));
        assert_eq!(outcome(&events), Outcome::Applied);
        assert!(matches!(events[1], Event::EscrowClosed { to_beneficiary: 0, to_depositor, by: B, .. } if to_depositor == amount));
    }
    assert_eq!(l.balance(D), Some(1000 - 2 * FEE), "the depositor is out only its two fees");
    assert_eq!(l.balance(B), Some(500 - 2 * FEE));
    assert_eq!(l.escrowed(), 0);
}

#[test]
fn a_timed_escrow_returns_to_the_depositor_only_from_its_expiry_round() {
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 200, 22, 0));

    // Executes in round 6: far too early.
    assert_eq!(outcome(&run(&mut l, &mut round, refund(D, id(D, 0), 1))), Outcome::Rejected(Reason::NotExpired));
    // Executes in round 19, then in round 21: still too early.
    round = 17;
    assert_eq!(outcome(&run(&mut l, &mut round, refund(D, id(D, 0), 2))), Outcome::Rejected(Reason::NotExpired));
    round = 19;
    assert_eq!(outcome(&run(&mut l, &mut round, refund(D, id(D, 0), 3))), Outcome::Rejected(Reason::NotExpired));
    assert_eq!(l.escrowed(), 200, "refused refunds leave the escrow open");
    assert_eq!(l.balance(D), Some(1000 - 200 - 4 * FEE), "each refused attempt still paid its fee");
    assert_eq!(l.next_nonce(D), Some(4), "and used its nonce");

    // Executes in round 22, the expiry round itself.
    round = 20;
    let events = run(&mut l, &mut round, refund(D, id(D, 0), 4));
    assert_eq!(events[0], executed(refund(D, id(D, 0), 4), Outcome::Applied, 22));
    assert_eq!(l.balance(D), Some(1000 - 5 * FEE));
    assert_eq!(l.escrowed(), 0);

    // An escrow that is already past its expiry when opened can be reclaimed at once.
    run(&mut l, &mut round, open(D, B, A, 50, 1, 5));
    assert_eq!(outcome(&run(&mut l, &mut round, refund(D, id(D, 5), 6))), Outcome::Applied);
}

#[test]
fn an_indefinite_bond_cannot_be_withdrawn_by_its_depositor() {
    // The custodian D posts a bond in favour of its client B.
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 300, 0, 0));
    for start in [4u64, 1_000, 1_000_000_000, u64::MAX - 10] {
        round = start;
        let nonce = l.next_nonce(D).unwrap();
        assert_eq!(
            outcome(&run(&mut l, &mut round, refund(D, id(D, 0), nonce))),
            Outcome::Rejected(Reason::NotExpired),
            "round {start}"
        );
    }
    assert_eq!(l.escrowed(), 300);
    // Only the beneficiary or the arbitrator can unlock it.
    round = 100;
    let events = run(&mut l, &mut round, resolve(A, id(D, 0), 300, 0));
    assert_eq!(outcome(&events), Outcome::Applied);
    assert_eq!(l.balance(B), Some(800));
}

#[test]
fn the_arbitrator_can_slash_split_or_dismiss() {
    let (mut l, mut round) = (bank(), 1);
    for nonce in 0..3 {
        run(&mut l, &mut round, open(D, B, A, 300, 0, nonce));
    }
    assert_eq!(l.balance(D), Some(1000 - 3 * (300 + FEE)));

    let cases = [(0, 300, 300, 0), (1, 120, 120, 180), (2, 0, 0, 300)];
    for (nonce, award, to_beneficiary, to_depositor) in cases {
        let ruling = resolve(A, id(D, nonce), award, nonce);
        let events = run(&mut l, &mut round, ruling);
        assert_eq!(outcome(&events), Outcome::Applied);
        match events[1] {
            Event::EscrowClosed { to_beneficiary: b, to_depositor: d, by, .. } => {
                assert_eq!((b, d, by), (to_beneficiary, to_depositor, A));
            }
            ref other => panic!("{other:?}"),
        }
    }
    assert_eq!(l.balance(B), Some(500 + 300 + 120));
    assert_eq!(l.balance(D), Some(1000 - 3 * (300 + FEE) + 180 + 300));
    assert_eq!(l.balance(A), Some(100 - 3 * FEE), "the arbitrator pays its fees and gains nothing");
    assert_eq!(l.escrowed(), 0);
}

#[test]
fn an_award_larger_than_the_escrow_is_refused() {
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 200, 0, 0));
    for award in [201, 10_000, u64::MAX] {
        let nonce = l.next_nonce(A).unwrap();
        assert_eq!(
            outcome(&run(&mut l, &mut round, resolve(A, id(D, 0), award, nonce))),
            Outcome::Rejected(Reason::AmountExceedsEscrow)
        );
    }
    assert_eq!(l.escrowed(), 200);
    assert_eq!(outcome(&run(&mut l, &mut round, resolve(A, id(D, 0), 200, 3))), Outcome::Applied);
}

#[test]
fn only_the_right_party_can_release_refund_or_resolve() {
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 200, 0, 0));
    let e = id(D, 0);
    let attempts = [
        // An outsider tries everything.
        release(X, e, 0),
        refund(X, e, 1),
        resolve(X, e, 200, 2),
        // The beneficiary cannot pay itself, nor rule in its own favour.
        release(B, e, 0),
        resolve(B, e, 200, 1),
        // The depositor cannot rule on its own escrow.
        resolve(D, e, 0, 1),
        // The arbitrator can only resolve.
        release(A, e, 0),
        refund(A, e, 1),
    ];
    for attempt in attempts {
        assert_eq!(outcome(&run(&mut l, &mut round, attempt)), Outcome::Rejected(Reason::NotAuthorized), "{attempt:?}");
        assert_eq!(l.escrow(e).map(|x| x.amount), Some(200));
    }
    assert_eq!(l.balance(X), Some(100 - 3 * FEE), "each refused attempt cost its sender the fee");
    assert_eq!((l.balance(B), l.balance(D)), (Some(500 - 2 * FEE), Some(1000 - 200 - 2 * FEE)));
}

#[test]
fn an_escrow_settles_exactly_once() {
    // The depositor releases; the arbitrator's ruling arrives afterwards.
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 200, 0, 0));
    assert_eq!(outcome(&run(&mut l, &mut round, release(D, id(D, 0), 1))), Outcome::Applied);
    for late in [resolve(A, id(D, 0), 0, 0), resolve(A, id(D, 0), 200, 1)] {
        assert_eq!(run(&mut l, &mut round, late), vec![executed(late, Outcome::Rejected(Reason::NoSuchEscrow), round - 1)]);
    }
    assert_eq!(outcome(&run(&mut l, &mut round, refund(B, id(D, 0), 0))), Outcome::Rejected(Reason::NoSuchEscrow));
    assert_eq!(outcome(&run(&mut l, &mut round, release(D, id(D, 0), 2))), Outcome::Rejected(Reason::NoSuchEscrow));
    assert_eq!(l.balance(B), Some(500 + 200 - FEE), "paid once");
    assert_eq!(l.balance(D), Some(1000 - 200 - 3 * FEE));

    // Both land in the same block. Whichever the block lists first wins.
    for release_first in [true, false] {
        let (mut l, mut round) = (bank(), 1);
        run(&mut l, &mut round, open(D, B, A, 200, 0, 0));
        let (releasing, ruling) = (release(D, id(D, 0), 1), resolve(A, id(D, 0), 0, 0));
        let order = if release_first { [releasing, ruling] } else { [ruling, releasing] };
        let events = run_all(&mut l, &mut round, &order);
        let outcomes: Vec<Outcome> = events
            .iter()
            .filter_map(|e| match e {
                Event::Executed { outcome, .. } => Some(*outcome),
                _ => None,
            })
            .collect();
        assert_eq!(outcomes, vec![Outcome::Applied, Outcome::Rejected(Reason::NoSuchEscrow)]);
        assert_eq!(events.iter().filter(|e| matches!(e, Event::EscrowClosed { .. })).count(), 1);
        let (to_b, to_d) = if release_first { (200, 0) } else { (0, 200) };
        assert_eq!(l.balance(B), Some(500 + to_b));
        assert_eq!(l.balance(D), Some(1000 - 200 - 2 * FEE + to_d));
        assert_eq!(l.escrowed(), 0);
    }
}

#[test]
fn a_nonsensical_escrow_is_refused_but_still_uses_its_nonce() {
    let (mut l, mut round) = (bank(), 1);
    let bad = [
        open(D, B, A, 0, 0, 0),        // nothing to lock
        open(D, 77, A, 100, 0, 1),     // unknown beneficiary
        open(D, B, 77, 100, 0, 2),     // unknown arbitrator
        open(D, D, A, 100, 0, 3),      // its own beneficiary
        open(D, B, D, 100, 0, 4),      // its own judge
        open(D, B, A, 1 << 56, 0, 5),  // beyond 56 bits
    ];
    for op in bad {
        assert_eq!(run(&mut l, &mut round, op), vec![executed(op, Outcome::Rejected(Reason::InvalidParameters), round - 1)]);
    }
    assert_eq!(outcome(&run(&mut l, &mut round, open(D, B, A, 5000, 0, 6))), Outcome::InsufficientFunds);
    assert_eq!(l.next_nonce(D), Some(7), "the account is not stuck");
    assert_eq!(l.balance(D), Some(1000 - 7 * FEE));
    assert_eq!(l.escrows().count(), 0);

    // An account that cannot pay the fee loses nothing, and moves on too.
    assert_eq!(outcome(&run(&mut l, &mut round, open(POOR, B, A, 1, 0, 0))), Outcome::CannotPayFee);
    assert_eq!((l.balance(POOR), l.next_nonce(POOR)), (Some(2), Some(1)));

    // The beneficiary may also be the arbitrator: the parties' own choice.
    assert_eq!(outcome(&run(&mut l, &mut round, open(D, B, B, 10, 0, 7))), Outcome::Applied);
    // Acting on an escrow that never existed.
    assert_eq!(outcome(&run(&mut l, &mut round, release(D, id(D, 99), 8))), Outcome::Rejected(Reason::NoSuchEscrow));
}

#[test]
fn forged_escrow_operations_never_execute() {
    // Validator 3 is Byzantine. It invents a ruling in the arbitrator's name
    // and a release in the depositor's, and vouches for them every round.
    let (mut l, mut round) = (bank(), 1);
    run(&mut l, &mut round, open(D, B, A, 200, 0, 0));
    let forged = [Entry::Propose(resolve(A, id(D, 0), 200, 0)), Entry::Propose(release(D, id(D, 0), 1))];
    let at = round;
    apply(&mut l, at, 3, &forged);
    for r in at + 1..at + 40 {
        assert!(apply(&mut l, r, 3, &[Entry::Attest { round: at, index: 0 }, Entry::Attest { round: at, index: 1 }]).is_empty());
    }
    assert_eq!(l.escrowed(), 200);
    assert_eq!((l.next_nonce(A), l.next_nonce(D)), (Some(0), Some(1)));
    // They are dropped after 64 rounds without a quorum.
    let dropped = apply(&mut l, at + 70, 0, &[]);
    assert_eq!(dropped.len(), 2);
    assert!(dropped.iter().all(|e| matches!(e, Event::Expired { .. })));
}

#[test]
fn every_operation_survives_encoding() {
    let ops = [
        Op::Transfer { from: 1, to: 2, amount: 3, fee: 4, nonce: 5 },
        open(D, B, A, u64::MAX, u64::MAX - 1, u64::MAX - 2),
        release(D, id(7, 8), 9),
        refund(B, id(u32::MAX, u64::MAX), 0),
        resolve(A, id(1, 2), 3, 4),
    ];
    let mut lengths = Vec::new();
    for op in ops {
        let mut bytes = Vec::new();
        op.encode(&mut bytes);
        assert_eq!(Op::decode(&bytes), Some((op, bytes.len())));
        // Every proper prefix is refused, and trailing bytes are left alone.
        for cut in 0..bytes.len() {
            assert_eq!(Op::decode(&bytes[..cut]), None, "{op:?} cut at {cut}");
        }
        let mut longer = bytes.clone();
        longer.push(0xEE);
        assert_eq!(Op::decode(&longer), Some((op, bytes.len())));
        lengths.push(bytes.len());
    }
    assert_eq!(lengths, [33, 45, 33, 33, 41]);
    assert_eq!(Op::decode(&[9, 0, 0, 0]), None, "unknown kind");

    let entries: Vec<Entry> = ops.iter().map(|op| Entry::Propose(*op)).chain([Entry::Attest { round: 6, index: 7 }]).collect();
    assert_eq!(decode_block(&encode_block(&entries), 100), entries);
    assert_eq!(decode_block(&encode_block(&entries), 2), entries[..2]);
}

#[test]
fn the_parties_of_an_escrow_are_told_what_happens_to_it() {
    let mut v = Validator::new(1, bank());
    let opening = open(D, B, A, 300, 0, 0);
    let terms = Escrow { depositor: D, beneficiary: B, arbitrator: A, amount: 300, expires_at_round: 0 };
    v.on_block(1, 0, &encode_block(&[Entry::Propose(opening)]));
    v.on_block(2, 1, &encode_block(&[Entry::Attest { round: 1, index: 0 }]));
    let notices = v.on_block(3, 2, &encode_block(&[Entry::Attest { round: 1, index: 0 }]));
    assert_eq!(
        notices,
        vec![
            (D, Notice::Receipt { op: opening, outcome: Outcome::Applied, round: 3 }),
            (B, Notice::EscrowOpened { id: id(D, 0), escrow: terms, round: 3 }),
            (A, Notice::EscrowOpened { id: id(D, 0), escrow: terms, round: 3 }),
        ]
    );

    let ruling = resolve(A, id(D, 0), 120, 0);
    v.on_block(4, 0, &encode_block(&[Entry::Propose(ruling)]));
    v.on_block(5, 1, &encode_block(&[Entry::Attest { round: 4, index: 0 }]));
    let notices = v.on_block(6, 2, &encode_block(&[Entry::Attest { round: 4, index: 0 }]));
    let closed = Notice::EscrowClosed { id: id(D, 0), to_beneficiary: 120, to_depositor: 180, by: A, round: 6 };
    assert_eq!(
        notices,
        vec![(A, Notice::Receipt { op: ruling, outcome: Outcome::Applied, round: 6 }), (D, closed.clone()), (B, closed)]
    );

    // A refused attempt is reported to its sender alone.
    let attempt = release(X, id(D, 0), 0);
    v.on_block(7, 0, &encode_block(&[Entry::Propose(attempt)]));
    v.on_block(8, 1, &encode_block(&[Entry::Attest { round: 7, index: 0 }]));
    let notices = v.on_block(9, 2, &encode_block(&[Entry::Attest { round: 7, index: 0 }]));
    assert_eq!(notices, vec![(X, Notice::Receipt { op: attempt, outcome: Outcome::Rejected(Reason::NoSuchEscrow), round: 9 })]);
}

#[test]
fn random_operations_conserve_the_supply() {
    let mut rng = TestRng::new(77);
    let mut l = bank();
    let accounts = [D, B, A, X, POOR, 900, 77];
    let (mut opened, mut closed, mut refused) = (0, 0, 0);
    for round in 1..6000u64 {
        let pending: Vec<(u64, u32)> = l.candidates().map(|(at, _, _)| at).collect();
        let open_ids: Vec<EscrowId> = l.escrows().map(|(id, _)| id).collect();
        let pick = |r: &mut TestRng| accounts[r.below(accounts.len() as u64) as usize];
        let entries: Vec<Entry> = (0..rng.below(5))
            .map(|_| {
                if !pending.is_empty() && rng.chance(2, 3) {
                    let (round, index) = pending[rng.below(pending.len() as u64) as usize];
                    return Entry::Attest { round, index };
                }
                let from = pick(&mut rng);
                let nonce = l.next_nonce(from).unwrap_or(0) + rng.below(2);
                let fee = rng.below(4);
                let escrow_id = if !open_ids.is_empty() && rng.chance(4, 5) {
                    open_ids[rng.below(open_ids.len() as u64) as usize]
                } else {
                    id(pick(&mut rng), rng.below(40))
                };
                Entry::Propose(match rng.below(6) {
                    0 => Op::Transfer { from, to: pick(&mut rng), amount: rng.below(300), fee, nonce },
                    1 | 2 => Op::OpenEscrow {
                        from,
                        beneficiary: pick(&mut rng),
                        arbitrator: pick(&mut rng),
                        amount: rng.below(300),
                        fee,
                        expires_at_round: if rng.chance(1, 2) { 0 } else { round + rng.below(60) },
                        nonce,
                    },
                    3 => Op::ReleaseEscrow { from, escrow_id, fee, nonce },
                    4 => Op::RefundEscrow { from, escrow_id, fee, nonce },
                    _ => Op::ResolveEscrow { from, escrow_id, beneficiary_amount: rng.below(320), fee, nonce },
                })
            })
            .collect();
        for event in apply(&mut l, round, rng.below(4) as u32, &entries) {
            match event {
                Event::EscrowOpened { .. } => opened += 1,
                Event::EscrowClosed { .. } => closed += 1,
                Event::Executed { outcome: Outcome::Rejected(_), .. } => refused += 1,
                _ => {}
            }
        }
        // What the escrow records hold is exactly what is locked.
        assert_eq!(l.escrowed(), l.escrows().map(|(_, e)| e.amount as u128).sum::<u128>());
    }
    assert!(opened > 20 && closed > 10 && refused > 20, "{opened} opened, {closed} closed, {refused} refused");
    assert_eq!(opened - closed, l.escrows().count());
}
