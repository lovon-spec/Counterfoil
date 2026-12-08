//! What one validator does around the ledger: remember what clients asked
//! for, decide what to say in its next block, and tell clients what happened.

use crate::codec::{encode_block, Entry};
use crate::ledger::{Event, Ledger, Outcome};
use crate::{AccountId, Amount, Escrow, EscrowId, Op, Round, ValidatorId};
use std::collections::BTreeMap;

/// A message from a validator to a client, sent over that client's
/// authenticated channel. A client treats a notice as final once `f + 1`
/// validators have sent the same one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Notice {
    /// To the sender: the operation executed with this outcome.
    Receipt { op: Op, outcome: Outcome, round: Round },
    /// To the payee: this transfer was applied in your favour.
    Credit { op: Op, round: Round },
    /// To the beneficiary and the arbitrator: an escrow naming you is open.
    EscrowOpened { id: EscrowId, escrow: Escrow, round: Round },
    /// To the escrow's parties other than the one who acted: it is settled.
    EscrowClosed { id: EscrowId, to_beneficiary: Amount, to_depositor: Amount, by: AccountId, round: Round },
    /// To the sender: the operation was dropped without a quorum.
    Expired { op: Op },
}

pub struct Validator {
    id: ValidatorId,
    ledger: Ledger,
    /// Operations received from their senders, one per `(sender, nonce)`.
    requests: BTreeMap<(AccountId, u64), Op>,
}

impl Validator {
    pub fn new(id: ValidatorId, ledger: Ledger) -> Self {
        Self { id, ledger, requests: BTreeMap::new() }
    }

    /// Restore a validator from persisted ledger state and accepted client
    /// requests. Requests whose nonce is already spent or that do not match
    /// their key are dropped.
    pub fn from_parts(id: ValidatorId, ledger: Ledger, mut requests: BTreeMap<(AccountId, u64), Op>) -> Self {
        requests.retain(|&(sender, nonce), op| {
            (op.sender(), op.nonce()) == (sender, nonce)
                && ledger.next_nonce(sender).is_some_and(|next| nonce >= next)
        });
        Self { id, ledger, requests }
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Accepted client operations still awaiting execution.
    pub fn requests(&self) -> &BTreeMap<(AccountId, u64), Op> {
        &self.requests
    }

    /// Replace the ledger with a verified checkpoint, forgetting any local
    /// requests whose nonce has already been executed.
    pub fn install_ledger(&mut self, ledger: Ledger) {
        self.ledger = ledger;
        let ledger = &self.ledger;
        self.requests.retain(|(sender, nonce), _| ledger.next_nonce(*sender).is_some_and(|next| *nonce >= next));
    }

    /// An operation arrived on the authenticated channel of account
    /// `channel`. Returns whether it was taken up. Only the sender itself
    /// can ask, and only the first request for a nonce counts: a validator
    /// that vouched for two different operations under one nonce could help
    /// both to a quorum.
    pub fn on_request(&mut self, channel: AccountId, op: Op) -> bool {
        let key = (op.sender(), op.nonce());
        if channel != op.sender() || !self.ledger.admissible(&op) || self.requests.contains_key(&key) {
            return false;
        }
        self.requests.insert(key, op);
        true
    }

    /// The block this validator wants to propose next: a vouch for every
    /// pending proposal that matches a request it holds, and a proposal for
    /// every request not yet in the log.
    pub fn next_block(&self) -> Vec<u8> {
        let mut entries = Vec::new();
        let mut in_log = Vec::new();
        for ((round, index), op, attesters) in self.ledger.candidates() {
            if self.requests.get(&(op.sender(), op.nonce())) == Some(op) {
                in_log.push(*op);
                if !attesters.contains(&self.id) {
                    entries.push(Entry::Attest { round, index });
                }
            }
        }
        for op in self.requests.values() {
            if !in_log.contains(op) && self.ledger.admissible(op) {
                entries.push(Entry::Propose(*op));
            }
        }
        entries.truncate(self.ledger.params().max_entries);
        encode_block(&entries)
    }

    /// Apply a delivered block. Returns the notices to send, each with the
    /// account it is for.
    pub fn on_block(&mut self, round: Round, proposer: ValidatorId, block: &[u8]) -> Vec<(AccountId, Notice)> {
        let mut notices = Vec::new();
        for event in self.ledger.apply_block(round, proposer, block) {
            match event {
                Event::Executed { op, outcome, round } => {
                    notices.push((op.sender(), Notice::Receipt { op, outcome, round }));
                    if let (Op::Transfer { to, .. }, Outcome::Applied) = (op, outcome) {
                        notices.push((to, Notice::Credit { op, round }));
                    }
                }
                Event::EscrowOpened { id, escrow, round } => {
                    let mut parties = vec![escrow.beneficiary, escrow.arbitrator];
                    parties.dedup();
                    for party in parties {
                        notices.push((party, Notice::EscrowOpened { id, escrow, round }));
                    }
                }
                Event::EscrowClosed { id, escrow, to_beneficiary, to_depositor, by, round } => {
                    let mut parties = vec![escrow.depositor, escrow.beneficiary, escrow.arbitrator];
                    parties.sort();
                    parties.dedup();
                    for party in parties.into_iter().filter(|p| *p != by) {
                        notices.push((party, Notice::EscrowClosed { id, to_beneficiary, to_depositor, by, round }));
                    }
                }
                Event::Expired { op } => {
                    // The sender has to ask again; do not keep proposing it.
                    if self.requests.get(&(op.sender(), op.nonce())) == Some(&op) {
                        self.requests.remove(&(op.sender(), op.nonce()));
                    }
                    notices.push((op.sender(), Notice::Expired { op }));
                }
            }
        }
        // Forget requests whose nonce is used up.
        let ledger = &self.ledger;
        self.requests.retain(|(sender, nonce), _| ledger.next_nonce(*sender).is_some_and(|next| *nonce >= next));
        notices
    }
}
