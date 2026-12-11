//! Consensus in the simulator at n = 4 and n = 7: good-case latency and
//! cost, safety and liveness under Byzantine parties and randomized
//! partially synchronous schedules, recovery of withheld content, and a
//! negative control with one Byzantine party too many.

use itl_consensus::{Config, Fingerprinter, Msg, Node as Consensus, Output, PartyId, PolyFingerprinter, Proposal, Round};
use itl_primitives::Fp127;
use itl_sim::net::{Fate, PartialSynchrony};
use itl_sim::{Ctx, Limits, Node, NodeId, Payload, Sim, MASK_BYTES};
use itl_testkit::TestRng;
use std::collections::BTreeMap;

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

/// Symmetric pairwise fingerprint keys: `keys[i][j] == keys[j][i]`.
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
}

impl Node<Wire, Delivered> for Honest {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Delivered>) {
        for block in self.blocks.drain(..) {
            self.node.submit(block);
        }
        apply(self.node.start(), ctx);
    }

    fn on_message(&mut self, from: NodeId, msg: Wire, ctx: &mut Ctx<Wire, Delivered>) {
        apply(self.node.on_message(from as PartyId, msg.0), ctx);
        assert!(self.node.is_consistent(), "a committed round bypassed the delivered log");
    }

    fn on_timer(&mut self, id: u64, ctx: &mut Ctx<Wire, Delivered>) {
        apply(self.node.on_timer(id), ctx);
    }
}

fn honest(i: usize, cfg: Config, keys: &[Vec<Fp127>], blocks_each: usize) -> Party {
    let blocks = (0..blocks_each).map(|b| format!("block {b} from party {i}").into_bytes()).collect();
    Box::new(Honest { node: Consensus::new(i as PartyId, cfg, PolyFingerprinter::new(keys[i].clone())), blocks })
}

// ---------------------------------------------------------------------------
// Byzantine behaviours
// ---------------------------------------------------------------------------

struct Silent;

impl Node<Wire, Delivered> for Silent {
    fn on_message(&mut self, _: NodeId, _: Wire, _: &mut Ctx<Wire, Delivered>) {}
}

/// The two stories an equivocating leader tells about `round`.
fn stories(round: Round) -> [Proposal; 2] {
    [
        Proposal { parent: round - 1, block: format!("story A of round {round}").into_bytes() },
        Proposal { parent: 0, block: format!("story B of round {round}").into_bytes() },
    ]
}

fn content_bytes(round: Round, p: &Proposal) -> Vec<u8> {
    // Must match the encoding inside the consensus crate.
    let mut bytes = b"itl.rbc.v1".to_vec();
    bytes.extend_from_slice(&round.to_le_bytes());
    bytes.extend_from_slice(&p.parent.to_le_bytes());
    bytes.extend_from_slice(&p.block);
    bytes
}

/// Tells even-numbered parties story A and odd-numbered parties story B for
/// every round led by a member of `leaders`, with matching Echo and Ready,
/// and votes both to commit and to time out every round. Several of these
/// with the same `leaders` collude.
struct Equivocator {
    cfg: Config,
    fp: PolyFingerprinter,
    leaders: Vec<PartyId>,
    rounds: Round,
    /// Parties that are told nothing at all in Init.
    withhold_from: Vec<NodeId>,
    /// Also vote to time out every round.
    disrupt: bool,
}

impl Node<Wire, Delivered> for Equivocator {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Delivered>) {
        let me = ctx.me() as PartyId;
        for round in 1..=self.rounds {
            for to in (0..self.cfg.n).filter(|&k| k != me as usize) {
                if self.leaders.contains(&self.cfg.leader(round)) {
                    let story = stories(round)[to % 2].clone();
                    let fp = self.fp.fingerprint(to as PartyId, &content_bytes(round, &story));
                    if self.cfg.leader(round) == me && !self.withhold_from.contains(&to) {
                        ctx.send(to, Wire(Msg::Init { round, proposal: story }));
                    }
                    ctx.send(to, Wire(Msg::Echo { round, fp }));
                    ctx.send(to, Wire(Msg::Ready { round, fp }));
                }
                ctx.send(to, Wire(Msg::Commit { round }));
                if self.disrupt {
                    ctx.send(to, Wire(Msg::Raise { round }));
                    ctx.send(to, Wire(Msg::Accept { round }));
                }
            }
        }
    }

    fn on_message(&mut self, from: NodeId, msg: Wire, ctx: &mut Ctx<Wire, Delivered>) {
        if let Msg::Pull { round } = msg.0 {
            ctx.send(from, Wire(Msg::Content { round, proposal: stories(round)[from % 2].clone() }));
        }
    }
}

/// Answers every message with a few random ones: any type, nearby rounds,
/// fingerprints of real, altered or made-up content.
struct Chaos {
    cfg: Config,
    fp: PolyFingerprinter,
    seen: Vec<(Round, Proposal)>,
    budget: u32,
}

impl Chaos {
    fn spray(&mut self, around: Round, ctx: &mut Ctx<Wire, Delivered>) {
        for _ in 0..ctx.rng().below(4) {
            if self.budget == 0 {
                return;
            }
            self.budget -= 1;
            let to = ctx.rng().below(self.cfg.n as u64) as usize;
            let round = (around + ctx.rng().below(4)).saturating_sub(1).max(1);
            let proposal = if !self.seen.is_empty() && ctx.rng().chance(2, 3) {
                let i = ctx.rng().below(self.seen.len() as u64) as usize;
                let mut p = self.seen[i].1.clone();
                if ctx.rng().chance(1, 3) {
                    p.block.push(0xFF);
                }
                p
            } else {
                Proposal { parent: ctx.rng().below(round), block: ctx.rng().bytes(8) }
            };
            let fp = if ctx.rng().chance(4, 5) {
                self.fp.fingerprint(to as PartyId, &content_bytes(round, &proposal))
            } else {
                ctx.rng().bytes(16).try_into().unwrap()
            };
            let msg = match ctx.rng().below(8) {
                0 => Msg::Init { round, proposal },
                1 => Msg::Echo { round, fp },
                2 => Msg::Ready { round, fp },
                3 => Msg::Pull { round },
                4 => Msg::Content { round, proposal },
                5 => Msg::Commit { round },
                6 => Msg::Raise { round },
                _ => Msg::Accept { round },
            };
            ctx.send(to, Wire(msg));
        }
    }
}

impl Node<Wire, Delivered> for Chaos {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Delivered>) {
        self.spray(1, ctx);
    }

    fn on_message(&mut self, _: NodeId, msg: Wire, ctx: &mut Ctx<Wire, Delivered>) {
        let round = msg.0.round();
        if let Msg::Init { proposal, .. } | Msg::Content { proposal, .. } = msg.0 {
            self.seen.push((round, proposal));
        }
        self.spray(round, ctx);
    }
}

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

fn collect_logs(sim: &Sim<Wire, Delivered>, honest: &[NodeId]) -> BTreeMap<NodeId, Vec<Delivered>> {
    let mut logs: BTreeMap<NodeId, Vec<Delivered>> = honest.iter().map(|&i| (i, Vec::new())).collect();
    for out in sim.outputs() {
        if let Some(log) = logs.get_mut(&out.node) {
            log.push(out.value.clone());
        }
    }
    logs
}

/// Total order: every pair of logs agrees on their common prefix, and
/// rounds increase along each log.
fn check_total_order(logs: &BTreeMap<NodeId, Vec<Delivered>>) -> Result<(), String> {
    for (i, log) in logs {
        if !log.windows(2).all(|w| w[0].0 < w[1].0) {
            return Err(format!("party {i} delivered rounds out of order"));
        }
        for (j, other) in logs {
            let common = log.len().min(other.len());
            if log[..common] != other[..common] {
                return Err(format!("parties {i} and {j} delivered different logs"));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn good_case_commits_in_four_delays_and_proposes_every_three() {
    for (n, f) in [(4usize, 1usize), (7, 2)] {
        let delta = 10u64;
        let cfg = Config { n, f, round_timeout: 80 };
        let keys = pairwise_keys(n, &mut TestRng::new(1));
        let parties: Vec<Party> = (0..n).map(|i| honest(i, cfg, &keys, 3)).collect();
        let net = move |_: u64, _: NodeId, _: NodeId, _: &Wire, _: &mut TestRng| Fate::Deliver { delay: delta };
        let mut sim = Sim::new(parties, Box::new(net), 1);
        // Exactly ten rounds: round k is proposed at 3(k-1) delays and its
        // last messages arrive four delays later.
        sim.run(Limits { until: 3 * 9 * delta + 4 * delta, ..Limits::default() });

        let honest_ids: Vec<NodeId> = (0..n).collect();
        let logs = collect_logs(&sim, &honest_ids);
        check_total_order(&logs).unwrap();
        for i in 0..n {
            let times: Vec<u64> = sim.outputs().iter().filter(|o| o.node == i).map(|o| o.time).collect();
            let expected: Vec<u64> = (0..10).map(|k| 4 * delta + 3 * delta * k).collect();
            assert_eq!(times, expected, "n = {n}: party {i} delivery times");
            // Round k is led by party (k - 1) mod n, proposing its own blocks in order.
            assert_eq!(logs[&i][0], (1, b"block 0 from party 0".to_vec()));
            assert_eq!(logs[&i][1], (2, b"block 0 from party 1".to_vec()));
        }

        let stats = sim.stats();
        for kind in ["raise", "accept", "pull", "content"] {
            assert!(!stats.by_kind.contains_key(kind), "the good case sent a {kind} message");
        }
        // Ten complete rounds. Round 11's Init and Echoes are already out
        // when the run stops.
        let pairs = (n * (n - 1)) as f64;
        let all_pairs = (n * (n - 1)) as u64;
        assert_eq!(stats.by_kind["init"].sent, 11 * (n as u64 - 1));
        assert_eq!(stats.by_kind["echo"].sent, 11 * all_pairs);
        assert_eq!(stats.by_kind["ready"].sent, 10 * all_pairs);
        assert_eq!(stats.by_kind["commit"].sent, 10 * all_pairs);

        // Measurements for docs/consensus.md (run with --nocapture).
        let block_bytes = 20.0;
        let control_msgs = 3.0 * pairs;
        let control_pad = control_msgs * MASK_BYTES as f64 + 2.0 * pairs * 25.0 + pairs * 9.0;
        let block_pad = (n as f64 - 1.0) * (MASK_BYTES as f64 + 17.0 + block_bytes);
        println!(
            "n = {n}: {} messages per round; pad per round {} bytes of control plus {} per {}-byte block; \
             commit after 4 delays, a proposal every 3",
            control_msgs + n as f64 - 1.0,
            control_pad,
            block_pad,
            block_bytes
        );
    }
}

#[test]
fn safety_and_liveness_with_byzantine_parties_under_partial_synchrony() {
    let mut rng = TestRng::new(300);
    for (n, f, runs) in [(4usize, 1usize, 250), (7, 2, 80)] {
        for run in 0..runs {
            let delta = rng.range(2, 20);
            let gst = rng.range(0, 3000);
            let cfg = Config { n, f, round_timeout: 8 * delta };
            let keys = pairwise_keys(n, &mut rng);

            let mut ids: Vec<usize> = (0..n).collect();
            for i in (1..n).rev() {
                ids.swap(i, rng.below(i as u64 + 1) as usize);
            }
            let byzantine: Vec<usize> = ids[..rng.range(0, f as u64) as usize].to_vec();
            let honest_ids: Vec<NodeId> = (0..n).filter(|i| !byzantine.contains(i)).collect();
            let leaders: Vec<PartyId> = byzantine.iter().map(|&i| i as PartyId).collect();

            let parties: Vec<Party> = (0..n)
                .map(|i| {
                    if !byzantine.contains(&i) {
                        return honest(i, cfg, &keys, 40);
                    }
                    let fp = PolyFingerprinter::new(keys[i].clone());
                    match rng.below(3) {
                        0 => Box::new(Silent) as Party,
                        1 => {
                            let withhold_from = if rng.chance(1, 2) { vec![honest_ids[0]] } else { vec![] };
                            Box::new(Equivocator { cfg, fp, leaders: leaders.clone(), rounds: 60, withhold_from, disrupt: true })
                        }
                        _ => Box::new(Chaos { cfg, fp, seen: Vec::new(), budget: 3000 }),
                    }
                })
                .collect();
            let net = PartialSynchrony {
                gst,
                delta,
                pre_gst_max_delay: rng.range(1, 2000),
                pre_gst_drop_per_mille: 0,
            };
            let seed = rng.next_u64();
            let mut sim = Sim::new(parties, Box::new(net), seed);
            sim.run(Limits { until: gst + 30 * cfg.round_timeout, ..Limits::default() });

            let logs = collect_logs(&sim, &honest_ids);
            let context = format!("n={n} run={run} seed={seed} byzantine={byzantine:?} gst={gst} delta={delta}");
            check_total_order(&logs).unwrap_or_else(|e| panic!("{context}: {e}"));
            // Liveness: thirty timeouts after GST, everyone has delivered
            // several blocks proposed by correct leaders.
            for (i, log) in &logs {
                let from_honest = log.iter().filter(|(_, b)| b.starts_with(b"block ")).count();
                assert!(from_honest >= 4, "{context}: party {i} delivered only {from_honest} honest blocks");
            }
        }
    }
}

#[test]
fn content_withheld_by_a_byzantine_leader_is_pulled_from_peers() {
    // Party 0 leads round 1 and tells parties 1 and 2 the same story (they
    // are told by index parity, so use an n where both are served story A:
    // parties 2 and 4), but sends nothing to party 6.
    let (n, f) = (7usize, 2usize);
    let cfg = Config { n, f, round_timeout: 600 };
    let keys = pairwise_keys(n, &mut TestRng::new(7));
    // Parties 0 and 1 are Byzantine. They lead round 1 (party 0) with story
    // A for even parties and story B for odd ones, and withhold from 6.
    let parties: Vec<Party> = (0..n)
        .map(|i| {
            if i < 2 {
                let fp = PolyFingerprinter::new(keys[i].clone());
                Box::new(Equivocator { cfg, fp, leaders: vec![0], rounds: 1, withhold_from: vec![6], disrupt: true }) as Party
            } else {
                honest(i, cfg, &keys, 2)
            }
        })
        .collect();
    let mut sim = Sim::new(parties, Box::new(PartialSynchrony::synchronous(10)), 3);
    sim.run(Limits { until: 5_000, ..Limits::default() });

    let honest_ids: Vec<NodeId> = (2..n).collect();
    let logs = collect_logs(&sim, &honest_ids);
    check_total_order(&logs).unwrap();
    // Even honest parties 2 and 4 hear story A, odd parties 3 and 5 hear B.
    // With the two Byzantine echoes, A gets 2 + 2 = 4 echoes at parties 2
    // and 4, below the echo quorum of 5, and likewise B. Nobody sends Ready
    // on echoes alone, so round 1 times out and is disabled, and party 6,
    // which was told nothing, still moves on with everyone else.
    for log in logs.values() {
        assert!(log.len() >= 2, "the committee must recover and keep delivering");
        assert!(log.iter().all(|(round, _)| *round > 1), "round 1 must not commit");
    }
    assert!(sim.stats().by_kind.contains_key("raise"));

    // Now a leader that does reach an echo quorum but withholds from one
    // party: n = 4, party 0 Byzantine, parties 1 and 3 hear story B, and
    // party 2 is told nothing. Parties 1 and 3 plus the Byzantine echo make
    // the quorum of 3, so B is delivered, and party 2 has to pull it.
    let (n, f) = (4usize, 1usize);
    let cfg = Config { n, f, round_timeout: 600 };
    let keys = pairwise_keys(n, &mut TestRng::new(8));
    let mut parties: Vec<Party> = (1..n).map(|i| honest(i, cfg, &keys, 2)).collect();
    let fp = PolyFingerprinter::new(keys[0].clone());
    parties.insert(0, Box::new(Equivocator { cfg, fp, leaders: vec![0], rounds: 1, withhold_from: vec![2], disrupt: true }));
    let mut sim = Sim::new(parties, Box::new(PartialSynchrony::synchronous(10)), 4);
    sim.run(Limits { until: 5_000, ..Limits::default() });

    let logs = collect_logs(&sim, &[1, 2, 3]);
    check_total_order(&logs).unwrap();
    let story_b = stories(1)[1].block.clone();
    for (i, log) in &logs {
        assert_eq!(log[0], (1, story_b.clone()), "party {i} must deliver the round-1 block");
    }
    let stats = sim.stats();
    assert!(stats.by_kind["pull"].sent >= 1 && stats.by_kind["content"].sent >= 1);
}

#[test]
fn negative_control_two_byzantine_parties_of_four_split_the_log() {
    // n = 4 tolerates one Byzantine party. Two colluding ones give honest
    // party 2 story A and honest party 3 story B for round 1, each backed
    // by a full set of echoes, readies and commit votes.
    let (n, f) = (4usize, 1usize);
    let cfg = Config { n, f, round_timeout: 600 };
    let mut violations = 0;
    for seed in 0..20 {
        let keys = pairwise_keys(n, &mut TestRng::new(seed));
        let parties: Vec<Party> = (0..n)
            .map(|i| {
                if i < 2 {
                    let fp = PolyFingerprinter::new(keys[i].clone());
                    Box::new(Equivocator { cfg, fp, leaders: vec![0], rounds: 1, withhold_from: vec![], disrupt: false }) as Party
                } else {
                    honest(i, cfg, &keys, 1)
                }
            })
            .collect();
        let mut sim = Sim::new(parties, Box::new(PartialSynchrony::synchronous(10)), seed);
        sim.run(Limits { until: 200, ..Limits::default() });
        let logs = collect_logs(&sim, &[2, 3]);
        assert_eq!(logs[&2][0].1, stories(1)[0].block);
        assert_eq!(logs[&3][0].1, stories(1)[1].block);
        if check_total_order(&logs).is_err() {
            violations += 1;
        }
    }
    assert_eq!(violations, 20, "the checker must catch every split");
}
