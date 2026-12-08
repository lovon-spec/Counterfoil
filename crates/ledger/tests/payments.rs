//! Payments end to end in the simulator: clients ask validators, validators
//! agree on blocks with the real consensus protocol, the ledger executes,
//! and clients collect receipts. Byzantine validators forge transfers,
//! replay executed ones, vouch for everything and send false notices.

mod common;

use common::{assert_supply_never_moved, build, final_states, finals, to_all, Plan, Seen, Wire, CLIENT, FEES};
use itl_ledger::{AccountId, Amount, Notice, Op, Outcome};
use itl_sim::net::PartialSynchrony;
use itl_sim::{Limits, NodeId, Sim};

const OPENING: [(AccountId, Amount); 3] = [(CLIENT, 1000), (CLIENT + 1, 500), (CLIENT + 2, 0)];

fn committee(n: usize, f: usize, byzantine: &[usize], plans: [Plan; 3], seed: u64) -> Sim<Wire, Seen> {
    build(n, f, byzantine, &OPENING, plans.into(), Box::new(PartialSynchrony::synchronous(10)), seed)
}

#[test]
fn payments_settle_and_forgeries_do_not() {
    for (n, f, byzantine) in [(4usize, 1usize, vec![3usize]), (7, 2, vec![2, 5]), (4, 1, vec![])] {
        // Client 0 pays client 1 three times; client 1 pays client 2 once.
        let a_to_b: Vec<Op> =
            (0..3).map(|nonce| Op::Transfer { from: CLIENT, to: CLIENT + 1, amount: 100, fee: 7, nonce }).collect();
        let b_to_c = Op::Transfer { from: CLIENT + 1, to: CLIENT + 2, amount: 50, fee: 7, nonce: 0 };
        let mut sim = committee(n, f, &byzantine, [to_all(n, 0, &a_to_b), to_all(n, 0, &[b_to_c]), vec![]], 11);
        sim.run(Limits { until: 6_000, ..Limits::default() });

        // Every honest validator ends with the same, correct balances.
        let honest: Vec<usize> = (0..n).filter(|v| !byzantine.contains(v)).collect();
        let states = final_states(&sim, &honest);
        assert_supply_never_moved(&sim, 1500);
        for (balances, escrowed, total) in &states {
            assert_eq!(balances, &states[0].0, "n = {n}: validators disagree");
            assert_eq!((*escrowed, *total), (0, 1500));
            assert_eq!(balances[&CLIENT], 1000 - 3 * 107, "n = {n}: only the three real payments left account 0");
            assert_eq!(balances[&(CLIENT + 1)], 500 + 300 - 57);
            assert_eq!(balances[&(CLIENT + 2)], 50);
            let fees: Amount = (0..n as AccountId).map(|i| balances[&(FEES + i)]).sum();
            assert_eq!(fees, 4 * 7, "n = {n}: every fee went to validators");
        }

        // Each client holds f + 1 matching notices for exactly what happened.
        let heard = finals(&sim, n);
        let mut payer: Vec<&(u64, Notice)> = heard.iter().filter(|(_, n)| matches!(n, Notice::Receipt { .. })).collect();
        // Notices travel separately, so they need not become final in nonce order.
        payer.sort_by_key(|(_, n)| match n {
            Notice::Receipt { op, .. } => op.nonce(),
            _ => 0,
        });
        assert_eq!(payer.len(), 3, "n = {n}: {payer:?}");
        for (nonce, (_, notice)) in payer.iter().enumerate() {
            assert!(
                matches!(notice, Notice::Receipt { op, outcome: Outcome::Applied, .. } if op.nonce() == nonce as u64),
                "n = {n}: receipt {nonce} is {notice:?}"
            );
        }
        // Whatever else the payer hears is a forged proposal in its name
        // being dropped, which is how it learns that someone tried.
        for (_, notice) in &heard {
            if let Notice::Expired { op } = notice {
                assert!(matches!(op, Op::Transfer { to, .. } if *to >= FEES), "n = {n}: a genuine payment expired: {op:?}");
            }
        }
        assert_eq!(heard.iter().any(|(_, n)| matches!(n, Notice::Expired { .. })), !byzantine.is_empty());
        let middle = finals(&sim, n + 1);
        assert_eq!(middle.iter().filter(|(_, n)| matches!(n, Notice::Credit { .. })).count(), 3);
        assert_eq!(middle.iter().filter(|(_, n)| matches!(n, Notice::Receipt { .. })).count(), 1);
        let last = finals(&sim, n + 2);
        assert_eq!(last.len(), 1, "n = {n}: the false credit must not become final: {last:?}");
        assert!(matches!(&last[0].1, Notice::Credit { op, .. } if *op == b_to_c));

        println!(
            "n = {n}, {} Byzantine: first payment final at the payer after {} delays, last after {}",
            byzantine.len(),
            payer.iter().map(|(t, _)| t / 10).min().unwrap(),
            payer.iter().map(|(t, _)| t / 10).max().unwrap()
        );
    }
}

#[test]
fn a_payer_who_tells_validators_different_things_gets_at_most_one_payment() {
    for split in 0..=4usize {
        let n = 4;
        // Validators below `split` hear "pay client 1", the rest "pay client 2".
        let to_b = Op::Transfer { from: CLIENT, to: CLIENT + 1, amount: 400, fee: 5, nonce: 0 };
        let to_c = Op::Transfer { from: CLIENT, to: CLIENT + 2, amount: 400, fee: 5, nonce: 0 };
        let requests: Plan = (0..n).map(|v: NodeId| (0, v, if v < split { to_b } else { to_c })).collect();
        let mut sim = committee(n, 1, &[3], [requests, vec![], vec![]], 20 + split as u64);
        sim.run(Limits { until: 8_000, ..Limits::default() });

        let states = final_states(&sim, &[0, 1, 2]);
        assert_supply_never_moved(&sim, 1500);
        for (balances, _, total) in &states {
            assert_eq!(balances, &states[0].0, "split {split}: validators disagree");
            assert_eq!(*total, 1500);
        }
        let b = &states[0].0;
        let paid_b = b[&(CLIENT + 1)] - 500;
        let paid_c = b[&(CLIENT + 2)];
        assert!(paid_b + paid_c <= 400, "split {split}: both payments went through");
        assert_eq!(b[&CLIENT], if paid_b + paid_c == 400 { 595 } else { 1000 });
        // With three honest validators told the same thing, it must settle.
        if split == 0 {
            assert_eq!(paid_c, 400);
        }
        if split >= 3 {
            assert_eq!(paid_b, 400);
        }
    }
}
