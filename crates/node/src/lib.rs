//! Counterfoil on a real network: validators and clients as threads talking
//! over TCP, every frame authenticated and, where it matters, encrypted with
//! pad material read from disk. The design is in `docs/network.md`.
//!
//! Standard library only: `std::net` for sockets, `std::thread` for
//! concurrency, no async runtime and no external crate.
//!
//! * [`wire`]: the binary form of consensus messages, client requests and
//!   notices, and which of them must be encrypted.
//! * [`link`]: one reliable, ordered, reconnecting link to one peer, on top
//!   of a pad channel.
//! * [`deploy`]: where a deployment keeps its key material, and how to
//!   create it.
//! * [`validator`] and [`client`]: the two kinds of process.
//! * [`config`]: the validator's plain-text configuration file.
//!
//! The binary `counterfoil-validator` runs one validator as its own process.

#![forbid(unsafe_code)]

pub mod client;
pub mod config;
pub mod deploy;
pub mod link;
pub mod state;
pub mod validator;
pub mod wire;

use itl_ledger::AccountId;
use std::fmt;

/// Channel identity of validator `i`.
pub fn validator_party(i: u32) -> u32 {
    i
}

/// Channel identity of the client that owns `account`. Validators and
/// clients share one id space on the wire; clients sit above 2^30.
pub fn client_party(account: AccountId) -> u32 {
    (1 << 30) | account
}

/// Pad consumed by sending, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadUsage {
    /// One-time masks: 16 bytes per frame sent.
    pub mask_bytes: u64,
    /// Encryption pad: one byte per encrypted body byte sent.
    pub enc_bytes: u64,
}

impl PadUsage {
    pub fn total(&self) -> u64 {
        self.mask_bytes + self.enc_bytes
    }
}

impl std::ops::Add for PadUsage {
    type Output = PadUsage;
    fn add(self, rhs: PadUsage) -> PadUsage {
        PadUsage { mask_bytes: self.mask_bytes + rhs.mask_bytes, enc_bytes: self.enc_bytes + rhs.enc_bytes }
    }
}

impl std::ops::Sub for PadUsage {
    type Output = PadUsage;
    fn sub(self, rhs: PadUsage) -> PadUsage {
        PadUsage { mask_bytes: self.mask_bytes - rhs.mask_bytes, enc_bytes: self.enc_bytes - rhs.enc_bytes }
    }
}

#[derive(Debug)]
pub enum NodeError {
    Io(std::io::Error),
    Pad(itl_pad::PadError),
    Entropy(itl_primitives::entropy::EntropyError),
    /// The configuration does not describe a usable committee.
    Config(&'static str),
}

impl fmt::Display for NodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for NodeError {}

impl From<std::io::Error> for NodeError {
    fn from(e: std::io::Error) -> Self {
        NodeError::Io(e)
    }
}

impl From<itl_primitives::entropy::EntropyError> for NodeError {
    fn from(e: itl_primitives::entropy::EntropyError) -> Self {
        NodeError::Entropy(e)
    }
}

impl From<itl_pad::PadError> for NodeError {
    fn from(e: itl_pad::PadError) -> Self {
        NodeError::Pad(e)
    }
}
