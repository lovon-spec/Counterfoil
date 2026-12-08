//! Escrows and bonds end to end in the simulator, over the real consensus
//! protocol, with Byzantine validators that forge releases and rulings in
//! other accounts' names, replay executed operations and vouch for
//! everything.
//!
//! One run covers: a trade escrow released by its depositor, a refund by the
//! beneficiary, a timed escrow reclaimed too early and then after expiry, an
//! indefinite bond its depositor cannot withdraw, an outsider trying all
//! three ways to settle it, an arbitrator splitting it, and a race between a
//! release and a ruling on the same escrow.

mod common;

use common::{assert_supply_never_moved, build, final_states, finals, to_all, Plan, Seen, Wire, CLIENT, FEES};
use itl_ledger::{AccountId, Amount, Escrow, EscrowId, Notice, Op, Outcome, Reason};
use itl_sim::net::Fate;
use itl_sim::{Limits, NodeId, Sim};
use itl_testkit::TestRng;
use std::collections::BTreeMap;

/// Depositor, beneficiary, arbitrator and an outsider.
const D: AccountId = CLIENT;
const B: AccountId = CLIENT + 1;
const A: AccountId = CLIENT + 2;
const X: AccountId = CLIENT + 3;
const FEE: Amount = 5;
const SUPPLY: u128 = 1700;

fn open(from: AccountId, beneficiary: AccountId, amount: Amount, expires_at_round: u64, nonce: u64) -> Op {
    Op::OpenEscrow { from, beneficiary, arbitrator: A, amount, fee: FEE, expires_at_round, nonce }
}

fn release(from: AccountId, escrow_id: EscrowId, nonce: u64) -> Op {
    Op::ReleaseEscrow { from, escrow_id, fee: FEE, nonce }
}

fn refund(from: AccountId, escrow_id: EscrowId, nonce: u64) -> Op {
    Op::RefundEscrow { from, escrow_id, fee: FEE, nonce }
}

fn resolve(from: AccountId, escrow_id: EscrowId, beneficiary_amount: Amount, nonce: u64) -> Op {
    Op::ResolveEscrow { from, escrow_id, beneficiary_amount, fee: FEE, nonce }
}

/// The escrows of the scenario.
const TRADE: EscrowId = EscrowId { depositor: D, nonce: 0 };
const RETURNED: EscrowId = EscrowId { depositor: D, nonce: 2 };
const TIMED: EscrowId = EscrowId { depositor: D, nonce: 3 };
const BOND: EscrowId = EscrowId { depositor: B, nonce: 1 };
const RACED: EscrowId = EscrowId { depositor: D, nonce: 6 };
/// The timed escrow expires at round 60. With every message taking 10
/// ticks a round takes 30, so that is tick 1770.
const TIMED_EXPIRY: u64 = 60;

fn scenario(n: usize, f: usize, byzantine: &[usize]) -> Sim<Wire, Seen> {
    let depositor: Plan = [
        to_all(
            n,
            0,
            &[
                open(D, B, 200, 0, 0),
                release(D, TRADE, 1),
                open(D, B, 100, 0, 2),
                open(D, B, 50, TIMED_EXPIRY, 3),
                refund(D, TIMED, 4), // far too early
            ],
        ),
        to_all(n, 3000, &[refund(D, TIMED, 5), open(D, B, 80, 0, 6)]),
        to_all(n, 4500, &[release(D, RACED, 7)]),
    ]
    .concat();
    // B returns one escrow, then posts an indefinite bond in D's favour and
    // tries to take it back.
    let beneficiary: Plan = to_all(n, 900, &[refund(B, RETURNED, 0), open(B, D, 300, 0, 1), refund(B, BOND, 2)]);
    let arbitrator: Plan = [to_all(n, 2400, &[resolve(A, BOND, 120, 0)]), to_all(n, 4500, &[resolve(A, RACED, 0, 1)])].concat();
    let outsider: Plan = to_all(n, 1800, &[release(X, BOND, 0), refund(X, BOND, 1), resolve(X, BOND, 300, 2)]);

    let opening = [(D, 1000), (B, 500), (A, 100), (X, 100)];
    let net = |_: u64, _: NodeId, _: NodeId, _: &Wire, _: &mut TestRng| Fate::Deliver { delay: 10 };
    build(n, f, byzantine, &opening, vec![depositor, beneficiary, arbitrator, outsider], Box::new(net), 5)
}

/// Final receipts at a client, as outcome and execution round by nonce.
fn receipts(sim: &Sim<Wire, Seen>, node: NodeId) -> BTreeMap<u64, (Outcome, u64)> {
    finals(sim, node)
        .into_iter()
        .filter_map(|(_, notice)| match notice {
            Notice::Receipt { op, outcome, round } => Some((op.nonce(), (outcome, round))),
            _ => None,
        })
        .collect()
}

fn outcomes(sim: &Sim<Wire, Seen>, node: NodeId) -> Vec<Outcome> {
    receipts(sim, node).values().map(|(outcome, _)| *outcome).collect()
}

#[test]
fn escrows_and_bonds_settle_correctly_under_byzantine_validators() {
    use Outcome::{Applied, Rejected};
    for (n, f, byzantine) in [(4usize, 1usize, vec![3usize]), (7, 2, vec![2, 5]), (4, 1, vec![])] {
        let mut sim = scenario(n, f, &byzantine);
        sim.run(Limits { until: 9_000, ..Limits::default() });
        let (depositor, beneficiary, arbitrator, outsider) = (n, n + 1, n + 2, n + 3);

        // The race: exactly one of the depositor's release and the
        // arbitrator's dismissal settled the last escrow.
        let release_won = receipts(&sim, depositor)[&7].0 == Applied;
        let ruling_won = receipts(&sim, arbitrator)[&1].0 == Applied;
        assert!(release_won != ruling_won, "n = {n}: release {release_won}, ruling {ruling_won}");
        let loser = Rejected(Reason::NoSuchEscrow);

        // What each client was told, with f + 1 matching receipts each.
        let early = Rejected(Reason::NotExpired);
        assert_eq!(
            outcomes(&sim, depositor),
            vec![Applied, Applied, Applied, Applied, early, Applied, Applied, if release_won { Applied } else { loser }],
            "n = {n}: depositor"
        );
        assert_eq!(outcomes(&sim, beneficiary), vec![Applied, Applied, early], "n = {n}: beneficiary");
        assert_eq!(outcomes(&sim, arbitrator), vec![Applied, if ruling_won { Applied } else { loser }], "n = {n}: arbitrator");
        assert_eq!(outcomes(&sim, outsider), vec![Rejected(Reason::NotAuthorized); 3], "n = {n}: outsider");

        // The timed escrow: refused before its expiry round, granted after.
        let timed = receipts(&sim, depositor);
        assert!(timed[&4].1 < TIMED_EXPIRY && timed[&5].1 >= TIMED_EXPIRY, "n = {n}: rounds {} and {}", timed[&4].1, timed[&5].1);

        // Every honest validator ends in the same, correct state, and the
        // supply was intact after every block along the way.
        assert_supply_never_moved(&sim, SUPPLY);
        let honest: Vec<usize> = (0..n).filter(|v| !byzantine.contains(v)).collect();
        let states = final_states(&sim, &honest);
        let (to_beneficiary, to_depositor) = if release_won { (80, 0) } else { (0, 80) };
        for (balances, escrowed, total) in &states {
            assert_eq!(balances, &states[0].0, "n = {n}: validators disagree");
            assert_eq!((*escrowed, *total), (0, SUPPLY), "n = {n}: every escrow is settled");
            // D: eight operations; 200 released away, 100 and 50 returned,
            // 120 awarded from the bond, 80 locked in the raced escrow.
            assert_eq!(balances[&D], 1000 - 8 * FEE - 200 + 120 - 80 + to_depositor, "n = {n}: depositor");
            // B: three operations; 200 received, 300 bonded, 180 of it returned.
            assert_eq!(balances[&B], 500 - 3 * FEE + 200 - 300 + 180 + to_beneficiary, "n = {n}: beneficiary");
            assert_eq!(balances[&A], 100 - 2 * FEE, "n = {n}: the arbitrator only ever pays fees");
            assert_eq!(balances[&X], 100 - 3 * FEE, "n = {n}: the outsider paid for three refusals");
            let fees: Amount = (0..n as AccountId).map(|i| balances[&(FEES + i)]).sum();
            assert_eq!(fees, 16 * FEE, "n = {n}: sixteen operations paid a fee");
        }

        // The other parties of each escrow were told, with f + 1 matching
        // notices, when it opened and how it closed.
        let told = |node: NodeId| -> Vec<Notice> { finals(&sim, node).into_iter().map(|(_, n)| n).collect() };
        let opened = |node: NodeId| -> Vec<EscrowId> {
            let mut ids: Vec<EscrowId> = told(node)
                .iter()
                .filter_map(|n| match n {
                    Notice::EscrowOpened { id, .. } => Some(*id),
                    _ => None,
                })
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(opened(beneficiary), vec![TRADE, RETURNED, TIMED, RACED]);
        assert_eq!(opened(arbitrator), vec![TRADE, RETURNED, TIMED, RACED, BOND]);
        assert_eq!(opened(depositor), vec![BOND]);
        let bond = Escrow { depositor: B, beneficiary: D, arbitrator: A, amount: 300, expires_at_round: 0 };
        assert!(told(depositor).iter().any(|n| matches!(n, Notice::EscrowOpened { id, escrow, .. } if *id == BOND && *escrow == bond)));

        let closed = |node: NodeId, escrow: EscrowId| -> Vec<(Amount, Amount, AccountId)> {
            told(node)
                .iter()
                .filter_map(|n| match n {
                    Notice::EscrowClosed { id, to_beneficiary, to_depositor, by, .. } if *id == escrow => {
                        Some((*to_beneficiary, *to_depositor, *by))
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(closed(beneficiary, TRADE), vec![(200, 0, D)]);
        assert_eq!(closed(depositor, RETURNED), vec![(0, 100, B)]);
        assert_eq!(closed(beneficiary, TIMED), vec![(0, 50, D)]);
        // The bond: 120 to its beneficiary D, 180 back to its depositor B.
        assert_eq!(closed(depositor, BOND), vec![(120, 180, A)]);
        assert_eq!(closed(beneficiary, BOND), vec![(120, 180, A)]);
        assert_eq!(closed(arbitrator, BOND), vec![], "the one who acted gets a receipt instead");
        let winner = if release_won { D } else { A };
        assert_eq!(closed(beneficiary, RACED), vec![(to_beneficiary, to_depositor, winner)], "n = {n}: one settlement, told once");

        // Nothing a Byzantine validator proposed in someone's name got through:
        // every final "expired" notice is about an operation its account never sent.
        let sent: Vec<Op> = [
            open(D, B, 200, 0, 0), release(D, TRADE, 1), open(D, B, 100, 0, 2), open(D, B, 50, TIMED_EXPIRY, 3),
            refund(D, TIMED, 4), refund(D, TIMED, 5), open(D, B, 80, 0, 6), release(D, RACED, 7),
            refund(B, RETURNED, 0), open(B, D, 300, 0, 1), refund(B, BOND, 2),
            resolve(A, BOND, 120, 0), resolve(A, RACED, 0, 1),
            release(X, BOND, 0), refund(X, BOND, 1), resolve(X, BOND, 300, 2),
        ]
        .to_vec();
        let mut forgeries_dropped = 0;
        for node in [depositor, beneficiary, arbitrator, outsider] {
            for notice in told(node) {
                if let Notice::Expired { op } = notice {
                    assert!(!sent.contains(&op), "n = {n}: a genuine operation expired: {op:?}");
                    forgeries_dropped += 1;
                }
            }
        }
        assert_eq!(forgeries_dropped > 0, !byzantine.is_empty(), "n = {n}");
    }
}
