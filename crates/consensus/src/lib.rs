//! Signature-free Byzantine consensus for the validator committee.
//!
//! The protocol is Simple-IT (arXiv 2606.14404) in its non-speculative form
//! over Bracha reliable broadcast, with one change: where reliable broadcast
//! would echo a message or its digest, parties exchange pairwise
//! fingerprints, because this system has no collision-resistant hash. The
//! protocol, the reasons for choosing it and the fingerprint argument are in
//! `docs/consensus.md`; the safety properties are model-checked in `spec/`.
//!
//! [`Node`] is a pure state machine. It is fed messages and timer expiries
//! and returns [`Output`]s; it never touches a socket, a clock or a source
//! of randomness, so the same code runs in the simulator and on a network.
//! It assumes authenticated channels (the sender of a message is known) and
//! that every message between correct parties eventually arrives.

#![forbid(unsafe_code)]
// Thresholds are written as in the literature (f + 1, 2f + 1, 3f + 1).
#![allow(clippy::int_plus_one)]

mod fingerprint;
mod node;

pub use fingerprint::{Fingerprint, Fingerprinter, PolyFingerprinter};
pub use node::Node;

pub type PartyId = u32;
pub type Round = u64;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Number of parties.
    pub n: usize,
    /// Byzantine parties tolerated. Requires `n >= 3f + 1`.
    pub f: usize,
    /// Round timer, in the caller's time unit. Must exceed seven times the
    /// bound on message delay: three for a correct leader's broadcast and
    /// four for a broadcast to reach everyone once one party has it, which
    /// includes a pull.
    pub round_timeout: u64,
}

impl Config {
    pub fn quorum(&self) -> usize {
        self.n - self.f
    }

    /// Echoes needed before sending Ready: any two such sets share a correct
    /// party.
    pub fn echo_quorum(&self) -> usize {
        (self.n + self.f + 2) / 2
    }

    pub fn leader(&self, round: Round) -> PartyId {
        ((round - 1) % self.n as u64) as PartyId
    }
}

/// A leader's proposal for a round: the round it builds on, and a block.
/// An empty block is the "no block" proposal and is never delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub parent: Round,
    pub block: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    // Reliable broadcast of the round's proposal.
    Init { round: Round, proposal: Proposal },
    Echo { round: Round, fp: Fingerprint },
    Ready { round: Round, fp: Fingerprint },
    /// Request for the proposal behind a Ready the receiver could not match.
    Pull { round: Round },
    Content { round: Round, proposal: Proposal },
    /// Vote to commit a round.
    Commit { round: Round },
    // Reliable notification of the round's timeout flag.
    Raise { round: Round },
    Accept { round: Round },
}

impl Msg {
    pub fn round(&self) -> Round {
        match self {
            Msg::Init { round, .. }
            | Msg::Echo { round, .. }
            | Msg::Ready { round, .. }
            | Msg::Pull { round }
            | Msg::Content { round, .. }
            | Msg::Commit { round }
            | Msg::Raise { round }
            | Msg::Accept { round } => *round,
        }
    }

    /// Bytes this message contributes to a frame body.
    pub fn wire_len(&self) -> usize {
        match self {
            Msg::Init { proposal, .. } | Msg::Content { proposal, .. } => 17 + proposal.block.len(),
            Msg::Echo { .. } | Msg::Ready { .. } => 25,
            Msg::Pull { .. } | Msg::Commit { .. } | Msg::Raise { .. } | Msg::Accept { .. } => 9,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    Send { to: PartyId, msg: Msg },
    /// Ask to be called back with `on_timer(round)` after `after` time units.
    SetTimer { round: Round, after: u64 },
    /// The next block of the totally ordered log.
    Deliver { round: Round, block: Vec<u8> },
    /// A round on the committed chain was finalised, in chain order. Emitted
    /// for every committed round (including empty ones), right after
    /// [`Output::Deliver`] if the round carried a non-empty block.
    Committed { round: Round },
}
