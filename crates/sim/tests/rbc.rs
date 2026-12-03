//! M0 exit criterion: a toy protocol runs under fault injection.
//!
//! Reliable broadcast is run over thousands of randomized schedules with
//! Byzantine nodes and a partially synchronous network. A negative control
//! with one Byzantine node too many shows that the harness does detect
//! violations when the fault assumption is broken.

use itl_sim::net::{Fate, PartialSynchrony};
use itl_sim::rbc::{check, Chaos, Honest, RbcMsg, Silent, TwoFaced, Value, Violation};
use itl_sim::{Limits, Node, NodeId, Outcome, Sim, MASK_BYTES};
use itl_testkit::TestRng;

type RbcNode = Box<dyn Node<RbcMsg, Value>>;

fn random_network(rng: &mut TestRng, drops: bool) -> PartialSynchrony {
    PartialSynchrony {
        gst: rng.range(0, 2_000),
        delta: rng.range(1, 50),
        pre_gst_max_delay: rng.range(1, 5_000),
        pre_gst_drop_per_mille: if drops { rng.range(1, 300) } else { 0 },
    }
}

/// Choose `count` distinct node ids.
fn pick(rng: &mut TestRng, n: usize, count: usize) -> Vec<NodeId> {
    let mut ids: Vec<NodeId> = (0..n).collect();
    for i in (1..n).rev() {
        ids.swap(i, rng.below(i as u64 + 1) as usize);
    }
    ids.truncate(count);
    ids
}

fn honest_ids(n: usize, byzantine: &[NodeId]) -> Vec<NodeId> {
    (0..n).filter(|i| !byzantine.contains(i)).collect()
}

fn pool() -> Vec<Value> {
    vec![b"alpha".to_vec(), b"beta".to_vec(), b"gamma".to_vec()]
}

/// A random Byzantine behaviour for a node that is not the sender.
fn byzantine_bystander(rng: &mut TestRng, n: usize) -> RbcNode {
    match rng.below(3) {
        0 => Box::new(Silent),
        1 => Box::new(Chaos { pool: pool(), budget: 200 }),
        _ => {
            let p = pool();
            let value_for = (0..n).map(|_| Some(p[rng.below(3) as usize].clone())).collect();
            Box::new(TwoFaced { is_sender: false, value_for })
        }
    }
}

#[test]
fn honest_sender_with_up_to_f_byzantine_nodes() {
    let mut rng = TestRng::new(100);
    for (n, f) in [(4usize, 1usize), (7, 2), (10, 3)] {
        for _ in 0..600 {
            let faulty = rng.below(f as u64 + 1) as usize;
            let byzantine = pick(&mut rng, n, faulty);
            let honest = honest_ids(n, &byzantine);
            let sender = honest[rng.below(honest.len() as u64) as usize];
            let input_len = rng.below(40) as usize;
            let input: Value = rng.bytes(input_len);

            let nodes: Vec<RbcNode> = (0..n)
                .map(|i| {
                    if byzantine.contains(&i) {
                        byzantine_bystander(&mut rng, n)
                    } else {
                        Box::new(Honest::new(n, f, sender, Some(input.clone()))) as RbcNode
                    }
                })
                .collect();
            let seed = rng.next_u64();
            let mut sim = Sim::new(nodes, Box::new(random_network(&mut rng, false)), seed);
            assert_eq!(sim.run(Limits::default()), Outcome::Quiescent);
            check(sim.outputs(), &honest, Some(&input), true)
                .unwrap_or_else(|v| panic!("n={n} f={f} seed={seed} byzantine={byzantine:?}: {v:?}"));
        }
    }
}

#[test]
fn byzantine_sender_cannot_split_honest_nodes() {
    let mut rng = TestRng::new(101);
    let mut runs_with_delivery = 0;
    let mut runs_without_delivery = 0;
    for (n, f) in [(4usize, 1usize), (7, 2), (10, 3)] {
        for _ in 0..600 {
            let byzantine = pick(&mut rng, n, f);
            let honest = honest_ids(n, &byzantine);
            let sender = byzantine[0];
            let p = pool();

            let nodes: Vec<RbcNode> = (0..n)
                .map(|i| {
                    if i == sender {
                        if rng.chance(1, 4) {
                            Box::new(Chaos { pool: pool(), budget: 300 }) as RbcNode
                        } else {
                            // Equivocate: each recipient hears one of two or three stories.
                            let stories = rng.range(1, 3);
                            let value_for =
                                (0..n).map(|_| Some(p[rng.below(stories) as usize].clone())).collect();
                            Box::new(TwoFaced { is_sender: true, value_for })
                        }
                    } else if byzantine.contains(&i) {
                        byzantine_bystander(&mut rng, n)
                    } else {
                        Box::new(Honest::new(n, f, sender, None))
                    }
                })
                .collect();
            let seed = rng.next_u64();
            let mut sim = Sim::new(nodes, Box::new(random_network(&mut rng, false)), seed);
            assert_eq!(sim.run(Limits::default()), Outcome::Quiescent);
            check(sim.outputs(), &honest, None, true)
                .unwrap_or_else(|v| panic!("n={n} f={f} seed={seed} byzantine={byzantine:?}: {v:?}"));
            if sim.outputs().iter().any(|o| honest.contains(&o.node)) {
                runs_with_delivery += 1;
            } else {
                runs_without_delivery += 1;
            }
        }
    }
    // The schedules must cover both outcomes, or the test proves little.
    assert!(runs_with_delivery > 100, "only {runs_with_delivery} runs delivered");
    assert!(runs_without_delivery > 100, "only {runs_without_delivery} runs were blocked");
}

#[test]
fn safety_holds_when_the_network_drops_messages() {
    // With loss before GST and no retransmission, liveness is not expected.
    // Agreement and integrity must hold regardless.
    let mut rng = TestRng::new(102);
    for _ in 0..1500 {
        let (n, f) = (7usize, 2usize);
        let byzantine = pick(&mut rng, n, f);
        let honest = honest_ids(n, &byzantine);
        let sender = rng.below(n as u64) as usize;
        let input = b"value".to_vec();
        let nodes: Vec<RbcNode> = (0..n)
            .map(|i| {
                if byzantine.contains(&i) {
                    Box::new(Chaos { pool: pool(), budget: 300 }) as RbcNode
                } else {
                    Box::new(Honest::new(n, f, sender, Some(input.clone())))
                }
            })
            .collect();
        let seed = rng.next_u64();
        let mut sim = Sim::new(nodes, Box::new(random_network(&mut rng, true)), seed);
        sim.run(Limits::default());
        let honest_input = honest.contains(&sender).then_some(&input);
        check(sim.outputs(), &honest, honest_input, false).unwrap_or_else(|v| panic!("seed={seed}: {v:?}"));
    }
}

#[test]
fn negative_control_one_byzantine_node_too_many_breaks_agreement() {
    // n = 4 tolerates one Byzantine node. With two colluding, the sender and
    // a helper tell node 2 "alpha" and node 3 "beta", and each honest node
    // sees a full quorum for its own story. The checker must catch it.
    let (n, f) = (4usize, 1usize);
    let story = |a: &[u8], b: &[u8]| vec![None, None, Some(a.to_vec()), Some(b.to_vec())];
    let mut violations = 0;
    for seed in 0..50 {
        let nodes: Vec<RbcNode> = vec![
            Box::new(TwoFaced { is_sender: true, value_for: story(b"alpha", b"beta") }),
            Box::new(TwoFaced { is_sender: false, value_for: story(b"alpha", b"beta") }),
            Box::new(Honest::new(n, f, 0, None)),
            Box::new(Honest::new(n, f, 0, None)),
        ];
        let mut sim = Sim::new(nodes, Box::new(PartialSynchrony::synchronous(10)), seed);
        assert_eq!(sim.run(Limits::default()), Outcome::Quiescent);
        match check(sim.outputs(), &[2, 3], None, true) {
            Err(Violation::Agreement { .. }) => violations += 1,
            other => panic!("seed {seed}: expected an agreement violation, got {other:?}"),
        }
    }
    assert_eq!(violations, 50);
}

#[test]
fn runs_are_reproducible_from_the_seed() {
    let run = |seed: u64| {
        let (n, f) = (7usize, 2usize);
        let mut nodes: Vec<RbcNode> = (0..n - 1)
            .map(|_| Box::new(Honest::new(n, f, 0, Some(b"reproducible".to_vec()))) as RbcNode)
            .collect();
        nodes.push(Box::new(Chaos { pool: pool(), budget: 100 }));
        let net = PartialSynchrony { gst: 500, delta: 20, pre_gst_max_delay: 2_000, pre_gst_drop_per_mille: 0 };
        let mut sim = Sim::new(nodes, Box::new(net), seed);
        sim.run(Limits::default());
        (sim.trace_digest(), sim.outputs().to_vec(), sim.stats().clone())
    };
    assert_eq!(run(42), run(42));
    assert_ne!(run(42).0, run(43).0);
}

#[test]
fn a_scripted_network_can_target_one_link() {
    // Hold every message to node 3 until time 10_000. The other three nodes
    // form a quorum and deliver early; node 3 delivers once the adversary
    // lets go. This is the shape of schedule a GST-based model allows.
    let (n, f) = (4usize, 1usize);
    let nodes: Vec<RbcNode> =
        (0..n).map(|_| Box::new(Honest::new(n, f, 0, Some(b"v".to_vec()))) as RbcNode).collect();
    let net = |now: u64, _from: NodeId, to: NodeId, _msg: &RbcMsg, _rng: &mut TestRng| {
        if to == 3 {
            Fate::Deliver { delay: 10_000u64.saturating_sub(now).max(1) }
        } else {
            Fate::Deliver { delay: 5 }
        }
    };
    let mut sim = Sim::new(nodes, Box::new(net), 1);
    assert_eq!(sim.run(Limits { until: 9_999, ..Limits::default() }), Outcome::TimeLimit);
    let early: Vec<NodeId> = sim.outputs().iter().map(|o| o.node).collect();
    assert_eq!(early.len(), 3);
    assert!(!early.contains(&3));
    assert_eq!(sim.run(Limits::default()), Outcome::Quiescent);
    check(sim.outputs(), &[0, 1, 2, 3], Some(&b"v".to_vec()), true).unwrap();
}

#[test]
fn pad_consumption_is_metered_per_message_kind() {
    // Four honest nodes, one broadcast of a 10-byte value. Messages a node
    // sends to itself are free, so each broadcast costs n - 1 = 3 messages.
    let (n, f) = (4usize, 1usize);
    let value = vec![7u8; 10];
    let nodes: Vec<RbcNode> =
        (0..n).map(|_| Box::new(Honest::new(n, f, 0, Some(value.clone()))) as RbcNode).collect();
    let mut sim = Sim::new(nodes, Box::new(PartialSynchrony::synchronous(10)), 9);
    assert_eq!(sim.run(Limits::default()), Outcome::Quiescent);

    let stats = sim.stats();
    assert_eq!(stats.by_kind["rbc.init"].sent, 3);
    assert_eq!(stats.by_kind["rbc.echo"].sent, 12);
    assert_eq!(stats.by_kind["rbc.ready"].sent, 12);
    assert_eq!(stats.messages_sent(), 27);
    let payload = 27 * (1 + value.len() as u64);
    assert_eq!(stats.pad_bytes(false), 27 * MASK_BYTES);
    assert_eq!(stats.pad_bytes(true), 27 * MASK_BYTES + payload);
    for kind in stats.by_kind.values() {
        assert_eq!(kind.delivered, kind.sent);
        assert_eq!(kind.dropped, 0);
    }
}
