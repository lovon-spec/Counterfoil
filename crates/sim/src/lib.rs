//! A deterministic discrete-event simulator for protocols over authenticated
//! point-to-point channels.
//!
//! Protocol logic is written as a [`Node`]: a state machine that reacts to
//! messages and timers by emitting effects through a [`Ctx`]. It never touches
//! a socket or a clock, so the same logic can later run over the real channel
//! layer. A run is fully determined by its seed: events are ordered by
//! `(time, insertion order)` and all randomness comes from one seeded
//! generator.
//!
//! Two kinds of fault are modelled:
//!
//! * **Byzantine nodes** are ordinary [`Node`] implementations that misbehave.
//!   Channels are authenticated, so a node cannot forge the origin of a
//!   message; the simulator stamps `from` itself.
//! * **The network adversary** is a [`net::Network`], which decides for every
//!   message whether and when it arrives.
//!
//! The simulator also meters what each run would cost in pad material, since
//! pad is the scarce resource of the real system.

pub mod net;
pub mod rbc;

use itl_testkit::TestRng;
use net::{Fate, Network};
use std::collections::BTreeMap;
use std::fmt;

pub type NodeId = usize;
/// Virtual time in arbitrary ticks.
pub type Time = u64;

/// Pad consumed to authenticate one message: one Wegman-Carter mask.
pub const MASK_BYTES: u64 = 16;

/// A protocol message.
pub trait Payload: Clone + fmt::Debug {
    /// A stable label for accounting, such as `"rbc.echo"`.
    fn kind(&self) -> &'static str;
    /// Size of the message body in bytes.
    fn wire_len(&self) -> usize;
}

enum Effect<M, O> {
    Send(NodeId, M),
    Timer(Time, u64),
    Output(O),
}

/// What a node may do while handling an event.
pub struct Ctx<'a, M, O> {
    me: NodeId,
    n: usize,
    now: Time,
    rng: &'a mut TestRng,
    effects: &'a mut Vec<Effect<M, O>>,
}

impl<M: Clone, O> Ctx<'_, M, O> {
    pub fn me(&self) -> NodeId {
        self.me
    }

    /// Number of nodes in the system.
    pub fn n(&self) -> usize {
        self.n
    }

    pub fn now(&self) -> Time {
        self.now
    }

    /// Simulation randomness, for Byzantine strategies. Honest protocol code
    /// must not use it: real nodes draw from a physical entropy source.
    pub fn rng(&mut self) -> &mut TestRng {
        self.rng
    }

    pub fn send(&mut self, to: NodeId, msg: M) {
        self.effects.push(Effect::Send(to, msg));
    }

    /// Send to every node, including this one.
    pub fn broadcast(&mut self, msg: M) {
        for to in 0..self.n {
            self.effects.push(Effect::Send(to, msg.clone()));
        }
    }

    pub fn set_timer(&mut self, after: Time, id: u64) {
        self.effects.push(Effect::Timer(after, id));
    }

    /// Record an externally visible result, such as a delivered value.
    pub fn output(&mut self, value: O) {
        self.effects.push(Effect::Output(value));
    }
}

/// A protocol participant, honest or Byzantine.
pub trait Node<M, O> {
    fn on_start(&mut self, _ctx: &mut Ctx<M, O>) {}
    fn on_message(&mut self, from: NodeId, msg: M, ctx: &mut Ctx<M, O>);
    fn on_timer(&mut self, _id: u64, _ctx: &mut Ctx<M, O>) {}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KindStats {
    /// Messages handed to the network. Messages a node sends to itself never
    /// leave the machine and are not counted.
    pub sent: u64,
    pub delivered: u64,
    pub dropped: u64,
    pub payload_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub by_kind: BTreeMap<&'static str, KindStats>,
    pub events: u64,
}

impl Stats {
    pub fn messages_sent(&self) -> u64 {
        self.by_kind.values().map(|k| k.sent).sum()
    }

    /// Pad bytes this run would consume: one mask per message, plus one pad
    /// byte per payload byte if messages are also encrypted.
    pub fn pad_bytes(&self, encrypted: bool) -> u64 {
        self.by_kind
            .values()
            .map(|k| k.sent * MASK_BYTES + if encrypted { k.payload_bytes } else { 0 })
            .sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output<O> {
    pub time: Time,
    pub node: NodeId,
    pub value: O,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No events remain: every message was delivered or dropped.
    Quiescent,
    /// The next event lies beyond the time limit.
    TimeLimit,
    EventLimit,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub until: Time,
    pub max_events: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { until: Time::MAX, max_events: 10_000_000 }
    }
}

enum Pending<M> {
    Deliver { from: NodeId, to: NodeId, msg: M },
    Timer { node: NodeId, id: u64 },
}

pub struct Sim<M: Payload, O: fmt::Debug> {
    nodes: Vec<Box<dyn Node<M, O>>>,
    net: Box<dyn Network<M>>,
    rng: TestRng,
    now: Time,
    next_seq: u64,
    queue: BTreeMap<(Time, u64), Pending<M>>,
    outputs: Vec<Output<O>>,
    stats: Stats,
    digest: u64,
    started: bool,
}

impl<M: Payload, O: fmt::Debug> Sim<M, O> {
    pub fn new(nodes: Vec<Box<dyn Node<M, O>>>, net: Box<dyn Network<M>>, seed: u64) -> Self {
        Self {
            nodes,
            net,
            rng: TestRng::new(seed),
            now: 0,
            next_seq: 0,
            queue: BTreeMap::new(),
            outputs: Vec::new(),
            stats: Stats::default(),
            digest: 0xcbf2_9ce4_8422_2325,
            started: false,
        }
    }

    pub fn now(&self) -> Time {
        self.now
    }

    pub fn outputs(&self) -> &[Output<O>] {
        &self.outputs
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// A fingerprint of everything that happened, for checking that two runs
    /// with the same seed are identical. Not a security mechanism.
    pub fn trace_digest(&self) -> u64 {
        self.digest
    }

    pub fn run(&mut self, limits: Limits) -> Outcome {
        if !self.started {
            self.started = true;
            for node in 0..self.nodes.len() {
                self.step(node, |n, ctx| n.on_start(ctx));
            }
        }
        loop {
            let Some((&(time, _), _)) = self.queue.first_key_value() else {
                return Outcome::Quiescent;
            };
            if time > limits.until {
                return Outcome::TimeLimit;
            }
            if self.stats.events >= limits.max_events {
                return Outcome::EventLimit;
            }
            let (_, pending) = self.queue.pop_first().expect("queue is not empty");
            self.now = time;
            self.stats.events += 1;
            match pending {
                Pending::Deliver { from, to, msg } => {
                    if from != to {
                        self.stats.by_kind.entry(msg.kind()).or_default().delivered += 1;
                    }
                    self.mix(format_args!("{time} deliver {from}->{to} {msg:?}"));
                    self.step(to, |n, ctx| n.on_message(from, msg, ctx));
                }
                Pending::Timer { node, id } => {
                    self.mix(format_args!("{time} timer {node} {id}"));
                    self.step(node, |n, ctx| n.on_timer(id, ctx));
                }
            }
        }
    }

    /// Run one handler on one node and apply the effects it emitted.
    fn step(&mut self, node: NodeId, handler: impl FnOnce(&mut dyn Node<M, O>, &mut Ctx<M, O>)) {
        let mut effects = Vec::new();
        let mut ctx =
            Ctx { me: node, n: self.nodes.len(), now: self.now, rng: &mut self.rng, effects: &mut effects };
        handler(self.nodes[node].as_mut(), &mut ctx);

        for effect in effects {
            match effect {
                Effect::Send(to, msg) => self.route(node, to, msg),
                Effect::Timer(after, id) => {
                    self.schedule(self.now.saturating_add(after), Pending::Timer { node, id })
                }
                Effect::Output(value) => {
                    let now = self.now;
                    self.mix(format_args!("{now} output {node} {value:?}"));
                    self.outputs.push(Output { time: now, node, value });
                }
            }
        }
    }

    fn route(&mut self, from: NodeId, to: NodeId, msg: M) {
        if to >= self.nodes.len() {
            return;
        }
        if to == from {
            // Local delivery is not on the network and costs no pad.
            self.schedule(self.now, Pending::Deliver { from, to, msg });
            return;
        }
        let entry = self.stats.by_kind.entry(msg.kind()).or_default();
        entry.sent += 1;
        entry.payload_bytes += msg.wire_len() as u64;
        match self.net.route(self.now, from, to, &msg, &mut self.rng) {
            Fate::Deliver { delay } => {
                self.schedule(self.now.saturating_add(delay), Pending::Deliver { from, to, msg })
            }
            Fate::Drop => {
                entry.dropped += 1;
                let now = self.now;
                self.mix(format_args!("{now} drop {from}->{to} {msg:?}"));
            }
        }
    }

    fn schedule(&mut self, time: Time, pending: Pending<M>) {
        self.queue.insert((time, self.next_seq), pending);
        self.next_seq += 1;
    }

    /// Fold a trace line into the digest (FNV-1a).
    fn mix(&mut self, line: fmt::Arguments<'_>) {
        for byte in line.to_string().bytes().chain([b'\n']) {
            self.digest = (self.digest ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}
