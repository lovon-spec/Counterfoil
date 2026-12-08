//! The hooks a long-running validator needs: pruning of old rounds, the idle
//! delay before an empty proposal, and proposals that repeat another
//! leader's bytes. Four correct parties are driven directly, with every
//! message delivered in the order it was sent.

use itl_consensus::{Config, Msg, Node, Output, PartyId, PolyFingerprinter};
use itl_primitives::Fp127;
use itl_testkit::TestRng;
use std::collections::VecDeque;

struct Committee {
    nodes: Vec<Node<PolyFingerprinter>>,
    queue: VecDeque<(PartyId, PartyId, Msg)>,
    logs: Vec<Vec<(u64, Vec<u8>)>>,
    timers: Vec<(PartyId, u64)>,
    inits: Vec<(u64, Vec<u8>)>,
}

impl Committee {
    #[allow(clippy::needless_range_loop)]
    fn new(n: usize) -> Self {
        let mut rng = TestRng::new(3);
        let mut keys = vec![vec![Fp127::new(0); n]; n];
        for i in 0..n {
            for j in i + 1..n {
                let k = Fp127::new((rng.next_u64() as u128) << 64 | rng.next_u64() as u128);
                keys[i][j] = k;
                keys[j][i] = k;
            }
        }
        let cfg = Config { n, f: (n - 1) / 3, round_timeout: 1000 };
        let nodes = (0..n).map(|i| Node::new(i as PartyId, cfg, PolyFingerprinter::new(keys[i].clone()))).collect();
        Self { nodes, queue: VecDeque::new(), logs: vec![Vec::new(); n], timers: Vec::new(), inits: Vec::new() }
    }

    fn absorb(&mut self, from: PartyId, outputs: Vec<Output>) {
        for output in outputs {
            match output {
                Output::Send { to, msg } => {
                    if let Msg::Init { round, proposal } = &msg {
                        if to == (from + 1) % self.nodes.len() as PartyId {
                            self.inits.push((*round, proposal.block.clone()));
                        }
                    }
                    self.queue.push_back((to, from, msg));
                }
                Output::SetTimer { round, .. } => self.timers.push((from, round)),
                Output::Deliver { round, block } => self.logs[from as usize].push((round, block)),
            }
        }
    }

    fn start(&mut self) {
        for i in 0..self.nodes.len() {
            let outputs = self.nodes[i].start();
            self.absorb(i as PartyId, outputs);
        }
    }

    /// Deliver queued messages until none are left or `stop` says so.
    fn run(&mut self, mut stop: impl FnMut(&Self) -> bool) {
        while let Some((to, from, msg)) = self.queue.pop_front() {
            let outputs = self.nodes[to as usize].on_message(from, msg);
            self.absorb(to, outputs);
            if stop(self) {
                return;
            }
        }
    }
}

#[test]
fn old_rounds_are_pruned_and_the_log_is_unaffected() {
    let mut c = Committee::new(4);
    for (i, node) in c.nodes.iter_mut().enumerate() {
        for k in 0..400 {
            node.submit(format!("block {k} of party {i}").into_bytes());
        }
    }
    c.start();
    c.run(|c| c.logs.iter().all(|log| log.len() >= 1200));

    for i in 0..4 {
        assert_eq!(c.logs[i][..1200], c.logs[0][..1200], "party {i} delivered a different log");
        let node = &c.nodes[i];
        assert!(node.current_round() > 1200);
        // 256 rounds are kept below the delivered log, plus the few in flight.
        assert!(node.tracked_rounds() <= 256 + 8, "party {i} holds {} rounds", node.tracked_rounds());
        assert!(node.pruned_below() >= 900, "party {i} pruned below {}", node.pruned_below());
    }
    // Messages for pruned rounds are ignored and create no state.
    let before = c.nodes[0].tracked_rounds();
    for round in 1..500 {
        assert!(c.nodes[0].on_message(1, Msg::Commit { round }).is_empty());
        assert!(c.nodes[0].on_message(2, Msg::Pull { round }).is_empty());
    }
    assert_eq!(c.nodes[0].tracked_rounds(), before);
    // A round inside the retained window can still be pulled.
    let recent = c.nodes[0].pruned_below() + 10;
    let answer = c.nodes[0].on_message(1, Msg::Pull { round: recent });
    assert!(matches!(answer.as_slice(), [Output::Send { to: 1, msg: Msg::Content { .. } }]), "{answer:?}");
}

#[test]
fn a_leader_repeats_another_leaders_bytes_when_it_means_them_too() {
    // Parties 0 and 1 lead rounds 1 and 2 and both want to say the same
    // thing, as two validators vouching for one ledger operation do. Party 1
    // proposes before round 1 has committed. It must still say it.
    let mut c = Committee::new(4);
    c.nodes[0].set_proposal(b"same statement".to_vec());
    c.nodes[1].set_proposal(b"same statement".to_vec());
    c.start();
    c.run(|c| c.inits.len() >= 2);
    assert_eq!(c.inits[0], (1, b"same statement".to_vec()));
    assert_eq!(c.inits[1], (2, b"same statement".to_vec()), "party 1 dropped its own statement");
    assert!(c.logs.iter().all(|log| log.is_empty()), "round 1 had not committed when party 1 proposed");

    // A party does not repeat itself: once its own block is delivered it has
    // nothing left to propose.
    c.run(|c| c.logs.iter().all(|log| log.len() >= 2));
    c.run(|c| c.inits.len() >= 6);
    assert_eq!(c.inits[4], (5, Vec::new()), "party 0 leads round 5 with nothing new to say");
}

#[test]
fn an_idle_leader_waits_before_proposing_an_empty_block() {
    let mut c = Committee::new(4);
    for node in c.nodes.iter_mut() {
        node.set_idle_delay(50);
    }
    c.start();
    // The leader of round 1 has nothing to propose: no Init, a timer instead.
    assert!(c.queue.is_empty());
    let propose_timer = c.timers.iter().find(|(party, id)| *party == 0 && *id != 1).map(|(_, id)| *id).unwrap();
    let outputs = c.nodes[0].on_timer(propose_timer);
    assert!(outputs.iter().any(|o| matches!(o, Output::Send { msg: Msg::Init { round: 1, .. }, .. })));
    // Firing it again does nothing.
    assert!(c.nodes[0].on_timer(propose_timer).is_empty());

    // With something to say, the leader does not wait.
    let mut c = Committee::new(4);
    for node in c.nodes.iter_mut() {
        node.set_idle_delay(50);
    }
    c.nodes[0].set_proposal(b"urgent".to_vec());
    c.start();
    assert!(c.queue.iter().any(|(_, _, msg)| matches!(msg, Msg::Init { round: 1, .. })));
}
