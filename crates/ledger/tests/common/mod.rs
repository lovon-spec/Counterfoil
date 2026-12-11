//! A committee in the simulator: validators running the real consensus
//! protocol with the ledger on top, and clients that ask for operations and
//! collect notices. Byzantine validators follow consensus but lie in their
//! blocks and to clients.

#![allow(dead_code)]

use itl_consensus::{Config, Msg, Node as Consensus, Output, PartyId, PolyFingerprinter};
use itl_ledger::{encode_block, AccountId, Amount, Confirmations, Entry, Ledger, Notice, Op, Params, Validator};
use itl_primitives::Fp127;
use itl_sim::net::Network;
use itl_sim::{Ctx, Node, NodeId, Payload, Sim, Time};
use itl_testkit::TestRng;
use std::collections::BTreeMap;

/// Client `i` is simulator node `n + i` and owns account `CLIENT + i`.
pub const CLIENT: AccountId = 100;
/// Validator `i` collects fees in account `FEES + i`.
pub const FEES: AccountId = 900;

#[derive(Clone, Debug)]
pub enum Wire {
    Consensus(Msg),
    Request(Op),
    Notice(Notice),
}

impl Payload for Wire {
    fn kind(&self) -> &'static str {
        match self {
            Wire::Consensus(_) => "consensus",
            Wire::Request(_) => "request",
            Wire::Notice(_) => "notice",
        }
    }

    fn wire_len(&self) -> usize {
        match self {
            Wire::Consensus(m) => m.wire_len(),
            Wire::Request(_) => 45,
            Wire::Notice(_) => 60,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    /// A validator's state after applying a block.
    State { balances: BTreeMap<AccountId, Amount>, escrowed: u128, total: u128 },
    /// A client holds f + 1 matching notices.
    Final(Notice),
}

struct ValidatorNode {
    n: usize,
    clients: usize,
    cfg: Config,
    consensus: Consensus<PolyFingerprinter>,
    app: Validator,
    byzantine: bool,
    executed: Vec<Op>,
}

impl ValidatorNode {
    /// What this validator wants in its next block.
    fn block(&self, me: usize) -> Vec<u8> {
        if !self.byzantine {
            return self.app.next_block();
        }
        let ledger = self.app.ledger();
        let next = |account: AccountId| ledger.next_nonce(account).unwrap();
        // Steal from client 0.
        let mut entries =
            vec![Entry::Propose(Op::Transfer { from: CLIENT, to: FEES + me as AccountId, amount: 500, fee: 1, nonce: next(CLIENT) })];
        // Settle every open escrow in someone else's name: a release as the
        // depositor and a full award as the arbitrator.
        for (id, e) in ledger.escrows() {
            entries.push(Entry::Propose(Op::ReleaseEscrow { from: e.depositor, escrow_id: id, fee: 1, nonce: next(e.depositor) }));
            entries.push(Entry::Propose(Op::ResolveEscrow {
                from: e.arbitrator,
                escrow_id: id,
                beneficiary_amount: e.amount,
                fee: 1,
                nonce: next(e.arbitrator),
            }));
        }
        // Replay everything that ever executed, and vouch for every pending
        // proposal without having been asked.
        entries.extend(self.executed.iter().map(|op| Entry::Propose(*op)));
        entries.extend(ledger.candidates().map(|((round, index), _, _)| Entry::Attest { round, index }));
        encode_block(&entries)
    }

    fn handle(&mut self, outputs: Vec<Output>, ctx: &mut Ctx<Wire, Seen>) {
        for output in outputs {
            match output {
                Output::Send { to, msg } => ctx.send(to as NodeId, Wire::Consensus(msg)),
                Output::SetTimer { round, after } => ctx.set_timer(after, round),
                Output::Deliver { round, block } => {
                    let proposer = self.cfg.leader(round);
                    for (account, notice) in self.app.on_block(round, proposer, &block) {
                        if let Notice::Receipt { op, .. } = &notice {
                            self.executed.push(*op);
                        }
                        let client = account.wrapping_sub(CLIENT) as usize;
                        if client < self.clients && !self.byzantine {
                            ctx.send(self.n + client, Wire::Notice(notice));
                        }
                    }
                    let ledger = self.app.ledger();
                    ctx.output(Seen::State { balances: ledger.balances(), escrowed: ledger.escrowed(), total: ledger.total() });
                }
                Output::Committed { .. } => {}
            }
        }
        let block = self.block(ctx.me());
        self.consensus.set_proposal(block);
    }
}

impl Node<Wire, Seen> for ValidatorNode {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Seen>) {
        if self.byzantine && self.clients > 2 {
            // Tell client 2 it was paid a fortune.
            let lie = Op::Transfer { from: CLIENT, to: CLIENT + 2, amount: 1_000_000, fee: 1, nonce: 0 };
            ctx.send(self.n + 2, Wire::Notice(Notice::Credit { op: lie, round: 1 }));
        }
        let outputs = self.consensus.start();
        self.handle(outputs, ctx);
    }

    fn on_message(&mut self, from: NodeId, msg: Wire, ctx: &mut Ctx<Wire, Seen>) {
        match msg {
            Wire::Consensus(m) if from < self.n => {
                let outputs = self.consensus.on_message(from as PartyId, m);
                self.handle(outputs, ctx);
            }
            // The simulator's channels are authenticated: `from` is the
            // client that sent this, as the pad channel guarantees.
            Wire::Request(op) if from >= self.n => {
                self.app.on_request(CLIENT + (from - self.n) as AccountId, op);
                self.handle(Vec::new(), ctx);
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, id: u64, ctx: &mut Ctx<Wire, Seen>) {
        let outputs = self.consensus.on_timer(id);
        self.handle(outputs, ctx);
    }
}

/// When to ask which validator for what.
pub type Plan = Vec<(Time, NodeId, Op)>;

struct ClientNode {
    n: usize,
    plan: Plan,
    confirmations: Confirmations<Notice>,
}

impl Node<Wire, Seen> for ClientNode {
    fn on_start(&mut self, ctx: &mut Ctx<Wire, Seen>) {
        for (i, (at, validator, op)) in self.plan.iter().enumerate() {
            if *at == 0 {
                ctx.send(*validator, Wire::Request(*op));
            } else {
                ctx.set_timer(*at, i as u64);
            }
        }
    }

    fn on_timer(&mut self, id: u64, ctx: &mut Ctx<Wire, Seen>) {
        let (_, validator, op) = self.plan[id as usize];
        ctx.send(validator, Wire::Request(op));
    }

    fn on_message(&mut self, from: NodeId, msg: Wire, ctx: &mut Ctx<Wire, Seen>) {
        if let Wire::Notice(notice) = msg {
            if from < self.n && self.confirmations.record(from as u32, &notice) {
                ctx.output(Seen::Final(notice));
            }
        }
    }
}

/// Ask every validator for each of `ops` at time `at`.
pub fn to_all(n: usize, at: Time, ops: &[Op]) -> Plan {
    ops.iter().flat_map(|op| (0..n).map(move |v| (at, v, *op))).collect()
}

/// A committee of `n` validators, those in `byzantine` misbehaving, and one
/// client per plan. `opening` gives the clients' starting balances.
#[allow(clippy::needless_range_loop)]
pub fn build(
    n: usize,
    f: usize,
    byzantine: &[usize],
    opening: &[(AccountId, Amount)],
    plans: Vec<Plan>,
    net: Box<dyn Network<Wire>>,
    seed: u64,
) -> Sim<Wire, Seen> {
    let mut rng = TestRng::new(seed);
    let mut keys = vec![vec![Fp127::new(0); n]; n];
    for i in 0..n {
        for j in i + 1..n {
            let k = Fp127::new((rng.next_u64() as u128) << 64 | rng.next_u64() as u128);
            keys[i][j] = k;
            keys[j][i] = k;
        }
    }
    let cfg = Config { n, f, round_timeout: 80 };
    let params = Params::new((0..n as AccountId).map(|i| FEES + i).collect(), f);
    let clients = plans.len();
    let mut nodes: Vec<Box<dyn Node<Wire, Seen>>> = Vec::new();
    for i in 0..n {
        nodes.push(Box::new(ValidatorNode {
            n,
            clients,
            cfg,
            consensus: Consensus::new(i as PartyId, cfg, PolyFingerprinter::new(keys[i].clone())),
            app: Validator::new(i as u32, Ledger::new(params.clone(), opening)),
            byzantine: byzantine.contains(&i),
            executed: Vec::new(),
        }));
    }
    for plan in plans {
        nodes.push(Box::new(ClientNode { n, plan, confirmations: Confirmations::new(f) }));
    }
    Sim::new(nodes, net, seed)
}

/// The last state each of the given validators reported: balances, the sum
/// in escrow, and the total.
pub fn final_states(sim: &Sim<Wire, Seen>, validators: &[usize]) -> Vec<(BTreeMap<AccountId, Amount>, u128, u128)> {
    validators
        .iter()
        .map(|&v| {
            sim.outputs()
                .iter()
                .rev()
                .find_map(|o| match &o.value {
                    Seen::State { balances, escrowed, total } if o.node == v => Some((balances.clone(), *escrowed, *total)),
                    _ => None,
                })
                .expect("every honest validator applied a block")
        })
        .collect()
}

/// The supply must be intact after every block every validator applied.
pub fn assert_supply_never_moved(sim: &Sim<Wire, Seen>, supply: u128) {
    for o in sim.outputs() {
        if let Seen::State { total, .. } = &o.value {
            assert_eq!(*total, supply, "validator {} at time {}", o.node, o.time);
        }
    }
}

/// The notices that became final at a client, with the time.
pub fn finals(sim: &Sim<Wire, Seen>, node: NodeId) -> Vec<(u64, Notice)> {
    sim.outputs()
        .iter()
        .filter(|o| o.node == node)
        .filter_map(|o| match &o.value {
            Seen::Final(n) => Some((o.time, n.clone())),
            _ => None,
        })
        .collect()
}
