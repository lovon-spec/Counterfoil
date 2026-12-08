//! Throwaway review tests.

use itl_consensus::{Config, Fingerprinter, Msg, Node as Consensus, Output, PartyId, PolyFingerprinter, Proposal, Round};
use itl_primitives::Fp127;
use itl_sim::net::Fate;
use itl_sim::{Ctx, Limits, Node, NodeId, Payload, Sim};
use itl_testkit::TestRng;

#[derive(Clone, Debug)]
struct Wire(Msg);

impl Payload for Wire {
    fn kind(&self) -> &'static str {
        match self.0 {
            Msg::Init { .. } => "init",
            Msg::Echo { .. } => "echo",
            Msg::Ready { .. } => "ready",
            Msg::Pull { .. } => "pull",
            Msg::Content { .. } => "content",
            Msg::Commit { .. } => "commit",
            Msg::Raise { .. } => "raise",
            Msg::Accept { .. } => "accept",
        }
    }
    fn wire_len(&self) -> usize {
        self.0.wire_len()
    }
}

type Delivered = (Round, Vec<u8>);
type Party = Box<dyn Node<Wire, Delivered>>;

#[allow(clippy::needless_range_loop)]
fn pairwise_keys(n: usize, rng: &mut TestRng) -> Vec<Vec<Fp127>> {
    let mut keys = vec![vec![Fp127::new(0); n]; n];
    for i in 0..n {
        for j in i + 1..n {
            let k = Fp127::new((rng.next_u64() as u128) << 64 | rng.next_u64() as u128);
            keys[i][j] = k;
            keys[j][i] = k;
        }
    }
    keys
}

fn apply(outputs: Vec<Output>, ctx: &mut Ctx<Wire, Delivered>) {
    for output in outputs {
        match output {
            Output::Send { to, msg } => ctx.send(to as NodeId, Wire(msg)),
            Output::SetTimer { round, after } => ctx.set_timer(after, round),
            Output::Deliver { round, block } => ctx.output((round, block)),
            Output::Committed { .. } => {}
        }
    }
}

struct Honest {
    node: Consensus<PolyFingerprinter>,
    blocks: Vec<Vec<u8>>,
    trace: bool,
}

impl Node<Wire, Delivered> for Honest {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Delivered>) {
        for block in self.blocks.drain(..) {
            self.node.submit(block);
        }
        apply(self.node.start(), ctx);
    }
    fn on_message(&mut self, from: NodeId, msg: Wire, ctx: &mut Ctx<Wire, Delivered>) {
        let before = self.node.current_round();
        let outs = self.node.on_message(from as PartyId, msg.0);
        if self.trace {
            for o in &outs {
                if let Output::Send { to: 0, msg } = o {
                    match msg {
                        Msg::Raise { round } => println!("t={} party {} RAISE round {round}", ctx.now(), ctx.me()),
                        Msg::Commit { round } => println!("t={} party {} VOTE round {round}", ctx.now(), ctx.me()),
                        Msg::Init { round, proposal } => println!(
                            "t={} party {} PROPOSE round {round} parent {} block {:?}",
                            ctx.now(),
                            ctx.me(),
                            proposal.parent,
                            String::from_utf8_lossy(&proposal.block)
                        ),
                        _ => {}
                    }
                }
            }
            if self.node.current_round() != before {
                println!("t={} party {} enters round {}", ctx.now(), ctx.me(), self.node.current_round());
            }
        }
        apply(outs, ctx);
        assert!(self.node.is_consistent());
    }
    fn on_timer(&mut self, id: u64, ctx: &mut Ctx<Wire, Delivered>) {
        let outs = self.node.on_timer(id);
        if self.trace {
            for o in &outs {
                if let Output::Send { to: 0, msg: Msg::Raise { round } } = o {
                    println!("t={} party {} RAISE round {round} (timer)", ctx.now(), ctx.me());
                }
            }
        }
        apply(outs, ctx);
    }
}

fn content_bytes(round: Round, p: &Proposal) -> Vec<u8> {
    let mut bytes = b"itl.rbc.v1".to_vec();
    bytes.extend_from_slice(&round.to_le_bytes());
    bytes.extend_from_slice(&p.parent.to_le_bytes());
    bytes.extend_from_slice(&p.block);
    bytes
}

/// Sends a fixed list of messages at start and is silent afterwards.
struct Scripted {
    msgs: Vec<(NodeId, Msg)>,
}

impl Node<Wire, Delivered> for Scripted {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Delivered>) {
        for (to, m) in self.msgs.drain(..) {
            ctx.send(to, Wire(m));
        }
    }
    fn on_message(&mut self, _: NodeId, _: Wire, _: &mut Ctx<Wire, Delivered>) {}
}

/// n = 7, f = 2, synchronous from time 0 with every delay <= delta = 10.
/// Byzantine parties 0 (leader of round 1) and 6 give the round-1 content to
/// correct parties 2, 3, 4 only. Parties 1 and 5 must pull it. Party 1 leads
/// round 2. Returns the logs of the correct parties.
fn withheld_then_correct_leader(round_timeout: u64, trace: bool) -> Vec<(u64, NodeId, Delivered)> {
    let (n, f) = (7usize, 2usize);
    let cfg = Config { n, f, round_timeout };
    let keys = pairwise_keys(n, &mut TestRng::new(11));
    let k_set = [2usize, 3, 4];
    let c = Proposal { parent: 0, block: b"byz round 1".to_vec() };
    let parties: Vec<Party> = (0..n)
        .map(|i| {
            if i == 0 || i == 6 {
                let fp = PolyFingerprinter::new(keys[i].clone());
                let mut msgs = Vec::new();
                for &k in &k_set {
                    let tag = fp.fingerprint(k as PartyId, &content_bytes(1, &c));
                    if i == 0 {
                        msgs.push((k, Msg::Init { round: 1, proposal: c.clone() }));
                    }
                    msgs.push((k, Msg::Echo { round: 1, fp: tag }));
                    msgs.push((k, Msg::Ready { round: 1, fp: tag }));
                }
                for to in 1..6 {
                    msgs.push((to, Msg::Commit { round: 1 }));
                    msgs.push((to, Msg::Raise { round: 2 }));
                    msgs.push((to, Msg::Accept { round: 2 }));
                }
                Box::new(Scripted { msgs }) as Party
            } else {
                let blocks = (0..3).map(|b| format!("block {b} from party {i}").into_bytes()).collect();
                Box::new(Honest {
                    node: Consensus::new(i as PartyId, cfg, PolyFingerprinter::new(keys[i].clone())),
                    blocks,
                    trace,
                })
            }
        })
        .collect();
    // The adversary schedules the network: every delay is 1 or 10, never above delta = 10.
    let net = move |_now: u64, from: NodeId, to: NodeId, msg: &Wire, _: &mut TestRng| {
        let inner = |x: NodeId| matches!(x, 0 | 2 | 3 | 4 | 6);
        let fast = inner(from)
            && inner(to)
            && match &msg.0 {
                Msg::Init { round, .. } | Msg::Echo { round, .. } | Msg::Ready { round, .. } => *round == 1,
                Msg::Raise { .. } | Msg::Accept { .. } => true,
                _ => false,
            };
        Fate::Deliver { delay: if fast { 1 } else { 10 } }
    };
    let mut sim = Sim::new(parties, Box::new(net), 1);
    sim.run(Limits { until: 600, ..Limits::default() });
    sim.outputs().iter().map(|o| (o.time, o.node, o.value.clone())).collect()
}

#[test]
fn a_round_timer_below_seven_delays_orphans_a_correct_leaders_block() {
    // Pulling withheld content takes four delays to reach everyone, not the
    // two of plain Bracha broadcast, so the timer must exceed 7 delta = 70.
    for timeout in [51u64, 60, 80] {
        let outs = withheld_then_correct_leader(timeout, false);
        let round2_committed = outs.iter().any(|(_, _, (r, _))| *r == 2);
        assert_eq!(round2_committed, timeout > 70, "round timeout {timeout}");
    }
}

/// n = 4, f = 1. Byzantine leader 0 gives the round-1 content to parties 1
/// and 2, echoes it to party 1 only and sends Ready to party 1 only.
#[test]
#[allow(clippy::needless_range_loop)]
fn a_leader_that_sends_ready_to_one_party_cannot_stall_the_rest() {
    let (n, f) = (4usize, 1usize);
    let cfg = Config { n, f, round_timeout: 80 };
    let keys = pairwise_keys(n, &mut TestRng::new(5));
    let c = Proposal { parent: 0, block: b"byz round 1".to_vec() };
    let fp = PolyFingerprinter::new(keys[0].clone());
    let tag = fp.fingerprint(1, &content_bytes(1, &c));
    let msgs = vec![
        (1, Msg::Init { round: 1, proposal: c.clone() }),
        (2, Msg::Init { round: 1, proposal: c.clone() }),
        (1, Msg::Echo { round: 1, fp: tag }),
        (1, Msg::Ready { round: 1, fp: tag }),
    ];
    let mut parties: Vec<Party> = vec![Box::new(Scripted { msgs })];
    for i in 1..n {
        let blocks = (0..3).map(|b| format!("block {b} from party {i}").into_bytes()).collect();
        parties.push(Box::new(Honest {
            node: Consensus::new(i as PartyId, cfg, PolyFingerprinter::new(keys[i].clone())),
            blocks,
            trace: false,
        }));
    }
    let net = move |_: u64, _: NodeId, _: NodeId, _: &Wire, _: &mut TestRng| Fate::Deliver { delay: 10 };
    let mut sim = Sim::new(parties, Box::new(net), 1);
    sim.run(Limits { until: 20_000, ..Limits::default() });
    for i in 1..n {
        let delivered = sim.outputs().iter().filter(|o| o.node == i).count();
        assert!(delivered >= 9, "party {i} delivered only {delivered} blocks");
    }
}

/// All seven parties correct. The only asymmetry: Init takes the full delta
/// (10) to reach party 6, every other message takes 1.
#[test]
fn a_slow_init_costs_at_most_f_plus_one_extra_copies() {
    let (n, f) = (7usize, 2usize);
    let cfg = Config { n, f, round_timeout: 600 };
    let keys = pairwise_keys(n, &mut TestRng::new(5));
    let parties: Vec<Party> = (0..n)
        .map(|i| {
            let blocks = vec![vec![i as u8 + 1; 1000]];
            Box::new(Honest {
                node: Consensus::new(i as PartyId, cfg, PolyFingerprinter::new(keys[i].clone())),
                blocks,
                trace: false,
            }) as Party
        })
        .collect();
    let net = move |_: u64, _: NodeId, to: NodeId, msg: &Wire, _: &mut TestRng| {
        let slow = to == 6 && matches!(msg.0, Msg::Init { .. });
        Fate::Deliver { delay: if slow { 10 } else { 1 } }
    };
    let mut sim = Sim::new(parties, Box::new(net), 1);
    // Party 6 sees every round's Readies before its Init.
    sim.run(Limits { until: 9, ..Limits::default() });
    let stats = sim.stats();
    let rounds = stats.by_kind["init"].sent / (n as u64 - 1);
    let pulls = stats.by_kind["pull"].sent;
    assert!(pulls > 0 && pulls <= (f as u64 + 1) * rounds, "{pulls} pulls in {rounds} rounds");
    // The last round's pulls are still in flight when the run stops.
    let answers = stats.by_kind["content"].sent;
    assert!(answers > 0 && answers <= pulls, "{answers} answers to {pulls} pulls");
    assert!(sim.outputs().iter().any(|o| o.node == 6), "party 6 delivers from the pulled copy");
}

fn lone_party(me: usize) -> (Consensus<PolyFingerprinter>, Vec<Vec<Fp127>>) {
    let cfg = Config { n: 4, f: 1, round_timeout: 80 };
    let keys = pairwise_keys(4, &mut TestRng::new(9));
    let mut node = Consensus::new(me as PartyId, cfg, PolyFingerprinter::new(keys[me].clone()));
    node.start();
    (node, keys)
}

#[test]
fn messages_for_far_future_rounds_create_no_state() {
    let (mut node, _) = lone_party(3);
    for i in 0..50_000u64 {
        assert!(node.on_message(0, Msg::Commit { round: 10_000 + i }).is_empty());
        node.on_message(1, Msg::Accept { round: 1 + i });
    }
    // Only rounds within the window of the current round are tracked.
    assert!(node.tracked_rounds() <= 4097, "{} rounds tracked", node.tracked_rounds());
    assert_eq!(node.current_round(), 1);
}

#[test]
fn a_pulled_party_gets_exactly_one_answer() {
    let (mut node, keys) = lone_party(3);
    let content = Proposal { parent: 0, block: b"withheld from party 3".to_vec() };
    let junk = Proposal { parent: 0, block: b"something else".to_vec() };
    // Parties 0 and 1 send Ready for content party 3 was never given.
    let mut pulls = Vec::new();
    for from in [0usize, 1] {
        let fp = PolyFingerprinter::new(keys[from].clone()).fingerprint(3, &content_bytes(1, &content));
        pulls.extend(node.on_message(from as PartyId, Msg::Ready { round: 1, fp }));
    }
    let pulled: Vec<PartyId> = pulls
        .iter()
        .filter_map(|o| match o {
            Output::Send { to, msg: Msg::Pull { round: 1 } } => Some(*to),
            _ => None,
        })
        .collect();
    assert_eq!(pulled, vec![0, 1]);

    // Party 0 answers with content its Ready did not vouch for, then with
    // the right one. The first answer is rejected and the second ignored.
    node.on_message(0, Msg::Content { round: 1, proposal: junk });
    node.on_message(0, Msg::Content { round: 1, proposal: content.clone() });
    assert_eq!(node.known_proposals(1), 0);
    // An unsolicited answer is ignored too.
    node.on_message(2, Msg::Content { round: 1, proposal: content.clone() });
    assert_eq!(node.known_proposals(1), 0);
    // Party 1's single answer is accepted.
    node.on_message(1, Msg::Content { round: 1, proposal: content });
    assert_eq!(node.known_proposals(1), 1);
}
