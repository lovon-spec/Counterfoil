//! The public ledger: a deterministic state machine over the blocks that
//! consensus delivers. The design is in `docs/ledger.md`.
//!
//! Nothing here is secret and nothing here is cryptographic. Authorization
//! comes from outside: a validator learns that an account wants an operation
//! from a frame on that account's authenticated channel, and tells the others
//! by putting the operation, or a reference to it, in a block it proposes.
//! An operation executes once a quorum of distinct validators has done so.
//!
//! Everything is integer arithmetic over ordered maps, so every validator
//! that applies the same blocks reaches the same state.

#![forbid(unsafe_code)]

mod client;
mod codec;
mod ledger;
mod validator;

pub use client::Confirmations;
pub use codec::{decode_block, encode_block, Entry};
pub use ledger::{Event, Ledger, Outcome, Params, Reason};
pub use validator::{Notice, Validator};

pub type AccountId = u32;
pub type ValidatorId = u32;
pub type Round = u64;
/// An amount in the smallest native unit.
pub type Amount = u64;

/// Largest amount and largest total supply: 56 bits, which leaves room in
/// the 61-bit sharing field for the comparisons of the later private layer.
pub const MAX_AMOUNT: Amount = (1 << 56) - 1;

/// Names an escrow: the account that opened it and the nonce of the
/// operation that did. Known to everyone as soon as that operation is
/// written, with no hash involved, and never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EscrowId {
    pub depositor: AccountId,
    pub nonce: u64,
}

/// An open escrow: `amount` taken from `depositor` and held by the ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Escrow {
    pub depositor: AccountId,
    pub beneficiary: AccountId,
    /// May split the amount between the two parties as it sees fit. Any
    /// account can serve: a person, an institution, later a contract.
    pub arbitrator: AccountId,
    pub amount: Amount,
    /// Zero: the depositor can never take the amount back on its own.
    /// Otherwise: the first round in which it can.
    pub expires_at_round: Round,
}

/// What an account can ask the ledger to do. `(sender, nonce)` names an
/// operation; an account's operations execute in nonce order, each nonce
/// once. Every operation carries a fee for the validators that authorize it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Op {
    /// Move `amount` from `from` to `to`.
    Transfer { from: AccountId, to: AccountId, amount: Amount, fee: Amount, nonce: u64 },
    /// Lock `amount` of `from` in a new escrow named `(from, nonce)`.
    OpenEscrow {
        from: AccountId,
        beneficiary: AccountId,
        arbitrator: AccountId,
        amount: Amount,
        fee: Amount,
        expires_at_round: Round,
        nonce: u64,
    },
    /// The depositor pays the whole escrow to the beneficiary.
    ReleaseEscrow { from: AccountId, escrow_id: EscrowId, fee: Amount, nonce: u64 },
    /// The whole escrow goes back to the depositor: at any time if the
    /// beneficiary asks, after expiry if the depositor asks.
    RefundEscrow { from: AccountId, escrow_id: EscrowId, fee: Amount, nonce: u64 },
    /// The arbitrator pays `beneficiary_amount` to the beneficiary and the
    /// rest back to the depositor.
    ResolveEscrow { from: AccountId, escrow_id: EscrowId, beneficiary_amount: Amount, fee: Amount, nonce: u64 },
}

impl Op {
    /// The account asking, which pays the fee and whose nonce is used.
    pub fn sender(&self) -> AccountId {
        match *self {
            Op::Transfer { from, .. }
            | Op::OpenEscrow { from, .. }
            | Op::ReleaseEscrow { from, .. }
            | Op::RefundEscrow { from, .. }
            | Op::ResolveEscrow { from, .. } => from,
        }
    }

    pub fn nonce(&self) -> u64 {
        match *self {
            Op::Transfer { nonce, .. }
            | Op::OpenEscrow { nonce, .. }
            | Op::ReleaseEscrow { nonce, .. }
            | Op::RefundEscrow { nonce, .. }
            | Op::ResolveEscrow { nonce, .. } => nonce,
        }
    }

    pub fn fee(&self) -> Amount {
        match *self {
            Op::Transfer { fee, .. }
            | Op::OpenEscrow { fee, .. }
            | Op::ReleaseEscrow { fee, .. }
            | Op::RefundEscrow { fee, .. }
            | Op::ResolveEscrow { fee, .. } => fee,
        }
    }

    /// The escrow this operation opens or acts on, if any.
    pub fn escrow_id(&self) -> Option<EscrowId> {
        match *self {
            Op::Transfer { .. } => None,
            Op::OpenEscrow { from, nonce, .. } => Some(EscrowId { depositor: from, nonce }),
            Op::ReleaseEscrow { escrow_id, .. }
            | Op::RefundEscrow { escrow_id, .. }
            | Op::ResolveEscrow { escrow_id, .. } => Some(escrow_id),
        }
    }
}
