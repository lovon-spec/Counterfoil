//! The ledger's rules, tested directly on delivered blocks.

use itl_ledger::{encode_block, AccountId, Confirmations, Entry, Event, Ledger, Notice, Op, Outcome, Params, Validator};
use itl_testkit::TestRng;

/// Fee accounts of validators 0 to 3. One Byzantine validator is tolerated,
/// so three must vouch.
const FEES: [AccountId; 4] = [900, 901, 902, 903];

fn ledger() -> Ledger {
    Ledger::new(Params::new(FEES.to_vec(), 1), &[(1, 1000), (2, 500), (3, 0)])
}

fn transfer(from: AccountId, to: AccountId, amount: u64, fee: u64, nonce: u64) -> Op {
    Op::Transfer { from, to, amount, fee, nonce }
}

fn propose(t: Op) -> Vec<u8> {
    encode_block(&[Entry::Propose(t)])
}

fn attest(round: u64, index: u32) -> Vec<u8> {
    encode_block(&[Entry::Attest { round, index }])
}

fn executed(t: Op, outcome: Outcome, round: u64) -> Event {
    Event::Executed { op: t, outcome, round }
}

#[test]
fn a_quorum_of_distinct_validators_executes_and_shares_the_fee() {
    let mut l = ledger();
    let t = transfer(1, 2, 100, 10, 0);
    assert!(l.apply_block(1, 0, &propose(t)).is_empty());
    assert!(l.apply_block(2, 1, &attest(1, 0)).is_empty());
    assert_eq!(l.apply_block(3, 2, &attest(1, 0)), vec![executed(t, Outcome::Applied, 3)]);

    assert_eq!(l.balance(1), Some(890));
    assert_eq!(l.balance(2), Some(600));
    // 10 split three ways: 3 each, and the odd unit to the first to vouch.
    assert_eq!([l.balance(900), l.balance(901), l.balance(902), l.balance(903)], [Some(4), Some(3), Some(3), Some(0)]);
    assert_eq!(l.total(), 1500);
    assert_eq!(l.next_nonce(1), Some(1));
    assert_eq!(l.candidates().count(), 0);
}

#[test]
fn one_validator_vouching_repeatedly_counts_once() {
    let mut l = ledger();
    let t = transfer(1, 2, 100, 10, 0);
    l.apply_block(1, 0, &propose(t));
    for round in 2..10 {
        assert!(l.apply_block(round, 0, &attest(1, 0)).is_empty());
        assert!(l.apply_block(round, 0, &propose(t)).is_empty());
    }
    assert_eq!(l.balance(1), Some(1000));
    // A second proposal of the same transfer by another validator is a vouch.
    assert!(l.apply_block(10, 1, &propose(t)).is_empty());
    assert_eq!(l.apply_block(11, 3, &propose(t)), vec![executed(t, Outcome::Applied, 11)]);
}

#[test]
fn a_forged_transfer_never_executes_and_expires() {
    // Validator 3 is Byzantine and invents a transfer out of account 1.
    let mut l = ledger();
    let theft = transfer(1, 903, 1000, 1, 0);
    l.apply_block(1, 3, &propose(theft));
    for round in 2..60 {
        assert!(l.apply_block(round, 3, &attest(1, 0)).is_empty());
    }
    assert_eq!(l.balance(1), Some(1000));
    // After 16 n = 64 rounds without a quorum the proposal is dropped.
    assert_eq!(l.apply_block(66, 0, &[]), vec![Event::Expired { op: theft }]);
    assert_eq!(l.candidates().count(), 0);
    assert!(l.apply_block(67, 1, &attest(1, 0)).is_empty());
    assert_eq!(l.next_nonce(1), Some(0), "an expired proposal does not use up the nonce");
}

#[test]
fn an_executed_transfer_cannot_be_replayed() {
    let mut l = ledger();
    let t = transfer(1, 2, 100, 10, 0);
    l.apply_block(1, 0, &propose(t));
    l.apply_block(2, 1, &attest(1, 0));
    l.apply_block(3, 2, &attest(1, 0));
    // Everyone, honest or not, proposes it again.
    for (round, v) in [(4, 0), (5, 1), (6, 2), (7, 3)] {
        assert!(l.apply_block(round, v, &propose(t)).is_empty());
        assert!(l.apply_block(round, v, &attest(1, 0)).is_empty());
    }
    assert_eq!(l.balance(1), Some(890));
    assert_eq!(l.candidates().count(), 0);
}

#[test]
fn of_two_transfers_under_one_nonce_at_most_one_executes() {
    // The payer told validators 0, 2 and 3 one thing and validator 1 another.
    let mut l = ledger();
    let (a, b) = (transfer(1, 2, 100, 10, 0), transfer(1, 3, 100, 10, 0));
    l.apply_block(1, 0, &propose(a));
    l.apply_block(2, 1, &propose(b));
    l.apply_block(3, 2, &attest(1, 0));
    let events = l.apply_block(4, 3, &attest(1, 0));
    assert_eq!(events, vec![Event::Expired { op: b }, executed(a, Outcome::Applied, 4)]);
    // The loser cannot be revived.
    for (round, v) in [(5, 0), (6, 2), (7, 3)] {
        assert!(l.apply_block(round, v, &attest(2, 0)).is_empty());
        assert!(l.apply_block(round, v, &propose(b)).is_empty());
    }
    assert_eq!((l.balance(2), l.balance(3)), (Some(600), Some(0)));
}

#[test]
fn transfers_execute_in_nonce_order() {
    let mut l = ledger();
    let (first, second) = (transfer(1, 2, 100, 10, 0), transfer(1, 3, 200, 10, 1));
    // The second is authorized first and has to wait.
    l.apply_block(1, 0, &propose(second));
    l.apply_block(2, 1, &attest(1, 0));
    assert!(l.apply_block(3, 2, &attest(1, 0)).is_empty());
    assert_eq!(l.balance(1), Some(1000));
    l.apply_block(4, 0, &propose(first));
    l.apply_block(5, 1, &attest(4, 0));
    assert_eq!(
        l.apply_block(6, 2, &attest(4, 0)),
        vec![executed(first, Outcome::Applied, 6), executed(second, Outcome::Applied, 6)]
    );
    assert_eq!(l.balance(1), Some(680));
}

#[test]
fn a_payer_short_of_funds_pays_the_fee_or_nothing() {
    let mut l = ledger();
    let too_much = transfer(2, 1, 1000, 10, 0);
    let broke = transfer(3, 1, 1, 5, 0);
    l.apply_block(1, 0, &encode_block(&[Entry::Propose(too_much), Entry::Propose(broke)]));
    l.apply_block(2, 1, &encode_block(&[Entry::Attest { round: 1, index: 0 }, Entry::Attest { round: 1, index: 1 }]));
    let events = l.apply_block(3, 2, &encode_block(&[Entry::Attest { round: 1, index: 0 }, Entry::Attest { round: 1, index: 1 }]));
    assert_eq!(events, vec![executed(too_much, Outcome::InsufficientFunds, 3), executed(broke, Outcome::CannotPayFee, 3)]);
    assert_eq!(l.balance(2), Some(490), "the fee is charged, the amount stays");
    assert_eq!(l.balance(3), Some(0));
    // Both nonces are used up, so the accounts are not stuck.
    assert_eq!((l.next_nonce(2), l.next_nonce(3)), (Some(1), Some(1)));
    assert_eq!(l.total(), 1500);
}

#[test]
fn malformed_proposals_are_ignored() {
    let mut l = ledger();
    let bad = [
        transfer(1, 1, 10, 1, 0),     // to itself
        transfer(1, 77, 10, 1, 0),    // unknown payee
        transfer(77, 1, 10, 1, 0),    // unknown payer
        transfer(1, 2, 0, 1, 0),      // nothing to move
        transfer(1, 2, 10, 0, 0),     // below the minimum fee
        transfer(1, 2, 1 << 56, 1, 0), // beyond 56 bits
        transfer(1, 2, 10, 1, 32),    // nonce too far ahead
    ];
    for (i, t) in bad.iter().enumerate() {
        assert!(!l.admissible(t), "case {i}");
        l.apply_block(1 + i as u64, 0, &propose(*t));
    }
    assert_eq!(l.candidates().count(), 0);
    // Garbage after a good entry is ignored; the good entry stands.
    let mut block = propose(transfer(1, 2, 10, 1, 0));
    block.extend_from_slice(&[9, 9, 9]);
    block.extend_from_slice(&propose(transfer(1, 2, 10, 1, 1)));
    l.apply_block(20, 0, &block);
    assert_eq!(l.candidates().count(), 1);
    // A proposer that is not a validator says nothing.
    assert!(l.apply_block(21, 4, &attest(20, 0)).is_empty());
}

#[test]
fn arbitrary_blocks_never_break_the_supply() {
    let mut rng = TestRng::new(1);
    let mut l = ledger();
    for round in 1..3000u64 {
        let block = if rng.chance(1, 2) {
            let len = rng.below(120) as usize;
            rng.bytes(len)
        } else {
            let pending: Vec<(u64, u32)> = l.candidates().map(|(at, _, _)| at).collect();
            let entries: Vec<Entry> = (0..rng.below(5))
                .map(|_| {
                    if !pending.is_empty() && rng.chance(1, 2) {
                        // Vouch for something that really is pending.
                        let (round, index) = pending[rng.below(pending.len() as u64) as usize];
                        Entry::Attest { round, index }
                    } else if rng.chance(1, 2) {
                        let accounts = [1, 2, 3, 900, 901];
                        let pick = |r: &mut TestRng| accounts[r.below(5) as usize];
                        Entry::Propose(transfer(pick(&mut rng), pick(&mut rng), rng.below(400), rng.below(9), rng.below(40)))
                    } else {
                        Entry::Attest { round: round - rng.below(round.min(6)), index: rng.below(4) as u32 }
                    }
                })
                .collect();
            encode_block(&entries)
        };
        l.apply_block(round, rng.below(5) as u32, &block);
        assert_eq!(l.total(), 1500);
    }
    assert!(l.next_nonce(1).unwrap() > 0, "the random run executed something");
}

#[test]
fn a_validator_vouches_only_for_what_the_payer_told_it() {
    let mut v = Validator::new(1, ledger());
    let t = transfer(1, 2, 100, 10, 0);
    let rival = transfer(1, 3, 100, 10, 0);

    assert!(!v.on_request(2, t), "only the payer's own channel counts");
    assert!(v.on_request(1, t));
    assert!(!v.on_request(1, rival), "one request per nonce");
    assert_eq!(v.next_block(), propose(t));

    // Validator 0 proposes something else under that nonce: no vouch, and
    // this validator proposes what it was told.
    v.on_block(1, 0, &propose(rival));
    assert_eq!(v.next_block(), propose(t));
    // Validator 2 proposes the transfer this validator was told about.
    v.on_block(2, 2, &propose(t));
    assert_eq!(v.next_block(), attest(2, 0));
    // Its own vouch lands; nothing more to say.
    v.on_block(3, 1, &attest(2, 0));
    assert!(v.next_block().is_empty());

    // The quorum completes. Payer and payee are told, and the request is forgotten.
    let notices = v.on_block(4, 3, &attest(2, 0));
    assert_eq!(
        notices,
        vec![
            (1, Notice::Expired { op: rival }),
            (1, Notice::Receipt { op: t, outcome: Outcome::Applied, round: 4 }),
            (2, Notice::Credit { op: t, round: 4 }),
        ]
    );
    assert!(v.next_block().is_empty());
    assert_eq!(v.ledger().balance(2), Some(600));
}

#[test]
fn a_statement_is_final_after_f_plus_one_distinct_validators() {
    let mut c: Confirmations<&str> = Confirmations::new(1);
    assert!(!c.record(3, &"paid"));
    assert!(!c.record(3, &"paid"), "the same validator twice is still one");
    assert!(!c.record(2, &"not paid"));
    assert!(!c.is_final(&"paid"));
    assert!(c.record(0, &"paid"));
    assert!(c.is_final(&"paid") && !c.is_final(&"not paid"));
    assert!(!c.record(1, &"paid"), "it became final once");
}

#[test]
fn ledger_snapshots_round_trip_canonically_and_reject_tampering() {
    let params = Params::new(vec![900, 901, 902, 903], 1);
    let genesis = [(1, 1000), (2, 500), (3, 0)];
    let mut l = Ledger::new(params.clone(), &genesis);

    // Execute an escrow open (nonce 0) so accounts, nonces, fees and escrows are all populated.
    let open = Op::OpenEscrow { from: 1, beneficiary: 2, arbitrator: 3, amount: 250, fee: 9, expires_at_round: 100, nonce: 0 };
    l.apply_block(1, 0, &propose(open));
    l.apply_block(2, 1, &attest(1, 0));
    l.apply_block(3, 2, &attest(1, 0));

    // Create an out-of-order authorized operation (nonce 2 before nonce 1) so `authorized` is non-empty.
    let t2 = transfer(1, 2, 50, 3, 2);
    l.apply_block(4, 0, &propose(t2));
    l.apply_block(5, 1, &attest(4, 0));
    l.apply_block(6, 2, &attest(4, 0));

    // Create a pending candidate (nonce 1 with only 2 of 3 vouches) so `candidates` is non-empty.
    let t1 = transfer(1, 3, 40, 3, 1);
    l.apply_block(7, 0, &propose(t1));
    l.apply_block(8, 1, &attest(7, 0));

    let snap = l.encode_snapshot();
    let mut restored = Ledger::from_snapshot(params.clone(), &genesis, &snap).expect("valid snapshot");
    assert_eq!(restored.encode_snapshot(), snap, "snapshot encoding must be canonical");
    assert_eq!(restored.balances(), l.balances());
    assert_eq!(restored.escrowed(), 250);
    assert_eq!(restored.total(), 1500);
    assert_eq!(restored.candidates().count(), 1);

    // Every prefix and every trailing byte must be refused.
    for cut in 0..snap.len() {
        assert!(Ledger::from_snapshot(params.clone(), &genesis, &snap[..cut]).is_none(), "prefix {cut} accepted");
    }
    let mut extended = snap.clone();
    extended.push(0);
    assert!(Ledger::from_snapshot(params.clone(), &genesis, &extended).is_none());

    // Tampering with a balance violates supply conservation and is refused.
    let mut inflated = snap.clone();
    // Header (8) + count (4) + first account id (4) -> balance starts at byte 16.
    inflated[16] = inflated[16].wrapping_add(1);
    assert!(Ledger::from_snapshot(params.clone(), &genesis, &inflated).is_none());

    // Completing nonce 1 triggers BOTH nonce 1 and queued nonce 2 identically on original and restored.
    let ev_orig = l.apply_block(9, 2, &attest(7, 0));
    let ev_rest = restored.apply_block(9, 2, &attest(7, 0));
    assert_eq!(ev_rest, ev_orig);
    assert_eq!(restored.encode_snapshot(), l.encode_snapshot());
    assert_eq!(restored.next_nonce(1), Some(3));

    // Validator::from_parts and install_ledger drop spent requests and keep pending ones.
    let pending = transfer(1, 2, 10, 3, 3);
    let mut requests = std::collections::BTreeMap::new();
    requests.insert((1, 0), open);
    requests.insert((1, 3), pending);
    let mut v = Validator::from_parts(0, Ledger::new(params.clone(), &genesis), requests);
    assert_eq!(v.requests().len(), 2);
    v.install_ledger(restored);
    assert_eq!(v.requests().len(), 1);
    assert_eq!(v.requests().get(&(1, 3)), Some(&pending));
}
