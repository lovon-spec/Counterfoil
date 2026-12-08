//! The consensus state machine of one party. Rule numbers in comments refer
//! to `docs/consensus.md`.

use crate::{Config, Fingerprint, Fingerprinter, Msg, Output, PartyId, Proposal, Round};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Messages for rounds more than this far beyond the current round are
/// ignored. Without a limit, one Byzantine party could make a correct party
/// keep state for any number of rounds. The price: a correct party that
/// falls further behind than this loses messages it would need, and has to
/// catch up by state transfer, which does not exist yet.
const ROUND_WINDOW: Round = 4096;

/// Rounds kept below the delivered log. Everything older is forgotten; see
/// "Pruning" in `docs/consensus.md` for what that costs and why it is safe.
const RETAIN_ROUNDS: Round = 256;

/// Marks a timer as the leader's delayed proposal instead of the round
/// timeout. Round numbers never reach this bit.
const PROPOSE_TIMER: Round = 1 << 63;

#[derive(Default)]
struct RoundState {
    // --- reliable broadcast of the proposal ---
    /// Proposals this party holds for the round.
    known: Vec<Proposal>,
    /// `fps[i][k]`: fingerprint of `known[i]` shared with party `k`.
    fps: Vec<Vec<Fingerprint>>,
    init_seen: bool,
    my_echo: Option<usize>,
    my_ready: Option<usize>,
    /// First Echo and first Ready received from each party.
    echo: BTreeMap<PartyId, Fingerprint>,
    ready: BTreeMap<PartyId, Fingerprint>,
    pulled: BTreeSet<PartyId>,
    /// Pulled parties whose one answer has been received.
    answered: BTreeSet<PartyId>,
    served: BTreeSet<PartyId>,
    /// The proposal reliable broadcast delivered.
    proposal: Option<Proposal>,
    // --- reliable notification of the timeout flag ---
    raise_from: BTreeSet<PartyId>,
    accept_from: BTreeSet<PartyId>,
    sent_accept: bool,
    disabled: bool,
    // --- round logic ---
    commit_from: BTreeSet<PartyId>,
    committed: bool,
    safe: bool,
    voted: bool,
    raised: bool,
}

pub struct Node<F: Fingerprinter> {
    me: PartyId,
    cfg: Config,
    fp: F,
    curr: Round,
    rounds: BTreeMap<Round, RoundState>,
    /// The last round whose chain has been delivered; 0 is genesis.
    last_output: Round,
    /// Rounds above `last_output` whose proposal has been delivered. Only
    /// these can become safe or be delivered, so only these are scanned.
    open: BTreeSet<Round>,
    /// Blocks submitted here and not yet seen in the delivered log.
    pending: VecDeque<Vec<u8>>,
    /// Rounds whose broadcast or notification state changed.
    dirty: BTreeSet<Round>,
    out: Vec<Output>,
    consistent: bool,
    /// Rounds below this are pruned and their messages ignored.
    floor: Round,
    /// How long a leader with nothing to propose waits before proposing an
    /// empty block. Zero: not at all.
    idle_delay: u64,
}

fn encode(round: Round, proposal: &Proposal) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(26 + proposal.block.len());
    bytes.extend_from_slice(b"itl.rbc.v1");
    bytes.extend_from_slice(&round.to_le_bytes());
    bytes.extend_from_slice(&proposal.parent.to_le_bytes());
    bytes.extend_from_slice(&proposal.block);
    bytes
}

impl<F: Fingerprinter> Node<F> {
    pub fn new(me: PartyId, cfg: Config, fp: F) -> Self {
        assert!(cfg.n >= 3 * cfg.f + 1, "consensus needs n >= 3f + 1");
        assert!(cfg.n > 1, "a committee of one has nobody to agree with");
        assert!((me as usize) < cfg.n);
        Self {
            me,
            cfg,
            fp,
            curr: 0,
            rounds: BTreeMap::new(),
            last_output: 0,
            open: BTreeSet::new(),
            pending: VecDeque::new(),
            dirty: BTreeSet::new(),
            out: Vec::new(),
            consistent: true,
            floor: 0,
            idle_delay: 0,
        }
    }

    pub fn current_round(&self) -> Round {
        self.curr
    }

    /// False if this party ever saw a committed round that does not extend
    /// its delivered log. That cannot happen with at most `f` Byzantine
    /// parties; if it does, the party stops delivering.
    pub fn is_consistent(&self) -> bool {
        self.consistent
    }

    /// Number of rounds this party holds state for.
    pub fn tracked_rounds(&self) -> usize {
        self.rounds.len()
    }

    /// Number of proposals this party holds for `round`.
    pub fn known_proposals(&self, round: Round) -> usize {
        self.rounds.get(&round).map_or(0, |rs| rs.known.len())
    }

    /// Queue a block to propose when this party next leads a round.
    pub fn submit(&mut self, block: Vec<u8>) {
        if !block.is_empty() {
            self.pending.push_back(block);
        }
    }

    /// Replace everything queued with one block: what this party will
    /// propose the next time it leads. An application that builds its block
    /// from current state calls this whenever that state changes.
    /// Make a leader that has nothing to propose wait `delay` time units
    /// before proposing an empty block, so that an idle committee does not
    /// run rounds, and spend pad, as fast as the network allows. The round
    /// timeout must exceed the delay plus seven message delays.
    pub fn set_idle_delay(&mut self, delay: u64) {
        self.idle_delay = delay;
    }

    /// The lowest round this party still holds state for.
    pub fn pruned_below(&self) -> Round {
        self.floor
    }

    pub fn set_proposal(&mut self, block: Vec<u8>) {
        self.pending.clear();
        self.submit(block);
    }

    pub fn start(&mut self) -> Vec<Output> {
        if self.curr == 0 {
            self.enter(1);
            self.progress();
        }
        std::mem::take(&mut self.out)
    }

    pub fn on_timer(&mut self, round: Round) -> Vec<Output> {
        if round & PROPOSE_TIMER != 0 {
            // The idle delay has passed: propose whatever there is by now.
            let round = round & !PROPOSE_TIMER;
            if round == self.curr && self.cfg.leader(round) == self.me {
                self.propose(round);
                self.progress();
            }
            return std::mem::take(&mut self.out);
        }
        // Rule 5: time out the current round unless already voted.
        if round == self.curr {
            let rs = self.rounds.entry(round).or_default();
            if !rs.voted && !rs.raised {
                rs.raised = true;
                rs.raise_from.insert(self.me);
                self.broadcast(Msg::Raise { round });
                self.dirty.insert(round);
                self.progress();
            }
        }
        std::mem::take(&mut self.out)
    }

    pub fn on_message(&mut self, from: PartyId, msg: Msg) -> Vec<Output> {
        let round = msg.round();
        if from as usize >= self.cfg.n || from == self.me || round == 0 {
            return Vec::new();
        }
        if round < self.floor || round > self.curr.saturating_add(ROUND_WINDOW) {
            return Vec::new();
        }
        let leader = self.cfg.leader(round);
        match msg {
            Msg::Init { proposal, .. } => {
                // RBC rule 2: echo the first Init from the round's leader.
                let seen = self.rounds.entry(round).or_default().init_seen;
                if from == leader && !seen {
                    self.rounds.entry(round).or_default().init_seen = true;
                    if let Some(idx) = self.add_known(round, proposal) {
                        self.send_echo(round, idx);
                    }
                }
            }
            Msg::Echo { fp, .. } => {
                self.rounds.entry(round).or_default().echo.entry(from).or_insert(fp);
            }
            Msg::Ready { fp, .. } => {
                self.rounds.entry(round).or_default().ready.entry(from).or_insert(fp);
            }
            Msg::Pull { .. } => {
                // RBC rule 6: hand over the proposal we sent Ready for.
                let rs = self.rounds.entry(round).or_default();
                if let Some(idx) = rs.my_ready {
                    if rs.served.insert(from) {
                        let proposal = rs.known[idx].clone();
                        self.out.push(Output::Send { to: from, msg: Msg::Content { round, proposal } });
                    }
                }
            }
            Msg::Content { proposal, .. } => {
                // RBC rule 7: accept content only if it is what the sender's
                // own Ready vouched for, and only one answer per pull. The
                // sender knows the pair's key and could otherwise supply any
                // number of contents under one fingerprint.
                let rs = self.rounds.entry(round).or_default();
                if rs.pulled.contains(&from) && rs.answered.insert(from) && proposal.parent < round {
                    if let Some(&claimed) = rs.ready.get(&from) {
                        if self.fp.fingerprint(from, &encode(round, &proposal)) == claimed {
                            self.add_known(round, proposal);
                        }
                    }
                }
            }
            Msg::Commit { .. } => {
                self.rounds.entry(round).or_default().commit_from.insert(from);
            }
            Msg::Raise { .. } => {
                self.rounds.entry(round).or_default().raise_from.insert(from);
            }
            Msg::Accept { .. } => {
                self.rounds.entry(round).or_default().accept_from.insert(from);
            }
        }
        self.dirty.insert(round);
        self.progress();
        std::mem::take(&mut self.out)
    }

    fn others(&self) -> impl Iterator<Item = PartyId> {
        let me = self.me;
        (0..self.cfg.n as PartyId).filter(move |&k| k != me)
    }

    fn broadcast(&mut self, msg: Msg) {
        for to in self.others() {
            self.out.push(Output::Send { to, msg: msg.clone() });
        }
    }

    /// Record a proposal for `round` and compute its fingerprint with every
    /// peer. Returns its index, or `None` if it is malformed.
    fn add_known(&mut self, round: Round, proposal: Proposal) -> Option<usize> {
        if proposal.parent >= round {
            return None;
        }
        let rs = self.rounds.entry(round).or_default();
        if let Some(idx) = rs.known.iter().position(|p| *p == proposal) {
            return Some(idx);
        }
        let bytes = encode(round, &proposal);
        let me = self.me;
        let fps = (0..self.cfg.n as PartyId)
            .map(|k| if k == me { [0u8; 16] } else { self.fp.fingerprint(k, &bytes) })
            .collect();
        rs.known.push(proposal);
        rs.fps.push(fps);
        Some(rs.known.len() - 1)
    }

    fn send_echo(&mut self, round: Round, idx: usize) {
        let rs = self.rounds.get_mut(&round).expect("round exists");
        rs.my_echo = Some(idx);
        for to in (0..self.cfg.n as PartyId).filter(|&k| k != self.me) {
            let fp = rs.fps[idx][to as usize];
            self.out.push(Output::Send { to, msg: Msg::Echo { round, fp } });
        }
    }

    /// Reliable broadcast rules 3, 4 and 5 for one round.
    fn broadcast_progress(&mut self, round: Round) {
        let (cfg, me) = (self.cfg, self.me);
        let Some(rs) = self.rounds.get_mut(&round) else { return };
        let support = |votes: &BTreeMap<PartyId, Fingerprint>, fps: &[Fingerprint]| {
            votes.iter().filter(|(k, fp)| fps[**k as usize] == **fp).count()
        };
        let mut delivered_now = false;
        for idx in 0..rs.known.len() {
            let echoes = support(&rs.echo, &rs.fps[idx]) + usize::from(rs.my_echo == Some(idx));
            let readies = support(&rs.ready, &rs.fps[idx]) + usize::from(rs.my_ready == Some(idx));
            if rs.my_ready.is_none() && (echoes >= cfg.echo_quorum() || readies >= cfg.f + 1) {
                rs.my_ready = Some(idx);
                for to in (0..cfg.n as PartyId).filter(|&k| k != me) {
                    let fp = rs.fps[idx][to as usize];
                    self.out.push(Output::Send { to, msg: Msg::Ready { round, fp } });
                }
            }
            let readies = support(&rs.ready, &rs.fps[idx]) + usize::from(rs.my_ready == Some(idx));
            if rs.proposal.is_none() && readies >= 2 * cfg.f + 1 {
                rs.proposal = Some(rs.known[idx].clone());
                delivered_now = true;
            }
        }
        if rs.proposal.is_none() {
            let unmatched: Vec<PartyId> = rs
                .ready
                .iter()
                .filter(|(k, fp)| !rs.fps.iter().any(|fps| fps[**k as usize] == **fp))
                .map(|(k, _)| *k)
                .collect();
            // Any f + 1 senders include a correct one, and all correct
            // parties send Ready for the same content, so f + 1 pulls suffice.
            if unmatched.len() >= cfg.f + 1 {
                for to in unmatched {
                    if rs.pulled.len() > cfg.f {
                        break;
                    }
                    if rs.pulled.insert(to) {
                        self.out.push(Output::Send { to, msg: Msg::Pull { round } });
                    }
                }
            }
        }
        if delivered_now && round > self.last_output {
            self.open.insert(round);
        }
    }

    /// Reliable notification rules 2 to 4 and round rule 7 for one round.
    fn notification_progress(&mut self, round: Round) {
        let (cfg, me) = (self.cfg, self.me);
        let Some(rs) = self.rounds.get_mut(&round) else { return };
        if !rs.sent_accept && (rs.raise_from.len() >= cfg.quorum() || rs.accept_from.len() >= cfg.f + 1) {
            rs.sent_accept = true;
            rs.accept_from.insert(me);
            self.broadcast(Msg::Accept { round });
        }
        let rs = self.rounds.get_mut(&round).expect("round exists");
        if rs.accept_from.len() >= 2 * cfg.f + 1 {
            rs.disabled = true;
        }
        if rs.commit_from.len() >= cfg.quorum() {
            rs.committed = true;
        }
    }

    fn is_safe(&self, round: Round) -> bool {
        round == 0 || self.rounds.get(&round).is_some_and(|rs| rs.safe)
    }

    fn is_disabled(&self, round: Round) -> bool {
        self.rounds.get(&round).is_some_and(|rs| rs.disabled)
    }

    fn safe_parent(&self, round: Round, parent: Round) -> bool {
        parent < round && self.is_safe(parent) && (parent + 1..round).all(|x| self.is_disabled(x))
    }

    /// Run every enabled rule until nothing changes.
    fn progress(&mut self) {
        loop {
            while let Some(round) = self.dirty.pop_first() {
                self.broadcast_progress(round);
                self.notification_progress(round);
            }
            let mut changed = false;

            // Rule 3: mark rounds safe. Rounds at or below the delivered
            // log cannot matter any more.
            let candidates: Vec<(Round, Round)> = self
                .open
                .iter()
                .filter_map(|r| {
                    let rs = self.rounds.get(r).filter(|rs| !rs.safe)?;
                    rs.proposal.as_ref().map(|p| (*r, p.parent))
                })
                .collect();
            for (round, parent) in candidates {
                if self.safe_parent(round, parent) {
                    self.rounds.get_mut(&round).expect("round exists").safe = true;
                    changed = true;
                }
            }

            // Rule 4: vote to commit the current round.
            let curr = self.curr;
            let rs = self.rounds.entry(curr).or_default();
            if rs.safe && !rs.raised && !rs.voted {
                rs.voted = true;
                rs.commit_from.insert(self.me);
                self.broadcast(Msg::Commit { round: curr });
                self.dirty.insert(curr);
                changed = true;
            }

            // Rule 9: move to the next round.
            let rs = self.rounds.entry(curr).or_default();
            if (rs.safe && (rs.voted || rs.raised)) || rs.disabled {
                self.enter(curr + 1);
                changed = true;
            }

            self.deliver();
            if !changed && self.dirty.is_empty() {
                break;
            }
        }
    }

    /// Rule 1, and rule 2 if this party leads the round.
    fn enter(&mut self, round: Round) {
        self.curr = round;
        self.rounds.entry(round).or_default();
        self.out.push(Output::SetTimer { round, after: self.cfg.round_timeout });
        if self.cfg.leader(round) != self.me {
            return;
        }
        if self.idle_delay > 0 && self.pending.is_empty() {
            self.out.push(Output::SetTimer { round: round | PROPOSE_TIMER, after: self.idle_delay });
            return;
        }
        self.propose(round);
    }

    /// Rule 2: propose for the round this party leads.
    fn propose(&mut self, round: Round) {
        if self.rounds.entry(round).or_default().init_seen {
            return;
        }
        // The highest safe parent. Every round below `round` was left
        // through rule 9, so each is safe or disabled and the scan ends.
        let mut parent = round - 1;
        while !self.is_safe(parent) {
            if parent == 0 || !self.is_disabled(parent) {
                return;
            }
            parent -= 1;
        }
        // Propose the first pending block that this party has not already
        // proposed on the chain it is extending. Only its own proposals
        // count: the same bytes from another leader are another statement.
        // In the ledger, two leaders vouching for one operation produce
        // identical blocks, and each vouch has to be made.
        let mut on_chain: Vec<&[u8]> = Vec::new();
        let mut at = parent;
        while at > self.last_output {
            let Some(p) = self.rounds.get(&at).and_then(|rs| rs.proposal.as_ref()) else { break };
            if self.cfg.leader(at) == self.me {
                on_chain.push(&p.block);
            }
            at = p.parent;
        }
        let block = self.pending.iter().find(|b| !on_chain.contains(&b.as_slice())).cloned().unwrap_or_default();

        let proposal = Proposal { parent, block };
        self.rounds.entry(round).or_default().init_seen = true;
        if let Some(idx) = self.add_known(round, proposal.clone()) {
            self.broadcast(Msg::Init { round, proposal });
            self.send_echo(round, idx);
            self.dirty.insert(round);
        }
    }

    /// Rule 8: deliver the chain of the highest committed, safe round.
    fn deliver(&mut self) {
        if !self.consistent {
            return;
        }
        let ready = |r: &Round| self.rounds.get(r).is_some_and(|rs| rs.committed && rs.safe);
        let Some(tip) = self.open.iter().rev().copied().find(ready) else {
            return;
        };
        let mut chain = Vec::new();
        let mut at = tip;
        while at > self.last_output {
            let p = self.rounds[&at].proposal.as_ref().expect("safe rounds have a proposal");
            chain.push((at, p.block.clone()));
            at = p.parent;
        }
        if at != self.last_output {
            // A committed round that bypasses the delivered log.
            self.consistent = false;
            return;
        }
        for (round, block) in chain.into_iter().rev() {
            if !block.is_empty() {
                // Its own delivered block need not be proposed again.
                if self.cfg.leader(round) == self.me {
                    self.pending.retain(|b| *b != block);
                }
                self.out.push(Output::Deliver { round, block });
            }
        }
        self.last_output = tip;
        self.open = self.open.split_off(&(tip + 1));
        // Forget rounds far below the delivered log.
        let floor = self.last_output.min(self.curr).saturating_sub(RETAIN_ROUNDS);
        if floor > self.floor {
            self.floor = floor;
            self.rounds = self.rounds.split_off(&floor);
        }
    }
}
