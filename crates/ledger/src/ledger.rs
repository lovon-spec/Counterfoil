//! Accounts, escrows, authorization and execution.

use crate::codec::{decode_block, Entry};
use crate::{AccountId, Amount, Escrow, EscrowId, Op, Round, ValidatorId, MAX_AMOUNT};
use std::collections::{BTreeMap, BTreeSet};

const SNAPSHOT_MAGIC: [u8; 4] = *b"ITLS";
const SNAPSHOT_VERSION: u32 = 1;

#[derive(Clone, Debug)]
pub struct Params {
    /// The fee account of each validator, indexed by validator id.
    pub validators: Vec<AccountId>,
    /// Distinct validators that must vouch for an operation before it executes.
    pub quorum: usize,
    /// Smallest fee an operation may carry.
    pub min_fee: Amount,
    /// Rounds a proposed operation may wait for its quorum before it is dropped.
    pub expiry_rounds: u64,
    /// How far ahead of an account's next nonce an operation may be.
    pub nonce_window: u64,
    /// Entries read from one block.
    pub max_entries: usize,
}

impl Params {
    /// Defaults for a committee tolerating `f` Byzantine validators: a quorum
    /// of `2f + 1`, so that a forged authorization needs the sender's key
    /// material at `f + 1` honest validators even when `f` validators collude.
    pub fn new(validators: Vec<AccountId>, f: usize) -> Self {
        let n = validators.len() as u64;
        Self { validators, quorum: 2 * f + 1, min_fee: 1, expiry_rounds: 16 * n, nonce_window: 32, max_entries: 1024 }
    }
}

/// Why an authorized operation was refused when it came to execute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// The operation's own fields make no sense: nothing to lock, an unknown
    /// party, or the depositor naming itself beneficiary or arbitrator.
    InvalidParameters,
    /// No open escrow has that id. It never existed or is already settled.
    NoSuchEscrow,
    /// The sender does not hold the role this operation needs.
    NotAuthorized,
    /// The depositor asked for its money back before it may.
    NotExpired,
    /// The arbitrator awarded more than the escrow holds.
    AmountExceedsEscrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// Fee paid, operation carried out.
    Applied,
    /// Fee paid, but the balance did not cover the amount.
    InsufficientFunds,
    /// The balance did not even cover the fee. Nothing moved.
    CannotPayFee,
    /// Fee paid, operation refused.
    Rejected(Reason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The operation was authorized and its nonce is used up.
    Executed { op: Op, outcome: Outcome, round: Round },
    /// Follows the `Executed` of an applied `OpenEscrow`.
    EscrowOpened { id: EscrowId, escrow: Escrow, round: Round },
    /// Follows the `Executed` of an applied release, refund or resolution.
    EscrowClosed { id: EscrowId, escrow: Escrow, to_beneficiary: Amount, to_depositor: Amount, by: AccountId, round: Round },
    /// The operation was proposed but dropped without a quorum. Its nonce is
    /// still free.
    Expired { op: Op },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Account {
    balance: Amount,
    next_nonce: u64,
}

#[derive(Clone, Debug)]
struct Candidate {
    op: Op,
    /// Validators that vouched, in order. The first proposed it.
    attesters: Vec<ValidatorId>,
    proposed_in: Round,
}

pub struct Ledger {
    params: Params,
    accounts: BTreeMap<AccountId, Account>,
    /// Open escrows. A settled escrow is removed.
    escrows: BTreeMap<EscrowId, Escrow>,
    /// Proposed operations waiting for a quorum, by block round and position.
    candidates: BTreeMap<(Round, u32), Candidate>,
    /// Authorized operations waiting for earlier nonces of the same account.
    authorized: BTreeMap<(AccountId, u64), Candidate>,
    /// Balances plus open escrows at genesis, and ever after.
    supply: u128,
}

impl Ledger {
    /// Create the ledger from the opening balances. Validator fee accounts
    /// that are not listed start at zero.
    pub fn new(params: Params, balances: &[(AccountId, Amount)]) -> Self {
        assert!(params.quorum >= 1 && params.quorum <= params.validators.len());
        let mut accounts: BTreeMap<AccountId, Account> =
            params.validators.iter().map(|&a| (a, Account::default())).collect();
        for &(id, balance) in balances {
            accounts.entry(id).or_default().balance = balance;
        }
        let supply: u128 = accounts.values().map(|a| a.balance as u128).sum();
        assert!(supply <= MAX_AMOUNT as u128, "total supply exceeds 56 bits");
        Self {
            params,
            accounts,
            escrows: BTreeMap::new(),
            candidates: BTreeMap::new(),
            authorized: BTreeMap::new(),
            supply,
        }
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    pub fn balance(&self, account: AccountId) -> Option<Amount> {
        self.accounts.get(&account).map(|a| a.balance)
    }

    pub fn next_nonce(&self, account: AccountId) -> Option<u64> {
        self.accounts.get(&account).map(|a| a.next_nonce)
    }

    pub fn balances(&self) -> BTreeMap<AccountId, Amount> {
        self.accounts.iter().map(|(id, a)| (*id, a.balance)).collect()
    }

    pub fn escrow(&self, id: EscrowId) -> Option<&Escrow> {
        self.escrows.get(&id)
    }

    /// The open escrows.
    pub fn escrows(&self) -> impl Iterator<Item = (EscrowId, &Escrow)> {
        self.escrows.iter().map(|(id, e)| (*id, e))
    }

    /// The sum held in open escrows.
    pub fn escrowed(&self) -> u128 {
        self.escrows.values().map(|e| e.amount as u128).sum()
    }

    /// All balances plus everything held in escrow, recomputed from the
    /// state. Equal to [`Self::genesis_supply`] at every moment.
    pub fn total(&self) -> u128 {
        self.accounts.values().map(|a| a.balance as u128).sum::<u128>() + self.escrowed()
    }

    pub fn genesis_supply(&self) -> u128 {
        self.supply
    }

    /// Proposed operations still waiting for a quorum, with their position
    /// in the log and the validators that have vouched so far.
    pub fn candidates(&self) -> impl Iterator<Item = ((Round, u32), &Op, &[ValidatorId])> {
        self.candidates.iter().map(|(at, c)| (*at, &c.op, c.attesters.as_slice()))
    }

    /// Whether an operation may enter the log: its sender exists, its fee is
    /// at least the minimum, and its nonce is neither used up, nor too far
    /// ahead, nor already authorized. A transfer must also be well formed.
    ///
    /// Escrow operations are judged when they execute, against the state at
    /// that moment, and a refused one still uses up its nonce and pays its
    /// fee.
    pub fn admissible(&self, op: &Op) -> bool {
        let Some(sender) = self.accounts.get(&op.sender()) else { return false };
        let in_order = (self.params.min_fee..=MAX_AMOUNT).contains(&op.fee())
            && op.nonce() >= sender.next_nonce
            && op.nonce() - sender.next_nonce < self.params.nonce_window
            && !self.authorized.contains_key(&(op.sender(), op.nonce()));
        in_order
            && match *op {
                Op::Transfer { from, to, amount, .. } => {
                    from != to && self.accounts.contains_key(&to) && (1..=MAX_AMOUNT).contains(&amount)
                }
                _ => true,
            }
    }

    /// Apply the block that consensus delivered for `round`, proposed by
    /// validator `proposer`. Returns what happened, in order.
    pub fn apply_block(&mut self, round: Round, proposer: ValidatorId, block: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        if proposer as usize >= self.params.validators.len() {
            return events;
        }

        // Drop operations that have waited too long for a quorum.
        let expired: Vec<(Round, u32)> = self
            .candidates
            .iter()
            .filter(|(_, c)| c.proposed_in.saturating_add(self.params.expiry_rounds) < round)
            .map(|(at, _)| *at)
            .collect();
        for at in expired {
            let c = self.candidates.remove(&at).expect("listed above");
            events.push(Event::Expired { op: c.op });
        }

        for (index, entry) in decode_block(block, self.params.max_entries).into_iter().enumerate() {
            let at = match entry {
                Entry::Propose(op) => {
                    if !self.admissible(&op) {
                        continue;
                    }
                    // The same operation proposed again is a vouch for the first proposal.
                    let existing = self.candidates.iter().find(|(_, c)| c.op == op).map(|(at, _)| *at);
                    existing.unwrap_or_else(|| {
                        let at = (round, index as u32);
                        self.candidates.insert(at, Candidate { op, attesters: Vec::new(), proposed_in: round });
                        at
                    })
                }
                Entry::Attest { round, index } => (round, index),
            };
            let Some(candidate) = self.candidates.get_mut(&at) else { continue };
            if candidate.attesters.contains(&proposer) {
                continue;
            }
            candidate.attesters.push(proposer);
            if candidate.attesters.len() < self.params.quorum {
                continue;
            }

            // Authorized. Rival proposals for the same nonce can no longer win.
            let candidate = self.candidates.remove(&at).expect("present");
            let key = (candidate.op.sender(), candidate.op.nonce());
            let rivals: Vec<(Round, u32)> = self
                .candidates
                .iter()
                .filter(|(_, c)| (c.op.sender(), c.op.nonce()) == key)
                .map(|(at, _)| *at)
                .collect();
            for rival in rivals {
                let c = self.candidates.remove(&rival).expect("listed above");
                events.push(Event::Expired { op: c.op });
            }
            if self.admissible(&candidate.op) {
                self.authorized.insert(key, candidate);
                self.execute_ready(key.0, round, &mut events);
            }
        }
        events
    }

    /// Execute the account's authorized operations for as long as the next
    /// nonce is among them.
    fn execute_ready(&mut self, sender: AccountId, round: Round, events: &mut Vec<Event>) {
        loop {
            let nonce = self.accounts[&sender].next_nonce;
            let Some(candidate) = self.authorized.remove(&(sender, nonce)) else { return };
            let op = candidate.op;
            let account = self.accounts.get_mut(&sender).expect("admissible operations have a sender");
            account.next_nonce += 1;

            let mut effects = Vec::new();
            let outcome = if account.balance < op.fee() {
                Outcome::CannotPayFee
            } else {
                // The fee goes to the validators that vouched, in equal
                // shares; what does not divide goes to the first of them.
                account.balance -= op.fee();
                let share = op.fee() / candidate.attesters.len() as Amount;
                let remainder = op.fee() - share * candidate.attesters.len() as Amount;
                for (i, v) in candidate.attesters.iter().enumerate() {
                    let credit = share + if i == 0 { remainder } else { 0 };
                    self.credit(self.params.validators[*v as usize], credit);
                }
                self.carry_out(op, round, &mut effects)
            };
            events.push(Event::Executed { op, outcome, round });
            events.append(&mut effects);
            debug_assert_eq!(self.total(), self.supply, "supply changed while executing {op:?}");
        }
    }

    fn credit(&mut self, account: AccountId, amount: Amount) {
        self.accounts.get_mut(&account).expect("credited accounts exist").balance += amount;
    }

    /// Take `amount` from `account`, or report that it is not there.
    fn debit(&mut self, account: AccountId, amount: Amount) -> bool {
        let a = self.accounts.get_mut(&account).expect("debited accounts exist");
        if a.balance < amount {
            return false;
        }
        a.balance -= amount;
        true
    }

    /// The operation's own effect, after its fee has been paid.
    fn carry_out(&mut self, op: Op, round: Round, effects: &mut Vec<Event>) -> Outcome {
        match op {
            Op::Transfer { from, to, amount, .. } => {
                if !self.debit(from, amount) {
                    return Outcome::InsufficientFunds;
                }
                self.credit(to, amount);
                Outcome::Applied
            }
            Op::OpenEscrow { from, beneficiary, arbitrator, amount, expires_at_round, nonce, .. } => {
                // The depositor may be neither beneficiary nor arbitrator:
                // as its own judge it could take a bond back at will.
                let sensible = (1..=MAX_AMOUNT).contains(&amount)
                    && self.accounts.contains_key(&beneficiary)
                    && self.accounts.contains_key(&arbitrator)
                    && beneficiary != from
                    && arbitrator != from;
                if !sensible {
                    return Outcome::Rejected(Reason::InvalidParameters);
                }
                if !self.debit(from, amount) {
                    return Outcome::InsufficientFunds;
                }
                let id = EscrowId { depositor: from, nonce };
                let escrow = Escrow { depositor: from, beneficiary, arbitrator, amount, expires_at_round };
                self.escrows.insert(id, escrow);
                effects.push(Event::EscrowOpened { id, escrow, round });
                Outcome::Applied
            }
            Op::ReleaseEscrow { from, escrow_id, .. } => {
                let Some(escrow) = self.escrows.get(&escrow_id).copied() else {
                    return Outcome::Rejected(Reason::NoSuchEscrow);
                };
                if from != escrow.depositor {
                    return Outcome::Rejected(Reason::NotAuthorized);
                }
                self.close(escrow_id, escrow, escrow.amount, from, round, effects)
            }
            Op::RefundEscrow { from, escrow_id, .. } => {
                let Some(escrow) = self.escrows.get(&escrow_id).copied() else {
                    return Outcome::Rejected(Reason::NoSuchEscrow);
                };
                if from == escrow.depositor {
                    if escrow.expires_at_round == 0 || round < escrow.expires_at_round {
                        return Outcome::Rejected(Reason::NotExpired);
                    }
                } else if from != escrow.beneficiary {
                    return Outcome::Rejected(Reason::NotAuthorized);
                }
                self.close(escrow_id, escrow, 0, from, round, effects)
            }
            Op::ResolveEscrow { from, escrow_id, beneficiary_amount, .. } => {
                let Some(escrow) = self.escrows.get(&escrow_id).copied() else {
                    return Outcome::Rejected(Reason::NoSuchEscrow);
                };
                if from != escrow.arbitrator {
                    return Outcome::Rejected(Reason::NotAuthorized);
                }
                if beneficiary_amount > escrow.amount {
                    return Outcome::Rejected(Reason::AmountExceedsEscrow);
                }
                self.close(escrow_id, escrow, beneficiary_amount, from, round, effects)
            }
        }
    }

    /// Canonical binary snapshot of the entire ledger state (accounts, nonces,
    /// open escrows, pending candidates and authorized operations). Every
    /// validator at the same committed round produces identical bytes.
    pub fn encode_snapshot(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());

        out.extend_from_slice(&(self.accounts.len() as u32).to_le_bytes());
        for (&id, a) in &self.accounts {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&a.balance.to_le_bytes());
            out.extend_from_slice(&a.next_nonce.to_le_bytes());
        }

        out.extend_from_slice(&(self.escrows.len() as u32).to_le_bytes());
        for (&id, e) in &self.escrows {
            out.extend_from_slice(&id.depositor.to_le_bytes());
            out.extend_from_slice(&id.nonce.to_le_bytes());
            out.extend_from_slice(&e.beneficiary.to_le_bytes());
            out.extend_from_slice(&e.arbitrator.to_le_bytes());
            out.extend_from_slice(&e.amount.to_le_bytes());
            out.extend_from_slice(&e.expires_at_round.to_le_bytes());
        }

        let encode_candidate = |out: &mut Vec<u8>, c: &Candidate| {
            c.op.encode(out);
            out.extend_from_slice(&c.proposed_in.to_le_bytes());
            out.extend_from_slice(&(c.attesters.len() as u32).to_le_bytes());
            for &v in &c.attesters {
                out.extend_from_slice(&v.to_le_bytes());
            }
        };

        out.extend_from_slice(&(self.candidates.len() as u32).to_le_bytes());
        for (&(round, index), c) in &self.candidates {
            out.extend_from_slice(&round.to_le_bytes());
            out.extend_from_slice(&index.to_le_bytes());
            encode_candidate(&mut out, c);
        }

        out.extend_from_slice(&(self.authorized.len() as u32).to_le_bytes());
        for (&(sender, nonce), c) in &self.authorized {
            out.extend_from_slice(&sender.to_le_bytes());
            out.extend_from_slice(&nonce.to_le_bytes());
            encode_candidate(&mut out, c);
        }

        out
    }

    /// Restore a ledger from a canonical snapshot produced by
    /// [`Self::encode_snapshot`], verifying canonical ordering, bounds,
    /// account/escrow invariants and conservation of `genesis_balances` supply.
    pub fn from_snapshot(params: Params, genesis_balances: &[(AccountId, Amount)], bytes: &[u8]) -> Option<Self> {
        let genesis = Ledger::new(params.clone(), genesis_balances);
        let expected_supply = genesis.supply;
        let n_validators = params.validators.len();

        let mut at = 0usize;
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let end = at.checked_add(n)?;
            let chunk = bytes.get(*at..end)?;
            *at = end;
            Some(chunk)
        };
        let read_u32 = |at: &mut usize| -> Option<u32> { Some(u32::from_le_bytes(take(at, 4)?.try_into().ok()?)) };
        let read_u64 = |at: &mut usize| -> Option<u64> { Some(u64::from_le_bytes(take(at, 8)?.try_into().ok()?)) };

        if take(&mut at, 4)? != SNAPSHOT_MAGIC || read_u32(&mut at)? != SNAPSHOT_VERSION {
            return None;
        }

        // Accounts (strictly ascending AccountId, exact same account set as genesis).
        let account_count = read_u32(&mut at)? as usize;
        if account_count != genesis.accounts.len() {
            return None;
        }
        let mut accounts = BTreeMap::new();
        let mut prev_id: Option<AccountId> = None;
        let mut total: u128 = 0;
        for _ in 0..account_count {
            let id = read_u32(&mut at)?;
            if prev_id.is_some_and(|p| id <= p) || !genesis.accounts.contains_key(&id) {
                return None;
            }
            prev_id = Some(id);
            let balance = read_u64(&mut at)?;
            let next_nonce = read_u64(&mut at)?;
            if balance > MAX_AMOUNT {
                return None;
            }
            total = total.checked_add(balance as u128)?;
            accounts.insert(id, Account { balance, next_nonce });
        }

        // Open escrows (strictly ascending EscrowId).
        let escrow_count = read_u32(&mut at)? as usize;
        let mut escrows = BTreeMap::new();
        let mut prev_escrow: Option<EscrowId> = None;
        for _ in 0..escrow_count {
            let depositor = read_u32(&mut at)?;
            let nonce = read_u64(&mut at)?;
            let id = EscrowId { depositor, nonce };
            if prev_escrow.is_some_and(|p| id <= p) {
                return None;
            }
            prev_escrow = Some(id);
            let beneficiary = read_u32(&mut at)?;
            let arbitrator = read_u32(&mut at)?;
            let amount = read_u64(&mut at)?;
            let expires_at_round = read_u64(&mut at)?;
            if !(1..=MAX_AMOUNT).contains(&amount)
                || !accounts.contains_key(&depositor)
                || !accounts.contains_key(&beneficiary)
                || !accounts.contains_key(&arbitrator)
                || beneficiary == depositor
                || arbitrator == depositor
            {
                return None;
            }
            total = total.checked_add(amount as u128)?;
            escrows.insert(id, Escrow { depositor, beneficiary, arbitrator, amount, expires_at_round });
        }

        if total != expected_supply {
            return None;
        }

        let read_candidate = |at: &mut usize| -> Option<Candidate> {
            let (op, used) = Op::decode(bytes.get(*at..)?)?;
            *at += used;
            let proposed_in = read_u64(at)?;
            let count = read_u32(at)? as usize;
            if count == 0 || count > n_validators {
                return None;
            }
            let mut attesters = Vec::with_capacity(count);
            let mut seen = BTreeSet::new();
            for _ in 0..count {
                let v = read_u32(at)?;
                if v as usize >= n_validators || !seen.insert(v) {
                    return None;
                }
                attesters.push(v);
            }
            Some(Candidate { op, attesters, proposed_in })
        };

        // Pending candidates (strictly ascending (round, index)).
        let cand_count = read_u32(&mut at)? as usize;
        let mut candidates = BTreeMap::new();
        let mut prev_cand: Option<(Round, u32)> = None;
        for _ in 0..cand_count {
            let round = read_u64(&mut at)?;
            let index = read_u32(&mut at)?;
            if prev_cand.is_some_and(|p| (round, index) <= p) {
                return None;
            }
            prev_cand = Some((round, index));
            let c = read_candidate(&mut at)?;
            if c.proposed_in != round || c.attesters.len() >= params.quorum || !accounts.contains_key(&c.op.sender()) {
                return None;
            }
            candidates.insert((round, index), c);
        }

        // Authorized operations waiting on earlier nonces (strictly ascending (sender, nonce)).
        let auth_count = read_u32(&mut at)? as usize;
        let mut authorized = BTreeMap::new();
        let mut prev_auth: Option<(AccountId, u64)> = None;
        for _ in 0..auth_count {
            let sender = read_u32(&mut at)?;
            let nonce = read_u64(&mut at)?;
            if prev_auth.is_some_and(|p| (sender, nonce) <= p) {
                return None;
            }
            prev_auth = Some((sender, nonce));
            let c = read_candidate(&mut at)?;
            let acc = accounts.get(&sender)?;
            if (c.op.sender(), c.op.nonce()) != (sender, nonce)
                || nonce <= acc.next_nonce
                || c.attesters.len() < params.quorum
            {
                return None;
            }
            authorized.insert((sender, nonce), c);
        }

        if at != bytes.len() {
            return None;
        }
        Some(Self { params, accounts, escrows, candidates, authorized, supply: expected_supply })
    }

    /// Settle an open escrow: `to_beneficiary` to the beneficiary, the rest
    /// to the depositor. The record is removed, so it cannot settle twice.
    fn close(
        &mut self,
        id: EscrowId,
        escrow: Escrow,
        to_beneficiary: Amount,
        by: AccountId,
        round: Round,
        effects: &mut Vec<Event>,
    ) -> Outcome {
        self.escrows.remove(&id);
        let to_depositor = escrow.amount - to_beneficiary;
        self.credit(escrow.beneficiary, to_beneficiary);
        self.credit(escrow.depositor, to_depositor);
        effects.push(Event::EscrowClosed { id, escrow, to_beneficiary, to_depositor, by, round });
        Outcome::Applied
    }
}
