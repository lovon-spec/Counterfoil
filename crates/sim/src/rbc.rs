//! Bracha reliable broadcast, the toy protocol that exercises the simulator.
//!
//! It is a fitting first protocol: it needs no signatures and no hashes, it
//! tolerates `f` Byzantine nodes out of `n >= 3f + 1` under full asynchrony,
//! and it is a building block of the signature-free consensus protocols.
//! Nodes echo whole values, never digests.
//!
//! Guarantees among honest nodes, for a designated sender:
//!
//! * **Agreement:** no two deliver different values.
//! * **Integrity:** each delivers at most once.
//! * **Validity:** if the sender is honest, all deliver its value.
//! * **Totality:** if one delivers, all deliver.
//!
//! Validity and totality need every message between honest nodes to arrive
//! eventually; this version does not retransmit.

// Thresholds are written as in the literature (f + 1, 2f + 1, 3f + 1).
#![allow(clippy::int_plus_one)]

use crate::{Ctx, Node, NodeId, Output, Payload};
use std::collections::{BTreeMap, BTreeSet};

pub type Value = Vec<u8>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RbcMsg {
    Init(Value),
    Echo(Value),
    Ready(Value),
}

impl Payload for RbcMsg {
    fn kind(&self) -> &'static str {
        match self {
            RbcMsg::Init(_) => "rbc.init",
            RbcMsg::Echo(_) => "rbc.echo",
            RbcMsg::Ready(_) => "rbc.ready",
        }
    }

    fn wire_len(&self) -> usize {
        let (RbcMsg::Init(v) | RbcMsg::Echo(v) | RbcMsg::Ready(v)) = self;
        1 + v.len()
    }
}

/// A correct participant.
pub struct Honest {
    n: usize,
    f: usize,
    sender: NodeId,
    input: Option<Value>,
    sent_echo: bool,
    sent_ready: bool,
    delivered: bool,
    /// Only the first echo and the first ready from each node count, which
    /// is all an honest node ever sends. This bounds memory at `n` values.
    echo_from: BTreeSet<NodeId>,
    ready_from: BTreeSet<NodeId>,
    echoes: BTreeMap<Value, usize>,
    readies: BTreeMap<Value, usize>,
}

impl Honest {
    /// `input` is the value to broadcast if this node is the sender.
    pub fn new(n: usize, f: usize, sender: NodeId, input: Option<Value>) -> Self {
        assert!(n >= 3 * f + 1, "reliable broadcast needs n >= 3f + 1");
        Self {
            n,
            f,
            sender,
            input,
            sent_echo: false,
            sent_ready: false,
            delivered: false,
            echo_from: BTreeSet::new(),
            ready_from: BTreeSet::new(),
            echoes: BTreeMap::new(),
            readies: BTreeMap::new(),
        }
    }

    /// Any two sets of this many nodes share an honest node.
    fn echo_quorum(&self) -> usize {
        (self.n + self.f + 2) / 2
    }

    fn send_ready(&mut self, value: &Value, ctx: &mut Ctx<RbcMsg, Value>) {
        if !self.sent_ready {
            self.sent_ready = true;
            ctx.broadcast(RbcMsg::Ready(value.clone()));
        }
    }
}

impl Node<RbcMsg, Value> for Honest {
    fn on_start(&mut self, ctx: &mut Ctx<RbcMsg, Value>) {
        if ctx.me() == self.sender {
            if let Some(v) = self.input.take() {
                ctx.broadcast(RbcMsg::Init(v));
            }
        }
    }

    fn on_message(&mut self, from: NodeId, msg: RbcMsg, ctx: &mut Ctx<RbcMsg, Value>) {
        match msg {
            RbcMsg::Init(v) => {
                if from == self.sender && !self.sent_echo {
                    self.sent_echo = true;
                    ctx.broadcast(RbcMsg::Echo(v));
                }
            }
            RbcMsg::Echo(v) => {
                if !self.echo_from.insert(from) {
                    return;
                }
                let count = self.echoes.entry(v.clone()).or_insert(0);
                *count += 1;
                if *count >= self.echo_quorum() {
                    self.send_ready(&v, ctx);
                }
            }
            RbcMsg::Ready(v) => {
                if !self.ready_from.insert(from) {
                    return;
                }
                let count = {
                    let c = self.readies.entry(v.clone()).or_insert(0);
                    *c += 1;
                    *c
                };
                if count >= self.f + 1 {
                    self.send_ready(&v, ctx);
                }
                if count >= 2 * self.f + 1 && !self.delivered {
                    self.delivered = true;
                    ctx.output(v);
                }
            }
        }
    }
}

/// A Byzantine node that never sends anything.
pub struct Silent;

impl Node<RbcMsg, Value> for Silent {
    fn on_message(&mut self, _: NodeId, _: RbcMsg, _: &mut Ctx<RbcMsg, Value>) {}
}

/// A Byzantine node that tells each recipient a story of its own choosing:
/// it sends `Init` (if it is the sender), `Echo` and `Ready` for
/// `value_for[recipient]`, and nothing to recipients without a value.
pub struct TwoFaced {
    pub is_sender: bool,
    pub value_for: Vec<Option<Value>>,
}

impl Node<RbcMsg, Value> for TwoFaced {
    fn on_start(&mut self, ctx: &mut Ctx<RbcMsg, Value>) {
        for (to, value) in self.value_for.iter().enumerate() {
            let Some(v) = value else { continue };
            if self.is_sender {
                ctx.send(to, RbcMsg::Init(v.clone()));
            }
            ctx.send(to, RbcMsg::Echo(v.clone()));
            ctx.send(to, RbcMsg::Ready(v.clone()));
        }
    }

    fn on_message(&mut self, _: NodeId, _: RbcMsg, _: &mut Ctx<RbcMsg, Value>) {}
}

/// A Byzantine node that answers every message with a few random protocol
/// messages, drawing values from a small pool so that collisions with honest
/// traffic are likely.
pub struct Chaos {
    pub pool: Vec<Value>,
    /// Stop after this many sends, so runs terminate.
    pub budget: u32,
}

impl Chaos {
    fn spray(&mut self, ctx: &mut Ctx<RbcMsg, Value>) {
        let burst = ctx.rng().below(4);
        for _ in 0..burst {
            if self.budget == 0 {
                return;
            }
            self.budget -= 1;
            let pick = ctx.rng().below(self.pool.len() as u64) as usize;
            let v = self.pool[pick].clone();
            let msg = match ctx.rng().below(3) {
                0 => RbcMsg::Init(v),
                1 => RbcMsg::Echo(v),
                _ => RbcMsg::Ready(v),
            };
            let n = ctx.n() as u64;
            let to = ctx.rng().below(n) as usize;
            ctx.send(to, msg);
        }
    }
}

impl Node<RbcMsg, Value> for Chaos {
    fn on_start(&mut self, ctx: &mut Ctx<RbcMsg, Value>) {
        self.spray(ctx);
        self.spray(ctx);
    }

    fn on_message(&mut self, _: NodeId, _: RbcMsg, ctx: &mut Ctx<RbcMsg, Value>) {
        self.spray(ctx);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    Agreement { a: NodeId, b: NodeId },
    Integrity { node: NodeId },
    Validity { node: NodeId },
    Totality { missing: NodeId },
}

/// Check a finished run against the reliable-broadcast properties.
///
/// `honest_input` is the sender's value if the sender is honest. Validity and
/// totality are liveness properties: pass `complete = true` only for runs
/// that reached quiescence on a network that drops nothing.
pub fn check(
    outputs: &[Output<Value>],
    honest: &[NodeId],
    honest_input: Option<&Value>,
    complete: bool,
) -> Result<(), Violation> {
    let mut delivered: BTreeMap<NodeId, &Value> = BTreeMap::new();
    for out in outputs.iter().filter(|o| honest.contains(&o.node)) {
        if delivered.insert(out.node, &out.value).is_some() {
            return Err(Violation::Integrity { node: out.node });
        }
    }
    let mut first: Option<(NodeId, &Value)> = None;
    for (&node, &value) in &delivered {
        match first {
            None => first = Some((node, value)),
            Some((a, v)) if v != value => return Err(Violation::Agreement { a, b: node }),
            Some(_) => {}
        }
        if honest_input.is_some_and(|input| input != value) {
            return Err(Violation::Validity { node });
        }
    }
    if complete {
        let must_deliver = honest_input.is_some() || !delivered.is_empty();
        for &node in honest {
            if must_deliver && !delivered.contains_key(&node) {
                return Err(if honest_input.is_some() {
                    Violation::Validity { node }
                } else {
                    Violation::Totality { missing: node }
                });
            }
        }
    }
    Ok(())
}
